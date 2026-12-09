use std::collections::VecDeque;
use std::sync::{Arc, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use tokio::sync::{broadcast, watch};
use tracing::{debug, info, warn};
use wasapi::{
    initialize_mta, Device, DeviceEnumerator, DeviceState, Direction, SampleType, StreamMode,
    WasapiError, WaveFormat,
};

use super::{AudioDeviceInfo, AudioTelemetry, CaptureConfig, SilenceDetector};
use crate::codec::RawAudioFrame;

pub fn list_render_devices() -> Result<Vec<AudioDeviceInfo>> {
    let _ = initialize_mta();
    let enumerator = DeviceEnumerator::new().context("failed to create WASAPI DeviceEnumerator")?;
    let default_id = enumerator
        .get_default_device(Direction::Render)
        .and_then(|d| d.get_id())
        .ok();

    let collection = enumerator
        .get_device_collection(Direction::Render)
        .context("failed to enumerate render devices")?;

    let mut devices = Vec::new();
    for item in &collection {
        let Ok(dev) = item else { continue };
        let Ok(state) = dev.get_state() else { continue };
        if state != DeviceState::Active {
            continue;
        }
        let id = dev.get_id().unwrap_or_default();
        let name = dev
            .get_friendlyname()
            .unwrap_or_else(|_| "Unknown Audio Device".to_string());
        let is_default = default_id.as_deref() == Some(id.as_str());
        devices.push(AudioDeviceInfo {
            id,
            name,
            is_default,
        });
    }

    Ok(devices)
}

fn select_render_device(enumerator: &DeviceEnumerator, query: Option<&str>) -> Result<Device> {
    let Some(q) = query.map(str::trim).filter(|s| !s.is_empty()) else {
        return enumerator
            .get_default_device(Direction::Render)
            .context("no default Windows playback device found");
    };

    let q_lower = q.to_ascii_lowercase();
    let collection = enumerator
        .get_device_collection(Direction::Render)
        .context("failed to enumerate render devices")?;

    for item in &collection {
        let Ok(dev) = item else { continue };
        if dev.get_state().ok() != Some(DeviceState::Active) {
            continue;
        }
        let id = dev.get_id().unwrap_or_default();
        let name = dev.get_friendlyname().unwrap_or_default();
        if id == q || name.to_ascii_lowercase().contains(&q_lower) {
            return Ok(dev);
        }
    }

    Err(anyhow!("no active playback device matching '{q}'"))
}

fn elevate_capture_thread_priority() {
    const THREAD_PRIORITY_HIGHEST: i32 = 2;
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThread() -> *mut core::ffi::c_void;
        fn SetThreadPriority(h_thread: *mut core::ffi::c_void, n_priority: i32) -> i32;
    }
    // SAFETY: GetCurrentThread returns a pseudo-handle to the calling thread, and
    // SetThreadPriority with THREAD_PRIORITY_HIGHEST safely requests elevated scheduling.
    unsafe {
        let handle = GetCurrentThread();
        if SetThreadPriority(handle, THREAD_PRIORITY_HIGHEST) == 0 {
            debug!("failed to elevate WASAPI capture thread priority");
        }
    }
}

pub fn run_wasapi_capture(
    config: CaptureConfig,
    tx: broadcast::Sender<Arc<RawAudioFrame>>,
    device_name: Arc<RwLock<String>>,
    telemetry: Arc<AudioTelemetry>,
    shutdown: watch::Receiver<bool>,
) {
    elevate_capture_thread_priority();
    if let Err(err) = initialize_mta().ok() {
        warn!(?err, "COM MTA initialization returned an error");
    }

    let mut seq: u32 = 0;
    let start = Instant::now();

    while !*shutdown.borrow() {
        match capture_session(
            &config,
            &tx,
            &device_name,
            &telemetry,
            &shutdown,
            &mut seq,
            start,
        ) {
            Ok(()) => break,
            Err(err) => {
                if *shutdown.borrow() {
                    break;
                }
                warn!(?err, "WASAPI loopback session interrupted; re-acquiring device in 300ms");
                thread::sleep(Duration::from_millis(300));
            }
        }
    }
}

