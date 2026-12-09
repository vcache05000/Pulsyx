use std::collections::VecDeque;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::runtime::{Builder as RuntimeBuilder, Runtime};
use tokio::sync::{broadcast, watch};
use tokio::task::JoinHandle;
use tracing::{error, info};

use crate::audio::{self, AudioLevels, AudioTelemetry, CaptureConfig};
use crate::config::Cli;
use crate::network::{self, IphoneUsbInfo, LanInfo, TailscaleInfo};
use crate::server::{
    self, AppState, ClientDiagnostics, ClientStatsStore, ClientTelemetry, ServerLogFn, VolumeState,
};
use crate::tls::{self, LocalTlsBundle};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StreamSettings {
    pub bind: String,
    pub port: u16,
    pub device: Option<String>,
    pub sample_rate: u32,
    pub frame_ms: u32,
    pub silence_gate: bool,
    pub test_tone: bool,
    pub prefer_https: bool,
}

impl Default for StreamSettings {
    fn default() -> Self {
        Self {
            bind: "auto".to_string(),
            port: 8765,
            device: None,
            sample_rate: 48000,
            frame_ms: 10,
            silence_gate: true,
            test_tone: false,
            prefer_https: true,
        }
    }
}

impl From<&Cli> for StreamSettings {
    fn from(cli: &Cli) -> Self {
        Self {
            bind: cli.bind.clone(),
            port: cli.port,
            device: cli.device.clone(),
            sample_rate: cli.sample_rate,
            frame_ms: cli.frame_ms,
            silence_gate: !cli.no_silence_gate,
            test_tone: cli.test_tone,
            prefer_https: !cli.http_only,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub timestamp: String,
    pub level: LogLevel,
    pub message: String,
}

fn format_hms_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let day_secs = secs % 86_400;
    let h = day_secs / 3600;
    let m = (day_secs % 3600) / 60;
    let s = day_secs % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

fn push_log_entry(logs: &Arc<Mutex<VecDeque<LogEntry>>>, level: LogLevel, msg: impl Into<String>) {
    if let Ok(mut guard) = logs.lock() {
        if guard.len() >= 200 {
            guard.pop_front();
        }
        guard.push_back(LogEntry {
            timestamp: format_hms_now(),
            level,
            message: msg.into(),
        });
    }
}

#[derive(Debug, Clone)]
pub struct StreamSnapshot {
    pub running: bool,
    pub local_addr: Option<SocketAddr>,
    pub urls: Vec<String>,
    pub primary_url: Option<String>,
    pub tailscale: TailscaleInfo,
    pub usb: IphoneUsbInfo,
    pub usb_mode: bool,
    pub usb_configuring: bool,
    pub lan: LanInfo,
    pub lan_mode: bool,
    pub lan_https_enabled: bool,
    pub lan_https_url: Option<String>,
    pub lan_setup_url: Option<String>,
    pub lan_configuring: bool,
    pub https_serve_enabled: bool,
    pub https_busy: bool,
    pub https_enabling: bool,
    pub refreshing_tailscale: bool,
    pub transitioning: bool,
    pub fell_back_to_localhost: bool,
    pub device_name: String,
    pub sample_rate: u32,
    pub frame_ms: u32,
    pub clients: usize,
    pub levels: AudioLevels,
    pub client_telemetry: Option<ClientTelemetry>,
    pub client_diagnostics: Option<ClientDiagnostics>,
    pub volume: VolumeState,
    pub uptime_secs: u64,
    pub last_error: Option<String>,
}

struct ActiveSession {
    settings: StreamSettings,
    shutdown_tx: watch::Sender<bool>,
    capture_handle: Option<thread::JoinHandle<()>>,
    server_tasks: Vec<JoinHandle<()>>,
    clients: Arc<AtomicUsize>,
    client_stats: Arc<ClientStatsStore>,
    device_name: Arc<RwLock<String>>,
    telemetry: Arc<AudioTelemetry>,
    started_at: Instant,
    local_addr: SocketAddr,
    urls: Vec<String>,
    usb_mode: bool,
    lan_mode: bool,
    lan_https_url: Option<String>,
    lan_setup_url: Option<String>,
    fell_back_to_localhost: bool,
}

pub struct StreamController {
    runtime: Runtime,
    active: Arc<Mutex<Option<ActiveSession>>>,
    tailscale: Arc<RwLock<TailscaleInfo>>,
    usb: Arc<RwLock<IphoneUsbInfo>>,
    usb_configuring: Arc<AtomicBool>,
    lan: Arc<RwLock<LanInfo>>,
    lan_configuring: Arc<AtomicBool>,
    https_serve_enabled: Arc<AtomicBool>,
    https_busy: Arc<AtomicBool>,
    https_enabling: Arc<AtomicBool>,
    refreshing_tailscale: Arc<AtomicBool>,
    transitioning: Arc<AtomicBool>,
    volume_tx: watch::Sender<VolumeState>,
    last_error: Arc<Mutex<Option<String>>>,
    logs: Arc<Mutex<VecDeque<LogEntry>>>,
}

impl StreamController {
    pub fn new() -> Result<Self> {
        let controller = Self::new_without_discovery()?;
        let (ts, usb, lan) = controller.runtime.block_on(async {
            tokio::join!(
                network::discover_tailscale(),
                network::discover_iphone_usb(),
                network::discover_lan(8765),
            )
        });
        if let Ok(mut guard) = controller.tailscale.write() {
            *guard = ts.clone();
        }
        if let Ok(mut guard) = controller.usb.write() {
            *guard = usb.clone();
        }
        if let Ok(mut guard) = controller.lan.write() {
            *guard = lan.clone();
        }
        if let Some(v4) = ts.ipv4 {
            controller.push_log(format!("Tailscale detected: {v4}"));
        } else {
            controller.push_log_with_level(
                LogLevel::Warn,
                "Tailscale interface not detected (localhost fallback)",
            );
        }
        if let Some(usb_ip) = usb.ipv4 {
            controller.push_log(format!("iPhone USB detected: {usb_ip}"));
        }
        if let Some(lan_ip) = lan.ipv4 {
            controller.push_log(format!(
                "Local LAN detected: {lan_ip} ({})",
                lan.adapter_alias.as_deref().unwrap_or("LAN")
            ));
        }
        Ok(controller)
    }

    pub fn new_nonblocking() -> Result<Self> {
        let controller = Self::new_without_discovery()?;
        controller.request_refresh_tailscale();
        Ok(controller)
    }

    fn new_without_discovery() -> Result<Self> {
        let runtime = RuntimeBuilder::new_multi_thread()
            .enable_all()
            .build()
            .context("failed to create Tokio runtime")?;
        let (volume_tx, _volume_rx) = watch::channel(VolumeState::default());
        let controller = Self {
            runtime,
            active: Arc::new(Mutex::new(None)),
            tailscale: Arc::new(RwLock::new(TailscaleInfo::default())),
            usb: Arc::new(RwLock::new(IphoneUsbInfo::default())),
            usb_configuring: Arc::new(AtomicBool::new(false)),
            lan: Arc::new(RwLock::new(LanInfo::default())),
            lan_configuring: Arc::new(AtomicBool::new(false)),
            https_serve_enabled: Arc::new(AtomicBool::new(false)),
            https_busy: Arc::new(AtomicBool::new(false)),
            https_enabling: Arc::new(AtomicBool::new(false)),
            refreshing_tailscale: Arc::new(AtomicBool::new(false)),
            transitioning: Arc::new(AtomicBool::new(false)),
            volume_tx,
            last_error: Arc::new(Mutex::new(None)),
            logs: Arc::new(Mutex::new(VecDeque::with_capacity(200))),
        };
        controller.push_log("Pulsyx initialized");
        Ok(controller)
    }

    pub fn push_log(&self, msg: impl Into<String>) {
        self.push_log_with_level(LogLevel::Info, msg);
    }

    pub fn push_log_with_level(&self, level: LogLevel, msg: impl Into<String>) {
        push_log_entry(&self.logs, level, msg);
    }

    pub fn clear_logs(&self) {
        if let Ok(mut guard) = self.logs.lock() {
            guard.clear();
        }
    }

    pub fn log_entries(&self) -> Vec<LogEntry> {
        self.logs
            .lock()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn logs(&self) -> Vec<String> {
        self.log_entries()
            .into_iter()
            .map(|e| format!("[{}] {}", e.timestamp, e.message))
            .collect()
    }

    pub fn refresh_tailscale(&mut self) {
        let port = self.active_settings().map(|s| s.port).unwrap_or(8765);
        let (ts, usb, lan) = self.runtime.block_on(async {
            tokio::join!(
                network::discover_tailscale(),
                network::discover_iphone_usb(),
                network::discover_lan(port),
            )
        });
        if let Ok(mut guard) = self.tailscale.write() {
            *guard = ts.clone();
        }
        if let Ok(mut guard) = self.usb.write() {
            *guard = usb.clone();
        }
        if let Ok(mut guard) = self.lan.write() {
            *guard = lan.clone();
        }
        if let Some(v4) = ts.ipv4 {
            self.push_log(format!("Refreshed Tailscale: {v4}"));
        } else {
            self.push_log_with_level(LogLevel::Warn, "Tailscale refresh: not detected");
        }
        if let Some(usb_ip) = usb.ipv4 {
            self.push_log(format!("Refreshed iPhone USB: {usb_ip}"));
        }
        if let Some(lan_ip) = lan.ipv4 {
            self.push_log(format!("Refreshed Local LAN: {lan_ip}"));
        }
    }

    pub fn request_refresh_tailscale(&self) {
        if self.refreshing_tailscale.swap(true, Ordering::SeqCst) {
            return;
        }
        let flag = self.refreshing_tailscale.clone();
        let ts_lock = self.tailscale.clone();
        let usb_lock = self.usb.clone();
        let lan_lock = self.lan.clone();
        let logs = self.logs.clone();
        let port = self.active_settings().map(|s| s.port).unwrap_or(8765);
        self.runtime.spawn(async move {
            let (ts, usb, lan) = tokio::join!(
                network::discover_tailscale(),
                network::discover_iphone_usb(),
                network::discover_lan(port),
            );
            if let Ok(mut guard) = ts_lock.write() {
                *guard = ts.clone();
            }
            if let Ok(mut guard) = usb_lock.write() {
                *guard = usb.clone();
            }
            if let Ok(mut guard) = lan_lock.write() {
                *guard = lan.clone();
            }
            if let Some(v4) = ts.ipv4 {
                push_log_entry(&logs, LogLevel::Info, format!("Tailscale detected: {v4}"));
            } else {
                push_log_entry(
                    &logs,
                    LogLevel::Warn,
                    "Tailscale interface not detected (localhost fallback)",
                );
            }
            if let Some(usb_ip) = usb.ipv4 {
                push_log_entry(
                    &logs,
                    LogLevel::Info,
                    if usb.is_internet_protected() {
                        format!("iPhone USB detected: {usb_ip} (local-only)")
                    } else {
                        format!("iPhone USB detected: {usb_ip} (internet gateway active)")
                    },
                );
            }
            if let Some(lan_ip) = lan.ipv4 {
                push_log_entry(
                    &logs,
                    LogLevel::Info,
                    format!(
                        "Local LAN detected: {lan_ip} ({})",
                        lan.adapter_alias.as_deref().unwrap_or("LAN")
                    ),
                );
            }
            flag.store(false, Ordering::SeqCst);
        });
    }

    /// Configures Windows Firewall rules (Private LocalSubnet) for Local Wi-Fi TCP + WebRTC UDP.
    pub fn request_allow_wifi_firewall(&self, port: u16) {
        if self.lan_configuring.swap(true, Ordering::SeqCst) {
            return;
        }
        self.clear_error();
        let lan_configuring = self.lan_configuring.clone();
        let lan_lock = self.lan.clone();
        let last_err = self.last_error.clone();
        let logs = self.logs.clone();

        self.runtime.spawn(async move {
            push_log_entry(
                &logs,
                LogLevel::Info,
                format!(
                    "Adding Windows Private Firewall rule for Local Wi-Fi (TCP {port}/{} + UDP)...",
                    network::https_port_for(port)
                ),
            );
            match network::allow_wifi_firewall(port).await {
                Ok(()) => {
                    let lan = network::discover_lan(port).await;
                    if let Ok(mut guard) = lan_lock.write() {
                        *guard = lan;
                    }
                    push_log_entry(
                        &logs,
                        LogLevel::Info,
                        "Windows Private Firewall rule added for Local Wi-Fi",
                    );
                }
                Err(err) => {
                    let msg = format!("{err:#}");
                    push_log_entry(
                        &logs,
                        LogLevel::Warn,
                        format!("Firewall setup failed: {msg}"),
                    );
                    if let Ok(mut g) = last_err.lock() {
                        *g = Some(msg);
                    }
                }
            }
            lan_configuring.store(false, Ordering::SeqCst);
        });
    }

    /// Configures Windows' Apple USB Ethernet adapter so PC internet never routes through iPhone cellular.
    /// When `auto_start` is true and isolation succeeds, starts/restarts the stream with `settings`.
    pub fn request_block_usb_internet(&self, settings: StreamSettings, auto_start: bool) {
        if self.usb_configuring.swap(true, Ordering::SeqCst) {
            return;
        }
        self.clear_error();
        let usb_configuring = self.usb_configuring.clone();
        let transitioning = self.transitioning.clone();
        let active = self.active.clone();
        let ts_lock = self.tailscale.clone();
        let usb_lock = self.usb.clone();
        let lan_lock = self.lan.clone();
        let https_enabled = self.https_serve_enabled.clone();
        let https_busy = self.https_busy.clone();
        let https_enabling = self.https_enabling.clone();
        let volume_tx = self.volume_tx.clone();
        let last_err = self.last_error.clone();
        let logs = self.logs.clone();

        self.runtime.spawn(async move {
            let preferred_ip = usb_lock.read().ok().and_then(|g| g.ipv4);
            push_log_entry(
                &logs,
                LogLevel::Info,
                "Blocking internet routing on iPhone USB adapter (requesting Windows admin)...",
            );
            match network::block_iphone_usb_internet(settings.port, preferred_ip).await {
                Ok(()) => {
                    tokio::time::sleep(Duration::from_millis(400)).await;
                    let usb = network::discover_iphone_usb().await;
                    if let Ok(mut guard) = usb_lock.write() {
                        *guard = usb.clone();
                    }
                    if usb.is_internet_protected() {
                        push_log_entry(
                            &logs,
                            LogLevel::Info,
                            format!(
                                "iPhone USB isolated to local-only ({}); PC internet stays on Wi-Fi/Ethernet",
                                usb.ipv4
                                    .map(|ip| ip.to_string())
                                    .unwrap_or_else(|| "172.20.10.x".to_string())
                            ),
                        );
                        if auto_start && !transitioning.swap(true, Ordering::SeqCst) {
                            if let Err(err) = start_session_async(
                                settings,
                                active,
                                ts_lock,
                                usb_lock,
                                lan_lock,
                                https_enabled,
                                https_busy,
                                https_enabling,
                                volume_tx,
                                last_err.clone(),
                                logs.clone(),
                            )
                            .await
                            {
                                let msg = format!("{err:#}");
                                push_log_entry(&logs, LogLevel::Error, format!("Error: {msg}"));
                                if let Ok(mut g) = last_err.lock() {
                                    *g = Some(msg);
                                }
                            }
                            transitioning.store(false, Ordering::SeqCst);
                        }
                    } else {
                        let msg = "iPhone USB adapter still shows an active default gateway. Click Refresh or retry Block USB Internet.".to_string();
                        push_log_entry(&logs, LogLevel::Warn, msg.clone());
                        if let Ok(mut g) = last_err.lock() {
                            *g = Some(msg);
                        }
                    }
                }
                Err(err) => {
                    let msg = format!("{err:#}");
                    push_log_entry(&logs, LogLevel::Warn, format!("USB setup failed: {msg}"));
                    if let Ok(mut g) = last_err.lock() {
                        *g = Some(msg);
                    }
                }
            }
            usb_configuring.store(false, Ordering::SeqCst);
        });
    }

    /// Restores DHCP, automatic metric, and IPv6 on Windows' Apple USB Ethernet adapter.
    pub fn request_reset_usb_adapter(&self) {
        if self.usb_configuring.swap(true, Ordering::SeqCst) {
            return;
        }
        self.clear_error();
        let usb_configuring = self.usb_configuring.clone();
        let usb_lock = self.usb.clone();
        let last_err = self.last_error.clone();
        let logs = self.logs.clone();

        self.runtime.spawn(async move {
            push_log_entry(
                &logs,
                LogLevel::Info,
                "Restoring DHCP on iPhone USB adapter (requesting Windows admin)...",
            );
            match network::reset_iphone_usb_adapter().await {
                Ok(()) => {
                    tokio::time::sleep(Duration::from_millis(800)).await;
                    let usb = network::discover_iphone_usb().await;
                    if let Ok(mut guard) = usb_lock.write() {
                        *guard = usb;
                    }
                    push_log_entry(&logs, LogLevel::Info, "iPhone USB adapter restored to DHCP");
                }
                Err(err) => {
                    let msg = format!("{err:#}");
                    push_log_entry(&logs, LogLevel::Warn, format!("USB reset failed: {msg}"));
                    if let Ok(mut g) = last_err.lock() {
                        *g = Some(msg);
                    }
                }
            }
            usb_configuring.store(false, Ordering::SeqCst);
        });
    }

    pub fn active_settings(&self) -> Option<StreamSettings> {
        self.active
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.settings.clone()))
    }

    pub fn volume(&self) -> VolumeState {
        *self.volume_tx.borrow()
    }

    pub fn set_volume(&self, volume: u8, muted: bool) {
        let next = VolumeState {
            volume: volume.min(100),
            muted,
        };
        self.volume_tx.send_if_modified(|cur| {
            if *cur != next {
                *cur = next;
                true
            } else {
                false
            }
        });
    }

    pub fn start(&mut self, settings: StreamSettings) -> Result<()> {
        let active = self.active.clone();
        let ts_lock = self.tailscale.clone();
        let usb_lock = self.usb.clone();
        let lan_lock = self.lan.clone();
        let https_enabled = self.https_serve_enabled.clone();
        let https_busy = self.https_busy.clone();
        let https_enabling = self.https_enabling.clone();
        let volume_tx = self.volume_tx.clone();
        let last_err = self.last_error.clone();
        let logs = self.logs.clone();

        self.clear_error();
        self.runtime.block_on(start_session_async(
            settings,
            active,
            ts_lock,
            usb_lock,
            lan_lock,
            https_enabled,
            https_busy,
            https_enabling,
            volume_tx,
            last_err,
            logs,
        ))
    }

    pub fn request_start(&self, settings: StreamSettings) {
        if self.transitioning.swap(true, Ordering::SeqCst) {
            return;
        }
        self.clear_error();
        let transitioning = self.transitioning.clone();
        let active = self.active.clone();
        let ts_lock = self.tailscale.clone();
        let usb_lock = self.usb.clone();
        let lan_lock = self.lan.clone();
        let https_enabled = self.https_serve_enabled.clone();
        let https_busy = self.https_busy.clone();
        let https_enabling = self.https_enabling.clone();
        let volume_tx = self.volume_tx.clone();
        let last_err = self.last_error.clone();
        let logs = self.logs.clone();

        self.runtime.spawn(async move {
            if let Err(err) = start_session_async(
                settings,
                active,
                ts_lock,
                usb_lock,
                lan_lock,
                https_enabled,
                https_busy,
                https_enabling,
                volume_tx,
                last_err.clone(),
                logs.clone(),
            )
            .await
            {
                let msg = format!("{err:#}");
                push_log_entry(&logs, LogLevel::Error, format!("Error: {msg}"));
                if let Ok(mut g) = last_err.lock() {
                    *g = Some(msg);
                }
            }
            transitioning.store(false, Ordering::SeqCst);
        });
    }

    pub fn stop(&mut self) {
        let active = self.active.clone();
        let https_enabled = self.https_serve_enabled.clone();
        let logs = self.logs.clone();
        self.runtime
            .block_on(stop_session_async(active, https_enabled, logs));
    }

    pub fn request_stop(&self) {
        if self.transitioning.swap(true, Ordering::SeqCst) {
            return;
        }
        let transitioning = self.transitioning.clone();
        let active = self.active.clone();
        let https_enabled = self.https_serve_enabled.clone();
        let logs = self.logs.clone();
        self.runtime.spawn(async move {
            stop_session_async(active, https_enabled, logs).await;
            transitioning.store(false, Ordering::SeqCst);
        });
    }

    /// Non-blocking Tailscale HTTPS toggle for the GUI (runs in background on Tokio runtime).
    pub fn request_tailscale_https(&self, enable: bool, port: u16) {
        if let Ok(mut guard) = self.active.lock() {
            if let Some(session) = guard.as_mut() {
                session.settings.prefer_https = enable;
            }
        }
        self.https_enabling.store(enable, Ordering::Relaxed);
        spawn_tailscale_https_task(
            enable,
            port,
            self.https_serve_enabled.clone(),
            self.https_busy.clone(),
            self.https_enabling.clone(),
            self.last_error.clone(),
            self.logs.clone(),
        );
    }

    /// Blocking Tailscale HTTPS setup for `--headless` CLI startup.
    pub fn ensure_tailscale_https_blocking(&mut self, port: u16) -> Result<()> {
        let dns_name = self
            .tailscale
            .read()
            .ok()
            .and_then(|g| g.dns_name.clone());
        if dns_name.is_none() || port == 0 {
            return Ok(());
        }
        self.runtime.block_on(network::enable_tailscale_serve(port))?;
        self.https_serve_enabled.store(true, Ordering::Relaxed);
        self.push_log(format!("Tailscale HTTPS active (proxying port {port})"));
        Ok(())
    }

    pub fn set_error(&self, err: String) {
        self.push_log_with_level(LogLevel::Error, format!("Error: {err}"));
        if let Ok(mut g) = self.last_error.lock() {
            *g = Some(err);
        }
    }

    pub fn clear_error(&self) {
        if let Ok(mut g) = self.last_error.lock() {
            *g = None;
        }
    }

    pub fn snapshot(&self) -> StreamSnapshot {
        let https_serve_enabled = self.https_serve_enabled.load(Ordering::Relaxed);
        let https_busy = self.https_busy.load(Ordering::Relaxed);
        let https_enabling = self.https_enabling.load(Ordering::Relaxed);
        let refreshing_tailscale = self.refreshing_tailscale.load(Ordering::Relaxed);
        let transitioning = self.transitioning.load(Ordering::Relaxed);
        let usb_configuring = self.usb_configuring.load(Ordering::Relaxed);
        let lan_configuring = self.lan_configuring.load(Ordering::Relaxed);
        let last_error = self.last_error.lock().ok().and_then(|g| g.clone());
        let tailscale = self
            .tailscale
            .read()
            .map(|g| g.clone())
            .unwrap_or_default();
        let usb = self.usb.read().map(|g| g.clone()).unwrap_or_default();
        let lan = self.lan.read().map(|g| g.clone()).unwrap_or_default();

        if let Ok(guard) = self.active.lock() {
            if let Some(session) = guard.as_ref() {
                let device_name = session
                    .device_name
                    .read()
                    .map(|g| g.clone())
                    .unwrap_or_else(|_| "Audio Device".to_string());

                let mut urls = session.urls.clone();
                let primary_url = if session.lan_mode {
                    session
                        .lan_https_url
                        .clone()
                        .or_else(|| urls.first().cloned())
                } else if https_serve_enabled && !session.usb_mode {
                    if let Some(dns) = &tailscale.dns_name {
                        let https = format!("https://{dns}");
                        if !urls.contains(&https) {
                            urls.insert(0, https.clone());
                        }
                        Some(https)
                    } else {
                        urls.first().cloned()
                    }
                } else {
                    urls.first().cloned()
                };

                return StreamSnapshot {
                    running: true,
                    local_addr: Some(session.local_addr),
                    urls,
                    primary_url,
                    tailscale,
                    usb,
                    usb_mode: session.usb_mode,
                    usb_configuring,
                    lan,
                    lan_mode: session.lan_mode,
                    lan_https_enabled: session.lan_https_url.is_some(),
                    lan_https_url: session.lan_https_url.clone(),
                    lan_setup_url: session.lan_setup_url.clone(),
                    lan_configuring,
                    https_serve_enabled: https_serve_enabled && !session.usb_mode && !session.lan_mode,
                    https_busy,
                    https_enabling,
                    refreshing_tailscale,
                    transitioning,
                    fell_back_to_localhost: session.fell_back_to_localhost,
                    device_name,
                    sample_rate: session.settings.sample_rate,
                    frame_ms: session.settings.frame_ms,
                    clients: session.clients.load(Ordering::Relaxed),
                    levels: session.telemetry.snapshot(),
                    client_telemetry: session.client_stats.aggregate(),
                    client_diagnostics: session.client_stats.diagnostics(),
                    volume: *self.volume_tx.borrow(),
                    uptime_secs: session.started_at.elapsed().as_secs(),
                    last_error,
                };
            }
        }

        StreamSnapshot {
            running: false,
            local_addr: None,
            urls: Vec::new(),
            primary_url: None,
            tailscale,
            usb,
            usb_mode: false,
            usb_configuring,
            lan,
            lan_mode: false,
            lan_https_enabled: false,
            lan_https_url: None,
            lan_setup_url: None,
            lan_configuring,
            https_serve_enabled: false,
            https_busy,
            https_enabling,
            refreshing_tailscale,
            transitioning,
            fell_back_to_localhost: false,
            device_name: "Not streaming".to_string(),
            sample_rate: 48000,
            frame_ms: 10,
            clients: 0,
            levels: AudioLevels::default(),
            client_telemetry: None,
            client_diagnostics: None,
            volume: *self.volume_tx.borrow(),
            uptime_secs: 0,
            last_error,
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn start_session_async(
    settings: StreamSettings,
    active: Arc<Mutex<Option<ActiveSession>>>,
    ts_lock: Arc<RwLock<TailscaleInfo>>,
    usb_lock: Arc<RwLock<IphoneUsbInfo>>,
    lan_lock: Arc<RwLock<LanInfo>>,
    https_enabled: Arc<AtomicBool>,
    https_busy: Arc<AtomicBool>,
    https_enabling: Arc<AtomicBool>,
    volume_tx: watch::Sender<VolumeState>,
    last_err: Arc<Mutex<Option<String>>>,
    logs: Arc<Mutex<VecDeque<LogEntry>>>,
) -> Result<()> {
    stop_session_async(active.clone(), https_enabled.clone(), logs.clone()).await;

    let (ts, usb, lan) = tokio::join!(
        network::discover_tailscale(),
        network::discover_iphone_usb(),
        network::discover_lan(settings.port),
    );
    if let Ok(mut guard) = ts_lock.write() {
        *guard = ts.clone();
    }
    if let Ok(mut guard) = usb_lock.write() {
        *guard = usb.clone();
    }
    if let Ok(mut guard) = lan_lock.write() {
        *guard = lan.clone();
    }

    let bind_lower = settings.bind.trim().to_ascii_lowercase();
    let usb_mode = matches!(bind_lower.as_str(), "usb" | "iphone-usb");
    let lan_mode = matches!(bind_lower.as_str(), "wifi" | "lan" | "local");
    if usb_mode && usb.is_connected() && !usb.is_internet_protected() {
        anyhow::bail!(
            "iPhone USB adapter still has an internet gateway. Click 'Block USB Internet' first so PC traffic stays on Wi-Fi or Ethernet."
        );
    }

    let (bind_addr, urls, fell_back_to_localhost) =
        network::resolve_bind_addr(&settings.bind, settings.port, &ts, &usb, &lan)?;

    let listener = TcpListener::bind(bind_addr)
        .await
        .with_context(|| format!("failed to bind HTTP/WS server on {bind_addr}"))?;
    let local_addr = listener.local_addr()?;

    let mut lan_https_listener: Option<TcpListener> = None;
    let mut lan_https_url: Option<String> = None;
    let mut lan_tls_bundle: Option<Arc<LocalTlsBundle>> = None;
    let lan_setup_url = if lan_mode && !fell_back_to_localhost {
        Some(format!(
            "http://{}:{}/https-setup",
            local_addr.ip(),
            local_addr.port()
        ))
    } else {
        None
    };

    if lan_mode && !fell_back_to_localhost && settings.prefer_https {
        let mut san_ips: Vec<IpAddr> = lan.all_ipv4s.iter().copied().map(IpAddr::V4).collect();
        if !san_ips.contains(&local_addr.ip()) {
            san_ips.insert(0, local_addr.ip());
        }
        match tls::load_or_create_local_tls(&san_ips) {
            Ok(bundle) => {
                let tls_port = network::https_port_for(local_addr.port());
                let tls_bind = SocketAddr::new(local_addr.ip(), tls_port);
                match TcpListener::bind(tls_bind).await {
                    Ok(tl) => {
                        let actual_tls_addr = tl.local_addr().unwrap_or(tls_bind);
                        lan_https_url = Some(format!(
                            "https://{}:{}",
                            actual_tls_addr.ip(),
                            actual_tls_addr.port()
                        ));
                        lan_https_listener = Some(tl);
                        lan_tls_bundle = Some(Arc::new(bundle));
                    }
                    Err(err) => {
                        push_log_entry(
                            &logs,
                            LogLevel::Warn,
                            format!(
                                "Local Wi-Fi HTTPS port {tls_bind} unavailable ({err}); serving HTTP only"
                            ),
                        );
                    }
                }
            }
            Err(err) => {
                push_log_entry(
                    &logs,
                    LogLevel::Warn,
                    format!("Local Wi-Fi TLS setup skipped ({err:#}); serving HTTP only"),
                );
            }
        }
    }

    let loopback_listener = if !usb_mode
        && !lan_mode
        && !local_addr.ip().is_loopback()
        && !local_addr.ip().is_unspecified()
        && local_addr.port() != 0
    {
        let lo_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), local_addr.port());
        TcpListener::bind(lo_addr).await.ok()
    } else {
        None
    };

    let tailscale_url = if usb_mode || lan_mode {
        None
    } else {
        ts.dns_name
            .as_ref()
            .map(|d| format!("https://{d}"))
            .or_else(|| ts.ipv4.map(|ip| format!("http://{ip}:{}", local_addr.port())))
    };

    let preferred_ip = if !local_addr.ip().is_unspecified() && !local_addr.ip().is_loopback() {
        Some(local_addr.ip())
    } else {
        None
    };

    let clients = Arc::new(AtomicUsize::new(0));
    let device_name = Arc::new(RwLock::new("Initializing audio...".to_string()));
    let telemetry = Arc::new(AudioTelemetry::default());
    let (tx, _rx) = broadcast::channel(128);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    let capture_handle = audio::spawn_capture(
        CaptureConfig {
            device: settings.device.clone(),
            sample_rate: settings.sample_rate,
            frame_ms: settings.frame_ms,
            silence_gate: settings.silence_gate,
            test_tone: settings.test_tone,
        },
        tx.clone(),
        device_name.clone(),
        telemetry.clone(),
        shutdown_rx.clone(),
    );

    let client_stats = Arc::new(ClientStatsStore::default());
    let logs_for_server = logs.clone();
    let log_sink: ServerLogFn = Arc::new(move |is_warn, msg| {
        push_log_entry(
            &logs_for_server,
            if is_warn {
                LogLevel::Warn
            } else {
                LogLevel::Info
            },
            msg,
        );
    });

    let state = AppState {
        tx,
        clients: clients.clone(),
        device_name: device_name.clone(),
        sample_rate: settings.sample_rate,
        frame_ms: settings.frame_ms,
        start_time: Instant::now(),
        tailscale_url,
        udp_port: local_addr.port(),
        preferred_ip,
        allow_webrtc: !usb_mode,
        usb_mode,
        lan_mode,
        local_https_url: lan_https_url.clone(),
        local_tls: lan_tls_bundle.clone(),
        volume_tx,
        client_stats: client_stats.clone(),
        log_sink: Some(log_sink),
    };

    let mut server_tasks = Vec::new();
    server_tasks.push(spawn_server_task_on_current(
        listener,
        state.clone(),
        shutdown_rx.clone(),
        logs.clone(),
    ));
    if let (Some(tls_listener), Some(bundle)) = (lan_https_listener, &lan_tls_bundle) {
        server_tasks.push(spawn_tls_server_task_on_current(
            tls_listener,
            bundle.server_config.clone(),
            state.clone(),
            shutdown_rx.clone(),
            logs.clone(),
        ));
    }
    if let Some(lo_listener) = loopback_listener {
        server_tasks.push(spawn_server_task_on_current(
            lo_listener,
            state,
            shutdown_rx.clone(),
            logs.clone(),
        ));
    }
    if usb_mode {
        let mut watch_sd = shutdown_rx;
        let watch_usb = usb_lock.clone();
        let watch_logs = logs.clone();
        server_tasks.push(tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(5));
            interval.tick().await;
            let mut warned_hijack = false;
            loop {
                tokio::select! {
                    _ = interval.tick() => {
                        let (hijack, inet_ip) = network::probe_usb_internet_hijack();
                        if let Ok(mut guard) = watch_usb.write() {
                            guard.ipv4_hijacking_internet = hijack;
                            guard.internet_ipv4 = inet_ip;
                            if hijack {
                                guard.has_default_gateway = true;
                            }
                        }
                        if hijack && !warned_hijack {
                            warned_hijack = true;
                            push_log_entry(
                                &watch_logs,
                                LogLevel::Warn,
                                "Warning: Windows routed IPv4 internet via iPhone USB — click 'Block USB Internet'",
                            );
                        } else if !hijack {
                            warned_hijack = false;
                        }
                    }
                    changed = watch_sd.changed() => {
                        if changed.is_err() || *watch_sd.borrow() {
                            break;
                        }
                    }
                }
            }
        }));
    }

    let mut resolved_urls: Vec<String> = urls
        .into_iter()
        .map(|u| {
            if settings.port == 0 {
                format!("http://{local_addr}")
            } else {
                u
            }
        })
        .collect();
    if let Some(https_u) = &lan_https_url {
        if !resolved_urls.contains(https_u) {
            resolved_urls.insert(0, https_u.clone());
        }
    }

    info!(%local_addr, sample_rate = settings.sample_rate, frame_ms = settings.frame_ms, "stream started");
    push_log_entry(
        &logs,
        LogLevel::Info,
        format!(
            "Stream started on {local_addr} ({} Hz, {} ms)",
            settings.sample_rate, settings.frame_ms
        ),
    );
    if let Some(https_u) = &lan_https_url {
        push_log_entry(
            &logs,
            LogLevel::Info,
            format!("Local Wi-Fi HTTPS active on {https_u}"),
        );
    }

    let auto_https = !usb_mode
        && !lan_mode
        && settings.prefer_https
        && ts.dns_name.is_some()
        && local_addr.port() != 0;
    let port = local_addr.port();

    if let Ok(mut guard) = active.lock() {
        *guard = Some(ActiveSession {
            settings,
            shutdown_tx,
            capture_handle: Some(capture_handle),
            server_tasks,
            clients,
            client_stats,
            device_name,
            telemetry,
            started_at: Instant::now(),
            local_addr,
            urls: resolved_urls,
            usb_mode,
            lan_mode,
            lan_https_url,
            lan_setup_url,
            fell_back_to_localhost,
        });
    }

    if auto_https {
        spawn_tailscale_https_task(
            true,
            port,
            https_enabled,
            https_busy,
            https_enabling,
            last_err,
            logs,
        );
    }

    Ok(())
}

