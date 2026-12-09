use std::collections::HashMap;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Query, State, WebSocketUpgrade};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use rustls::ServerConfig;
use serde::{Deserialize, Serialize};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;
use tokio_rustls::server::TlsStream;
use tokio_rustls::TlsAcceptor;
use tracing::{debug, info, warn};

use crate::codec::{
    default_opus_bitrate, sanitize_opus_bitrate, sanitize_opus_frame_ms, volume_to_gain,
    ChannelMode, ClientEncoderState, CodecKind, GainSmoother, RawAudioFrame,
};
use crate::tls::LocalTlsBundle;
use crate::webrtc::{
    collect_host_ips, start_webrtc_session_with_ips, WebrtcConfig, WebrtcControl, WebrtcMode,
};

pub type ServerLogFn = Arc<dyn Fn(bool, String) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeState {
    pub volume: u8,
    pub muted: bool,
}

impl Default for VolumeState {
    fn default() -> Self {
        Self {
            volume: 100,
            muted: false,
        }
    }
}

impl VolumeState {
    pub fn gain(self) -> f32 {
        volume_to_gain(self.volume, self.muted)
    }
}

const INDEX_HTML: &str = include_str!("../web/index.html");
const STYLES_CSS: &str = include_str!("../web/styles.css");
const APP_JS: &str = include_str!("../web/app.js");
const WORKLET_JS: &str = include_str!("../web/worklet.js");
const MANIFEST_JSON: &str = include_str!("../web/manifest.json");

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClientTelemetry {
    pub latency_ms: u32,
    pub rtt_ms: u32,
    pub buffer_ms: u32,
    pub bitrate_kbps: u32,
    pub drops: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClientDiagnostics {
    pub effective_target_ms: u32,
    pub jitter_peak_ms: u32,
    pub max_arrival_gap_ms: u32,
    pub peak_rtt_ms: u32,
    pub peak_arrival_gap_ms: u32,
    pub underruns: u64,
    pub overflows: u64,
    pub seq_drops: u64,
    pub decoder_drops: u64,
    pub server_lagged: u64,
    pub reconnects: u64,
    pub opus_frame_ms: u32,
    pub opus_bitrate_kbps: u32,
    pub adaptive: bool,
    pub net_type: String,
    pub transport: String,
    pub avg_buffer_ms: u32,
    pub peak_buffer_ms: u32,
    pub neteq_min_ms: u32,
}

#[derive(Debug, Clone, Default)]
struct ClientEntry {
    reported: Option<ClientTelemetry>,
    lagged_drops: u64,
    diagnostics: Option<ClientDiagnostics>,
    peak_rtt_ms: u32,
    peak_arrival_gap_ms: u32,
    buffer_sum_ms: u64,
    buffer_samples: u64,
    peak_buffer_ms: u32,
}

#[derive(Debug, Default)]
pub struct ClientStatsStore {
    next_id: AtomicU64,
    entries: RwLock<HashMap<u64, ClientEntry>>,
}

impl ClientStatsStore {
    pub fn register(&self) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        if let Ok(mut guard) = self.entries.write() {
            guard.insert(id, ClientEntry::default());
        }
        id
    }

    pub fn update(&self, id: u64, stats: ClientTelemetry) {
        if let Ok(mut guard) = self.entries.write() {
            let entry = guard.entry(id).or_default();
            entry.peak_rtt_ms = entry.peak_rtt_ms.max(stats.rtt_ms);
            if stats.buffer_ms > 0 {
                entry.buffer_sum_ms = entry.buffer_sum_ms.saturating_add(stats.buffer_ms as u64);
                entry.buffer_samples = entry.buffer_samples.saturating_add(1);
                entry.peak_buffer_ms = entry.peak_buffer_ms.max(stats.buffer_ms);
            }
            entry.reported = Some(stats);
        }
    }

    pub fn update_diagnostics(&self, id: u64, mut diag: ClientDiagnostics) {
        if let Ok(mut guard) = self.entries.write() {
            let entry = guard.entry(id).or_default();
            let reported_rtt = entry.reported.map(|r| r.rtt_ms).unwrap_or(0);
            entry.peak_rtt_ms = entry.peak_rtt_ms.max(reported_rtt).max(diag.peak_rtt_ms);
            entry.peak_arrival_gap_ms = entry
                .peak_arrival_gap_ms
                .max(diag.max_arrival_gap_ms)
                .max(diag.peak_arrival_gap_ms);
            diag.peak_rtt_ms = entry.peak_rtt_ms;
            diag.peak_arrival_gap_ms = entry.peak_arrival_gap_ms;
            diag.server_lagged = entry.lagged_drops;
            diag.avg_buffer_ms = entry
                .buffer_sum_ms
                .checked_div(entry.buffer_samples)
                .unwrap_or(0) as u32;
            diag.peak_buffer_ms = entry.peak_buffer_ms;
            entry.diagnostics = Some(diag);
        }
    }

    pub fn record_lagged(&self, id: u64, skipped: u64) {
        if let Ok(mut guard) = self.entries.write() {
            let entry = guard.entry(id).or_default();
            entry.lagged_drops = entry.lagged_drops.saturating_add(skipped);
        }
    }

    pub fn remove(&self, id: u64) {
        if let Ok(mut guard) = self.entries.write() {
            guard.remove(&id);
        }
    }

    pub fn aggregate(&self) -> Option<ClientTelemetry> {
        let guard = self.entries.read().ok()?;
        let mut reported_count = 0u64;
        let (mut lat, mut rtt, mut buf, mut kbps, mut drops) = (0u64, 0u64, 0u64, 0u64, 0u64);
        let mut any = false;
        for entry in guard.values() {
            if entry.reported.is_none() && entry.lagged_drops == 0 {
                continue;
            }
            any = true;
            if let Some(s) = entry.reported {
                reported_count += 1;
                lat += s.latency_ms as u64;
                rtt += s.rtt_ms as u64;
                buf += s.buffer_ms as u64;
                kbps += s.bitrate_kbps as u64;
            }
            let client_drops = entry.reported.map(|s| s.drops).unwrap_or(0);
            drops = drops.saturating_add(client_drops.max(entry.lagged_drops));
        }
        if !any {
            return None;
        }
        Some(ClientTelemetry {
            latency_ms: lat.checked_div(reported_count).unwrap_or(0) as u32,
            rtt_ms: rtt.checked_div(reported_count).unwrap_or(0) as u32,
            buffer_ms: buf.checked_div(reported_count).unwrap_or(0) as u32,
            bitrate_kbps: kbps.min(u32::MAX as u64) as u32,
            drops,
        })
    }

    pub fn diagnostics(&self) -> Option<ClientDiagnostics> {
        let guard = self.entries.read().ok()?;
        let mut agg = ClientDiagnostics::default();
        let mut any = false;
        let mut total_buf_sum = 0u64;
        let mut total_buf_samples = 0u64;
        for entry in guard.values() {
            if entry.diagnostics.is_none() && entry.lagged_drops == 0 {
                continue;
            }
            any = true;
            agg.server_lagged = agg.server_lagged.saturating_add(entry.lagged_drops);
            agg.peak_rtt_ms = agg.peak_rtt_ms.max(entry.peak_rtt_ms);
            agg.peak_arrival_gap_ms = agg.peak_arrival_gap_ms.max(entry.peak_arrival_gap_ms);
            agg.peak_buffer_ms = agg.peak_buffer_ms.max(entry.peak_buffer_ms);
            total_buf_sum = total_buf_sum.saturating_add(entry.buffer_sum_ms);
            total_buf_samples = total_buf_samples.saturating_add(entry.buffer_samples);
            if let Some(d) = &entry.diagnostics {
                agg.effective_target_ms = agg.effective_target_ms.max(d.effective_target_ms);
                agg.jitter_peak_ms = agg.jitter_peak_ms.max(d.jitter_peak_ms);
                agg.max_arrival_gap_ms = agg.max_arrival_gap_ms.max(d.max_arrival_gap_ms);
                agg.underruns = agg.underruns.saturating_add(d.underruns);
                agg.overflows = agg.overflows.saturating_add(d.overflows);
                agg.seq_drops = agg.seq_drops.saturating_add(d.seq_drops);
                agg.decoder_drops = agg.decoder_drops.saturating_add(d.decoder_drops);
                agg.reconnects = agg.reconnects.saturating_add(d.reconnects);
                if agg.opus_frame_ms == 0 {
                    agg.opus_frame_ms = d.opus_frame_ms;
                }
                if agg.opus_bitrate_kbps == 0 {
                    agg.opus_bitrate_kbps = d.opus_bitrate_kbps;
                }
                agg.adaptive = agg.adaptive || d.adaptive;
                if agg.net_type.is_empty() && !d.net_type.is_empty() {
                    agg.net_type = d.net_type.clone();
                }
                if !d.transport.is_empty()
                    && (agg.transport.is_empty()
                        || d.transport == "webrtc-dc"
                        || (d.transport == "webrtc" && agg.transport != "webrtc-dc"))
                {
                    agg.transport = d.transport.clone();
                }
                agg.neteq_min_ms = agg.neteq_min_ms.max(d.neteq_min_ms);
            }
        }
        if any {
            agg.avg_buffer_ms = total_buf_sum.checked_div(total_buf_samples).unwrap_or(0) as u32;
            Some(agg)
        } else {
            None
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub tx: broadcast::Sender<Arc<RawAudioFrame>>,
    pub clients: Arc<AtomicUsize>,
    pub device_name: Arc<RwLock<String>>,
    pub sample_rate: u32,
    pub frame_ms: u32,
    pub start_time: Instant,
    pub tailscale_url: Option<String>,
    pub udp_port: u16,
    pub preferred_ip: Option<IpAddr>,
    pub allow_webrtc: bool,
    pub usb_mode: bool,
    pub lan_mode: bool,
    pub local_https_url: Option<String>,
    pub local_tls: Option<Arc<LocalTlsBundle>>,
    pub volume_tx: watch::Sender<VolumeState>,
    pub client_stats: Arc<ClientStatsStore>,
    pub log_sink: Option<ServerLogFn>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostInfoResponse {
    pub version: &'static str,
    pub device_name: String,
    pub sample_rate: u32,
    pub frame_ms: u32,
    pub clients: usize,
    pub tailscale_url: Option<String>,
    pub codecs: [&'static str; 3],
    pub webrtc: bool,
    pub usb_mode: bool,
    pub lan_mode: bool,
    pub local_https_url: Option<String>,
    pub has_local_cert: bool,
    pub volume: u8,
    pub muted: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WsQuery {
    pub codec: Option<String>,
    pub channels: Option<u8>,
    pub opus_frame_ms: Option<u32>,
    pub bitrate: Option<u32>,
    pub audio: Option<u8>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum ClientControlMsg {
    Ping {
        t: Option<f64>,
    },
    #[serde(rename_all = "camelCase")]
    Config {
        codec: Option<String>,
        channels: Option<u8>,
        opus_frame_ms: Option<u32>,
        bitrate: Option<u32>,
    },
    #[serde(rename_all = "camelCase")]
    Stats {
        latency_ms: Option<u32>,
        rtt_ms: Option<u32>,
        buffer_ms: Option<u32>,
        bitrate_kbps: Option<u32>,
        drops: Option<u64>,
        effective_target_ms: Option<u32>,
        jitter_peak_ms: Option<u32>,
        max_arrival_gap_ms: Option<u32>,
        underruns: Option<u64>,
        overflows: Option<u64>,
        seq_drops: Option<u64>,
        decoder_drops: Option<u64>,
        reconnects: Option<u64>,
        opus_frame_ms: Option<u32>,
        opus_bitrate_kbps: Option<u32>,
        adaptive: Option<bool>,
        net_type: Option<String>,
        transport: Option<String>,
        neteq_min_ms: Option<u32>,
    },
    #[serde(rename_all = "camelCase")]
    Event {
        message: String,
        level: Option<String>,
    },
    #[serde(rename = "webrtc_offer", rename_all = "camelCase")]
    WebrtcOffer {
        sdp: String,
        mode: Option<String>,
        codec: Option<String>,
        channels: Option<u8>,
        opus_frame_ms: Option<u32>,
        bitrate: Option<u32>,
        red: Option<bool>,
    },
    #[serde(rename = "webrtc_stop")]
    WebrtcStop,
    #[serde(rename_all = "camelCase")]
    Volume { volume: u8, muted: bool },
}

/// Wraps `TcpListener` to enable `TCP_NODELAY` on every accepted connection for minimal latency.
pub struct NodelayListener(pub TcpListener);

impl axum::serve::Listener for NodelayListener {
    type Io = TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            match self.0.accept().await {
                Ok((stream, addr)) => {
                    let _ = stream.set_nodelay(true);
                    return (stream, addr);
                }
                Err(err) => {
                    warn!(?err, "TCP accept error");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            }
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

pub struct TlsListener {
    local_addr: SocketAddr,
    rx: mpsc::Receiver<(TlsStream<TcpStream>, SocketAddr)>,
    accept_task: JoinHandle<()>,
}

impl TlsListener {
    pub fn new(listener: TcpListener, tls_config: Arc<ServerConfig>) -> std::io::Result<Self> {
        let local_addr = listener.local_addr()?;
        let acceptor = TlsAcceptor::from(tls_config);
        let (tx, rx) = mpsc::channel(32);

        let accept_task = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, addr)) => {
                        let _ = stream.set_nodelay(true);
                        let acc = acceptor.clone();
                        let tx_conn = tx.clone();
                        tokio::spawn(async move {
                            match tokio::time::timeout(Duration::from_secs(5), acc.accept(stream))
                                .await
                            {
                                Ok(Ok(tls_stream)) => {
                                    let _ = tx_conn.send((tls_stream, addr)).await;
                                }
                                Ok(Err(err)) => {
                                    debug!(?err, %addr, "TLS handshake failed");
                                }
                                Err(_) => {
                                    debug!(%addr, "TLS handshake timed out");
                                }
                            }
                        });
                    }
                    Err(err) => {
                        warn!(?err, "TLS TCP accept error");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
            }
        });

        Ok(Self {
            local_addr,
            rx,
            accept_task,
        })
    }
}

impl Drop for TlsListener {
    fn drop(&mut self) {
        self.accept_task.abort();
    }
}

impl axum::serve::Listener for TlsListener {
    type Io = TlsStream<TcpStream>;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        match self.rx.recv().await {
            Some(conn) => conn,
            None => std::future::pending().await,
        }
    }

    fn local_addr(&self) -> std::io::Result<Self::Addr> {
        Ok(self.local_addr)
    }
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/", get(serve_index))
        .route("/styles.css", get(serve_css))
        .route("/app.js", get(serve_app_js))
        .route("/worklet.js", get(serve_worklet_js))
        .route("/manifest.json", get(serve_manifest))
        .route("/https-setup", get(serve_https_setup))
        .route(
            "/cert/pulsyx-ca.mobileconfig",
            get(serve_ios_mobileconfig),
        )
        .route("/cert/pulsyx-ca.cer", get(serve_ca_cer))
        .route("/api/info", get(api_info))
        .route("/ws", get(ws_handler))
        .with_state(state)
}

pub async fn serve<F>(listener: TcpListener, state: AppState, shutdown: F) -> anyhow::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    let app = build_router(state);
    axum::serve(NodelayListener(listener), app)
        .with_graceful_shutdown(shutdown)
        .await?;
    Ok(())
}

pub async fn serve_tls<F>(
    listener: TcpListener,
    tls_config: Arc<ServerConfig>,
    state: AppState,
    shutdown: F,
) -> anyhow::Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    let tls_listener = TlsListener::new(listener, tls_config)?;
    let app = build_router(state);
    axum::serve(tls_listener, app)
        .with_graceful_shutdown(shutdown)
        .await?;
    Ok(())
}

async fn serve_index() -> impl IntoResponse {
    (
        [(header::CACHE_CONTROL, "no-cache")],
        Html(INDEX_HTML),
    )
}

async fn serve_css() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        STYLES_CSS,
    )
}