fn capture_session(
    config: &CaptureConfig,
    tx: &broadcast::Sender<Arc<RawAudioFrame>>,
    device_name: &Arc<RwLock<String>>,
    telemetry: &Arc<AudioTelemetry>,
    shutdown: &watch::Receiver<bool>,
    seq: &mut u32,
    start: Instant,
) -> Result<()> {
    let enumerator = DeviceEnumerator::new()?;
    let device = select_render_device(&enumerator, config.device.as_deref())?;
    let friendly = device
        .get_friendlyname()
        .unwrap_or_else(|_| "Windows Default Playback".to_string());

    if let Ok(mut guard) = device_name.write() {
        *guard = friendly.clone();
    }

    let mut audio_client = device.get_iaudioclient()?;
    let desired_format = WaveFormat::new(
        16,
        16,
        SampleType::Int,
        config.sample_rate as usize,
        2,
        None,
    );
    let buffer_hns = (config.frame_ms.max(10) as i64 * 2) * 10_000;

    let mut active_format = desired_format.clone();
    let mode = StreamMode::EventsShared {
        autoconvert: true,
        buffer_duration_hns: buffer_hns,
    };

    if let Err(err) = audio_client.initialize_client(&desired_format, Direction::Capture, mode, None) {
        debug!(?err, "autoconvert init failed, falling back to device mix format");
        let mix_format = audio_client.get_mixformat()?;
        let fallback_mode = StreamMode::EventsShared {
            autoconvert: false,
            buffer_duration_hns: buffer_hns,
        };
        audio_client.initialize_client(&mix_format, Direction::Capture, fallback_mode, None)?;
        active_format = mix_format;
    }

    let src_sample_rate = active_format.get_samplespersec();
    let src_channels = active_format.get_nchannels() as usize;
    let src_bits = active_format.get_bitspersample();
    let src_subformat = active_format.get_subformat()?;
    let src_block_align = active_format.get_blockalign() as usize;

    let h_event = audio_client.set_get_eventhandle()?;
    let capture_client = audio_client.get_audiocaptureclient()?;
    let buffer_frames = audio_client.get_buffer_size()? as usize;

    let mut raw_queue: VecDeque<u8> = VecDeque::with_capacity(buffer_frames * src_block_align * 4);
    let mut pcm_stereo: VecDeque<i16> = VecDeque::with_capacity(buffer_frames * 4);
    let mut detector = SilenceDetector::new(config.silence_gate, config.frame_ms);

    let out_frame_samples = (config.sample_rate as usize * config.frame_ms as usize) / 1000;
    let src_frame_samples = ((src_sample_rate as usize * config.frame_ms as usize) / 1000).max(1);
    let src_chunk_bytes = src_frame_samples * src_block_align;

    info!(
        device = %friendly,
        src_sample_rate,
        src_channels,
        src_bits,
        ?src_subformat,
        target_sample_rate = config.sample_rate,
        frame_ms = config.frame_ms,
        "WASAPI loopback capture started"
    );

    audio_client.start_stream()?;

    let mut last_frame_time = Instant::now();
    let mut last_active_frame_at: Option<Instant> = None;
    let frame_period = Duration::from_millis(config.frame_ms as u64);

    let result: Result<()> = (|| {
        while !*shutdown.borrow() {
            match h_event.wait_for_event(50) {
                Ok(()) => {}
                Err(WasapiError::EventTimeout) => {
                    // Normal in WASAPI loopback when no audio is playing on Windows
                    if last_frame_time.elapsed() >= frame_period && detector.tick_idle() {
                        last_frame_time = Instant::now();
                        last_active_frame_at = None;
                        let ts_ms = start.elapsed().as_millis() as u64;
                        telemetry.mark_silent();
                        let frame = Arc::new(RawAudioFrame {
                            seq: *seq,
                            timestamp_ms: ts_ms as u32,
                            sample_rate: config.sample_rate,
                            samples: Vec::new(),
                            frame_count: out_frame_samples as u16,
                            is_silence: true,
                        });
                        let _ = tx.send(frame);
                        *seq = seq.wrapping_add(1);
                    }
                    continue;
                }
                Err(e) => return Err(e.into()),
            }

            capture_client.read_from_device_to_deque(&mut raw_queue)?;

            while raw_queue.len() >= src_chunk_bytes {
                let raw_chunk: Vec<u8> = raw_queue.drain(..src_chunk_bytes).collect();
                convert_to_stereo_i16(
                    &raw_chunk,
                    src_channels,
                    src_bits,
                    src_subformat,
                    src_sample_rate,
                    config.sample_rate,
                    &mut pcm_stereo,
                );

                while pcm_stereo.len() >= out_frame_samples * 2 {
                    let samples: Vec<i16> = pcm_stereo.drain(..out_frame_samples * 2).collect();
                    last_frame_time = Instant::now();
                    let ts_ms = start.elapsed().as_millis() as u64;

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
                            seq: *seq,
                            timestamp_ms: ts_ms as u32,
                            sample_rate: config.sample_rate,
                            samples: if is_silence { Vec::new() } else { samples },
                            frame_count: out_frame_samples as u16,
                            is_silence,
                        });
                        let _ = tx.send(frame);
                        *seq = seq.wrapping_add(1);
                    }
                }
            }
        }
        Ok(())
    })();

    let _ = audio_client.stop_stream();
    result
}