async fn stop_session_async(
    active: Arc<Mutex<Option<ActiveSession>>>,
    https_enabled: Arc<AtomicBool>,
    logs: Arc<Mutex<VecDeque<LogEntry>>>,
) {
    let taken = active.lock().ok().and_then(|mut g| g.take());
    let Some(mut session) = taken else {
        return;
    };
    let _ = session.shutdown_tx.send(true);
    for task in session.server_tasks.drain(..) {
        let _ = tokio::time::timeout(Duration::from_secs(2), task).await;
    }
    if let Some(handle) = session.capture_handle.take() {
        let _ = tokio::task::spawn_blocking(move || {
            let _ = handle.join();
        })
        .await;
    }
    session.telemetry.reset();
    https_enabled.store(false, Ordering::Relaxed);
    push_log_entry(&logs, LogLevel::Info, "Stream stopped");
}

fn spawn_server_task_on_current(
    listener: TcpListener,
    state: AppState,
    mut sig_rx: watch::Receiver<bool>,
    logs: Arc<Mutex<VecDeque<LogEntry>>>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let shutdown_fut = async move {
            while !*sig_rx.borrow() {
                if sig_rx.changed().await.is_err() {
                    break;
                }
            }
        };
        if let Err(err) = server::serve(listener, state, shutdown_fut).await {
            error!(?err, "HTTP/WS server exited with error");
            push_log_entry(&logs, LogLevel::Error, format!("Server error: {err}"));
        }
    })
}

