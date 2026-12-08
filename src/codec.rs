use anyhow::{bail, Result};
use bytes::{BufMut, Bytes, BytesMut};
use rusty_opus::{Application, OpusDecoder, OpusEncoder};
use serde::{Deserialize, Serialize};

pub const PACKET_MAGIC: u8 = 0x50; // 'P'
pub const PACKET_VERSION: u8 = 1;
pub const HEADER_LEN: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PayloadType {
    Pcm16 = 0,
    ImaAdpcm = 1,
    Silence = 2,
    Opus = 3,
}

impl TryFrom<u8> for PayloadType {
    type Error = anyhow::Error;

    fn try_from(value: u8) -> Result<Self> {
        match value {
            0 => Ok(Self::Pcm16),
            1 => Ok(Self::ImaAdpcm),
            2 => Ok(Self::Silence),
            3 => Ok(Self::Opus),
            other => bail!("unknown payload type: {other}"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CodecKind {
    Pcm16,
    #[serde(rename = "adpcm")]
    ImaAdpcm,
    Opus,
}

impl CodecKind {
    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "pcm16" | "pcm" => Some(Self::Pcm16),
            "adpcm" | "ima_adpcm" | "ima-adpcm" => Some(Self::ImaAdpcm),
            "opus" => Some(Self::Opus),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ChannelMode {
    Mono = 1,
    Stereo = 2,
}

impl ChannelMode {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Mono),
            2 => Some(Self::Stereo),
            _ => None,
        }
    }

    pub fn count(self) -> usize {
        self as usize
    }
}

/// Captured stereo 16-bit PCM frame (interleaved `[L0, R0, L1, R1, ...]`).
#[derive(Debug, Clone)]
pub struct RawAudioFrame {
    pub seq: u32,
    pub timestamp_ms: u32,
    pub sample_rate: u32,
    /// Interleaved stereo i16 samples; length is `frame_count * 2` (or empty if `is_silence` with `frame_count` derived from `silence_frames`).
    pub samples: Vec<i16>,
    /// Number of stereo sample frames represented by this packet.
    pub frame_count: u16,
    pub is_silence: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedPacket {
    pub payload_type: PayloadType,
    pub channels: ChannelMode,
    pub seq: u32,
    pub timestamp_ms: u32,
    pub frame_count: u16,
    /// Decoded interleaved i16 samples (`frame_count * channels`). Empty for `Silence`.
    pub samples: Vec<i16>,
}

const STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

const INDEX_TABLE: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

#[derive(Debug, Clone, Default)]
pub struct ImaAdpcmEncoderState {
    step_index: [u8; 2],
}

impl ImaAdpcmEncoderState {
    pub fn reset(&mut self) {
        self.step_index = [0, 0];
    }
}

pub struct OpusStreamEncoder {
    encoder: OpusEncoder,
    channels: ChannelMode,
    pcm_f32: Vec<f32>,
    packet_buf: Vec<u8>,
}

impl OpusStreamEncoder {
    pub fn new(channels: ChannelMode) -> Result<Self> {
        let mut encoder =
            OpusEncoder::new(48_000, channels.count(), Application::RestrictedLowDelay)
                .map_err(|e| anyhow::anyhow!("failed to init OpusEncoder: {e:?}"))?;
        encoder.bitrate_bps = match channels {
            ChannelMode::Stereo => 128_000,
            ChannelMode::Mono => 64_000,
        };
        Ok(Self {
            encoder,
            channels,
            pcm_f32: Vec::with_capacity(2880 * 2),
            packet_buf: vec![0u8; 1500],
        })
    }

    /// Encodes a `RawAudioFrame` to an Opus packet (resampling to 48 kHz if needed).
    /// Returns `(opus_frame_count_48k, packet_bytes)`.
    pub fn encode_frame(&mut self, frame: &RawAudioFrame) -> Result<(u16, &[u8])> {
        let src_frames = frame.frame_count as usize;
        let ch = self.channels.count();
        let target_frames = nearest_valid_opus_frames(frame.sample_rate, src_frames);

        self.pcm_f32.clear();
        if frame.sample_rate == 48_000 && src_frames == target_frames {
            match self.channels {
                ChannelMode::Stereo => {
                    for &s in &frame.samples[..src_frames * 2] {
                        self.pcm_f32.push(s as f32 / 32768.0);
                    }
                }
                ChannelMode::Mono => {
                    for &[l, r] in frame.samples[..src_frames * 2].as_chunks::<2>().0 {
                        self.pcm_f32
                            .push(((l as i32 + r as i32) as f32) / 65536.0);
                    }
                }
            }
        } else {
            let ratio = (src_frames as f64) / (target_frames as f64);
            for i in 0..target_frames {
                let pos = i as f64 * ratio;
                let idx = (pos as usize).min(src_frames.saturating_sub(1));
                let next = (idx + 1).min(src_frames.saturating_sub(1));
                let frac = (pos - idx as f64) as f32;
                let l0 = frame.samples[idx * 2] as f32 / 32768.0;
                let r0 = frame.samples[idx * 2 + 1] as f32 / 32768.0;
                let l1 = frame.samples[next * 2] as f32 / 32768.0;
                let r1 = frame.samples[next * 2 + 1] as f32 / 32768.0;
                let l = l0 * (1.0 - frac) + l1 * frac;
                let r = r0 * (1.0 - frac) + r1 * frac;
                if ch == 2 {
                    self.pcm_f32.push(l);
                    self.pcm_f32.push(r);
                } else {
                    self.pcm_f32.push((l + r) * 0.5);
                }
            }
        }

        let len = self
            .encoder
            .encode(&self.pcm_f32, target_frames, &mut self.packet_buf)
            .map_err(|e| anyhow::anyhow!("Opus encode error: {e:?}"))?;
        Ok((target_frames as u16, &self.packet_buf[..len]))
    }
}

fn nearest_valid_opus_frames(sample_rate: u32, src_frames: usize) -> usize {
    const VALID: [usize; 6] = [120, 240, 480, 960, 1920, 2880];
    let scaled = ((src_frames as u64 * 48_000) / sample_rate.max(1) as u64) as usize;
    *VALID
        .iter()
        .min_by_key(|&&v| v.abs_diff(scaled))
        .unwrap_or(&480)
}

#[derive(Default)]
pub struct ClientEncoderState {
    pub adpcm: ImaAdpcmEncoderState,
    opus: Option<OpusStreamEncoder>,
}

impl ClientEncoderState {
    pub fn reset(&mut self) {
        self.adpcm.reset();
        self.opus = None;
    }

    pub fn encode(
        &mut self,
        frame: &RawAudioFrame,
        codec: CodecKind,
        channels: ChannelMode,
    ) -> Bytes {
        if frame.is_silence || frame.frame_count == 0 || frame.samples.is_empty() {
            let mut buf = BytesMut::with_capacity(HEADER_LEN + 2);
            write_header(
                &mut buf,
                PayloadType::Silence,
                channels,
                frame.seq,
                frame.timestamp_ms,
            );
            buf.put_u16_le(frame.frame_count);
            self.adpcm.reset();
            return buf.freeze();
        }

        if codec == CodecKind::Opus {
            let need_init = self
                .opus
                .as_ref()
                .is_none_or(|enc| enc.channels != channels);
            if need_init {
                self.opus = OpusStreamEncoder::new(channels).ok();
            }
            if let Some(enc) = &mut self.opus {
                if let Ok((opus_frames, pkt)) = enc.encode_frame(frame) {
                    let mut buf = BytesMut::with_capacity(HEADER_LEN + 2 + pkt.len());
                    write_header(
                        &mut buf,
                        PayloadType::Opus,
                        channels,
                        frame.seq,
                        frame.timestamp_ms,
                    );
                    buf.put_u16_le(opus_frames);
                    buf.extend_from_slice(pkt);
                    return buf.freeze();
                }
            }
            // Fallback to PCM16 if Opus init/encode unexpectedly fails
            return encode_frame(frame, CodecKind::Pcm16, channels, &mut self.adpcm);
        }

        encode_frame(frame, codec, channels, &mut self.adpcm)
    }
}

#[inline]
fn encode_adpcm_nibble(sample: i16, predictor: &mut i32, step_index: &mut i32) -> u8 {
    let step = STEP_TABLE[*step_index as usize];
    let mut diff = sample as i32 - *predictor;
    let mut nibble: u8 = 0;

    if diff < 0 {
        nibble = 8;
        diff = -diff;
    }

    let mut delta = step >> 3;
    if diff >= step {
        nibble |= 4;
        diff -= step;
        delta += step;
    }
    if diff >= (step >> 1) {
        nibble |= 2;
        diff -= step >> 1;
        delta += step >> 1;
    }
    if diff >= (step >> 2) {
        nibble |= 1;
        delta += step >> 2;
    }

    if (nibble & 8) != 0 {
        *predictor -= delta;
    } else {
        *predictor += delta;
    }
    *predictor = (*predictor).clamp(-32768, 32767);

    *step_index = (*step_index + INDEX_TABLE[nibble as usize]).clamp(0, 88);
    nibble
}

#[inline]
fn decode_adpcm_nibble(nibble: u8, predictor: &mut i32, step_index: &mut i32) -> i16 {
    let step = STEP_TABLE[*step_index as usize];
    let mut delta = step >> 3;
    if (nibble & 4) != 0 {
        delta += step;
    }
    if (nibble & 2) != 0 {
        delta += step >> 1;
    }
    if (nibble & 1) != 0 {
        delta += step >> 2;
    }
    if (nibble & 8) != 0 {
        *predictor -= delta;
    } else {
        *predictor += delta;
    }
    *predictor = (*predictor).clamp(-32768, 32767);
    *step_index = (*step_index + INDEX_TABLE[(nibble & 0x0F) as usize]).clamp(0, 88);
    *predictor as i16
}

#[inline]
fn downmix_stereo_to_mono(l: i16, r: i16) -> i16 {
    ((l as i32 + r as i32) >> 1) as i16
}

fn write_header(
    buf: &mut BytesMut,
    payload_type: PayloadType,
    channels: ChannelMode,
    seq: u32,
    timestamp_ms: u32,
) {
    buf.put_u8(PACKET_MAGIC);
    buf.put_u8(PACKET_VERSION);
    buf.put_u8(payload_type as u8);
    buf.put_u8(channels as u8);
    buf.put_u32_le(seq);
    buf.put_u32_le(timestamp_ms);
}

/// Encodes a `RawAudioFrame` into the compact binary WebSocket wire format.
pub fn encode_frame(
    frame: &RawAudioFrame,
    codec: CodecKind,
    channels: ChannelMode,
    adpcm_state: &mut ImaAdpcmEncoderState,
) -> Bytes {
    if frame.is_silence || frame.frame_count == 0 || frame.samples.is_empty() {
        let mut buf = BytesMut::with_capacity(HEADER_LEN + 2);
        write_header(
            &mut buf,
            PayloadType::Silence,
            channels,
            frame.seq,
            frame.timestamp_ms,
        );
        buf.put_u16_le(frame.frame_count);
        adpcm_state.reset();
        return buf.freeze();
    }

    let n = frame.frame_count as usize;
    match codec {
        CodecKind::Pcm16 => {
            let payload_bytes = n * channels.count() * 2;
            let mut buf = BytesMut::with_capacity(HEADER_LEN + payload_bytes);
            write_header(
                &mut buf,
                PayloadType::Pcm16,
                channels,
                frame.seq,
                frame.timestamp_ms,
            );
            match channels {
                ChannelMode::Stereo => {
                    for &s in &frame.samples[..n * 2] {
                        buf.put_i16_le(s);
                    }
                }
                ChannelMode::Mono => {
                    for &[l, r] in frame.samples[..n * 2].as_chunks::<2>().0 {
                        buf.put_i16_le(downmix_stereo_to_mono(l, r));
                    }
                }
            }
            buf.freeze()
        }
        CodecKind::ImaAdpcm => {
            let payload_bytes = match channels {
                ChannelMode::Stereo => 2 + 8 + (n - 1),
                ChannelMode::Mono => 2 + 4 + (n - 1).div_ceil(2),
            };
            let mut buf = BytesMut::with_capacity(HEADER_LEN + payload_bytes);
            write_header(
                &mut buf,
                PayloadType::ImaAdpcm,
                channels,
                frame.seq,
                frame.timestamp_ms,
            );
            buf.put_u16_le(frame.frame_count);

            match channels {
                ChannelMode::Stereo => {
                    let mut pred_l = frame.samples[0] as i32;
                    let mut pred_r = frame.samples[1] as i32;
                    let mut idx_l = (adpcm_state.step_index[0] as i32).clamp(0, 88);
                    let mut idx_r = (adpcm_state.step_index[1] as i32).clamp(0, 88);

                    buf.put_i16_le(pred_l as i16);
                    buf.put_u8(idx_l as u8);
                    buf.put_u8(0);
                    buf.put_i16_le(pred_r as i16);
                    buf.put_u8(idx_r as u8);
                    buf.put_u8(0);

                    for i in 1..n {
                        let l = frame.samples[i * 2];
                        let r = frame.samples[i * 2 + 1];
                        let nl = encode_adpcm_nibble(l, &mut pred_l, &mut idx_l);
                        let nr = encode_adpcm_nibble(r, &mut pred_r, &mut idx_r);
                        buf.put_u8((nl & 0x0F) | ((nr & 0x0F) << 4));
                    }

                    adpcm_state.step_index[0] = idx_l as u8;
                    adpcm_state.step_index[1] = idx_r as u8;
                }
                ChannelMode::Mono => {
                    let s0 = downmix_stereo_to_mono(frame.samples[0], frame.samples[1]);
                    let mut pred = s0 as i32;
                    let mut idx = (adpcm_state.step_index[0] as i32).clamp(0, 88);

                    buf.put_i16_le(s0);
                    buf.put_u8(idx as u8);
                    buf.put_u8(0);

                    let mut i = 1;
                    while i < n {
                        let s1 = downmix_stereo_to_mono(
                            frame.samples[i * 2],
                            frame.samples[i * 2 + 1],
                        );
                        let n1 = encode_adpcm_nibble(s1, &mut pred, &mut idx);
                        let n2 = if i + 1 < n {
                            let s2 = downmix_stereo_to_mono(
                                frame.samples[(i + 1) * 2],
                                frame.samples[(i + 1) * 2 + 1],
                            );
                            encode_adpcm_nibble(s2, &mut pred, &mut idx)
                        } else {
                            0
                        };
                        buf.put_u8((n1 & 0x0F) | ((n2 & 0x0F) << 4));
                        i += 2;
                    }

                    adpcm_state.step_index[0] = idx as u8;
                }
            }

            buf.freeze()
        }
        CodecKind::Opus => {
            let mut tmp = ClientEncoderState::default();
            tmp.encode(frame, CodecKind::Opus, channels)
        }
    }
}

/// Decodes a binary WebSocket packet back into samples (used for verification and tests).
pub fn decode_packet(data: &[u8]) -> Result<DecodedPacket> {
    if data.len() < HEADER_LEN {
        bail!("packet too short: {} bytes", data.len());
    }
    if data[0] != PACKET_MAGIC {
        bail!("invalid packet magic: 0x{:02x}", data[0]);
    }
    if data[1] != PACKET_VERSION {
        bail!("unsupported packet version: {}", data[1]);
    }

    let payload_type = PayloadType::try_from(data[2])?;
    let channels =
        ChannelMode::from_u8(data[3]).ok_or_else(|| anyhow::anyhow!("invalid channel count"))?;
    let seq = u32::from_le_bytes(data[4..8].try_into()?);
    let timestamp_ms = u32::from_le_bytes(data[8..12].try_into()?);
    let payload = &data[HEADER_LEN..];

    match payload_type {
        PayloadType::Silence => {
            if payload.len() < 2 {
                bail!("silence packet missing frame_count");
            }
            let frame_count = u16::from_le_bytes(payload[0..2].try_into()?);
            Ok(DecodedPacket {
                payload_type,
                channels,
                seq,
                timestamp_ms,
                frame_count,
                samples: Vec::new(),
            })
        }
        PayloadType::Pcm16 => {
            let bytes_per_frame = channels.count() * 2;
            if !payload.len().is_multiple_of(bytes_per_frame) {
                bail!("pcm16 payload length not aligned to frame size");
            }
            let frame_count = (payload.len() / bytes_per_frame) as u16;
            let mut samples = Vec::with_capacity(payload.len() / 2);
            for &[b0, b1] in payload.as_chunks::<2>().0 {
                samples.push(i16::from_le_bytes([b0, b1]));
            }
            Ok(DecodedPacket {
                payload_type,
                channels,
                seq,
                timestamp_ms,
                frame_count,
                samples,
            })
        }
        PayloadType::ImaAdpcm => {
            if payload.len() < 2 {
                bail!("adpcm packet missing frame_count");
            }
            let frame_count = u16::from_le_bytes(payload[0..2].try_into()?);
            let n = frame_count as usize;
            if n == 0 {
                bail!("adpcm packet has zero frame_count");
            }

            let mut offset = 2usize;
            match channels {
                ChannelMode::Stereo => {
                    let expected = 2 + 8 + (n - 1);
                    if payload.len() < expected {
                        bail!("adpcm stereo payload truncated");
                    }
                    let mut pred_l = i16::from_le_bytes([payload[offset], payload[offset + 1]]) as i32;
                    let mut idx_l = (payload[offset + 2] as i32).clamp(0, 88);
                    offset += 4;
                    let mut pred_r = i16::from_le_bytes([payload[offset], payload[offset + 1]]) as i32;
                    let mut idx_r = (payload[offset + 2] as i32).clamp(0, 88);
                    offset += 4;

                    let mut samples = Vec::with_capacity(n * 2);
                    samples.push(pred_l as i16);
                    samples.push(pred_r as i16);

                    for i in 0..(n - 1) {
                        let byte = payload[offset + i];
                        let s_l = decode_adpcm_nibble(byte & 0x0F, &mut pred_l, &mut idx_l);
                        let s_r = decode_adpcm_nibble((byte >> 4) & 0x0F, &mut pred_r, &mut idx_r);
                        samples.push(s_l);
                        samples.push(s_r);
                    }

                    Ok(DecodedPacket {
                        payload_type,
                        channels,
                        seq,
                        timestamp_ms,
                        frame_count,
                        samples,
                    })
                }
                ChannelMode::Mono => {
                    let expected = 2 + 4 + (n - 1).div_ceil(2);
                    if payload.len() < expected {
                        bail!("adpcm mono payload truncated");
                    }
                    let mut pred = i16::from_le_bytes([payload[offset], payload[offset + 1]]) as i32;
                    let mut idx = (payload[offset + 2] as i32).clamp(0, 88);
                    offset += 4;

                    let mut samples = Vec::with_capacity(n);
                    samples.push(pred as i16);

                    let mut decoded = 1usize;
                    let mut byte_idx = 0usize;
                    while decoded < n {
                        let byte = payload[offset + byte_idx];
                        byte_idx += 1;
                        samples.push(decode_adpcm_nibble(byte & 0x0F, &mut pred, &mut idx));
                        decoded += 1;
                        if decoded < n {
                            samples.push(decode_adpcm_nibble(
                                (byte >> 4) & 0x0F,
                                &mut pred,
                                &mut idx,
                            ));
                            decoded += 1;
                        }
                    }

                    Ok(DecodedPacket {
                        payload_type,
                        channels,
                        seq,
                        timestamp_ms,
                        frame_count,
                        samples,
                    })
                }
            }
        }
        PayloadType::Opus => {
            if payload.len() < 3 {
                bail!("opus packet too short");
            }
            let frame_count = u16::from_le_bytes(payload[0..2].try_into()?);
            let n = frame_count as usize;
            let mut decoder = OpusDecoder::new(48_000, channels.count())
                .map_err(|e| anyhow::anyhow!("failed to init OpusDecoder: {e:?}"))?;
            let mut out_f32 = vec![0.0f32; n * channels.count()];
            let decoded_frames = decoder
                .decode(&payload[2..], n, &mut out_f32)
                .map_err(|e| anyhow::anyhow!("Opus decode error: {e:?}"))?;
            let samples = out_f32[..decoded_frames * channels.count()]
                .iter()
                .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16)
                .collect();
            Ok(DecodedPacket {
                payload_type,
                channels,
                seq,
                timestamp_ms,
                frame_count: decoded_frames as u16,
                samples,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;

    fn sine_stereo_frame(seq: u32, frame_count: u16) -> RawAudioFrame {
        let mut samples = Vec::with_capacity(frame_count as usize * 2);
        for i in 0..frame_count as usize {
            let t = i as f64 / 48000.0;
            let l = ((TAU * 440.0 * t).sin() * 14000.0) as i16;
            let r = ((TAU * 660.0 * t).sin() * 14000.0) as i16;
            samples.push(l);
            samples.push(r);
        }
        RawAudioFrame {
            seq,
            timestamp_ms: seq * 10,
            sample_rate: 48000,
            samples,
            frame_count,
            is_silence: false,
        }
    }

    fn compute_snr_db(orig: &[i16], decoded: &[i16]) -> f64 {
        assert_eq!(orig.len(), decoded.len());
        let mut sig = 0.0f64;
        let mut err = 0.0f64;
        for (&a, &b) in orig.iter().zip(decoded.iter()) {
            let af = a as f64;
            let diff = af - b as f64;
            sig += af * af;
            err += diff * diff;
        }
        if err == 0.0 {
            return 100.0;
        }
        10.0 * (sig / err).log10()
    }

    #[test]
    fn pcm16_stereo_and_mono_roundtrip() {
        let frame = sine_stereo_frame(7, 480);
        let mut state = ImaAdpcmEncoderState::default();

        let bytes_st = encode_frame(&frame, CodecKind::Pcm16, ChannelMode::Stereo, &mut state);
        let dec_st = decode_packet(&bytes_st).unwrap();
        assert_eq!(dec_st.payload_type, PayloadType::Pcm16);
        assert_eq!(dec_st.channels, ChannelMode::Stereo);
        assert_eq!(dec_st.seq, 7);
        assert_eq!(dec_st.frame_count, 480);
        assert_eq!(dec_st.samples, frame.samples);

        let bytes_mo = encode_frame(&frame, CodecKind::Pcm16, ChannelMode::Mono, &mut state);
        let dec_mo = decode_packet(&bytes_mo).unwrap();
        assert_eq!(dec_mo.channels, ChannelMode::Mono);
        assert_eq!(dec_mo.samples.len(), 480);
        assert_eq!(
            dec_mo.samples[10],
            ((frame.samples[20] as i32 + frame.samples[21] as i32) >> 1) as i16
        );
    }

    #[test]
    fn adpcm_stereo_and_mono_roundtrip_snr() {
        let mut state = ImaAdpcmEncoderState::default();
        // Warm up 2 frames so step_index adapts from cold start (0) to signal level
        for seq in 0..2 {
            let warm = sine_stereo_frame(seq, 480);
            let _ = encode_frame(&warm, CodecKind::ImaAdpcm, ChannelMode::Stereo, &mut state);
        }

        for n in [480u16, 481u16] {
            let frame = sine_stereo_frame(3, n);

            let bytes_st =
                encode_frame(&frame, CodecKind::ImaAdpcm, ChannelMode::Stereo, &mut state);
            let dec_st = decode_packet(&bytes_st).unwrap();
            assert_eq!(dec_st.payload_type, PayloadType::ImaAdpcm);
            assert_eq!(dec_st.channels, ChannelMode::Stereo);
            assert_eq!(dec_st.samples.len(), n as usize * 2);
            let snr_st = compute_snr_db(&frame.samples, &dec_st.samples);
            assert!(snr_st > 32.0, "stereo ADPCM SNR too low: {snr_st:.2} dB");

            let bytes_mo =
                encode_frame(&frame, CodecKind::ImaAdpcm, ChannelMode::Mono, &mut state);
            let dec_mo = decode_packet(&bytes_mo).unwrap();
            assert_eq!(dec_mo.channels, ChannelMode::Mono);
            assert_eq!(dec_mo.samples.len(), n as usize);
            let mono_ref: Vec<i16> = frame
                .samples
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[l, r]| downmix_stereo_to_mono(l, r))
                .collect();
            let snr_mo = compute_snr_db(&mono_ref, &dec_mo.samples);
            assert!(snr_mo > 32.0, "mono ADPCM SNR too low: {snr_mo:.2} dB");
        }
    }

    #[test]
    fn silence_and_malformed_packets() {
        let mut state = ImaAdpcmEncoderState::default();
        let frame = RawAudioFrame {
            seq: 99,
            timestamp_ms: 990,
            sample_rate: 48000,
            samples: Vec::new(),
            frame_count: 480,
            is_silence: true,
        };
        let bytes = encode_frame(&frame, CodecKind::ImaAdpcm, ChannelMode::Stereo, &mut state);
        let dec = decode_packet(&bytes).unwrap();
        assert_eq!(dec.payload_type, PayloadType::Silence);
        assert_eq!(dec.seq, 99);
        assert_eq!(dec.frame_count, 480);
        assert!(dec.samples.is_empty());

        assert!(decode_packet(&[0x50, 1, 0]).is_err());
        assert!(decode_packet(&[0x00; 12]).is_err());
    }

    #[test]
    fn opus_stereo_and_mono_roundtrip() {
        let mut state = ClientEncoderState::default();
        for ch in [ChannelMode::Stereo, ChannelMode::Mono] {
            state.reset();
            let mut last_samples = Vec::new();
            for seq in 0..5u32 {
                let frame = sine_stereo_frame(seq, 480);
                let pkt = state.encode(&frame, CodecKind::Opus, ch);
                let dec = decode_packet(&pkt).unwrap();
                assert_eq!(dec.payload_type, PayloadType::Opus);
                assert_eq!(dec.channels, ch);
                assert_eq!(dec.frame_count, 480);
                assert_eq!(dec.samples.len(), 480 * ch.count());
                last_samples = dec.samples;
            }
            let rms: f64 = (last_samples
                .iter()
                .map(|&s| (s as f64) * (s as f64))
                .sum::<f64>()
                / last_samples.len() as f64)
                .sqrt();
            assert!(rms > 1500.0, "decoded Opus RMS too low for {ch:?}: {rms}");
        }
    }

    #[test]
    fn opus_44100_resampling_roundtrip() {
        let mut state = ClientEncoderState::default();
        let mut samples = Vec::with_capacity(441 * 2);
        for i in 0..441usize {
            let t = i as f64 / 44100.0;
            let v = ((TAU * 440.0 * t).sin() * 12000.0) as i16;
            samples.push(v);
            samples.push(v);
        }
        let frame = RawAudioFrame {
            seq: 1,
            timestamp_ms: 10,
            sample_rate: 44100,
            samples,
            frame_count: 441,
            is_silence: false,
        };
        let pkt = state.encode(&frame, CodecKind::Opus, ChannelMode::Stereo);
        let dec = decode_packet(&pkt).unwrap();
        assert_eq!(dec.payload_type, PayloadType::Opus);
        assert_eq!(dec.frame_count, 480);
        assert_eq!(dec.samples.len(), 960);
    }
}
