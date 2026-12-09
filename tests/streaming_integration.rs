use std::net::SocketAddr;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, watch};
use tokio_tungstenite::tungstenite::Message;

use pulsyx::audio::{self, AudioTelemetry, CaptureConfig};
use pulsyx::codec::{decode_packet, ChannelMode, PayloadType};
use pulsyx::server::{self, AppState, ClientStatsStore, VolumeState};

async fn spawn_test_server() -> (
    SocketAddr,
    watch::Sender<bool>,
    Arc<ClientStatsStore>,
    watch::Sender<VolumeState>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let device_name = Arc::new(RwLock::new("Test Audio".to_string()));
    let (tx, _rx) = broadcast::channel(16);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let telemetry = Arc::new(AudioTelemetry::default());
    audio::spawn_capture(
        CaptureConfig {
            device: None,
            sample_rate: 48000,
            frame_ms: 10,
            silence_gate: false,
            test_tone: true,
        },
        tx.clone(),
        device_name.clone(),
        telemetry.clone(),
        shutdown_rx.clone(),
    );

    let client_stats = Arc::new(ClientStatsStore::default());
    let (volume_tx, _volume_rx) = watch::channel(VolumeState::default());
    let state = AppState {
        tx,
        clients: Arc::new(AtomicUsize::new(0)),
        device_name,
        sample_rate: 48000,
        frame_ms: 10,
        start_time: Instant::now(),
        tailscale_url: None,
        udp_port: 0,
        volume_tx: volume_tx.clone(),
        client_stats: client_stats.clone(),
        log_sink: None,
    };

    let mut sig_rx = shutdown_rx;
    tokio::spawn(async move {
        let _ = server::serve(listener, state, async move {
            while !*sig_rx.borrow() {
                if sig_rx.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;
    });

    (addr, shutdown_tx, client_stats, volume_tx)
}

async fn http_get(addr: SocketAddr, path: &str) -> (String, String) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let req = format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).await.unwrap();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap_or((&raw, ""));
    (head.to_string(), body.to_string())
}

#[tokio::test]
async fn static_assets_and_api_info() {
    let (addr, shutdown, _stats, _vol_tx) = spawn_test_server().await;

    let (head, body) = http_get(addr, "/").await;
    assert!(head.starts_with("HTTP/1.1 200 OK"));
    assert!(body.contains("Pulsyx"));

    let (head_js, body_js) = http_get(addr, "/app.js").await;
    assert!(head_js.starts_with("HTTP/1.1 200 OK"));
    assert!(body_js.contains("FallbackAudioPlayer"));
    assert!(body_js.contains("createMediaStreamDestination"));
    assert!(body_js.contains("audioSession"));

    let (head_manifest, body_manifest) = http_get(addr, "/manifest.json").await;
    assert!(head_manifest.starts_with("HTTP/1.1 200 OK"));
    let manifest: serde_json::Value = serde_json::from_str(&body_manifest).unwrap();
    assert_eq!(manifest["name"], "Pulsyx");

    let (head_wk, body_wk) = http_get(addr, "/worklet.js").await;
    assert!(head_wk.starts_with("HTTP/1.1 200 OK"));
    assert!(body_wk.contains("PulsyxProcessor"));

    let (head_css, body_css) = http_get(addr, "/styles.css").await;
    assert!(head_css.starts_with("HTTP/1.1 200 OK"));
    assert!(body_css.contains(".play-btn"));

    let (head_info, body_info) = http_get(addr, "/api/info").await;
    assert!(head_info.starts_with("HTTP/1.1 200 OK"));
    let info: serde_json::Value = serde_json::from_str(&body_info).unwrap();
    assert_eq!(info["sampleRate"], 48000);
    assert_eq!(info["frameMs"], 10);

    let _ = shutdown.send(true);
}

#[tokio::test]
async fn websocket_streaming_and_live_codec_switch() {
    let (addr, shutdown, client_stats, volume_tx) = spawn_test_server().await;
    let url = format!("ws://{addr}/ws?codec=pcm16&channels=2");
    let (mut ws, _) = tokio_tungstenite::connect_async(&url).await.unwrap();

    // Expect initial hello message
    let hello_msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let hello_json: serde_json::Value = serde_json::from_str(hello_msg.to_text().unwrap()).unwrap();
    assert_eq!(hello_json["type"], "hello");
    assert_eq!(hello_json["sampleRate"], 48000);
    assert_eq!(hello_json["volume"], 100);
    assert_eq!(hello_json["muted"], false);

    // Send ping and wait for pong + at least one PCM16 stereo binary frame
    ws.send(Message::Text(r#"{"type":"ping","t":123.5}"#.into()))
        .await
        .unwrap();

    let mut got_pong = false;
    let mut got_pcm = false;
    for _ in 0..10 {
        let msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        match msg {
            Message::Text(txt) => {
                let v: serde_json::Value = serde_json::from_str(&txt).unwrap();
                if v["type"] == "pong" {
                    assert_eq!(v["t"], 123.5);
                    got_pong = true;
                }
            }
            Message::Binary(bin) => {
                let dec = decode_packet(&bin).unwrap();
                assert_eq!(dec.payload_type, PayloadType::Pcm16);
                assert_eq!(dec.channels, ChannelMode::Stereo);
                assert_eq!(dec.frame_count, 480);
                assert!(dec.samples.iter().any(|&s| s != 0));
                got_pcm = true;
            }
            _ => {}
        }
        if got_pong && got_pcm {
            break;
        }
    }
    assert!(got_pong && got_pcm);

    // Switch live to ADPCM mono
    ws.send(Message::Text(
        r#"{"type":"config","codec":"adpcm","channels":1}"#.into(),
    ))
    .await
    .unwrap();

    let mut got_ack = false;
    let mut got_adpcm = false;
    for _ in 0..15 {
        let msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        match msg {
            Message::Text(txt) => {
                let v: serde_json::Value = serde_json::from_str(&txt).unwrap();
                if v["type"] == "config_ack" {
                    assert_eq!(v["codec"], "adpcm");
                    assert_eq!(v["channels"], 1);
                    got_ack = true;
                }
            }
            Message::Binary(bin) if got_ack => {
                let dec = decode_packet(&bin).unwrap();
                assert_eq!(dec.payload_type, PayloadType::ImaAdpcm);
                assert_eq!(dec.channels, ChannelMode::Mono);
                assert_eq!(dec.frame_count, 480);
                got_adpcm = true;
                break;
            }
            _ => {}
        }
    }
    assert!(got_ack && got_adpcm);

    // Switch live to Opus stereo
    ws.send(Message::Text(
        r#"{"type":"config","codec":"opus","channels":2}"#.into(),
    ))
    .await
    .unwrap();

    let mut got_opus_ack = false;
    let mut got_opus = false;
    for _ in 0..15 {
        let msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        match msg {
            Message::Text(txt) => {
                let v: serde_json::Value = serde_json::from_str(&txt).unwrap();
                if v["type"] == "config_ack" && v["codec"] == "opus" {
                    assert_eq!(v["channels"], 2);
                    got_opus_ack = true;
                }
            }
            Message::Binary(bin) if got_opus_ack => {
                let dec = decode_packet(&bin).unwrap();
                assert_eq!(dec.payload_type, PayloadType::Opus);
                assert_eq!(dec.channels, ChannelMode::Stereo);
                assert_eq!(dec.frame_count, 480);
                assert_eq!(dec.samples.len(), 960);
                got_opus = true;
                break;
            }
            _ => {}
        }
    }
    assert!(got_opus_ack && got_opus);

    // Send client telemetry stats and verify host aggregates them
    ws.send(Message::Text(
        r#"{"type":"stats","latencyMs":52,"rttMs":4,"bufferMs":40,"bitrateKbps":128,"drops":1}"#
            .into(),
    ))
    .await
    .unwrap();

    let mut agg = None;
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(15)).await;
        agg = client_stats.aggregate();
        if agg.is_some() {
            break;
        }
    }
    let agg = agg.expect("client telemetry should be recorded");
    assert_eq!(agg.latency_ms, 52);
    assert_eq!(agg.rtt_ms, 4);
    assert_eq!(agg.buffer_ms, 40);
    assert_eq!(agg.bitrate_kbps, 128);
    assert_eq!(agg.drops, 1);

    // Test bidirectional volume sync (client -> host and host -> client)
    ws.send(Message::Text(
        r#"{"type":"volume","volume":60,"muted":false}"#.into(),
    ))
    .await
    .unwrap();
    let mut synced = false;
    for _ in 0..20 {
        if *volume_tx.borrow()
            == (VolumeState {
                volume: 60,
                muted: false,
            })
        {
            synced = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert!(synced, "client volume message should update shared host VolumeState");

    let _ = volume_tx.send(VolumeState {
        volume: 40,
        muted: true,
    });
    let mut got_host_vol = false;
    for _ in 0..20 {
        let msg = tokio::time::timeout(Duration::from_secs(2), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let Message::Text(txt) = msg {
            let v: serde_json::Value = serde_json::from_str(&txt).unwrap();
            if v["type"] == "volume" {
                assert_eq!(v["volume"], 40);
                assert_eq!(v["muted"], true);
                got_host_vol = true;
                break;
            }
        }
    }
    assert!(got_host_vol, "host volume update should broadcast to connected WS client");

    let _ = ws.close(None).await;
    for _ in 0..20 {
        if client_stats.aggregate().is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    assert_eq!(client_stats.aggregate(), None);

    let _ = shutdown.send(true);
}
