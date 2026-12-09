use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use bytes::{BufMut, Bytes, BytesMut};
use str0m::change::{SdpAnswer, SdpOffer};
use str0m::channel::ChannelId;
use str0m::format::Codec;
use str0m::media::{Frequency, MediaKind, MediaTime, Mid, Pt};
use str0m::net::{Protocol, Receive};
use str0m::rtp::Extension;
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc, RtcConfig};
use tokio::net::UdpSocket;
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};

use crate::codec::{
    sanitize_opus_bitrate, sanitize_opus_frame_ms, ChannelMode, ClientEncoderState, CodecKind,
    GainSmoother, OpusStreamEncoder, PayloadType, RawAudioFrame, PACKET_MAGIC,
};
use crate::network::{is_iphone_usb_ipv4, is_tailscale_ipv4, is_virtual_adapter_name};
use crate::server::{ClientStatsStore, ServerLogFn, VolumeState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WebrtcMode {
    Media,
    DataChannel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WebrtcConfig {
    pub codec: CodecKind,
    pub channels: ChannelMode,
    pub opus_frame_ms: u32,
    pub bitrate_bps: u32,
    pub red: bool,
}

#[derive(Debug, Clone, Copy)]
pub enum WebrtcControl {
    UpdateConfig(WebrtcConfig),
    Stop,
}

pub struct WebrtcOfferResult {
    pub answer_sdp: String,
    pub udp_port: u16,
    pub ctrl_tx: mpsc::Sender<WebrtcControl>,
    pub task: JoinHandle<()>,
}

/// Gathers local IPv4 host addresses for ICE host candidates.
/// If `preferred_ip` is a non-Tailscale IPv4 (e.g., local Wi-Fi LAN), it is ordered first;
/// otherwise Tailscale (`100.64.0.0/10`) is ordered first, then LAN IPv4s, then `127.0.0.1`.
pub fn collect_host_ips(preferred_ip: Option<IpAddr>) -> Vec<IpAddr> {
    let mut preferred_first = None;
    let mut tailscale = Vec::new();
    let mut lan = Vec::new();

    if let Some(IpAddr::V4(v4)) = preferred_ip {
        if !v4.is_unspecified() && !v4.is_loopback() && !v4.is_link_local() && !is_iphone_usb_ipv4(v4)
        {
            if is_tailscale_ipv4(v4) {
                tailscale.push(IpAddr::V4(v4));
            } else {
                preferred_first = Some(IpAddr::V4(v4));
            }
        }
    }

    if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
        for (name, ip) in ifaces {
            if is_virtual_adapter_name(&name) {
                continue;
            }
            if let IpAddr::V4(v4) = ip {
                if v4.is_unspecified()
                    || v4.is_loopback()
                    || v4.is_link_local()
                    || is_iphone_usb_ipv4(v4)
                {
                    continue;
                }
                let ip_addr = IpAddr::V4(v4);
                if Some(ip_addr) == preferred_first {
                    continue;
                }
                if is_tailscale_ipv4(v4) {
                    if !tailscale.contains(&ip_addr) {
                        tailscale.push(ip_addr);
                    }
                } else if !lan.contains(&ip_addr) {
                    lan.push(ip_addr);
                }
            }
        }
    }

    let mut out = Vec::with_capacity(tailscale.len() + lan.len() + 2);
    if let Some(p) = preferred_first {
        out.push(p);
    }
    out.extend(tailscale);
    out.extend(lan);
    let lo = IpAddr::V4(Ipv4Addr::LOCALHOST);
    if !out.contains(&lo) {
        out.push(lo);
    }
    out
}

/// Binds a UDP socket on `preferred_port`, falling back to an ephemeral port if busy.
pub async fn bind_udp_socket(preferred_port: u16) -> Result<UdpSocket> {
    if preferred_port != 0 {
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), preferred_port);
        if let Ok(sock) = UdpSocket::bind(addr).await {
            return Ok(sock);
        }
    }
    let fallback = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0);
    UdpSocket::bind(fallback)
        .await
        .context("failed to bind WebRTC UDP socket")
}

