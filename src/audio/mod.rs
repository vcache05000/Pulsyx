pub mod synthetic;
#[cfg(target_os = "windows")]
pub mod wasapi_capture;

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::thread;

use anyhow::Result;
use tokio::sync::{broadcast, watch};

use crate::codec::RawAudioFrame;

#[derive(Debug, Clone)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Debug, Clone)]
pub struct CaptureConfig {
    pub device: Option<String>,
    pub sample_rate: u32,
    pub frame_ms: u32,
    pub silence_gate: bool,
    pub test_tone: bool,
}

/// Tracks continuous silence so DTX heartbeat frames can replace full audio packets.
#[derive(Debug, Clone)]
pub struct SilenceDetector {
    enabled: bool,
    holdover_frames: u32,
    heartbeat_interval_frames: u32,
    silent_frames: u32,
    since_heartbeat: u32,
    in_silence: bool,
}

impl SilenceDetector {
    pub fn new(enabled: bool, frame_ms: u32) -> Self {
        let frame_ms = frame_ms.max(1);
        let holdover_frames = 300u32.div_ceil(frame_ms);
        let heartbeat_interval_frames = 200u32.div_ceil(frame_ms);
        Self {
            enabled,
            holdover_frames,
            heartbeat_interval_frames,
            silent_frames: 0,
            since_heartbeat: 0,
            in_silence: false,
        }
    }

    /// Returns `Some(true)` to emit a silence heartbeat, `Some(false)` to emit full audio,
    /// or `None` to suppress this silent frame until the next heartbeat.
    pub fn observe(&mut self, samples: &[i16]) -> Option<bool> {
        if !self.enabled {
            return Some(false);
        }

        let is_quiet = samples.iter().all(|&s| s.abs() <= 2);
        if !is_quiet {
            self.silent_frames = 0;
            self.since_heartbeat = 0;
            self.in_silence = false;
            return Some(false);
        }

        self.silent_frames = self.silent_frames.saturating_add(1);
        if self.silent_frames <= self.holdover_frames {
            return Some(false);
        }

        if !self.in_silence {
            self.in_silence = true;
            self.since_heartbeat = 0;
            return Some(true);
        }

        self.since_heartbeat = self.since_heartbeat.saturating_add(1);
        if self.since_heartbeat >= self.heartbeat_interval_frames {
            self.since_heartbeat = 0;
            Some(true)
        } else {
            None
        }
    }

    /// Used when WASAPI event wait times out (device is idle/silent).
    pub fn tick_idle(&mut self) -> bool {
        if !self.enabled {
            return false;
        }
        if !self.in_silence {
            self.in_silence = true;
            self.silent_frames = self.holdover_frames.saturating_add(1);
            self.since_heartbeat = 0;
            return true;
        }
        self.silent_frames = self.silent_frames.saturating_add(1);
        self.since_heartbeat = self.since_heartbeat.saturating_add(1);
        if self.since_heartbeat >= self.heartbeat_interval_frames {
            self.since_heartbeat = 0;
            true
        } else {
            false
        }
    }
}