async fn serve_app_js() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "application/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        APP_JS,
    )
}

async fn serve_worklet_js() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "application/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        WORKLET_JS,
    )
}

async fn serve_manifest() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "application/manifest+json; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        MANIFEST_JSON,
    )
}

async fn serve_ios_mobileconfig(State(state): State<AppState>) -> Response {
    let Some(bundle) = &state.local_tls else {
        return (StatusCode::NOT_FOUND, "Local HTTPS certificate not active").into_response();
    };
    (
        [
            (header::CONTENT_TYPE, "application/x-apple-aspen-config"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"pulsyx-local-ca.mobileconfig\"",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bundle.ios_mobileconfig_xml.clone(),
    )
        .into_response()
}

async fn serve_ca_cer(State(state): State<AppState>) -> Response {
    let Some(bundle) = &state.local_tls else {
        return (StatusCode::NOT_FOUND, "Local HTTPS certificate not active").into_response();
    };
    (
        [
            (header::CONTENT_TYPE, "application/pkix-cert"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"pulsyx-local-ca.cer\"",
            ),
            (header::CACHE_CONTROL, "no-store"),
        ],
        bundle.ca_der.clone(),
    )
        .into_response()
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

async fn serve_https_setup(State(state): State<AppState>) -> impl IntoResponse {
    let https_btn = if let Some(url) = &state.local_https_url {
        let escaped = escape_html(url);
        format!(
            r#"<a class="btn btn-primary" href="{escaped}">Open HTTPS Player (Opus + PulsyxUDP)</a>"#
        )
    } else {
        r#"<span class="note">Start Pulsyx with Local Wi-Fi HTTPS enabled to activate the HTTPS link.</span>"#.to_string()
    };

    let cert_actions = if state.local_tls.is_some() {
        r#"
        <a class="btn btn-accent" href="/cert/pulsyx-ca.mobileconfig">1. Install iOS Certificate Profile</a>
        <a class="btn btn-secondary" href="/cert/pulsyx-ca.cer">Download Android / Desktop CA (.cer)</a>
        "#
    } else {
        r#"<p class="note">Local HTTPS certificate is only generated in Local Wi-Fi mode with HTTPS enabled.</p>"#
    };

    let html = format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover" />
  <title>Pulsyx — Local Wi-Fi HTTPS Setup</title>
  <style>
    :root {{ color-scheme: dark; }}
    * {{ box-sizing: border-box; }}
    body {{
      margin: 0; padding: 24px 16px;
      background: #141413; color: #f4f2ec;
      font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
      line-height: 1.5;
    }}
    .wrap {{ max-width: 520px; margin: 0 auto; border: 1px solid #262623; background: #1c1c1a; padding: 22px; }}
    h1 {{ font-size: 1.2rem; margin: 0 0 6px; }}
    .sub {{ color: #b8b3a8; font-size: 0.9rem; margin: 0 0 18px; }}
    .actions {{ display: flex; flex-direction: column; gap: 10px; margin-bottom: 20px; }}
    .btn {{
      display: block; text-align: center; text-decoration: none;
      padding: 12px 14px; font-weight: 600; font-size: 0.94rem;
      border-radius: 4px; border: 1px solid #3d3d38; color: #f4f2ec;
    }}
    .btn-accent {{ background: #c9331a; border-color: #c9331a; color: #fff; }}
    .btn-primary {{ background: #2d8f58; border-color: #2d8f58; color: #fff; }}
    .btn-secondary {{ background: #252522; }}
    ol {{ padding-left: 20px; margin: 0 0 18px; color: #d8d3c8; font-size: 0.9rem; }}
    li + li {{ margin-top: 8px; }}
    strong {{ color: #f4f2ec; }}
    .note {{ color: #b8b3a8; font-size: 0.85rem; }}
  </style>
</head>
<body>
  <main class="wrap">
    <h1>Local Wi-Fi HTTPS Setup</h1>
    <p class="sub">Install once on your phone to unlock <strong>Opus</strong>, <strong>AudioWorklet</strong>, and <strong>PulsyxUDP</strong> over local Wi-Fi.</p>
    <div class="actions">
      {cert_actions}
      {https_btn}
      <a class="btn btn-secondary" href="/">Continue with Plain HTTP (WSTCP)</a>
    </div>
    <ol>
      <li>Tap <strong>Install iOS Certificate Profile</strong> and allow the download, then open <strong>Settings &rarr; Profile Downloaded &rarr; Install</strong>.</li>
      <li>Open <strong>Settings &rarr; General &rarr; About &rarr; Certificate Trust Settings</strong> and toggle on <strong>Pulsyx Local CA</strong>.</li>
      <li>Tap <strong>Open HTTPS Player</strong> above (or scan the stream QR code on your PC).</li>
    </ol>
    <p class="note">On Windows, if your phone cannot reach this page, click <strong>Allow Firewall</strong> in the Pulsyx desktop app.</p>
  </main>
</body>
</html>"#
    );
    ([(header::CACHE_CONTROL, "no-store")], Html(html))
}

async fn api_info(State(state): State<AppState>) -> Json<HostInfoResponse> {
    let device_name = state
        .device_name
        .read()
        .map(|g| g.clone())
        .unwrap_or_else(|_| "Windows System Audio".to_string());
    let vol = *state.volume_tx.borrow();
    Json(HostInfoResponse {
        version: env!("CARGO_PKG_VERSION"),
        device_name,
        sample_rate: state.sample_rate,
        frame_ms: state.frame_ms,
        clients: state.clients.load(Ordering::Relaxed),
        tailscale_url: state.tailscale_url.clone(),
        codecs: ["opus", "pcm16", "adpcm"],
        webrtc: state.allow_webrtc,
        usb_mode: state.usb_mode,
        lan_mode: state.lan_mode,
        local_https_url: state.local_https_url.clone(),
        has_local_cert: state.local_tls.is_some(),
        volume: vol.volume,
        muted: vol.muted,
    })
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<WsQuery>,
    State(state): State<AppState>,
) -> Response {
    let initial_codec = query
        .codec
        .as_deref()
        .and_then(CodecKind::from_str_loose)
        .unwrap_or(CodecKind::Pcm16);
    let initial_channels = query
        .channels
        .and_then(ChannelMode::from_u8)
        .unwrap_or(ChannelMode::Stereo);
    let initial_opus_frame_ms = query
        .opus_frame_ms
        .map(sanitize_opus_frame_ms)
        .unwrap_or_else(|| sanitize_opus_frame_ms(state.frame_ms));
    let initial_bitrate = query.bitrate.map(sanitize_opus_bitrate);
    let start_ws_audio = query.audio != Some(0);

    ws.on_upgrade(move |socket| {
        handle_ws_client(
            socket,
            state,
            initial_codec,
            initial_channels,
            initial_opus_frame_ms,
            initial_bitrate,
            start_ws_audio,
        )
    })
}

fn emit_server_log(state: &AppState, is_warn: bool, msg: String) {
    if let Some(sink) = &state.log_sink {
        sink(is_warn, msg);
    }
}

fn effective_opus_bitrate(codec: CodecKind, channels: ChannelMode, bitrate: Option<u32>) -> u32 {
    if codec == CodecKind::Opus {
        bitrate.unwrap_or_else(|| default_opus_bitrate(channels))
    } else {
        0
    }
}

struct ClientCounterGuard {
    clients: Arc<AtomicUsize>,
    stats: Arc<ClientStatsStore>,
    client_id: u64,
}

impl Drop for ClientCounterGuard {
    fn drop(&mut self) {
        self.clients.fetch_sub(1, Ordering::Relaxed);
        self.stats.remove(self.client_id);
    }
}

async fn teardown_webrtc(
    session: &mut Option<(WebrtcMode, mpsc::Sender<WebrtcControl>, JoinHandle<()>)>,
) {
    if let Some((_, ctrl_tx, mut handle)) = session.take() {
        let _ = ctrl_tx.try_send(WebrtcControl::Stop);
        drop(ctrl_tx);
        if tokio::time::timeout(Duration::from_millis(250), &mut handle)
            .await
            .is_err()
        {
            handle.abort();
        }
    }
}

async fn handle_ws_client(
    socket: WebSocket,
    state: AppState,
    mut codec: CodecKind,
    mut channels: ChannelMode,
    mut opus_frame_ms: u32,
    mut opus_bitrate: Option<u32>,
    start_ws_audio: bool,
) {
    let active = state.clients.fetch_add(1, Ordering::Relaxed) + 1;
    let client_id = state.client_stats.register();
    let _guard = ClientCounterGuard {
        clients: state.clients.clone(),
        stats: state.client_stats.clone(),
        client_id,
    };
    let active_bps = effective_opus_bitrate(codec, channels, opus_bitrate);
    info!(
        active_clients = active,
        ?codec,
        ?channels,
        opus_frame_ms,
        bitrate_bps = active_bps,
        "web client connected"
    );
    emit_server_log(
        &state,
        false,
        if codec == CodecKind::Opus {
            format!(
                "Web client #{client_id} connected (Opus {}k · {} ms · {})",
                active_bps / 1000,
                opus_frame_ms,
                if channels == ChannelMode::Stereo {
                    "stereo"
                } else {
                    "mono"
                }
            )
        } else {
            format!("Web client #{client_id} connected ({codec:?} {channels:?})")
        },
    );

    let (mut sink, mut stream) = socket.split();
    let mut rx = state.tx.subscribe();
    let mut volume_rx = state.volume_tx.subscribe();
    let initial_vol = *volume_rx.borrow_and_update();
    let mut encoder_state = ClientEncoderState::default();
    let mut gain_smoother = GainSmoother::default();
    let mut last_event_at: Option<Instant> = None;
    let mut ws_audio_paused = !start_ws_audio;
    let mut webrtc_red = true;
    let mut webrtc_session: Option<(WebrtcMode, mpsc::Sender<WebrtcControl>, JoinHandle<()>)> =
        None;

    let hello = serde_json::json!({
        "type": "hello",
        "sampleRate": state.sample_rate,
        "frameMs": state.frame_ms,
        "deviceName": state.device_name.read().map(|g| g.clone()).unwrap_or_default(),
        "codec": codec,
        "channels": channels.count(),
        "opusFrameMs": opus_frame_ms,
        "bitrate": active_bps,
        "webrtc": state.allow_webrtc,
        "usbMode": state.usb_mode,
        "lanMode": state.lan_mode,
        "localHttpsUrl": state.local_https_url,
        "hasLocalCert": state.local_tls.is_some(),
        "volume": initial_vol.volume,
        "muted": initial_vol.muted,
        "serverTimeMs": state.start_time.elapsed().as_millis() as u64,
    });
    if sink
        .send(Message::Text(hello.to_string().into()))
        .await
        .is_err()
    {
        return;
    }

    let max_backlog = (500 / state.frame_ms.max(1)).max(25) as usize;
    let keep_recent = (120 / state.frame_ms.max(1)).max(6) as usize;

    loop {
        tokio::select! {
            recv = rx.recv(), if !ws_audio_paused => {
                match recv {
                    Ok(mut frame) => {
                        if rx.len() > max_backlog {
                            let to_skip = rx.len().saturating_sub(keep_recent);
                            let mut skipped = 0u64;
                            for _ in 0..to_skip {
                                match rx.try_recv() {
                                    Ok(newer) => {
                                        frame = newer;
                                        skipped = skipped.saturating_add(1);
                                    }
                                    Err(broadcast::error::TryRecvError::Lagged(n)) => {
                                        skipped = skipped.saturating_add(n);
                                    }
                                    Err(_) => break,
                                }
                            }
                            if skipped > 0 {
                                state.client_stats.record_lagged(client_id, skipped);
                                encoder_state.note_lagged(skipped);
                                emit_server_log(
                                    &state,
                                    true,
                                    format!("Client #{client_id} backlog fast-forward ({skipped} frames)"),
                                );
                            }
                        }

                        let mut batch: Vec<Bytes> = Vec::with_capacity(4);
                        let target_gain = (*volume_rx.borrow()).gain();
                        let scaled = gain_smoother.process(&frame, target_gain);
                        if let Some(pkt) = encoder_state.encode_configured(
                            &scaled,
                            codec,
                            channels,
                            opus_frame_ms,
                            opus_bitrate,
                        ) {
                            batch.push(pkt);
                        }
                        for _ in 0..3 {
                            match rx.try_recv() {
                                Ok(next_frame) => {
                                    let target_gain = (*volume_rx.borrow()).gain();
                                    let scaled_next = gain_smoother.process(&next_frame, target_gain);
                                    if let Some(pkt) = encoder_state.encode_configured(
                                        &scaled_next,
                                        codec,
                                        channels,
                                        opus_frame_ms,
                                        opus_bitrate,
                                    ) {
                                        batch.push(pkt);
                                    }
                                }
                                Err(broadcast::error::TryRecvError::Lagged(skipped)) => {
                                    state.client_stats.record_lagged(client_id, skipped);
                                    encoder_state.note_lagged(skipped);
                                    emit_server_log(
                                        &state,
                                        true,
                                        format!("Client #{client_id} lagged behind broadcast ({skipped} frames)"),
                                    );
                                    break;
                                }
                                Err(_) => break,
                            }
                        }

                        if !batch.is_empty() {
                            let send_fut = async {
                                for pkt in batch {
                                    sink.feed(Message::Binary(pkt)).await?;
                                }
                                sink.flush().await
                            };
                            match tokio::time::timeout(Duration::from_secs(4), send_fut).await {
                                Ok(Ok(())) => {}
                                Ok(Err(_)) | Err(_) => {
                                    debug!("client socket send closed or timed out");
                                    emit_server_log(
                                        &state,
                                        true,
                                        format!("Client #{client_id} write stalled (>4s); disconnected"),
                                    );
                                    break;
                                }
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        debug!(skipped, "client lagged behind broadcast; jumped to live");
                        state.client_stats.record_lagged(client_id, skipped);
                        encoder_state.note_lagged(skipped);
                        emit_server_log(
                            &state,
                            true,
                            format!("Client #{client_id} lagged behind broadcast ({skipped} frames)"),
                        );
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            vol_res = volume_rx.changed() => {
                if vol_res.is_ok() {
                    let vol = *volume_rx.borrow_and_update();
                    let msg = serde_json::json!({
                        "type": "volume",
                        "volume": vol.volume,
                        "muted": vol.muted,
                    });
                    if sink.send(Message::Text(msg.to_string().into())).await.is_err() {
                        break;
                    }
                }
            }
            incoming = stream.next() => {
                match incoming {
                    Some(Ok(Message::Text(txt))) => {
                        if let Ok(msg) = serde_json::from_str::<ClientControlMsg>(&txt) {
                            match msg {
                                ClientControlMsg::Ping { t } => {
                                    let pong = serde_json::json!({
                                        "type": "pong",
                                        "t": t,
                                        "serverTimeMs": state.start_time.elapsed().as_millis() as u64,
                                        "clients": state.clients.load(Ordering::Relaxed),
                                        "deviceName": state.device_name.read().map(|g| g.clone()).unwrap_or_default(),
                                    });
                                    if sink.send(Message::Text(pong.to_string().into())).await.is_err() {
                                        break;
                                    }
                                }
                                ClientControlMsg::Config {
                                    codec: new_codec,
                                    channels: new_ch,
                                    opus_frame_ms: new_opus_frame_ms,
                                    bitrate: new_bitrate,
                                } => {
                                    let mut need_reset = false;
                                    if let Some(c) = new_codec.as_deref().and_then(CodecKind::from_str_loose) {
                                        if c != codec {
                                            codec = c;
                                            need_reset = true;
                                        }
                                    }
                                    if let Some(ch) = new_ch.and_then(ChannelMode::from_u8) {
                                        if ch != channels {
                                            channels = ch;
                                            need_reset = true;
                                        }
                                    }
                                    if let Some(fm) = new_opus_frame_ms.map(sanitize_opus_frame_ms) {
                                        if fm != opus_frame_ms {
                                            opus_frame_ms = fm;
                                            need_reset = true;
                                        }
                                    }
                                    if let Some(bps) = new_bitrate.map(sanitize_opus_bitrate) {
                                        opus_bitrate = Some(bps);
                                        if !need_reset {
                                            encoder_state.set_opus_bitrate(bps);
                                        }
                                    }
                                    if need_reset {
                                        encoder_state.reset();
                                    }
                                    let ack_bps = effective_opus_bitrate(codec, channels, opus_bitrate);
                                    if let Some((rtc_mode, ctrl_tx, _)) = &webrtc_session {
                                        if *rtc_mode == WebrtcMode::DataChannel
                                            || codec == CodecKind::Opus
                                        {
                                            let _ = ctrl_tx.try_send(WebrtcControl::UpdateConfig(
                                                WebrtcConfig {
                                                    codec,
                                                    channels,
                                                    opus_frame_ms,
                                                    bitrate_bps: ack_bps,
                                                    red: webrtc_red,
                                                },
                                            ));
                                        }
                                    }
                                    let ack = serde_json::json!({
                                        "type": "config_ack",
                                        "codec": codec,
                                        "channels": channels.count(),
                                        "opusFrameMs": opus_frame_ms,
                                        "bitrate": ack_bps,
                                    });
                                    if sink.send(Message::Text(ack.to_string().into())).await.is_err() {
                                        break;
                                    }
                                }
                                ClientControlMsg::Stats {
                                    latency_ms,
                                    rtt_ms,
                                    buffer_ms,
                                    bitrate_kbps,
                                    drops,
                                    effective_target_ms,
                                    jitter_peak_ms,
                                    max_arrival_gap_ms,
                                    underruns,
                                    overflows,
                                    seq_drops,
                                    decoder_drops,
                                    reconnects,
                                    opus_frame_ms: rep_frame_ms,
                                    opus_bitrate_kbps,
                                    adaptive,
                                    net_type,
                                    transport,
                                    neteq_min_ms,
                                } => {
                                    state.client_stats.update(
                                        client_id,
                                        ClientTelemetry {
                                            latency_ms: latency_ms.unwrap_or(0),
                                            rtt_ms: rtt_ms.unwrap_or(0),
                                            buffer_ms: buffer_ms.unwrap_or(0),
                                            bitrate_kbps: bitrate_kbps.unwrap_or(0),
                                            drops: drops.unwrap_or(0),
                                        },
                                    );
                                    if effective_target_ms.is_some()
                                        || jitter_peak_ms.is_some()
                                        || max_arrival_gap_ms.is_some()
                                        || underruns.is_some()
                                        || overflows.is_some()
                                        || seq_drops.is_some()
                                        || decoder_drops.is_some()
                                        || reconnects.is_some()
                                        || net_type.is_some()
                                        || transport.is_some()
                                        || neteq_min_ms.is_some()
                                    {
                                        state.client_stats.update_diagnostics(
                                            client_id,
                                            ClientDiagnostics {
                                                effective_target_ms: effective_target_ms.unwrap_or(0),
                                                jitter_peak_ms: jitter_peak_ms.unwrap_or(0),
                                                max_arrival_gap_ms: max_arrival_gap_ms.unwrap_or(0),
                                                peak_rtt_ms: rtt_ms.unwrap_or(0),
                                                peak_arrival_gap_ms: max_arrival_gap_ms.unwrap_or(0),
                                                underruns: underruns.unwrap_or(0),
                                                overflows: overflows.unwrap_or(0),
                                                seq_drops: seq_drops.unwrap_or(0),
                                                decoder_drops: decoder_drops.unwrap_or(0),
                                                server_lagged: 0,
                                                reconnects: reconnects.unwrap_or(0),
                                                opus_frame_ms: rep_frame_ms.unwrap_or(opus_frame_ms),
                                                opus_bitrate_kbps: opus_bitrate_kbps.unwrap_or_else(|| {
                                                    effective_opus_bitrate(
                                                        codec,
                                                        channels,
                                                        opus_bitrate,
                                                    ) / 1000
                                                }),
                                                adaptive: adaptive.unwrap_or(false),
                                                net_type: net_type.unwrap_or_default(),
                                                transport: transport.unwrap_or_default(),
                                                avg_buffer_ms: 0,
                                                peak_buffer_ms: 0,
                                                neteq_min_ms: neteq_min_ms.unwrap_or(0),
                                            },
                                        );
                                    }
                                }
                                ClientControlMsg::Event { message, level } => {
                                    let allow = last_event_at
                                        .is_none_or(|prev| prev.elapsed() >= Duration::from_millis(500));
                                    if allow {
                                        last_event_at = Some(Instant::now());
                                        let sanitized: String = message
                                            .chars()
                                            .filter(|c| !c.is_control())
                                            .take(160)
                                            .collect();
                                        if !sanitized.is_empty() {
                                            let is_warn = level
                                                .as_deref()
                                                .is_some_and(|l| l.eq_ignore_ascii_case("warn"));
                                            emit_server_log(
                                                &state,
                                                is_warn,
                                                format!("Client #{client_id}: {sanitized}"),
                                            );
                                        }
                                    }
                                }
                                ClientControlMsg::WebrtcOffer {
                                    sdp,
                                    mode: offer_mode,
                                    codec: offer_codec,
                                    channels: offer_ch,
                                    opus_frame_ms: offer_fm,
                                    bitrate: offer_bps,
                                    red: offer_red,
                                } => {
                                    if !state.allow_webrtc {
                                        ws_audio_paused = false;
                                        let reply = serde_json::json!({
                                            "type": "webrtc_error",
                                            "message": "WebRTC UDP disabled in USB mode",
                                        });
                                        if sink
                                            .send(Message::Text(reply.to_string().into()))
                                            .await
                                            .is_err()
                                        {
                                            break;
                                        }
                                        continue;
                                    }
                                    teardown_webrtc(&mut webrtc_session).await;
                                    webrtc_red = offer_red.unwrap_or(true);
                                    let rtc_mode = if offer_mode
                                        .as_deref()
                                        .is_some_and(|m| m.eq_ignore_ascii_case("datachannel"))
                                    {
                                        WebrtcMode::DataChannel
                                    } else {
                                        WebrtcMode::Media
                                    };
                                    codec = match rtc_mode {
                                        WebrtcMode::Media => CodecKind::Opus,
                                        WebrtcMode::DataChannel => offer_codec
                                            .as_deref()
                                            .and_then(CodecKind::from_str_loose)
                                            .unwrap_or(codec),
                                    };
                                    if let Some(ch) = offer_ch.and_then(ChannelMode::from_u8) {
                                        channels = ch;
                                    }
                                    if let Some(fm) = offer_fm.map(sanitize_opus_frame_ms) {
                                        opus_frame_ms = fm;
                                    }
                                    if let Some(bps) = offer_bps.map(sanitize_opus_bitrate) {
                                        opus_bitrate = Some(bps);
                                    }
                                    let bps = effective_opus_bitrate(
                                        CodecKind::Opus,
                                        channels,
                                        opus_bitrate,
                                    );
                                    let cfg = WebrtcConfig {
                                        codec,
                                        channels,
                                        opus_frame_ms,
                                        bitrate_bps: bps,
                                        red: webrtc_red,
                                    };
                                    let override_ips = state
                                        .preferred_ip
                                        .map(|ip| collect_host_ips(Some(ip)));
                                    match start_webrtc_session_with_ips(
                                        &sdp,
                                        state.udp_port,
                                        override_ips,
                                        rtc_mode,
                                        cfg,
                                        state.tx.subscribe(),
                                        state.volume_tx.subscribe(),
                                        state.client_stats.clone(),
                                        client_id,
                                        state.log_sink.clone(),
                                    )
                                    .await
                                    {
                                        Ok(res) => {
                                            ws_audio_paused = true;
                                            let reply = serde_json::json!({
                                                "type": "webrtc_answer",
                                                "sdp": res.answer_sdp,
                                                "udpPort": res.udp_port,
                                            });
                                            webrtc_session =
                                                Some((rtc_mode, res.ctrl_tx, res.task));
                                            if sink
                                                .send(Message::Text(reply.to_string().into()))
                                                .await
                                                .is_err()
                                            {
                                                break;
                                            }
                                        }
                                        Err(err) => {
                                            ws_audio_paused = false;
                                            emit_server_log(
                                                &state,
                                                true,
                                                format!("Client #{client_id} WebRTC offer failed: {err}"),
                                            );
                                            let reply = serde_json::json!({
                                                "type": "webrtc_error",
                                                "message": err.to_string(),
                                            });
                                            if sink
                                                .send(Message::Text(reply.to_string().into()))
                                                .await
                                                .is_err()
                                            {
                                                break;
                                            }
                                        }
                                    }
                                }
                                ClientControlMsg::WebrtcStop => {
                                    teardown_webrtc(&mut webrtc_session).await;
                                    encoder_state.reset();
                                    ws_audio_paused = false;
                                    let reply = serde_json::json!({ "type": "webrtc_stopped" });
                                    if sink
                                        .send(Message::Text(reply.to_string().into()))
                                        .await
                                        .is_err()
                                    {
                                        break;
                                    }
                                }
                                ClientControlMsg::Volume { volume, muted } => {
                                    let next = VolumeState {
                                        volume: volume.min(100),
                                        muted,
                                    };
                                    state.volume_tx.send_if_modified(|cur| {
                                        if *cur != next {
                                            *cur = next;
                                            true
                                        } else {
                                            false
                                        }
                                    });
                                    let _ = volume_rx.borrow_and_update();
                                }
                            }
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {}
                    Some(Err(_)) => break,
                }
            }
        }
    }

    teardown_webrtc(&mut webrtc_session).await;
    info!("web client disconnected");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_stats_store_aggregates_lag_and_reported_drops() {
        let store = ClientStatsStore::default();
        assert_eq!(store.aggregate(), None);

        let id = store.register();
        // No stats or lag yet
        assert_eq!(store.aggregate(), None);

        store.record_lagged(id, 3);
        let agg = store.aggregate().expect("lagged drops visible");
        assert_eq!(agg.drops, 3);

        // Client reports 2 drops (less than server lag 3) -> max(2, 3) = 3 (no double-count)
        store.update(
            id,
            ClientTelemetry {
                latency_ms: 48,
                rtt_ms: 6,
                buffer_ms: 35,
                bitrate_kbps: 120,
                drops: 2,
            },
        );
        let agg = store.aggregate().expect("combined telemetry");
        assert_eq!(agg.latency_ms, 48);
        assert_eq!(agg.drops, 3);

        // Client reports 5 drops (e.g., 3 seq + 2 worklet underruns) -> max(5, 3) = 5
        store.update(
            id,
            ClientTelemetry {
                latency_ms: 48,
                rtt_ms: 6,
                buffer_ms: 35,
                bitrate_kbps: 120,
                drops: 5,
            },
        );
        assert_eq!(store.aggregate().unwrap().drops, 5);

        store.remove(id);
        assert_eq!(store.aggregate(), None);
    }

    #[test]
    fn ws_query_and_config_parse_bitrate_and_frame_ms() {
        let q: WsQuery =
            serde_json::from_str(r#"{"codec":"opus","channels":2,"opusFrameMs":20,"bitrate":256000}"#)
                .unwrap();
        assert_eq!(q.codec.as_deref(), Some("opus"));
        assert_eq!(q.channels, Some(2));
        assert_eq!(q.opus_frame_ms, Some(20));
        assert_eq!(q.bitrate, Some(256_000));

        // Backwards compatible when new fields are omitted
        let q_old: WsQuery = serde_json::from_str(r#"{"codec":"pcm16"}"#).unwrap();
        assert_eq!(q_old.opus_frame_ms, None);
        assert_eq!(q_old.bitrate, None);

        let cfg: ClientControlMsg = serde_json::from_str(
            r#"{"type":"config","codec":"opus","channels":2,"opusFrameMs":10,"bitrate":192000}"#,
        )
        .unwrap();
        match cfg {
            ClientControlMsg::Config {
                codec,
                channels,
                opus_frame_ms,
                bitrate,
            } => {
                assert_eq!(codec.as_deref(), Some("opus"));
                assert_eq!(channels, Some(2));
                assert_eq!(opus_frame_ms, Some(10));
                assert_eq!(bitrate, Some(192_000));
            }
            _ => panic!("expected Config"),
        }
    }

    #[test]
    fn client_stats_store_diagnostics_aggregation() {
        let store = ClientStatsStore::default();
        assert_eq!(store.diagnostics(), None);

        let id = store.register();
        store.record_lagged(id, 4);
        store.update(
            id,
            ClientTelemetry {
                latency_ms: 48,
                rtt_ms: 35,
                buffer_ms: 42,
                bitrate_kbps: 256,
                drops: 2,
            },
        );
        store.update(
            id,
            ClientTelemetry {
                latency_ms: 72,
                rtt_ms: 20,
                buffer_ms: 98,
                bitrate_kbps: 256,
                drops: 2,
            },
        );
        store.update_diagnostics(
            id,
            ClientDiagnostics {
                effective_target_ms: 65,
                jitter_peak_ms: 22,
                max_arrival_gap_ms: 85,
                peak_rtt_ms: 12,
                peak_arrival_gap_ms: 40,
                underruns: 1,
                overflows: 0,
                seq_drops: 1,
                decoder_drops: 0,
                server_lagged: 0,
                reconnects: 1,
                opus_frame_ms: 10,
                opus_bitrate_kbps: 256,
                adaptive: true,
                net_type: "cellular".to_string(),
                transport: "webrtc".to_string(),
                avg_buffer_ms: 0,
                peak_buffer_ms: 0,
                neteq_min_ms: 25,
            },
        );

        let d = store.diagnostics().expect("diagnostics present");
        assert_eq!(d.effective_target_ms, 65);
        assert_eq!(d.neteq_min_ms, 25);
        assert_eq!(d.jitter_peak_ms, 22);
        assert_eq!(d.max_arrival_gap_ms, 85);
        assert_eq!(d.peak_arrival_gap_ms, 85);
        assert_eq!(d.peak_rtt_ms, 35);
        assert_eq!(d.avg_buffer_ms, 70);
        assert_eq!(d.peak_buffer_ms, 98);
        assert_eq!(d.underruns, 1);
        assert_eq!(d.seq_drops, 1);
        assert_eq!(d.server_lagged, 4);
        assert_eq!(d.reconnects, 1);
        assert_eq!(d.opus_bitrate_kbps, 256);
        assert_eq!(d.net_type, "cellular");
        assert_eq!(d.transport, "webrtc");
        assert!(d.adaptive);
    }

    #[tokio::test]
    async fn ws_streams_opus_256k_and_handles_live_config_update() {
        use crate::codec::decode_packet;
        use tokio_tungstenite::tungstenite::Message as WsMsg;

        let (tx, _rx) = broadcast::channel(32);
        let (volume_tx, _volume_rx) = watch::channel(VolumeState::default());
        let state = AppState {
            tx: tx.clone(),
            clients: Arc::new(AtomicUsize::new(0)),
            device_name: Arc::new(RwLock::new("Test Tone".to_string())),
            sample_rate: 48_000,
            frame_ms: 10,
            start_time: Instant::now(),
            tailscale_url: None,
            udp_port: 0,
            preferred_ip: None,
            allow_webrtc: true,
            usb_mode: false,
            lan_mode: false,
            local_https_url: None,
            local_tls: None,
            volume_tx,
            client_stats: Arc::new(ClientStatsStore::default()),
            log_sink: None,
        };

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (sd_tx, mut sd_rx) = tokio::sync::watch::channel(false);
        let srv_handle = tokio::spawn(async move {
            let _ = serve(listener, state, async move {
                let _ = sd_rx.changed().await;
            })
            .await;
        });

        let url = format!("ws://{addr}/ws?codec=opus&channels=2&opusFrameMs=10&bitrate=256000");
        let (mut ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();

        // First message should be hello with opusFrameMs=10 and bitrate=256000
        let hello_msg = ws.next().await.unwrap().unwrap();
        let hello_json: serde_json::Value = match hello_msg {
            WsMsg::Text(t) => serde_json::from_str(&t).unwrap(),
            other => panic!("expected hello text, got {other:?}"),
        };
        assert_eq!(hello_json["type"], "hello");
        assert_eq!(hello_json["opusFrameMs"], 10);
        assert_eq!(hello_json["bitrate"], 256_000);

        // Send live bitrate config update (should ack without dropping stream)
        ws.send(WsMsg::Text(
            r#"{"type":"config","codec":"opus","channels":2,"opusFrameMs":10,"bitrate":192000}"#
                .into(),
        ))
        .await
        .unwrap();
        let ack_msg = ws.next().await.unwrap().unwrap();
        let ack_json: serde_json::Value = match ack_msg {
            WsMsg::Text(t) => serde_json::from_str(&t).unwrap(),
            other => panic!("expected config_ack text, got {other:?}"),
        };
        assert_eq!(ack_json["type"], "config_ack");
        assert_eq!(ack_json["bitrate"], 192_000);

        // Push 3 audio frames into broadcast channel
        let samples = vec![4000i16; 480 * 2];
        for seq in 0..3u32 {
            let _ = tx.send(Arc::new(RawAudioFrame {
                seq,
                timestamp_ms: seq * 10,
                sample_rate: 48_000,
                samples: samples.clone(),
                frame_count: 480,
                is_silence: false,
            }));
        }

        // Verify 3 binary Opus packets arrive with contiguous wire seq 0, 1, 2
        for expected_seq in 0..3u32 {
            let msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
            match msg {
                WsMsg::Binary(bytes) => {
                    let dec = decode_packet(&bytes).unwrap();
                    assert_eq!(dec.payload_type, crate::codec::PayloadType::Opus);
                    assert_eq!(dec.seq, expected_seq);
                    assert_eq!(dec.frame_count, 480);
                }
                other => panic!("expected binary audio packet, got {other:?}"),
            }
        }

        let _ = sd_tx.send(true);
        let _ = srv_handle.await;
    }
}