/// Matches a remote peer address to the best corresponding local ICE host candidate.
pub fn match_local_addr(remote: SocketAddr, candidates: &[SocketAddr]) -> SocketAddr {
    if candidates.is_empty() {
        return SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    }
    match remote.ip() {
        ip if ip.is_loopback() => candidates
            .iter()
            .copied()
            .find(|c| c.ip().is_loopback())
            .unwrap_or(candidates[0]),
        IpAddr::V4(v4) if is_tailscale_ipv4(v4) => candidates
            .iter()
            .copied()
            .find(|c| matches!(c.ip(), IpAddr::V4(cv4) if is_tailscale_ipv4(cv4)))
            .unwrap_or(candidates[0]),
        _ => candidates
            .iter()
            .copied()
            .find(|c| match c.ip() {
                IpAddr::V4(cv4) => !cv4.is_loopback() && !is_tailscale_ipv4(cv4),
                IpAddr::V6(cv6) => !cv6.is_loopback(),
            })
            .or_else(|| candidates.iter().copied().find(|c| !c.ip().is_loopback()))
            .unwrap_or(candidates[0]),
    }
}

/// Ensures the SDP answer advertises stereo/mono Opus parameters, target bitrate, and `ptime`.
pub fn ensure_opus_fmtp(
    sdp: &str,
    channels: ChannelMode,
    bitrate_bps: u32,
    opus_frame_ms: u32,
) -> String {
    let bps = sanitize_opus_bitrate(bitrate_bps);
    let frame_ms = sanitize_opus_frame_ms(opus_frame_ms);
    let frame_ms_str = frame_ms.to_string();
    let stereo_val = if channels == ChannelMode::Stereo {
        "1"
    } else {
        "0"
    };

    let mut opus_pt: Option<String> = None;
    for line in sdp.lines() {
        let trimmed = line.trim_end_matches('\r');
        if let Some(rest) = trimmed.strip_prefix("a=rtpmap:") {
            let mut parts = rest.split_whitespace();
            if let (Some(pt), Some(codec)) = (parts.next(), parts.next()) {
                if codec.to_ascii_lowercase().starts_with("opus/") {
                    opus_pt = Some(pt.to_string());
                    break;
                }
            }
        }
    }

    let Some(pt) = opus_pt else {
        return sdp.to_string();
    };

    let fmtp_prefix = format!("a=fmtp:{pt} ");
    let rtpmap_prefix = format!("a=rtpmap:{pt} ");
    let has_ptime = sdp
        .lines()
        .any(|l| l.trim_end_matches('\r').starts_with("a=ptime:"));
    let mut found_fmtp = false;
    let mut emitted_ptime = false;
    let mut in_audio = false;
    let mut out_lines = Vec::new();

    for raw in sdp.split_inclusive('\n') {
        let has_crlf = raw.ends_with("\r\n");
        let line_ending = if has_crlf {
            "\r\n"
        } else if raw.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let line = raw.trim_end_matches(['\r', '\n']);

        if line.starts_with("m=") {
            in_audio = line.starts_with("m=audio ");
        }

        if in_audio && line.starts_with("a=ptime:") {
            emitted_ptime = true;
            out_lines.push(format!("a=ptime:{frame_ms_str}{line_ending}"));
        } else if let Some(existing) = line.strip_prefix(&fmtp_prefix) {
            found_fmtp = true;
            let mut kvs: Vec<(String, Option<String>)> = existing
                .split(';')
                .filter(|s| !s.trim().is_empty())
                .map(|pair| {
                    if let Some((k, v)) = pair.split_once('=') {
                        (k.trim().to_string(), Some(v.trim().to_string()))
                    } else {
                        (pair.trim().to_string(), None)
                    }
                })
                .collect();

            set_fmtp_kv(&mut kvs, "minptime", &frame_ms_str);
            set_fmtp_kv(&mut kvs, "stereo", stereo_val);
            set_fmtp_kv(&mut kvs, "sprop-stereo", stereo_val);
            set_fmtp_kv(&mut kvs, "maxplaybackrate", "48000");
            set_fmtp_kv(&mut kvs, "maxaveragebitrate", &bps.to_string());

            let joined: Vec<String> = kvs
                .into_iter()
                .map(|(k, v)| match v {
                    Some(val) => format!("{k}={val}"),
                    None => k,
                })
                .collect();
            out_lines.push(format!("{fmtp_prefix}{}{line_ending}", joined.join(";")));
            if !has_ptime && !emitted_ptime {
                emitted_ptime = true;
                out_lines.push(format!("a=ptime:{frame_ms_str}{line_ending}"));
            }
        } else {
            out_lines.push(raw.to_string());
            if !found_fmtp && line.starts_with(&rtpmap_prefix) {
                found_fmtp = true;
                out_lines.push(format!(
                    "{fmtp_prefix}minptime={frame_ms_str};useinbandfec=1;stereo={stereo_val};sprop-stereo={stereo_val};maxplaybackrate=48000;maxaveragebitrate={bps}{line_ending}"
                ));
                if !has_ptime && !emitted_ptime {
                    emitted_ptime = true;
                    out_lines.push(format!("a=ptime:{frame_ms_str}{line_ending}"));
                }
            }
        }
    }

    out_lines.concat()
}