pub fn list_devices() -> Result<Vec<AudioDeviceInfo>> {
    #[cfg(target_os = "windows")]
    {
        wasapi_capture::list_render_devices()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(vec![AudioDeviceInfo {
            id: "synthetic-stereo".to_string(),
            name: "Synthetic Stereo Test Tone (non-Windows)".to_string(),
            is_default: true,
        }])
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct AudioLevels {
    pub rms_l: f32,
    pub rms_r: f32,
    pub peak_l: f32,
    pub peak_r: f32,
    pub is_silent: bool,
    pub frames_sent: u64,
    pub peak_capture_gap_ms: u32,
}

#[derive(Debug, Default)]
pub struct AudioTelemetry {
    rms_l: AtomicU32,
    rms_r: AtomicU32,
    peak_l: AtomicU32,
    peak_r: AtomicU32,
    is_silent: AtomicBool,
    frames_sent: AtomicU64,
    peak_capture_gap_ms: AtomicU32,
}

impl AudioTelemetry {
    pub fn update_from_stereo_i16(&self, samples: &[i16]) {
        if samples.is_empty() {
            return;
        }
        let mut sum_l = 0.0f64;
        let mut sum_r = 0.0f64;
        let mut max_l = 0.0f32;
        let mut max_r = 0.0f32;
        let mut count = 0usize;

        for &[l, r] in samples.as_chunks::<2>().0 {
            let fl = (l as f32 / 32768.0).abs();
            let fr = (r as f32 / 32768.0).abs();
            sum_l += (fl * fl) as f64;
            sum_r += (fr * fr) as f64;
            if fl > max_l {
                max_l = fl;
            }
            if fr > max_r {
                max_r = fr;
            }
            count += 1;
        }

        if count > 0 {
            let rms_l = ((sum_l / count as f64).sqrt() as f32).clamp(0.0, 1.0);
            let rms_r = ((sum_r / count as f64).sqrt() as f32).clamp(0.0, 1.0);
            self.rms_l.store(rms_l.to_bits(), Ordering::Relaxed);
            self.rms_r.store(rms_r.to_bits(), Ordering::Relaxed);
            self.peak_l
                .store(max_l.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
            self.peak_r
                .store(max_r.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        }
        self.is_silent.store(false, Ordering::Relaxed);
        self.frames_sent.fetch_add(1, Ordering::Relaxed);
    }

    pub fn record_capture_gap_ms(&self, gap_ms: u32) {
        self.peak_capture_gap_ms.fetch_max(gap_ms, Ordering::Relaxed);
    }

    pub fn mark_silent(&self) {
        self.rms_l.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.rms_r.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.peak_l.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.peak_r.store(0.0f32.to_bits(), Ordering::Relaxed);
        self.is_silent.store(true, Ordering::Relaxed);
    }

    pub fn reset(&self) {
        self.mark_silent();
        self.is_silent.store(false, Ordering::Relaxed);
        self.frames_sent.store(0, Ordering::Relaxed);
        self.peak_capture_gap_ms.store(0, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> AudioLevels {
        AudioLevels {
            rms_l: f32::from_bits(self.rms_l.load(Ordering::Relaxed)),
            rms_r: f32::from_bits(self.rms_r.load(Ordering::Relaxed)),
            peak_l: f32::from_bits(self.peak_l.load(Ordering::Relaxed)),
            peak_r: f32::from_bits(self.peak_r.load(Ordering::Relaxed)),
            is_silent: self.is_silent.load(Ordering::Relaxed),
            frames_sent: self.frames_sent.load(Ordering::Relaxed),
            peak_capture_gap_ms: self.peak_capture_gap_ms.load(Ordering::Relaxed),
        }
    }
}

pub fn spawn_capture(
    config: CaptureConfig,
    tx: broadcast::Sender<Arc<RawAudioFrame>>,
    device_name: Arc<RwLock<String>>,
    telemetry: Arc<AudioTelemetry>,
    shutdown: watch::Receiver<bool>,
) -> thread::JoinHandle<()> {
    thread::Builder::new()
        .name("pulsyx-audio-capture".to_string())
        .spawn(move || {
            #[cfg(target_os = "windows")]
            let use_synthetic = config.test_tone;
            #[cfg(not(target_os = "windows"))]
            let use_synthetic = true;

            if use_synthetic {
                synthetic::run_synthetic_capture(config, tx, device_name, telemetry, shutdown);
            } else {
                #[cfg(target_os = "windows")]
                wasapi_capture::run_wasapi_capture(config, tx, device_name, telemetry, shutdown);
            }
        })
        .expect("failed to spawn audio capture thread")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_detector_holdover_and_heartbeat() {
        let mut det = SilenceDetector::new(true, 10);
        let loud = vec![1000i16; 960];
        let quiet = vec![0i16; 960];

        assert_eq!(det.observe(&loud), Some(false));
        // 30 frames (300ms) of holdover still emit full audio
        for _ in 0..30 {
            assert_eq!(det.observe(&quiet), Some(false));
        }
        // First post-holdover frame emits silence immediately so the client doesn't underrun
        assert_eq!(det.observe(&quiet), Some(true));
        // Next 19 frames are suppressed, 20th emits silence heartbeat
        for _ in 0..19 {
            assert_eq!(det.observe(&quiet), None);
        }
        assert_eq!(det.observe(&quiet), Some(true));
        // Loud audio resumes immediately
        assert_eq!(det.observe(&loud), Some(false));
    }

    #[test]
    fn silence_detector_tick_idle_emits_immediately_on_transition() {
        let mut det = SilenceDetector::new(true, 10);
        let loud = vec![1000i16; 960];

        assert_eq!(det.observe(&loud), Some(false));
        // First idle tick transitions to silence immediately
        assert!(det.tick_idle());
        // Next 19 ticks are suppressed, 20th emits heartbeat
        for _ in 0..19 {
            assert!(!det.tick_idle());
        }
        assert!(det.tick_idle());
        // Loud audio clears in_silence so a subsequent idle transition emits immediately again
        assert_eq!(det.observe(&loud), Some(false));
        assert!(det.tick_idle());
    }

    #[test]
    fn audio_telemetry_tracks_levels_and_silence() {
        let tel = AudioTelemetry::default();
        let samples = vec![16384i16, -8192i16, 16384i16, -8192i16];
        tel.update_from_stereo_i16(&samples);
        tel.record_capture_gap_ms(14);
        tel.record_capture_gap_ms(9);
        let snap = tel.snapshot();
        assert!(!snap.is_silent);
        assert_eq!(snap.frames_sent, 1);
        assert_eq!(snap.peak_capture_gap_ms, 14);
        assert!((snap.peak_l - 0.5).abs() < 0.01);
        assert!((snap.peak_r - 0.25).abs() < 0.01);

        tel.mark_silent();
        let silent = tel.snapshot();
        assert!(silent.is_silent);
        assert_eq!(silent.rms_l, 0.0);
        assert_eq!(silent.peak_r, 0.0);
    }
}