fn convert_to_stereo_i16(
    raw: &[u8],
    channels: usize,
    bits: u16,
    subformat: SampleType,
    src_rate: u32,
    dst_rate: u32,
    out: &mut VecDeque<i16>,
) {
    if channels == 0 {
        return;
    }

    let bytes_per_sample = (bits / 8) as usize;
    if bytes_per_sample == 0 {
        return;
    }
    let frame_bytes = channels * bytes_per_sample;
    let total_frames = raw.len() / frame_bytes;
    if total_frames == 0 {
        return;
    }

    let mut stereo_buf = Vec::with_capacity(total_frames * 2);
    for frame in raw.chunks_exact(frame_bytes) {
        let l = read_sample_i16(&frame[0..bytes_per_sample], subformat, bits);
        let r = if channels >= 2 {
            read_sample_i16(&frame[bytes_per_sample..bytes_per_sample * 2], subformat, bits)
        } else {
            l
        };
        stereo_buf.push(l);
        stereo_buf.push(r);
    }

    if src_rate == dst_rate {
        out.extend(stereo_buf);
        return;
    }

    // Simple linear resampler fallback if driver rejected autoconvert
    let out_frames = ((total_frames as u64 * dst_rate as u64) / src_rate as u64).max(1) as usize;
    let ratio = (total_frames as f64) / (out_frames as f64);
    for i in 0..out_frames {
        let pos = i as f64 * ratio;
        let idx = (pos as usize).min(total_frames - 1);
        let next = (idx + 1).min(total_frames - 1);
        let frac = pos - idx as f64;
        let l = stereo_buf[idx * 2] as f64 * (1.0 - frac) + stereo_buf[next * 2] as f64 * frac;
        let r =
            stereo_buf[idx * 2 + 1] as f64 * (1.0 - frac) + stereo_buf[next * 2 + 1] as f64 * frac;
        out.push_back(l.round().clamp(-32768.0, 32767.0) as i16);
        out.push_back(r.round().clamp(-32768.0, 32767.0) as i16);
    }
}

#[inline]
fn read_sample_i16(bytes: &[u8], subformat: SampleType, bits: u16) -> i16 {
    match (subformat, bits) {
        (SampleType::Float, 32) => {
            let f = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            (f.clamp(-1.0, 1.0) * 32767.0).round() as i16
        }
        (SampleType::Int, 16) => i16::from_le_bytes([bytes[0], bytes[1]]),
        (SampleType::Int, 32) => {
            let v = i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            (v >> 16) as i16
        }
        (SampleType::Int, 24) => {
            let v = ((bytes[2] as i8 as i32) << 16) | ((bytes[1] as i32) << 8) | (bytes[0] as i32);
            (v >> 8) as i16
        }
        _ => 0,
    }
}