fn set_fmtp_kv(kvs: &mut Vec<(String, Option<String>)>, key: &str, val: &str) {
    if let Some((_, existing_val)) = kvs.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(key)) {
        *existing_val = Some(val.to_string());
    } else {
        kvs.push((key.to_string(), Some(val.to_string())));
    }
}

/// Packs two consecutive Opus packets into a single UDP-friendly redundancy bundle (`[0x50, 0x02]`).
pub fn pack_redundant_bundle(prev: &[u8], curr: &[u8]) -> Bytes {
    let mut buf = BytesMut::with_capacity(6 + prev.len() + curr.len());
    buf.put_u8(PACKET_MAGIC);
    buf.put_u8(2);
    buf.put_u16_le(prev.len() as u16);
    buf.extend_from_slice(prev);
    buf.put_u16_le(curr.len() as u16);
    buf.extend_from_slice(curr);
    buf.freeze()
}

fn build_opus_rtc(cfg: WebrtcConfig, mode: WebrtcMode) -> Rtc {
    if mode == WebrtcMode::DataChannel {
        return RtcConfig::new().build(Instant::now());
    }
    let _ = cfg.channels;
    let mut builder = RtcConfig::new()
        .clear_codecs()
        .enable_opus(true, cfg.red);
    if cfg.red {
        builder = builder.set_red_distances(&[1]);
    }
    builder
        .set_extension(5, Extension::PlayoutDelay)
        .build(Instant::now())
}

