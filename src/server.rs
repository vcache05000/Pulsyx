use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Query, State, WebSocketUpgrade};
use axum::http::header;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;
use tracing::{debug, info, warn};

use crate::codec::{ChannelMode, ClientEncoderState, CodecKind, RawAudioFrame};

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

#[derive(Debug, Clone, Default)]
struct ClientEntry {
    reported: Option<ClientTelemetry>,
    lagged_drops: u64,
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
            entry.reported = Some(stats);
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
    pub client_stats: Arc<ClientStatsStore>,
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
}

#[derive(Debug, Deserialize)]
pub struct WsQuery {
    pub codec: Option<String>,
    pub channels: Option<u8>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum ClientControlMsg {
    Ping {
        t: Option<f64>,
    },
    Config {
        codec: Option<String>,
        channels: Option<u8>,
    },
    #[serde(rename_all = "camelCase")]
    Stats {
        latency_ms: Option<u32>,
        rtt_ms: Option<u32>,
        buffer_ms: Option<u32>,
        bitrate_kbps: Option<u32>,
        drops: Option<u64>,
    },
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

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/", get(serve_index))
        .route("/styles.css", get(serve_css))
        .route("/app.js", get(serve_app_js))
        .route("/worklet.js", get(serve_worklet_js))
        .route("/manifest.json", get(serve_manifest))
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

async fn api_info(State(state): State<AppState>) -> Json<HostInfoResponse> {
    let device_name = state
        .device_name
        .read()
        .map(|g| g.clone())
        .unwrap_or_else(|_| "Windows System Audio".to_string());
    Json(HostInfoResponse {
        version: env!("CARGO_PKG_VERSION"),
        device_name,
        sample_rate: state.sample_rate,
        frame_ms: state.frame_ms,
        clients: state.clients.load(Ordering::Relaxed),
        tailscale_url: state.tailscale_url.clone(),
        codecs: ["opus", "pcm16", "adpcm"],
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

    ws.on_upgrade(move |socket| handle_ws_client(socket, state, initial_codec, initial_channels))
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

async fn handle_ws_client(
    socket: WebSocket,
    state: AppState,
    mut codec: CodecKind,
    mut channels: ChannelMode,
) {
    let active = state.clients.fetch_add(1, Ordering::Relaxed) + 1;
    let client_id = state.client_stats.register();
    let _guard = ClientCounterGuard {
        clients: state.clients.clone(),
        stats: state.client_stats.clone(),
        client_id,
    };
    info!(active_clients = active, ?codec, ?channels, "web client connected");

    let (mut sink, mut stream) = socket.split();
    let mut rx = state.tx.subscribe();
    let mut encoder_state = ClientEncoderState::default();

    let hello = serde_json::json!({
        "type": "hello",
        "sampleRate": state.sample_rate,
        "frameMs": state.frame_ms,
        "deviceName": state.device_name.read().map(|g| g.clone()).unwrap_or_default(),
        "codec": codec,
        "channels": channels.count(),
        "serverTimeMs": state.start_time.elapsed().as_millis() as u64,
    });
    if sink
        .send(Message::Text(hello.to_string().into()))
        .await
        .is_err()
    {
        return;
    }

    loop {
        tokio::select! {
            recv = rx.recv() => {
                match recv {
                    Ok(frame) => {
                        let pkt = encoder_state.encode(&frame, codec, channels);
                        match tokio::time::timeout(
                            Duration::from_millis(500),
                            sink.send(Message::Binary(pkt))
                        ).await {
                            Ok(Ok(())) => {}
                            Ok(Err(_)) | Err(_) => {
                                debug!("client socket send closed or timed out");
                                break;
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Lagged(skipped)) => {
                        debug!(skipped, "client lagged behind broadcast; jumped to live");
                        state.client_stats.record_lagged(client_id, skipped);
                        encoder_state.reset();
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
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
                                ClientControlMsg::Config { codec: new_codec, channels: new_ch } => {
                                    if let Some(c) = new_codec.as_deref().and_then(CodecKind::from_str_loose) {
                                        codec = c;
                                    }
                                    if let Some(ch) = new_ch.and_then(ChannelMode::from_u8) {
                                        channels = ch;
                                    }
                                    encoder_state.reset();
                                    let ack = serde_json::json!({
                                        "type": "config_ack",
                                        "codec": codec,
                                        "channels": channels.count(),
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
}
