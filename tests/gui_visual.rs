use std::collections::HashSet;
use std::net::Ipv4Addr;
use std::path::Path;

use egui_kittest::Harness;

use pulsyx::audio::{AudioDeviceInfo, AudioLevels};
use pulsyx::controller::{StreamSettings, StreamSnapshot};
use pulsyx::gui::{apply_hero_theme, install_hero_fonts, GuiTab, HeroTheme, PulsyxGuiApp};
use pulsyx::network::{IphoneUsbInfo, LanInfo, TailscaleInfo};
use pulsyx::server::{ClientTelemetry, VolumeState};

fn sample_devices() -> Vec<AudioDeviceInfo> {
    vec![
        AudioDeviceInfo {
            id: "dev-1".to_string(),
            name: "Speakers (Realtek High Definition Audio)".to_string(),
            is_default: true,
        },
        AudioDeviceInfo {
            id: "dev-2".to_string(),
            name: "Headphones (SteelSeries Arctis Nova Pro)".to_string(),
            is_default: false,
        },
    ]
}

fn default_settings() -> StreamSettings {
    StreamSettings {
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

fn render_state_png(
    filename: &str,
    settings: StreamSettings,
    snap: StreamSnapshot,
    tab: GuiTab,
    dark_mode: bool,
    levels: (f32, f32, f32, f32),
    banner: Option<(String, bool)>,
) {
    let mut app = PulsyxGuiApp::new_preview(settings, sample_devices(), tab, dark_mode)
        .expect("preview app init");
    app.set_preview_levels(levels.0, levels.1, levels.2, levels.3);
    let mut samples = Vec::with_capacity(48);
    for i in 0..48 {
        if (12..20).contains(&i) {
            samples.push((0.1, true, false));
        } else if i == 20 {
            samples.push((0.72, false, true));
        } else {
            let amp = 0.35 + ((i as f32) * 0.45).sin().abs() * 0.45;
            samples.push((amp, false, false));
        }
    }
    app.seed_preview_timeline(&samples);
    app.status_banner = banner;
    app.push_preview_log("WASAPI loopback initialized (48000 Hz, stereo, 10 ms)");
    app.push_preview_log("Tailscale HTTPS active (proxying port 8765)");
    app.push_preview_log("Web client connected (Opus stereo)");

    let theme = if dark_mode {
        HeroTheme::dark()
    } else {
        HeroTheme::light()
    };

    let mut fonts_installed = false;
    let mut harness = Harness::builder()
        .with_size([780.0, 500.0])
        .with_pixels_per_point(1.0)
        .with_accessibility_check(false)
        .build_ui(move |ui| {
            if !fonts_installed {
                install_hero_fonts(ui.ctx());
                fonts_installed = true;
            }
            apply_hero_theme(ui.ctx(), theme);
            app.set_preview_levels(levels.0, levels.1, levels.2, levels.3);
            app.render_with_snapshot(ui, &snap);
        });

    harness.run_steps(2);
    let img = harness.render().expect("wgpu software render failed");
    assert!(img.width() == 780 && img.height() == 500);

    let unique_colors: HashSet<[u8; 4]> = img.pixels().step_by(97).map(|p| p.0).collect();
    assert!(
        unique_colors.len() > 8,
        "rendered image '{filename}' looks blank ({} colors)",
        unique_colors.len()
    );

    let out_dir = Path::new("screenshots");
    std::fs::create_dir_all(out_dir).expect("create screenshots dir");
    img.save(out_dir.join(filename))
        .expect("save rendered PNG");
}

#[test]
fn render_pc_gui_visual_states() {
    let ts_connected = TailscaleInfo {
        ipv4: Some(Ipv4Addr::new(100, 82, 14, 5)),
        ipv6: None,
        dns_name: Some("gaming-pc.tailnet.ts.net".to_string()),
    };

    let live_snap = StreamSnapshot {
        running: true,
        local_addr: Some("100.82.14.5:8765".parse().unwrap()),
        urls: vec![
            "https://gaming-pc.tailnet.ts.net".to_string(),
            "http://100.82.14.5:8765".to_string(),
        ],
        primary_url: Some("https://gaming-pc.tailnet.ts.net".to_string()),
        tailscale: ts_connected.clone(),
        usb: IphoneUsbInfo::default(),
        usb_mode: false,
        usb_configuring: false,
        lan: LanInfo::default(),
        lan_mode: false,
        lan_https_enabled: false,
        lan_https_url: None,
        lan_setup_url: None,
        lan_configuring: false,
        https_serve_enabled: true,
        https_busy: false,
        https_enabling: false,
        refreshing_tailscale: false,
        transitioning: false,
        fell_back_to_localhost: false,
        device_name: "Speakers (Realtek High Definition Audio)".to_string(),
        sample_rate: 48000,
        frame_ms: 10,
        clients: 2,
        levels: AudioLevels {
            rms_l: 0.28,
            rms_r: 0.24,
            peak_l: 0.62,
            peak_r: 0.55,
            is_silent: false,
            frames_sent: 1240,
            peak_capture_gap_ms: 0,
        },
        client_telemetry: Some(ClientTelemetry {
            latency_ms: 52,
            rtt_ms: 4,
            buffer_ms: 40,
            bitrate_kbps: 128,
            drops: 0,
        }),
        client_diagnostics: None,
        volume: VolumeState {
            volume: 85,
            muted: false,
        },
        uptime_secs: 42,
        last_error: None,
    };

    // 1. Broadcast (Dark)
    render_state_png(
        "pc_broadcast.png",
        default_settings(),
        live_snap.clone(),
        GuiTab::Broadcast,
        true,
        (0.28, 0.24, 0.62, 0.55),
        None,
    );

    // 2. Broadcast (Light)
    render_state_png(
        "pc_broadcast_light.png",
        default_settings(),
        live_snap.clone(),
        GuiTab::Broadcast,
        false,
        (0.28, 0.24, 0.62, 0.55),
        None,
    );

    // 3. Stats (Dark)
    render_state_png(
        "pc_stats.png",
        default_settings(),
        live_snap.clone(),
        GuiTab::Stats,
        true,
        (0.28, 0.24, 0.62, 0.55),
        None,
    );

    // 4. Preferences (Dark 2-column)
    render_state_png(
        "pc_preferences.png",
        default_settings(),
        live_snap,
        GuiTab::Preferences,
        true,
        (0.0, 0.0, 0.0, 0.0),
        None,
    );

    // 4. Logs + Danger Alert
    render_state_png(
        "pc_logs.png",
        default_settings(),
        StreamSnapshot {
            running: true,
            local_addr: Some("127.0.0.1:8765".parse().unwrap()),
            urls: vec!["http://127.0.0.1:8765".to_string()],
            primary_url: Some("http://127.0.0.1:8765".to_string()),
            tailscale: TailscaleInfo::default(),
            usb: IphoneUsbInfo::default(),
            usb_mode: false,
            usb_configuring: false,
            lan: LanInfo::default(),
            lan_mode: false,
            lan_https_enabled: false,
            lan_https_url: None,
            lan_setup_url: None,
            lan_configuring: false,
            https_serve_enabled: false,
            https_busy: false,
            https_enabling: false,
            refreshing_tailscale: false,
            transitioning: false,
            fell_back_to_localhost: true,
            device_name: "Synthetic Stereo Test Tone".to_string(),
            sample_rate: 44100,
            frame_ms: 20,
            clients: 0,
            levels: AudioLevels::default(),
            client_telemetry: None,
            client_diagnostics: None,
            volume: VolumeState::default(),
            uptime_secs: 15,
            last_error: Some("Tailscale is not running; bound to localhost.".to_string()),
        },
        GuiTab::Logs,
        true,
        (0.0, 0.0, 0.0, 0.0),
        Some(("Tailscale is not running; bound to localhost.".to_string(), true)),
    );

    // 5. Localhost Fallback Recovery + Wrapping Multi-Line Alert
    render_state_png(
        "pc_localhost_fallback.png",
        default_settings(),
        StreamSnapshot {
            running: true,
            local_addr: Some("127.0.0.1:8765".parse().unwrap()),
            urls: vec!["http://127.0.0.1:8765".to_string()],
            primary_url: Some("http://127.0.0.1:8765".to_string()),
            tailscale: TailscaleInfo::default(),
            usb: IphoneUsbInfo::default(),
            usb_mode: false,
            usb_configuring: false,
            lan: LanInfo::default(),
            lan_mode: false,
            lan_https_enabled: false,
            lan_https_url: None,
            lan_setup_url: None,
            lan_configuring: false,
            https_serve_enabled: false,
            https_busy: false,
            https_enabling: false,
            refreshing_tailscale: false,
            transitioning: false,
            fell_back_to_localhost: true,
            device_name: "Speakers (Realtek High Definition Audio)".to_string(),
            sample_rate: 44100,
            frame_ms: 10,
            clients: 0,
            levels: AudioLevels::default(),
            client_telemetry: None,
            client_diagnostics: None,
            volume: VolumeState::default(),
            uptime_secs: 5,
            last_error: None,
        },
        GuiTab::Broadcast,
        true,
        (0.0, 0.0, 0.0, 0.0),
        Some((
            "Tailscale HTTPS serve failed: enable HTTPS in your Tailscale Admin Console or switch to Local Wi-Fi.".to_string(),
            false,
        )),
    );
}
