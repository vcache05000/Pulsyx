use std::f64::consts::TAU;
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use tokio::sync::{broadcast, watch};
use tracing::info;

use super::{AudioTelemetry, CaptureConfig, SilenceDetector};
use crate::codec::RawAudioFrame;

/// Generates a pleasant stereo test signal paced in real time for testing without WASAPI.
pub fn run_synthetic_capture(
    config: CaptureConfig,
    tx: broadcast::Sender<Arc<RawAudioFrame>>,
    device_name: Arc<RwLock<String>>,
    telemetry: Arc<AudioTelemetry>,
    shutdown: watch::Receiver<bool>,
) {
    if let Ok(mut name) = device_name.write() {
        *name = "Synthetic Stereo Test Tone".to_string();
    }

    let sample_rate = config.sample_rate;
    let frame_ms = config.frame_ms;
    let frame_samples = (sample_rate as usize * frame_ms as usize) / 1000;
    let frame_dur = Duration::from_micros((frame_ms as u64) * 1000);

    let mut detector = SilenceDetector::new(config.silence_gate, frame_ms);
    let mut seq: u32 = 0;
    let mut sample_index: u64 = 0;
    let start = Instant::now();
    let mut next_tick = start;
    let mut last_active_frame_at: Option<Instant> = None;

    info!(
        sample_rate,
        frame_ms, "started synthetic stereo audio capture"
    );

    while !*shutdown.borrow() {
        let mut samples = Vec::with_capacity(frame_samples * 2);
        for _ in 0..frame_samples {
            let t = sample_index as f64 / sample_rate as f64;
            // Gentle 0.5 Hz amplitude pulse so VU meter and waveform visibly breathe
            let env = 0.55 + 0.45 * (TAU * 0.5 * t).sin();
            let l = ((TAU * 440.0 * t).sin() * 8000.0 * env) as i16;
            let r = ((TAU * 554.37 * t).sin() * 8000.0 * env) as i16;
            samples.push(l);
            samples.push(r);
            sample_index += 1;
        }

        let timestamp_ms = start.elapsed().as_millis() as u32;
        if let Some(is_silence) = detector.observe(&samples) {
            if is_silence {
                last_active_frame_at = None;
                telemetry.mark_silent();
            } else {
                let now = Instant::now();
                if let Some(prev) = last_active_frame_at {
                    let gap_ms = prev.elapsed().as_millis().min(u32::MAX as u128) as u32;
                    telemetry.record_capture_gap_ms(gap_ms);
                }
                last_active_frame_at = Some(now);
                telemetry.update_from_stereo_i16(&samples);
            }
            let frame = Arc::new(RawAudioFrame {
                seq,
                timestamp_ms,
                sample_rate,
                samples: if is_silence { Vec::new() } else { samples },
                frame_count: frame_samples as u16,
                is_silence,
            });
            let _ = tx.send(frame);
            seq = seq.wrapping_add(1);
        }

        next_tick += frame_dur;
        let now = Instant::now();
        if next_tick > now {
            thread::sleep(next_tick - now);
        } else if now.duration_since(next_tick) > Duration::from_millis(200) {
            next_tick = now;
        }
    }
}