fn spawn_tls_server_task_on_current(
    listener: TcpListener,
    tls_config: Arc<rustls::ServerConfig>,
    state: AppState,
    mut sig_rx: watch::Receiver<bool>,
    logs: Arc<Mutex<VecDeque<LogEntry>>>,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let shutdown_fut = async move {
            while !*sig_rx.borrow() {
                if sig_rx.changed().await.is_err() {
                    break;
                }
            }
        };
        if let Err(err) = server::serve_tls(listener, tls_config, state, shutdown_fut).await {
            error!(?err, "HTTPS/WSS server exited with error");
            push_log_entry(&logs, LogLevel::Error, format!("HTTPS server error: {err}"));
        }
    })
}

fn spawn_tailscale_https_task(
    enable: bool,
    port: u16,
    enabled_flag: Arc<AtomicBool>,
    busy_flag: Arc<AtomicBool>,
    enabling_flag: Arc<AtomicBool>,
    last_err: Arc<Mutex<Option<String>>>,
    logs: Arc<Mutex<VecDeque<LogEntry>>>,
) {
    if busy_flag.swap(true, Ordering::SeqCst) {
        return;
    }
    enabling_flag.store(enable, Ordering::Relaxed);
    if let Ok(mut g) = last_err.lock() {
        *g = None;
    }

    push_log_entry(
        &logs,
        LogLevel::Info,
        if enable {
            format!("Configuring Tailscale HTTPS proxy -> 127.0.0.1:{port}...")
        } else {
            "Disabling Tailscale HTTPS proxy...".to_string()
        },
    );

    tokio::spawn(async move {
        let res = if enable {
            network::enable_tailscale_serve(port).await
        } else {
            network::disable_tailscale_serve().await
        };
        match res {
            Ok(()) => {
                enabled_flag.store(enable, Ordering::Relaxed);
                push_log_entry(
                    &logs,
                    LogLevel::Info,
                    if enable {
                        format!("Tailscale HTTPS active (proxying port {port})")
                    } else {
                        "Tailscale HTTPS disabled".to_string()
                    },
                );
            }
            Err(err) => {
                let msg = format!("{err:#}");
                if let Ok(mut g) = last_err.lock() {
                    *g = Some(msg.clone());
                }
                push_log_entry(
                    &logs,
                    LogLevel::Error,
                    format!("HTTPS setup failed: {msg}"),
                );
            }
        }
        busy_flag.store(false, Ordering::SeqCst);
    });
}