fn emit_log(sink: &Option<ServerLogFn>, is_warn: bool, msg: String) {
    if let Some(s) = sink {
        s(is_warn, msg);
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn start_webrtc_session(
    offer_sdp: &str,
    preferred_udp_port: u16,
    mode: WebrtcMode,
    cfg: WebrtcConfig,
    rx: broadcast::Receiver<Arc<RawAudioFrame>>,
    volume_rx: watch::Receiver<VolumeState>,
    client_stats: Arc<ClientStatsStore>,
    client_id: u64,
    log_sink: Option<ServerLogFn>,
) -> Result<WebrtcOfferResult> {
    start_webrtc_session_with_ips(
        offer_sdp,
        preferred_udp_port,
        None,
        mode,
        cfg,
        rx,
        volume_rx,
        client_stats,
        client_id,
        log_sink,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn start_webrtc_session_with_ips(
    offer_sdp: &str,
    preferred_udp_port: u16,
    override_host_ips: Option<Vec<IpAddr>>,
    mode: WebrtcMode,
    cfg: WebrtcConfig,
    mut rx: broadcast::Receiver<Arc<RawAudioFrame>>,
    volume_rx: watch::Receiver<VolumeState>,
    client_stats: Arc<ClientStatsStore>,
    client_id: u64,
    log_sink: Option<ServerLogFn>,
) -> Result<WebrtcOfferResult> {
    let offer = SdpOffer::from_sdp_string(offer_sdp).context("invalid WebRTC SDP offer")?;
    let socket = bind_udp_socket(preferred_udp_port).await?;
    let udp_port = socket.local_addr()?.port();

    let host_ips = override_host_ips.unwrap_or_else(|| collect_host_ips(None));
    let mut rtc = build_opus_rtc(cfg, mode);
    let mut local_candidates = Vec::with_capacity(host_ips.len());
    for ip in host_ips {
        let addr = SocketAddr::new(ip, udp_port);
        if let Ok(cand) = Candidate::host(addr, "udp") {
            rtc.add_local_candidate(cand);
            local_candidates.push(addr);
        }
    }

    let answer: SdpAnswer = rtc
        .sdp_api()
        .accept_offer(offer)
        .context("failed to accept WebRTC SDP offer")?;
    let answer_sdp = match mode {
        WebrtcMode::Media => ensure_opus_fmtp(
            &answer.to_sdp_string(),
            cfg.channels,
            cfg.bitrate_bps,
            cfg.opus_frame_ms,
        ),
        WebrtcMode::DataChannel => answer.to_sdp_string(),
    };

    let (ctrl_tx, mut ctrl_rx) = mpsc::channel::<WebrtcControl>(16);
    let task = tokio::spawn(async move {
        let mut recv_buf = vec![0u8; 2048];
        let mut active_cfg = WebrtcConfig {
            codec: cfg.codec,
            channels: cfg.channels,
            opus_frame_ms: sanitize_opus_frame_ms(cfg.opus_frame_ms),
            bitrate_bps: sanitize_opus_bitrate(cfg.bitrate_bps),
            red: cfg.red,
        };
        let mut encoder = if mode == WebrtcMode::Media {
            OpusStreamEncoder::new_configured(
                active_cfg.channels,
                active_cfg.bitrate_bps,
                active_cfg.opus_frame_ms,
            )
            .ok()
        } else {
            None
        };
        let mut dc_encoder = ClientEncoderState::default();
        let mut gain_smoother = GainSmoother::default();
        let mut prev_opus_pkt: Option<Bytes> = None;
        let mut dc_id: Option<ChannelId> = None;
        let mut media_mid: Option<Mid> = None;
        let mut opus_pt: Option<Pt> = None;
        let mut red_negotiated = false;
        let mut ice_connected = false;
        let mut logged_connected = false;
        let mut rtp_ts_48k: u64 = 0;
        let mut was_silent = true;
        let mut wallclock_origin: Option<(Instant, u64)> = None;

        'session: loop {
            let timeout = loop {
                match rtc.poll_output() {
                    Ok(Output::Timeout(t)) => break t,
                    Ok(Output::Transmit(t)) => {
                        let _ = socket.send_to(&t.contents, t.destination).await;
                    }
                    Ok(Output::Event(ev)) => match ev {
                        Event::Connected => {
                            ice_connected = true;
                            if mode == WebrtcMode::Media && !logged_connected {
                                logged_connected = true;
                                info!(client_id, udp_port, red = red_negotiated, "WebRTC UDP connected");
                                emit_log(
                                    &log_sink,
                                    false,
                                    if red_negotiated {
                                        format!(
                                            "Client #{client_id} WebRTC UDP connected (port {udp_port}, RED)"
                                        )
                                    } else {
                                        format!(
                                            "Client #{client_id} WebRTC UDP connected (port {udp_port})"
                                        )
                                    },
                                );
                            }
                        }
                        Event::IceConnectionStateChange(st) => {
                            let is_up = matches!(
                                st,
                                IceConnectionState::Connected | IceConnectionState::Completed
                            );
                            ice_connected = is_up || rtc.is_connected();
                            if mode == WebrtcMode::Media && is_up && !logged_connected {
                                logged_connected = true;
                                info!(client_id, udp_port, red = red_negotiated, "WebRTC ICE connected");
                                emit_log(
                                    &log_sink,
                                    false,
                                    if red_negotiated {
                                        format!(
                                            "Client #{client_id} WebRTC UDP connected (port {udp_port}, RED)"
                                        )
                                    } else {
                                        format!(
                                            "Client #{client_id} WebRTC UDP connected (port {udp_port})"
                                        )
                                    },
                                );
                            }
                        }
                        Event::MediaAdded(m) if m.kind == MediaKind::Audio => {
                            media_mid = Some(m.mid);
                            if let Some(writer) = rtc.writer(m.mid) {
                                let opus_param = writer
                                    .payload_params()
                                    .find(|p| p.spec().codec == Codec::Opus);
                                opus_pt = opus_param.map(|p| p.pt());
                                red_negotiated =
                                    opus_param.is_some_and(|p| p.red().is_some());
                            }
                        }
                        Event::ChannelOpen(cid, _label) => {
                            dc_id = Some(cid);
                            if !logged_connected {
                                logged_connected = true;
                                info!(client_id, udp_port, "WebRTC UDP Fast (DataChannel) connected");
                                emit_log(
                                    &log_sink,
                                    false,
                                    format!(
                                        "Client #{client_id} WebRTC UDP Fast (DataChannel) connected (port {udp_port})"
                                    ),
                                );
                            }
                        }
                        Event::ChannelClose(cid) if dc_id == Some(cid) => {
                            debug!(client_id, "WebRTC DataChannel closed");
                            break 'session;
                        }
                        Event::Closed => {
                            debug!(client_id, "WebRTC session closed by peer");
                            break 'session;
                        }
                        _ => {}
                    },
                    Err(err) => {
                        warn!(?err, client_id, "str0m poll_output error");
                        emit_log(
                            &log_sink,
                            true,
                            format!("Client #{client_id} WebRTC error: {err}"),
                        );
                        break 'session;
                    }
                }
            };

            let wait = timeout
                .saturating_duration_since(Instant::now())
                .min(Duration::from_secs(60));

            tokio::select! {
                _ = tokio::time::sleep(wait) => {
                    if let Err(err) = rtc.handle_input(Input::Timeout(Instant::now())) {
                        warn!(?err, client_id, "str0m timeout input error");
                        break 'session;
                    }
                }
                recv_res = socket.recv_from(&mut recv_buf) => {
                    match recv_res {
                        Ok((n, src)) => {
                            let dst = match_local_addr(src, &local_candidates);
                            if let Ok(r) = Receive::new(Protocol::Udp, src, dst, &recv_buf[..n]) {
                                let input = Input::Receive(Instant::now(), r);
                                if rtc.accepts(&input) {
                                    if let Err(err) = rtc.handle_input(input) {
                                        warn!(?err, client_id, "str0m receive input error");
                                        break 'session;
                                    }
                                }
                            }
                        }
                        Err(err) => {
                            warn!(?err, client_id, "WebRTC UDP recv error");
                            break 'session;
                        }
                    }
                }
                frame_res = rx.recv() => {
                    match frame_res {
                        Ok(frame) => {
                            let target_gain = (*volume_rx.borrow()).gain();
                            let scaled = gain_smoother.process(&frame, target_gain);
                            if mode == WebrtcMode::DataChannel {
                                let Some(cid) = dc_id else {
                                    continue;
                                };
                                if let Some(pkt) = dc_encoder.encode_configured(
                                    &scaled,
                                    active_cfg.codec,
                                    active_cfg.channels,
                                    active_cfg.opus_frame_ms,
                                    Some(active_cfg.bitrate_bps),
                                ) {
                                    let is_silence = pkt.len() >= 3
                                        && pkt[2] == PayloadType::Silence as u8;
                                    let is_opus = pkt.len() >= 3
                                        && pkt[2] == PayloadType::Opus as u8;
                                    let wire = if active_cfg.codec == CodecKind::Opus && is_opus {
                                        let bundled = prev_opus_pkt
                                            .as_ref()
                                            .filter(|prev| prev.len() + pkt.len() + 6 <= 1150)
                                            .map(|prev| pack_redundant_bundle(prev, &pkt));
                                        prev_opus_pkt = Some(pkt.clone());
                                        bundled.unwrap_or(pkt)
                                    } else {
                                        if is_silence {
                                            prev_opus_pkt = None;
                                        }
                                        pkt
                                    };
                                    if let Some(mut ch) = rtc.channel(cid) {
                                        if ch.buffered_amount() < 16_384 {
                                            let _ = ch.write(true, &wire);
                                        }
                                    }
                                }
                                continue;
                            }

                            if frame.is_silence || frame.frame_count == 0 || frame.samples.is_empty() {
                                if let Some(enc) = &mut encoder {
                                    enc.clear_pending();
                                }
                                let sr = frame.sample_rate.max(1) as u64;
                                let delta_48k = ((frame.frame_count as u64) * 48_000) / sr;
                                rtp_ts_48k = rtp_ts_48k.wrapping_add(delta_48k.max(1));
                                was_silent = true;
                                wallclock_origin = None;
                                continue;
                            }

                            if !(ice_connected || rtc.is_connected()) {
                                continue;
                            }
                            let (Some(mid), Some(pt)) = (media_mid, opus_pt) else {
                                continue;
                            };

                            if let Some(enc) = &mut encoder {
                                if let Ok(Some((opus_frames, pkt))) = enc.push_and_encode(&scaled) {
                                    if let Some(writer) = rtc.writer(mid) {
                                        let mtime = MediaTime::new(rtp_ts_48k, Frequency::FORTY_EIGHT_KHZ);
                                        let now = Instant::now();
                                        let wallclock = match wallclock_origin {
                                            Some((origin_inst, origin_ts)) => {
                                                let elapsed_samples = rtp_ts_48k.wrapping_sub(origin_ts);
                                                let media_wall = origin_inst
                                                    + Duration::from_nanos(
                                                        elapsed_samples.saturating_mul(1_000_000_000) / 48_000,
                                                    );
                                                let drift = if media_wall >= now {
                                                    media_wall.duration_since(now)
                                                } else {
                                                    now.duration_since(media_wall)
                                                };
                                                if drift > Duration::from_millis(50) {
                                                    wallclock_origin = Some((now, rtp_ts_48k));
                                                    now
                                                } else {
                                                    media_wall
                                                }
                                            }
                                            None => {
                                                wallclock_origin = Some((now, rtp_ts_48k));
                                                now
                                            }
                                        };
                                        let writer = writer.playout_delay(
                                            MediaTime::ZERO,
                                            MediaTime::from_millis(60),
                                        );
                                        let writer = if was_silent {
                                            was_silent = false;
                                            writer.start_of_talkspurt(true)
                                        } else {
                                            writer
                                        };
                                        if let Err(err) = writer.write(pt, wallclock, mtime, pkt) {
                                            debug!(?err, client_id, "str0m writer.write error");
                                        }
                                    }
                                    rtp_ts_48k = rtp_ts_48k.wrapping_add(opus_frames as u64);
                                }
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(skipped)) => {
                            client_stats.record_lagged(client_id, skipped);
                            if mode == WebrtcMode::DataChannel {
                                dc_encoder.note_lagged(skipped);
                                prev_opus_pkt = None;
                            } else {
                                if let Some(enc) = &mut encoder {
                                    enc.clear_pending();
                                }
                                rtp_ts_48k = rtp_ts_48k.wrapping_add(skipped.saturating_mul(480));
                                was_silent = true;
                                wallclock_origin = None;
                            }
                        }
                        Err(broadcast::error::RecvError::Closed) => break 'session,
                    }
                }
                ctrl = ctrl_rx.recv() => {
                    match ctrl {
                        Some(WebrtcControl::UpdateConfig(new_cfg)) => {
                            let new_frame_ms = sanitize_opus_frame_ms(new_cfg.opus_frame_ms);
                            let new_bps = sanitize_opus_bitrate(new_cfg.bitrate_bps);
                            let need_reset = new_cfg.codec != active_cfg.codec
                                || new_cfg.channels != active_cfg.channels
                                || new_frame_ms != active_cfg.opus_frame_ms;
                            active_cfg = WebrtcConfig {
                                codec: new_cfg.codec,
                                channels: new_cfg.channels,
                                opus_frame_ms: new_frame_ms,
                                bitrate_bps: new_bps,
                                red: active_cfg.red,
                            };
                            if mode == WebrtcMode::DataChannel {
                                if need_reset {
                                    dc_encoder.reset();
                                    prev_opus_pkt = None;
                                } else {
                                    dc_encoder.set_opus_bitrate(active_cfg.bitrate_bps);
                                }
                            } else if need_reset || encoder.is_none() {
                                encoder = OpusStreamEncoder::new_configured(
                                    active_cfg.channels,
                                    active_cfg.bitrate_bps,
                                    active_cfg.opus_frame_ms,
                                )
                                .ok();
                                was_silent = true;
                                wallclock_origin = None;
                            } else if let Some(enc) = &mut encoder {
                                enc.set_bitrate(active_cfg.bitrate_bps);
                            }
                        }
                        Some(WebrtcControl::Stop) | None => break 'session,
                    }
                }
            }
        }

        if logged_connected {
            emit_log(
                &log_sink,
                false,
                format!("Client #{client_id} WebRTC UDP stopped"),
            );
        }
    });

    Ok(WebrtcOfferResult {
        answer_sdp,
        udp_port,
        ctrl_tx,
        task,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use str0m::media::Direction;

    #[test]
    fn ensure_opus_fmtp_adds_stereo_and_bitrate() {
        let sdp = "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=rtpmap:111 opus/48000/2\r\na=fmtp:111 minptime=10;useinbandfec=1\r\n";
        let out = ensure_opus_fmtp(sdp, ChannelMode::Stereo, 256_000, 10);
        assert!(out.contains("stereo=1"));
        assert!(out.contains("sprop-stereo=1"));
        assert!(out.contains("maxplaybackrate=48000"));
        assert!(out.contains("maxaveragebitrate=256000"));
        assert!(out.contains("minptime=10"));
        assert!(out.contains("a=ptime:10"));
    }

    async fn run_webrtc_loopback(client_use_red: bool, server_use_red: bool) -> String {
        let lo = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let client_sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client_addr = client_sock.local_addr().unwrap();

        let mut client_rtc = RtcConfig::new()
            .clear_codecs()
            .enable_opus(true, client_use_red)
            .build(Instant::now());
        client_rtc
            .add_local_candidate(Candidate::host(client_addr, "udp").unwrap());
        let mut change = client_rtc.sdp_api();
        let _mid = change.add_media(MediaKind::Audio, Direction::RecvOnly, None, None, None);
        let (offer, pending) = change.apply().unwrap();

        let (tx, _rx) = broadcast::channel(64);
        let (_vol_tx, vol_rx) = watch::channel(VolumeState::default());
        let stats = Arc::new(ClientStatsStore::default());
        let cid = stats.register();

        let server_res = start_webrtc_session_with_ips(
            &offer.to_sdp_string(),
            0,
            Some(vec![lo]),
            WebrtcMode::Media,
            WebrtcConfig {
                codec: CodecKind::Opus,
                channels: ChannelMode::Stereo,
                opus_frame_ms: 10,
                bitrate_bps: 128_000,
                red: server_use_red,
            },
            tx.subscribe(),
            vol_rx,
            stats,
            cid,
            None,
        )
        .await
        .unwrap();

        assert!(
            server_res.answer_sdp.contains("stereo=1"),
            "answer SDP should advertise stereo=1: {}",
            server_res.answer_sdp
        );

        let answer = SdpAnswer::from_sdp_string(&server_res.answer_sdp).unwrap();
        client_rtc.sdp_api().accept_answer(pending, answer).unwrap();

        let mut connected = false;
        let mut received_packets = 0usize;
        let mut buf = vec![0u8; 2048];
        let mut frame_seq = 0u32;
        let samples = vec![3000i16; 480 * 2];

        let mut send_tick = tokio::time::interval(Duration::from_millis(10));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(4);

        while tokio::time::Instant::now() < deadline && received_packets < 3 {
            let timeout = loop {
                match client_rtc.poll_output().unwrap() {
                    Output::Timeout(t) => break t,
                    Output::Transmit(t) => {
                        let _ = client_sock.send_to(&t.contents, t.destination).await;
                    }
                    Output::Event(ev) => match ev {
                        Event::Connected => connected = true,
                        Event::MediaData(data) => {
                            if !data.data.is_empty() {
                                received_packets += 1;
                            }
                        }
                        _ => {}
                    },
                }
            };

            let wait = timeout
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(50));

            tokio::select! {
                _ = tokio::time::sleep(wait) => {
                    client_rtc.handle_input(Input::Timeout(Instant::now())).unwrap();
                }
                Ok((n, src)) = client_sock.recv_from(&mut buf) => {
                    if let Ok(r) = Receive::new(Protocol::Udp, src, client_addr, &buf[..n]) {
                        let input = Input::Receive(Instant::now(), r);
                        if client_rtc.accepts(&input) {
                            client_rtc.handle_input(input).unwrap();
                        }
                    }
                }
                _ = send_tick.tick() => {
                    if connected {
                        let _ = tx.send(Arc::new(RawAudioFrame {
                            seq: frame_seq,
                            timestamp_ms: frame_seq * 10,
                            sample_rate: 48_000,
                            samples: samples.clone(),
                            frame_count: 480,
                            is_silence: false,
                        }));
                        frame_seq += 1;
                    }
                }
            }
        }

        let _ = server_res.ctrl_tx.send(WebrtcControl::Stop).await;
        let _ = tokio::time::timeout(Duration::from_secs(1), server_res.task).await;

        assert!(connected, "WebRTC client peer did not reach Connected state");
        assert!(
            received_packets >= 3,
            "expected at least 3 Opus packets over UDP, got {received_packets}"
        );
        server_res.answer_sdp
    }

    #[tokio::test]
    async fn webrtc_loopback_streams_opus_over_udp() {
        run_webrtc_loopback(false, true).await;
    }

    #[tokio::test]
    async fn webrtc_red_negotiates_and_streams_opus() {
        let answer_sdp = run_webrtc_loopback(true, true).await;
        assert!(
            answer_sdp.contains("red/48000/2"),
            "answer SDP should negotiate audio/red: {answer_sdp}"
        );
    }

    #[tokio::test]
    async fn webrtc_without_red_omits_red_codec() {
        let answer_sdp = run_webrtc_loopback(true, false).await;
        assert!(
            !answer_sdp.contains("red/48000/2"),
            "answer SDP should omit audio/red when red=false: {answer_sdp}"
        );
    }

    #[tokio::test]
    async fn webrtc_datachannel_streams_opus_with_redundancy() {
        use crate::codec::decode_packet;
        use str0m::channel::{ChannelConfig, Reliability};

        let lo = IpAddr::V4(Ipv4Addr::LOCALHOST);
        let client_sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let client_addr = client_sock.local_addr().unwrap();

        let mut client_rtc = RtcConfig::new().build(Instant::now());
        client_rtc
            .add_local_candidate(Candidate::host(client_addr, "udp").unwrap());
        let mut change = client_rtc.sdp_api();
        let _dc_id = change.add_channel_with_config(ChannelConfig {
            label: "pulsyx-audio".to_string(),
            ordered: false,
            reliability: Reliability::MaxRetransmits { retransmits: 0 },
            negotiated: None,
            protocol: String::new(),
        });
        let (offer, pending) = change.apply().unwrap();

        let (tx, _rx) = broadcast::channel(64);
        let (_vol_tx, vol_rx) = watch::channel(VolumeState::default());
        let stats = Arc::new(ClientStatsStore::default());
        let cid = stats.register();

        let server_res = start_webrtc_session_with_ips(
            &offer.to_sdp_string(),
            0,
            Some(vec![lo]),
            WebrtcMode::DataChannel,
            WebrtcConfig {
                codec: CodecKind::Opus,
                channels: ChannelMode::Stereo,
                opus_frame_ms: 10,
                bitrate_bps: 128_000,
                red: true,
            },
            tx.subscribe(),
            vol_rx,
            stats,
            cid,
            None,
        )
        .await
        .unwrap();

        let answer = SdpAnswer::from_sdp_string(&server_res.answer_sdp).unwrap();
        client_rtc.sdp_api().accept_answer(pending, answer).unwrap();

        let mut dc_open = false;
        let mut bundled_pairs: Vec<(u32, u32)> = Vec::new();
        let mut buf = vec![0u8; 2048];
        let mut frame_seq = 0u32;
        let samples = vec![3000i16; 480 * 2];

        let mut send_tick = tokio::time::interval(Duration::from_millis(10));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(4);

        while tokio::time::Instant::now() < deadline && bundled_pairs.is_empty() {
            let timeout = loop {
                match client_rtc.poll_output().unwrap() {
                    Output::Timeout(t) => break t,
                    Output::Transmit(t) => {
                        let _ = client_sock.send_to(&t.contents, t.destination).await;
                    }
                    Output::Event(ev) => match ev {
                        Event::ChannelOpen(_, _) => dc_open = true,
                        Event::ChannelData(cd) => {
                            let d = &cd.data;
                            if d.len() >= 4 && d[0] == PACKET_MAGIC && d[1] == 2 {
                                let len1 = u16::from_le_bytes([d[2], d[3]]) as usize;
                                let p1 = &d[4..4 + len1];
                                let off2 = 4 + len1;
                                let len2 = u16::from_le_bytes([d[off2], d[off2 + 1]]) as usize;
                                let p2 = &d[off2 + 2..off2 + 2 + len2];
                                let dec1 = decode_packet(p1).unwrap();
                                let dec2 = decode_packet(p2).unwrap();
                                assert_eq!(dec1.payload_type, PayloadType::Opus);
                                assert_eq!(dec2.payload_type, PayloadType::Opus);
                                bundled_pairs.push((dec1.seq, dec2.seq));
                            }
                        }
                        _ => {}
                    },
                }
            };

            let wait = timeout
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(50));

            tokio::select! {
                _ = tokio::time::sleep(wait) => {
                    client_rtc.handle_input(Input::Timeout(Instant::now())).unwrap();
                }
                Ok((n, src)) = client_sock.recv_from(&mut buf) => {
                    if let Ok(r) = Receive::new(Protocol::Udp, src, client_addr, &buf[..n]) {
                        let input = Input::Receive(Instant::now(), r);
                        if client_rtc.accepts(&input) {
                            client_rtc.handle_input(input).unwrap();
                        }
                    }
                }
                _ = send_tick.tick() => {
                    if dc_open {
                        let _ = tx.send(Arc::new(RawAudioFrame {
                            seq: frame_seq,
                            timestamp_ms: frame_seq * 10,
                            sample_rate: 48_000,
                            samples: samples.clone(),
                            frame_count: 480,
                            is_silence: false,
                        }));
                        frame_seq += 1;
                    }
                }
            }
        }

        let _ = server_res.ctrl_tx.send(WebrtcControl::Stop).await;
        let _ = tokio::time::timeout(Duration::from_secs(1), server_res.task).await;

        assert!(dc_open, "DataChannel did not open");
        assert!(
            !bundled_pairs.is_empty(),
            "expected at least one 0x50 0x02 redundant Opus bundle over DataChannel"
        );
        assert_eq!(bundled_pairs[0].0 + 1, bundled_pairs[0].1);
    }
}