impl Drop for StreamController {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_start_snapshot_and_restart() {
        let mut ctrl = StreamController::new().expect("controller");
        let settings = StreamSettings {
            bind: "localhost".to_string(),
            port: 0,
            device: None,
            sample_rate: 44100,
            frame_ms: 20,
            silence_gate: false,
            test_tone: true,
            prefer_https: false,
        };

        ctrl.start(settings.clone()).unwrap();
        std::thread::sleep(Duration::from_millis(60));
        let snap = ctrl.snapshot();
        assert!(snap.running);
        assert!(snap.local_addr.is_some());
        assert!(snap.primary_url.is_some());
        assert!(snap.levels.frames_sent > 0);
        assert_eq!(snap.sample_rate, 44100);
        assert_eq!(snap.frame_ms, 20);

        ctrl.stop();
        let stopped = ctrl.snapshot();
        assert!(!stopped.running);
        assert!(!stopped.https_serve_enabled);
        assert_eq!(stopped.levels.frames_sent, 0);

        // Restart cleanly
        ctrl.start(settings).unwrap();
        assert!(ctrl.snapshot().running);
        ctrl.stop();
    }

    #[test]
    fn logs_record_timestamps_levels_and_clear() {
        let ctrl = StreamController::new().expect("controller");
        ctrl.clear_logs();
        assert!(ctrl.log_entries().is_empty());

        ctrl.push_log_with_level(LogLevel::Warn, "Sample warning");
        ctrl.push_log_with_level(LogLevel::Error, "Sample error");
        let entries = ctrl.log_entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].level, LogLevel::Warn);
        assert_eq!(entries[1].level, LogLevel::Error);
        assert_eq!(entries[0].timestamp.len(), 8);
        assert!(ctrl.logs()[0].starts_with('['));

        ctrl.clear_logs();
        assert!(ctrl.log_entries().is_empty());
    }

    #[test]
    fn stream_settings_deserialize_with_defaults() {
        let partial = r#"{"port":9000,"pin":"4242"}"#;
        let parsed: StreamSettings = serde_json::from_str(partial).expect("deserialize");
        assert_eq!(parsed.port, 9000);
        assert_eq!(parsed.sample_rate, 48000);
        assert_eq!(parsed.frame_ms, 10);
        assert!(parsed.prefer_https);
    }

    #[test]
    fn nonblocking_request_start_refresh_and_stop() {
        let mut ctrl = StreamController::new_nonblocking().expect("controller");
        let settings = StreamSettings {
            bind: "localhost".to_string(),
            port: 0,
            test_tone: true,
            prefer_https: false,
            ..StreamSettings::default()
        };
        ctrl.request_start(settings);
        let mut started = false;
        for _ in 0..40 {
            if ctrl.snapshot().running && !ctrl.snapshot().transitioning {
                started = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(started, "stream should start asynchronously");

        ctrl.request_stop();
        let mut stopped = false;
        for _ in 0..40 {
            if !ctrl.snapshot().running && !ctrl.snapshot().transitioning {
                stopped = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(stopped, "stream should stop asynchronously");
        ctrl.stop();
    }
}
