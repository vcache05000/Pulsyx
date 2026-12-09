use std::collections::VecDeque;
use std::net::IpAddr;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::Result;
use eframe::egui;
use serde::{Deserialize, Serialize};

use crate::audio::{self, AudioDeviceInfo};
use crate::config::Cli;
use crate::controller::{LogEntry, LogLevel, StreamController, StreamSettings, StreamSnapshot};
use crate::network;

#[derive(Debug, Clone, Copy)]
pub struct HeroTheme {
    pub is_dark: bool,
    pub rail_bg: egui::Color32,
    pub rail_border: egui::Color32,
    pub rail_border_strong: egui::Color32,
    pub rail_surface: egui::Color32,
    pub rail_surface_hover: egui::Color32,
    pub rail_fg: egui::Color32,
    pub rail_fg_muted: egui::Color32,
    pub rail_accent: egui::Color32,
    pub rail_warning: egui::Color32,
    pub background: egui::Color32,
    pub surface: egui::Color32,
    pub surface_secondary: egui::Color32,
    pub surface_tertiary: egui::Color32,
    pub border: egui::Color32,
    pub border_strong: egui::Color32,
    pub fg: egui::Color32,
    pub fg_muted: egui::Color32,
    pub fg_subtle: egui::Color32,
    pub accent: egui::Color32,
    pub accent_soft: egui::Color32,
    pub accent_fg: egui::Color32,
    pub success: egui::Color32,
    pub success_soft: egui::Color32,
    pub success_fg: egui::Color32,
    pub warning: egui::Color32,
    pub warning_soft: egui::Color32,
    pub warning_fg: egui::Color32,
    pub danger: egui::Color32,
    pub danger_soft: egui::Color32,
    pub danger_fg: egui::Color32,
    pub stop_bg: egui::Color32,
    pub stop_fg: egui::Color32,
}

impl HeroTheme {
    pub fn dark() -> Self {
        Self {
            is_dark: true,
            rail_bg: egui::Color32::from_rgb(20, 20, 19),
            rail_border: egui::Color32::from_rgb(35, 35, 32),
            rail_border_strong: egui::Color32::from_rgb(117, 117, 107),
            rail_surface: egui::Color32::from_rgb(30, 30, 28),
            rail_surface_hover: egui::Color32::from_rgb(40, 40, 37),
            rail_fg: egui::Color32::from_rgb(245, 243, 238),
            rail_fg_muted: egui::Color32::from_rgb(181, 176, 166),
            rail_accent: egui::Color32::from_rgb(240, 109, 82),
            rail_warning: egui::Color32::from_rgb(224, 155, 61),
            background: egui::Color32::from_rgb(14, 14, 13),
            surface: egui::Color32::from_rgb(22, 22, 20),
            surface_secondary: egui::Color32::from_rgb(37, 37, 34),
            surface_tertiary: egui::Color32::from_rgb(48, 48, 44),
            border: egui::Color32::from_rgb(36, 36, 33),
            border_strong: egui::Color32::from_rgb(61, 61, 56),
            fg: egui::Color32::from_rgb(244, 242, 236),
            fg_muted: egui::Color32::from_rgb(184, 179, 168),
            fg_subtle: egui::Color32::from_rgb(158, 153, 142),
            accent: egui::Color32::from_rgb(201, 51, 26),
            accent_soft: egui::Color32::from_rgb(56, 22, 16),
            accent_fg: egui::Color32::from_rgb(224, 128, 108),
            success: egui::Color32::from_rgb(45, 143, 88),
            success_soft: egui::Color32::from_rgb(20, 40, 29),
            success_fg: egui::Color32::from_rgb(138, 198, 160),
            warning: egui::Color32::from_rgb(196, 126, 36),
            warning_soft: egui::Color32::from_rgb(44, 32, 16),
            warning_fg: egui::Color32::from_rgb(224, 178, 102),
            danger: egui::Color32::from_rgb(220, 38, 38),
            danger_soft: egui::Color32::from_rgb(56, 18, 18),
            danger_fg: egui::Color32::from_rgb(252, 165, 165),
            stop_bg: egui::Color32::from_rgb(220, 216, 207),
            stop_fg: egui::Color32::from_rgb(20, 20, 19),
        }
    }

    pub fn light() -> Self {
        Self {
            is_dark: false,
            rail_bg: egui::Color32::from_rgb(24, 24, 22),
            rail_border: egui::Color32::from_rgb(50, 50, 45),
            rail_border_strong: egui::Color32::from_rgb(120, 120, 110),
            rail_surface: egui::Color32::from_rgb(37, 37, 33),
            rail_surface_hover: egui::Color32::from_rgb(48, 48, 43),
            rail_fg: egui::Color32::from_rgb(247, 246, 242),
            rail_fg_muted: egui::Color32::from_rgb(190, 185, 174),
            rail_accent: egui::Color32::from_rgb(240, 109, 82),
            rail_warning: egui::Color32::from_rgb(224, 155, 61),
            background: egui::Color32::from_rgb(242, 240, 234),
            surface: egui::Color32::from_rgb(249, 248, 244),
            surface_secondary: egui::Color32::from_rgb(235, 232, 224),
            surface_tertiary: egui::Color32::from_rgb(224, 220, 210),
            border: egui::Color32::from_rgb(221, 217, 206),
            border_strong: egui::Color32::from_rgb(199, 194, 181),
            fg: egui::Color32::from_rgb(22, 22, 20),
            fg_muted: egui::Color32::from_rgb(74, 72, 66),
            fg_subtle: egui::Color32::from_rgb(92, 89, 81),
            accent: egui::Color32::from_rgb(201, 51, 26),
            accent_soft: egui::Color32::from_rgb(251, 231, 227),
            accent_fg: egui::Color32::from_rgb(166, 39, 18),
            success: egui::Color32::from_rgb(33, 118, 68),
            success_soft: egui::Color32::from_rgb(230, 242, 234),
            success_fg: egui::Color32::from_rgb(30, 96, 56),
            warning: egui::Color32::from_rgb(156, 86, 22),
            warning_soft: egui::Color32::from_rgb(248, 239, 216),
            warning_fg: egui::Color32::from_rgb(122, 66, 16),
            danger: egui::Color32::from_rgb(185, 28, 28),
            danger_soft: egui::Color32::from_rgb(254, 226, 226),
            danger_fg: egui::Color32::from_rgb(153, 27, 27),
            stop_bg: egui::Color32::from_rgb(24, 24, 22),
            stop_fg: egui::Color32::from_rgb(247, 246, 242),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuiTab {
    Broadcast,
    Stats,
    Preferences,
    Logs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BindMode {
    TailscaleAuto,
    IphoneUsb,
    LocalWifi,
    AllInterfaces,
    Localhost,
    Custom,
}

impl BindMode {
    fn from_str(s: &str) -> (Self, String) {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" | "tailscale" => (Self::TailscaleAuto, String::new()),
            "usb" | "iphone-usb" => (Self::IphoneUsb, String::new()),
            "wifi" | "lan" | "local" => (Self::LocalWifi, String::new()),
            "all" | "0.0.0.0" => (Self::AllInterfaces, String::new()),
            "localhost" | "127.0.0.1" => (Self::Localhost, String::new()),
            _ => (Self::Custom, s.trim().to_string()),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::TailscaleAuto => "Tailscale Only (Auto)",
            Self::IphoneUsb => "iPhone USB (Wired · TCP)",
            Self::LocalWifi => "Local Wi-Fi / LAN (HTTP + HTTPS)",
            Self::AllInterfaces => "All Interfaces (LAN + Tailscale)",
            Self::Localhost => "Localhost Only (127.0.0.1)",
            Self::Custom => "Custom IP Address",
        }
    }

    fn to_bind_string(self, custom_ip: &str) -> String {
        match self {
            Self::TailscaleAuto => "auto".to_string(),
            Self::IphoneUsb => "usb".to_string(),
            Self::LocalWifi => "wifi".to_string(),
            Self::AllInterfaces => "all".to_string(),
            Self::Localhost => "localhost".to_string(),
            Self::Custom => custom_ip.trim().to_string(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UiScale {
    #[default]
    Auto,
    Scale100,
    Scale115,
    Scale125,
    Scale140,
}

impl UiScale {
    pub fn resolve(self, native_ppp: f32, monitor_phys_px: Option<egui::Vec2>) -> f32 {
        match self {
            Self::Scale100 => 1.0,
            Self::Scale115 => 1.15,
            Self::Scale125 => 1.25,
            Self::Scale140 => 1.40,
            Self::Auto => {
                // Only boost automatically when Windows/OS scaling is 100% on a high-res display.
                // Never double-scale if the OS already applies 125%/150%/200% scaling.
                if native_ppp <= 1.05 {
                    if let Some(phys) = monitor_phys_px {
                        if phys.y >= 1900.0 {
                            return 1.40;
                        }
                        if phys.y >= 1350.0 {
                            return 1.25;
                        }
                    }
                }
                1.0
            }
        }
    }

    fn step_up(self, current_effective: f32) -> Self {
        let base = if self == Self::Auto {
            Self::nearest_fixed(current_effective)
        } else {
            self
        };
        match base {
            Self::Scale100 => Self::Scale115,
            Self::Scale115 => Self::Scale125,
            Self::Scale125 | Self::Scale140 | Self::Auto => Self::Scale140,
        }
    }

    fn step_down(self, current_effective: f32) -> Self {
        let base = if self == Self::Auto {
            Self::nearest_fixed(current_effective)
        } else {
            self
        };
        match base {
            Self::Scale140 => Self::Scale125,
            Self::Scale125 => Self::Scale115,
            Self::Scale115 | Self::Scale100 | Self::Auto => Self::Scale100,
        }
    }

    fn nearest_fixed(zoom: f32) -> Self {
        if zoom >= 1.33 {
            Self::Scale140
        } else if zoom >= 1.20 {
            Self::Scale125
        } else if zoom >= 1.08 {
            Self::Scale115
        } else {
            Self::Scale100
        }
    }
}

pub fn run_gui(cli: Cli) -> Result<()> {
    let controller = StreamController::new_nonblocking()?;
    let icon = build_app_icon();

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Pulsyx — Windows System Audio")
            .with_inner_size([780.0, 500.0])
            .with_min_inner_size([700.0, 460.0])
            .with_icon(icon),
        ..Default::default()
    };

    eframe::run_native(
        "Pulsyx",
        native_options,
        Box::new(move |cc| {
            install_hero_fonts(&cc.egui_ctx);
            let app = PulsyxGuiApp::new(controller, &cli);
            apply_hero_theme(&cc.egui_ctx, app.theme());
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("GUI error: {e}"))
}

const INTER_FONT_BYTES: &[u8] = include_bytes!("../assets/fonts/Inter-Variable.ttf");
const JETBRAINS_MONO_FONT_BYTES: &[u8] =
    include_bytes!("../assets/fonts/JetBrainsMono-Variable.ttf");

pub fn install_hero_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    let inter_tweak = egui::epaint::text::FontTweak {
        hinting: Some(true),
        hinting_target: egui::epaint::text::HintingTarget::default(),
        subpixel_binning: Some(true),
        coords: egui::epaint::text::VariationCoords::new([(b"wght", 460.0), (b"opsz", 14.0)]),
        ..Default::default()
    };
    fonts.font_data.insert(
        "inter".to_owned(),
        std::sync::Arc::new(egui::FontData::from_static(INTER_FONT_BYTES).tweak(inter_tweak)),
    );
    if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        fam.insert(0, "inter".to_owned());
    }

    let mono_tweak = egui::epaint::text::FontTweak {
        hinting: Some(true),
        hinting_target: egui::epaint::text::HintingTarget::default(),
        subpixel_binning: Some(true),
        coords: egui::epaint::text::VariationCoords::new([(b"wght", 460.0)]),
        ..Default::default()
    };
    fonts.font_data.insert(
        "jetbrains-mono".to_owned(),
        std::sync::Arc::new(
            egui::FontData::from_static(JETBRAINS_MONO_FONT_BYTES).tweak(mono_tweak),
        ),
    );
    if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        fam.insert(0, "jetbrains-mono".to_owned());
    }

    ctx.set_fonts(fonts);
}

pub fn apply_hero_theme(ctx: &egui::Context, t: HeroTheme) {
    let mut visuals = if t.is_dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.text_options.font_hinting = true;
    visuals.text_options.subpixel_binning = true;
    visuals.panel_fill = t.background;
    visuals.window_fill = t.surface;
    visuals.extreme_bg_color = t.background;
    visuals.faint_bg_color = t.surface_secondary;

    visuals.widgets.noninteractive.bg_fill = t.surface;
    visuals.widgets.noninteractive.weak_bg_fill = t.surface;
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, t.border);
    visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::same(4);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, t.fg);

    visuals.widgets.inactive.bg_fill = t.surface_secondary;
    visuals.widgets.inactive.weak_bg_fill = t.surface_secondary;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, t.border_strong);
    visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(4);
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, t.fg);

    visuals.widgets.hovered.bg_fill = t.surface_tertiary;
    visuals.widgets.hovered.weak_bg_fill = t.surface_tertiary;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(
        1.0,
        if t.is_dark {
            egui::Color32::from_rgb(84, 84, 77)
        } else {
            egui::Color32::from_rgb(175, 170, 156)
        },
    );
    visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(4);
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, t.fg);

    visuals.widgets.active.bg_fill = t.surface_tertiary;
    visuals.widgets.active.weak_bg_fill = t.surface_tertiary;
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.5, t.accent);
    visuals.widgets.active.corner_radius = egui::CornerRadius::same(4);

    visuals.window_stroke = egui::Stroke::new(1.0, t.border_strong);
    visuals.window_corner_radius = egui::CornerRadius::same(6);
    visuals.popup_shadow = egui::Shadow {
        offset: [0, 4],
        blur: 12,
        spread: 0,
        color: egui::Color32::from_black_alpha(if t.is_dark { 96 } else { 28 }),
    };

    visuals.selection.bg_fill = t.accent_soft;
    visuals.selection.stroke = egui::Stroke::new(1.0, t.fg);
    ctx.options_mut(|o| {
        o.zoom_with_keyboard = false;
    });
    ctx.all_styles_mut(|style| {
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(13.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(13.0));
        style
            .text_styles
            .insert(egui::TextStyle::Monospace, egui::FontId::monospace(12.5));
        style
            .text_styles
            .insert(egui::TextStyle::Small, egui::FontId::proportional(11.5));
        style.visuals = visuals.clone();
    });
}

fn build_app_icon() -> egui::IconData {
    let w = 64usize;
    let h = 64usize;
    let mut rgba = vec![0u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let off = (y * w + x) * 4;
            let dx = x as f32 - 31.5;
            let dy = y as f32 - 31.5;
            let _ = dx;
            let in_tile = (4..60).contains(&x) && (4..60).contains(&y);
            if !in_tile {
                rgba[off..off + 4].copy_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let mut c = [20u8, 20, 19, 255];
            if (4..=6).contains(&x) || (57..=59).contains(&x) || (4..=6).contains(&y) || (57..=59).contains(&y) {
                c = [44, 44, 40, 255];
            }
            let bar_idx = (x as i32 - 18) / 7;
            let bar_x = (x as i32 - 18).rem_euclid(7);
            if (18..46).contains(&x) && bar_x < 4 {
                let half_h = match bar_idx {
                    0 | 3 => 7.0,
                    1 => 15.0,
                    2 => 11.0,
                    _ => 0.0,
                };
                if dy.abs() <= half_h {
                    c = if bar_idx == 1 || bar_idx == 3 {
                        [201, 51, 26, 255]
                    } else {
                        [244, 242, 236, 255]
                    };
                }
            }
            rgba[off..off + 4].copy_from_slice(&c);
        }
    }
    egui::IconData {
        rgba,
        width: w as u32,
        height: h as u32,
    }
}

fn default_volume_percent() -> u8 {
    100
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct PersistedGuiConfig {
    dark_mode: bool,
    #[serde(default)]
    ui_scale: UiScale,
    #[serde(default = "default_volume_percent")]
    volume: u8,
    #[serde(default)]
    muted: bool,
    settings: StreamSettings,
}

impl Default for PersistedGuiConfig {
    fn default() -> Self {
        Self {
            dark_mode: true,
            ui_scale: UiScale::Auto,
            volume: 100,
            muted: false,
            settings: StreamSettings::default(),
        }
    }
}

fn config_file_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("Pulsyx").join("settings.json"))
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|dir| dir.join("pulsyx").join("settings.json"))
    }
}

fn load_persisted_config() -> Option<PersistedGuiConfig> {
    let path = config_file_path()?;
    let raw = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_persisted_config(cfg: &PersistedGuiConfig) {
    let Some(path) = config_file_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = std::fs::write(path, json);
    }
}

fn format_sample_rate(hz: u32) -> String {
    if hz.is_multiple_of(1000) {
        format!("{} kHz", hz / 1000)
    } else {
        format!("{:.1} kHz", hz as f32 / 1000.0)
    }
}

fn format_uptime(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{}h {:02}m", secs / 3600, (secs % 3600) / 60)
    }
}

fn format_u64_commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i.is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

pub struct PulsyxGuiApp {
    controller: StreamController,
    draft: StreamSettings,
    active_tab: GuiTab,
    dark_mode: bool,
    ui_scale: UiScale,
    applied_zoom: f32,
    pending_window_size: Option<egui::Vec2>,
    persist_enabled: bool,
    bind_mode: BindMode,
    custom_ip: String,
    port_str: String,
    show_advanced: bool,
    show_lan_cert_qr: bool,
    selected_url: Option<String>,
    devices: Vec<AudioDeviceInfo>,
    qr_texture: Option<egui::TextureHandle>,
    qr_url: String,
    disp_l: f32,
    disp_r: f32,
    peak_hold_l: f32,
    peak_hold_r: f32,
    timeline: VecDeque<(f32, bool, bool)>,
    last_timeline_sample: Option<Instant>,
    copied_until: Option<Instant>,
    logs_copied_until: Option<Instant>,
    stats_copied_until: Option<Instant>,
    stop_confirm_until: Option<Instant>,
    pub status_banner: Option<(String, bool)>,
}

impl PulsyxGuiApp {
    pub fn new_preview(
        settings: StreamSettings,
        devices: Vec<AudioDeviceInfo>,
        tab: GuiTab,
        dark_mode: bool,
    ) -> Result<Self> {
        let controller = StreamController::new()?;
        let (bind_mode, custom_ip) = BindMode::from_str(&settings.bind);
        let port_str = settings.port.to_string();
        Ok(Self {
            controller,
            draft: settings,
            active_tab: tab,
            dark_mode,
            ui_scale: UiScale::Auto,
            applied_zoom: 1.0,
            pending_window_size: None,
            persist_enabled: false,
            bind_mode,
            custom_ip,
            port_str,
            show_advanced: false,
            show_lan_cert_qr: false,
            selected_url: None,
            devices,
            qr_texture: None,
            qr_url: String::new(),
            disp_l: 0.0,
            disp_r: 0.0,
            peak_hold_l: 0.0,
            peak_hold_r: 0.0,
            timeline: VecDeque::with_capacity(48),
            last_timeline_sample: None,
            copied_until: None,
            logs_copied_until: None,
            stats_copied_until: None,
            stop_confirm_until: None,
            status_banner: None,
        })
    }

    pub fn set_preview_levels(&mut self, l: f32, r: f32, peak_l: f32, peak_r: f32) {
        self.disp_l = l;
        self.disp_r = r;
        self.peak_hold_l = peak_l;
        self.peak_hold_r = peak_r;
    }

    pub fn seed_preview_timeline(&mut self, samples: &[(f32, bool, bool)]) {
        self.timeline.clear();
        for &s in samples.iter().take(48) {
            self.timeline.push_back(s);
        }
    }

    pub fn push_preview_log(&self, msg: impl Into<String>) {
        self.controller.push_log(msg);
    }

    fn new(controller: StreamController, cli: &Cli) -> Self {
        let mut draft = StreamSettings::from(cli);
        let mut dark_mode = true;
        let mut ui_scale = UiScale::Auto;
        if let Some(saved) = load_persisted_config() {
            dark_mode = saved.dark_mode;
            ui_scale = saved.ui_scale;
            controller.set_volume(saved.volume.min(100), saved.muted);
            let mut merged = saved.settings;
            if cli.bind != "auto" {
                merged.bind = cli.bind.clone();
            }
            if cli.port != 8765 {
                merged.port = cli.port;
            }
            if cli.device.is_some() {
                merged.device = cli.device.clone();
            }
            if cli.sample_rate != 48000 {
                merged.sample_rate = cli.sample_rate;
            }
            if cli.frame_ms != 10 {
                merged.frame_ms = cli.frame_ms;
            }
            if cli.no_silence_gate {
                merged.silence_gate = false;
            }
            if cli.test_tone {
                merged.test_tone = true;
            }
            if cli.http_only {
                merged.prefer_https = false;
            }
            draft = merged;
        }

        let (bind_mode, custom_ip) = BindMode::from_str(&draft.bind);
        let port_str = draft.port.to_string();
        let devices = audio::list_devices().unwrap_or_default();

        if !cli.no_autostart {
            controller.request_start(draft.clone());
        }

        Self {
            controller,
            draft,
            active_tab: GuiTab::Broadcast,
            dark_mode,
            ui_scale,
            applied_zoom: 1.0,
            pending_window_size: None,
            persist_enabled: true,
            bind_mode,
            custom_ip,
            port_str,
            show_advanced: false,
            show_lan_cert_qr: false,
            selected_url: None,
            devices,
            qr_texture: None,
            qr_url: String::new(),
            disp_l: 0.0,
            disp_r: 0.0,
            peak_hold_l: 0.0,
            peak_hold_r: 0.0,
            timeline: VecDeque::with_capacity(48),
            last_timeline_sample: None,
            copied_until: None,
            logs_copied_until: None,
            stats_copied_until: None,
            stop_confirm_until: None,
            status_banner: None,
        }
    }

    fn persist_now(&self) {
        if self.persist_enabled {
            let vol = self.controller.volume();
            save_persisted_config(&PersistedGuiConfig {
                dark_mode: self.dark_mode,
                ui_scale: self.ui_scale,
                volume: vol.volume,
                muted: vol.muted,
                settings: self.draft.clone(),
            });
        }
    }

    fn validate_port(&self) -> Option<&'static str> {
        match self.port_str.trim().parse::<u16>() {
            Ok(p) if p > 0 => None,
            _ => Some("Port must be between 1 and 65535"),
        }
    }

    fn validate_custom_ip(&self) -> Option<&'static str> {
        if self.bind_mode != BindMode::Custom {
            return None;
        }
        let s = self.custom_ip.trim();
        if s.is_empty() {
            return Some("Enter a valid IPv4 or IPv6 address");
        }
        if s.parse::<IpAddr>().is_err() {
            return Some("Invalid IP address format");
        }
        None
    }

    fn has_validation_errors(&self) -> bool {
        self.validate_port().is_some() || self.validate_custom_ip().is_some()
    }

    fn usb_needs_block(&self, snap: &StreamSnapshot) -> bool {
        snap.usb.is_connected() && !snap.usb.is_internet_protected()
    }

    fn trigger_block_usb_internet(&mut self, auto_start: bool) {
        if let Err(msg) = self.sync_draft_fields() {
            self.status_banner = Some((msg, true));
            return;
        }
        self.persist_now();
        self.status_banner = None;
        self.controller
            .request_block_usb_internet(self.draft.clone(), auto_start);
    }

    fn theme(&self) -> HeroTheme {
        if self.dark_mode {
            HeroTheme::dark()
        } else {
            HeroTheme::light()
        }
    }

    fn sync_draft_fields(&mut self) -> Result<(), String> {
        let port: u16 = self
            .port_str
            .trim()
            .parse()
            .map_err(|_| "Port must be a valid number (1-65535)".to_string())?;
        if port == 0 {
            return Err("Port must be between 1 and 65535".to_string());
        }
        let bind = self.bind_mode.to_bind_string(&self.custom_ip);
        if self.bind_mode == BindMode::Custom && bind.is_empty() {
            return Err("Enter a custom IP address or choose another bind mode".to_string());
        }
        self.draft.port = port;
        self.draft.bind = bind;
        Ok(())
    }

    fn start_or_restart(&mut self) {
        if let Err(msg) = self.sync_draft_fields() {
            self.status_banner = Some((msg, true));
            return;
        }
        self.persist_now();
        self.stop_confirm_until = None;
        self.status_banner = None;
        self.controller.request_start(self.draft.clone());
    }

    fn ensure_qr_texture(&mut self, ctx: &egui::Context, url: &str) {
        if self.qr_url == url && self.qr_texture.is_some() {
            return;
        }
        if let Some((w, h, rgba)) = network::render_qr_rgba(url, 8) {
            let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
            let tex = ctx.load_texture("pulsyx-qr", img, egui::TextureOptions::NEAREST);
            self.qr_texture = Some(tex);
            self.qr_url = url.to_string();
        }
    }

    fn render_command_rail(&mut self, ui: &mut egui::Ui, snap: &StreamSnapshot, t: HeroTheme) {
        let rail_w = ui.available_width();
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 8.0;

            // Brand header
            ui.horizontal(|ui| {
                let (icon_rect, _) =
                    ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::hover());
                let p = ui.painter();
                p.rect_filled(icon_rect, 4.0, t.rail_surface);
                let cx = icon_rect.center().x;
                let cy = icon_rect.center().y;
                for (idx, (dx, half_h)) in [(-7.0, 4.0), (-2.3, 8.0), (2.3, 5.5), (7.0, 3.8)]
                    .into_iter()
                    .enumerate()
                {
                    let r = egui::Rect::from_center_size(
                        egui::pos2(cx + dx, cy),
                        egui::vec2(2.4, half_h * 2.0),
                    );
                    let col = if idx == 1 || idx == 3 {
                        t.rail_accent
                    } else {
                        t.rail_fg
                    };
                    p.rect_filled(r, 0.5, col);
                }

                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new("Pulsyx")
                        .size(16.5)
                        .strong()
                        .color(t.rail_fg),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    rail_signal_badge(ui, t, snap);
                });
            });

            ui.add_space(8.0);

            // Vertical Navigation Tabs with Vector Icons
            let prefs_dirty = snap.running && self.has_pending_changes();
            for (tab, label, icon) in [
                (GuiTab::Broadcast, "Broadcast", RailIcon::Broadcast),
                (GuiTab::Stats, "Stats", RailIcon::Stats),
                (GuiTab::Preferences, "Preferences", RailIcon::Preferences),
                (GuiTab::Logs, "Logs", RailIcon::Logs),
            ] {
                let active = self.active_tab == tab;
                let fill = if active {
                    t.rail_surface_hover
                } else {
                    egui::Color32::TRANSPARENT
                };

                let show_unsaved = tab == GuiTab::Preferences && prefs_dirty;
                let a11y_label = if show_unsaved {
                    format!("{label} (unsaved changes)")
                } else {
                    label.to_string()
                };
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(rail_w, 36.0), egui::Sense::click());
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Tab, true, active, &a11y_label)
                });
                if resp.clicked() {
                    self.active_tab = tab;
                }
                if show_unsaved {
                    resp.clone().on_hover_text("Unsaved preference changes");
                }
                let hovered = resp.hovered();
                let bg = if hovered && !active {
                    t.rail_surface
                } else {
                    fill
                };
                ui.painter().rect_filled(rect, 4.0, bg);
                if resp.has_focus() {
                    ui.painter().rect_stroke(
                        rect.expand(1.0),
                        5.0,
                        egui::Stroke::new(2.0, t.rail_accent),
                        egui::StrokeKind::Outside,
                    );
                }

                let icon_col = if active {
                    t.rail_accent
                } else if hovered {
                    t.rail_fg
                } else {
                    t.rail_fg_muted
                };
                let fg = if active || hovered {
                    t.rail_fg
                } else {
                    t.rail_fg_muted
                };

                draw_rail_icon(
                    ui.painter(),
                    egui::pos2(rect.left() + 18.0, rect.center().y),
                    icon,
                    icon_col,
                    if bg == egui::Color32::TRANSPARENT {
                        t.rail_bg
                    } else {
                        bg
                    },
                );
                ui.painter().text(
                    egui::pos2(rect.left() + 36.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    label,
                    egui::FontId::proportional(13.0),
                    fg,
                );
                if show_unsaved {
                    let unsaved_rect = egui::Rect::from_center_size(
                        egui::pos2(rect.right() - 14.0, rect.center().y),
                        egui::vec2(6.0, 6.0),
                    );
                    ui.painter().rect_filled(unsaved_rect, 3.0, t.rail_warning);
                }
            }

            // Bottom-pinned theme toggle + Volume & Mute control
            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                let (theme_lbl, theme_icon) = if self.dark_mode {
                    ("Light Mode", RailIcon::Sun)
                } else {
                    ("Dark Mode", RailIcon::Moon)
                };
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(rail_w, 34.0), egui::Sense::click());
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, theme_lbl));
                if resp.clicked() {
                    self.dark_mode = !self.dark_mode;
                    apply_hero_theme(ui.ctx(), self.theme());
                    self.persist_now();
                }
                let bg = if resp.hovered() {
                    t.rail_surface_hover
                } else {
                    t.rail_surface
                };
                ui.painter().rect_filled(rect, 4.0, bg);
                ui.painter().rect_stroke(
                    rect,
                    4.0,
                    egui::Stroke::new(1.0, t.rail_border),
                    egui::StrokeKind::Inside,
                );
                if resp.has_focus() {
                    ui.painter().rect_stroke(
                        rect.expand(1.0),
                        5.0,
                        egui::Stroke::new(2.0, t.rail_accent),
                        egui::StrokeKind::Outside,
                    );
                }
                draw_rail_icon(
                    ui.painter(),
                    egui::pos2(rect.left() + 18.0, rect.center().y),
                    theme_icon,
                    t.rail_fg,
                    bg,
                );
                ui.painter().text(
                    egui::pos2(rect.left() + 36.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    theme_lbl,
                    egui::FontId::proportional(12.5),
                    t.rail_fg,
                );

                ui.add_space(10.0);

                // Volume Control Section (above theme toggle)
                let vol = snap.volume;
                let (ctrl_rect, _) =
                    ui.allocate_exact_size(egui::vec2(rail_w, 28.0), egui::Sense::hover());
                let mute_rect =
                    egui::Rect::from_min_size(ctrl_rect.min, egui::vec2(28.0, 28.0));
                let mute_id = ui.scope_id().with("rail_mute_btn");
                let mute_resp = ui
                    .interact(mute_rect, mute_id, egui::Sense::click())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(if vol.muted { "Unmute audio" } else { "Mute audio" });
                mute_resp.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::Role::Button,
                        true,
                        if vol.muted { "Unmute" } else { "Mute" },
                    )
                });
                if mute_resp.clicked() {
                    self.controller.set_volume(vol.volume, !vol.muted);
                    self.persist_now();
                }

                let mute_bg = if vol.muted {
                    egui::Color32::from_rgb(52, 22, 18)
                } else if mute_resp.hovered() {
                    t.rail_surface_hover
                } else {
                    t.rail_surface
                };
                let mute_stroke = if vol.muted {
                    egui::Stroke::new(1.0, t.accent)
                } else {
                    egui::Stroke::new(1.0, t.rail_border)
                };
                ui.painter().rect_filled(mute_rect, 4.0, mute_bg);
                ui.painter()
                    .rect_stroke(mute_rect, 4.0, mute_stroke, egui::StrokeKind::Inside);
                if mute_resp.has_focus() {
                    ui.painter().rect_stroke(
                        mute_rect.expand(1.0),
                        5.0,
                        egui::Stroke::new(2.0, t.rail_accent),
                        egui::StrokeKind::Outside,
                    );
                }
                draw_speaker_icon(
                    ui.painter(),
                    mute_rect.center(),
                    vol.muted,
                    if vol.muted { t.rail_accent } else { t.rail_fg },
                );

                let slider_rect = egui::Rect::from_min_max(
                    egui::pos2(mute_rect.right() + 8.0, ctrl_rect.top()),
                    egui::pos2(ctrl_rect.right(), ctrl_rect.bottom()),
                );
                let slider_id = ui.scope_id().with("rail_volume_slider");
                let slider_resp = ui
                    .interact(slider_rect, slider_id, egui::Sense::click_and_drag())
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Stream volume (synced with listeners)");
                slider_resp.widget_info(|| {
                    egui::WidgetInfo::slider(true, vol.volume as f64, "Volume")
                });

                let pad = 6.0_f32;
                let track_left = slider_rect.left() + pad;
                let track_right = (slider_rect.right() - pad).max(track_left + 1.0);
                let track_w = track_right - track_left;

                let mut changed_persist = false;
                let mut next_vol = vol.volume;
                let mut next_muted = vol.muted;
                if slider_resp.dragged() || slider_resp.clicked() {
                    if let Some(pos) = ui.input(|i| i.pointer.interact_pos()) {
                        let frac = ((pos.x - track_left) / track_w).clamp(0.0, 1.0);
                        next_vol = (frac * 100.0).round() as u8;
                        if next_muted && next_vol > 0 {
                            next_muted = false;
                        }
                    }
                }
                if slider_resp.drag_stopped() || slider_resp.clicked() {
                    changed_persist = true;
                }
                if slider_resp.hovered() {
                    let scroll_y = ui.input(|i| i.smooth_scroll_delta.y);
                    if scroll_y.abs() > 0.5 {
                        let step: i16 = if scroll_y > 0.0 { 5 } else { -5 };
                        next_vol = (next_vol as i16 + step).clamp(0, 100) as u8;
                        if next_muted && next_vol > 0 {
                            next_muted = false;
                        }
                        changed_persist = true;
                    }
                }
                if slider_resp.has_focus() {
                    let (inc, dec, home, end) = ui.input(|i| {
                        (
                            i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::ArrowUp),
                            i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::ArrowDown),
                            i.key_pressed(egui::Key::Home),
                            i.key_pressed(egui::Key::End),
                        )
                    });
                    if inc {
                        next_vol = next_vol.saturating_add(5).min(100);
                        next_muted = false;
                        changed_persist = true;
                    } else if dec {
                        next_vol = next_vol.saturating_sub(5);
                        changed_persist = true;
                    } else if home {
                        next_vol = 0;
                        changed_persist = true;
                    } else if end {
                        next_vol = 100;
                        next_muted = false;
                        changed_persist = true;
                    }
                }
                if next_vol != vol.volume || next_muted != vol.muted {
                    self.controller.set_volume(next_vol, next_muted);
                }
                if changed_persist {
                    self.persist_now();
                }

                let active_frac = (next_vol as f32 / 100.0).clamp(0.0, 1.0);
                let cy = slider_rect.center().y;
                let track_rect = egui::Rect::from_min_max(
                    egui::pos2(track_left, cy - 2.0),
                    egui::pos2(track_right, cy + 2.0),
                );
                ui.painter().rect_filled(track_rect, 1.0, t.rail_border);

                let thumb_x = track_left + track_w * active_frac;
                if thumb_x > track_left {
                    let fill_rect = egui::Rect::from_min_max(
                        egui::pos2(track_left, cy - 2.0),
                        egui::pos2(thumb_x, cy + 2.0),
                    );
                    let fill_col = if next_muted {
                        t.rail_border_strong
                    } else {
                        t.accent
                    };
                    ui.painter().rect_filled(fill_rect, 1.0, fill_col);
                }

                let thumb_rect = egui::Rect::from_center_size(
                    egui::pos2(thumb_x, cy),
                    egui::vec2(10.0, 20.0),
                );
                let thumb_col = if next_muted {
                    t.rail_fg_muted
                } else if slider_resp.hovered() || slider_resp.dragged() {
                    egui::Color32::WHITE
                } else {
                    t.rail_fg
                };
                ui.painter().rect_filled(thumb_rect, 2.0, thumb_col);
                ui.painter().rect_stroke(
                    thumb_rect,
                    2.0,
                    egui::Stroke::new(1.0, t.rail_bg),
                    egui::StrokeKind::Inside,
                );
                if slider_resp.has_focus() {
                    ui.painter().rect_stroke(
                        slider_rect.expand(1.0),
                        4.0,
                        egui::Stroke::new(2.0, t.rail_accent),
                        egui::StrokeKind::Outside,
                    );
                }

                ui.add_space(6.0);

                // Header row: "Volume" label + tabular readout
                let (hdr_rect, _) =
                    ui.allocate_exact_size(egui::vec2(rail_w, 16.0), egui::Sense::hover());
                ui.painter().text(
                    egui::pos2(hdr_rect.left(), hdr_rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    "Volume",
                    egui::FontId::proportional(12.0),
                    t.rail_fg_muted,
                );
                let (vol_txt, vol_col) = if next_muted {
                    ("Muted".to_string(), t.rail_accent)
                } else {
                    (format!("{next_vol}%"), t.rail_fg)
                };
                ui.painter().text(
                    egui::pos2(hdr_rect.right(), hdr_rect.center().y),
                    egui::Align2::RIGHT_CENTER,
                    vol_txt,
                    egui::FontId::monospace(12.0),
                    vol_col,
                );

                ui.add_space(10.0);
                draw_h_rule(ui, t.rail_border);
            });
        });
    }

    fn render_broadcast_view(
        &mut self,
        ui: &mut egui::Ui,
        snap: &StreamSnapshot,
        t: HeroTheme,
        has_banner: bool,
    ) {
        let target_l = if snap.running { snap.levels.rms_l } else { 0.0 };
        let target_r = if snap.running { snap.levels.rms_r } else { 0.0 };
        self.disp_l = self.disp_l * 0.65 + target_l * 0.35;
        self.disp_r = self.disp_r * 0.65 + target_r * 0.35;

        let pk_l = if snap.running { snap.levels.peak_l } else { 0.0 };
        let pk_r = if snap.running { snap.levels.peak_r } else { 0.0 };
        self.peak_hold_l = (self.peak_hold_l * 0.96).max(pk_l);
        self.peak_hold_r = (self.peak_hold_r * 0.96).max(pk_r);

        if snap.running {
            let now = Instant::now();
            let should_sample = self
                .last_timeline_sample
                .is_none_or(|prev| now.duration_since(prev) >= Duration::from_millis(83));
            if should_sample {
                self.last_timeline_sample = Some(now);
                let raw_level = (self.disp_l.max(self.disp_r) * 2.3).clamp(0.0, 1.0);
                let is_silent = snap.levels.is_silent;
                let peak = pk_l.max(pk_r);
                let clipped = !is_silent && peak > 0.85;
                if self.timeline.len() >= 48 {
                    self.timeline.pop_front();
                }
                self.timeline.push_back((
                    if is_silent { 0.1 } else { raw_level.max(0.08) },
                    is_silent,
                    clipped,
                ));
            }
        } else {
            self.timeline.clear();
            self.last_timeline_sample = None;
        }

        if !snap.lan_mode || !snap.lan_https_enabled {
            self.show_lan_cert_qr = false;
        }
        let active_url = self
            .selected_url
            .as_ref()
            .filter(|u| snap.urls.contains(u))
            .cloned()
            .or_else(|| snap.primary_url.clone());
        let qr_target = if self.show_lan_cert_qr && snap.lan_setup_url.is_some() {
            snap.lan_setup_url.clone()
        } else {
            active_url.clone()
        };
        if let Some(url) = &qr_target {
            self.ensure_qr_texture(ui.ctx(), url);
        }

        let (sr, fm) = if snap.running {
            (snap.sample_rate, snap.frame_ms)
        } else {
            (self.draft.sample_rate, self.draft.frame_ms)
        };

        // Band 1: Top Action Band (Device Title + Meta + Start/Stop Stream CTA)
        egui::Frame::new()
            .fill(t.surface)
            .inner_margin(egui::Margin::symmetric(20, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let confirm_armed = self
                            .stop_confirm_until
                            .is_some_and(|until| Instant::now() < until);
                        let (cta_label, cta_fill, cta_fg, icon_kind, icon_col) =
                            if snap.transitioning {
                                let lbl = if snap.running {
                                    "Stopping..."
                                } else {
                                    "Starting..."
                                };
                                (
                                    lbl.to_string(),
                                    t.surface_secondary,
                                    t.fg_muted,
                                    0u8,
                                    t.fg_muted,
                                )
                            } else if snap.running {
                                if confirm_armed && snap.clients > 0 {
                                    (
                                        format!("Confirm Stop ({})", snap.clients),
                                        t.danger,
                                        egui::Color32::WHITE,
                                        2u8,
                                        egui::Color32::WHITE,
                                    )
                                } else {
                                    (
                                        "Stop Stream".to_string(),
                                        t.stop_bg,
                                        t.stop_fg,
                                        2u8,
                                        t.accent,
                                    )
                                }
                            } else {
                                (
                                    "Start Stream".to_string(),
                                    t.accent,
                                    egui::Color32::WHITE,
                                    1u8,
                                    egui::Color32::WHITE,
                                )
                            };
                        let usb_start_blocked = !snap.running
                            && self.bind_mode == BindMode::IphoneUsb
                            && self.usb_needs_block(snap);
                        let cta_enabled = !snap.transitioning
                            && !snap.usb_configuring
                            && (snap.running
                                || (!self.has_validation_errors() && !usb_start_blocked));
                        let (rect, resp) = ui.allocate_exact_size(
                            egui::vec2(152.0, 42.0),
                            if cta_enabled {
                                egui::Sense::click()
                            } else {
                                egui::Sense::hover()
                            },
                        );
                        resp.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, cta_enabled, &cta_label)
                        });
                        if usb_start_blocked {
                            resp.clone().on_hover_text(
                                "Click Block USB Internet first so PC traffic stays on Wi-Fi or Ethernet",
                            );
                        }
                        let bg = if !cta_enabled {
                            t.surface_secondary
                        } else if resp.hovered() {
                            if !snap.running {
                                if t.is_dark {
                                    egui::Color32::from_rgb(178, 44, 21)
                                } else {
                                    egui::Color32::from_rgb(168, 41, 20)
                                }
                            } else if confirm_armed && snap.clients > 0 {
                                if t.is_dark {
                                    egui::Color32::from_rgb(185, 28, 28)
                                } else {
                                    egui::Color32::from_rgb(153, 27, 27)
                                }
                            } else if t.is_dark {
                                egui::Color32::from_rgb(236, 232, 224)
                            } else {
                                egui::Color32::from_rgb(42, 42, 38)
                            }
                        } else {
                            cta_fill
                        };
                        ui.painter().rect_filled(rect, 4.0, bg);
                        if cta_enabled && resp.has_focus() {
                            let focus_col = if t.is_dark { t.rail_accent } else { t.accent };
                            ui.painter().rect_stroke(
                                rect.expand(1.5),
                                5.0,
                                egui::Stroke::new(2.0, focus_col),
                                egui::StrokeKind::Outside,
                            );
                        }
                        let galley = ui.painter().layout_no_wrap(
                            cta_label.clone(),
                            egui::FontId::proportional(14.0),
                            cta_fg,
                        );
                        let text_w = galley.size().x;
                        if icon_kind == 0 {
                            let text_pos = egui::pos2(
                                rect.center().x - text_w * 0.5,
                                rect.center().y - galley.size().y * 0.5,
                            );
                            ui.painter().galley(text_pos, galley, cta_fg);
                        } else {
                            let icon_w = 10.0;
                            let gap = 8.0;
                            let group_w = icon_w + gap + text_w;
                            let start_x = rect.center().x - group_w * 0.5;
                            let icon_cx = start_x + icon_w * 0.5;
                            let icon_cy = rect.center().y;
                            if icon_kind == 1 {
                                let pts = vec![
                                    egui::pos2(icon_cx - 4.0, icon_cy - 5.5),
                                    egui::pos2(icon_cx + 5.5, icon_cy),
                                    egui::pos2(icon_cx - 4.0, icon_cy + 5.5),
                                ];
                                ui.painter().add(egui::Shape::convex_polygon(
                                    pts,
                                    icon_col,
                                    egui::Stroke::NONE,
                                ));
                            } else {
                                let sq = egui::Rect::from_center_size(
                                    egui::pos2(icon_cx, icon_cy),
                                    egui::vec2(9.0, 9.0),
                                );
                                ui.painter().rect_filled(sq, 1.0, icon_col);
                            }
                            let text_pos = egui::pos2(
                                start_x + icon_w + gap,
                                rect.center().y - galley.size().y * 0.5,
                            );
                            ui.painter().galley(text_pos, galley, cta_fg);
                        }
                        if cta_enabled && resp.clicked() {
                            self.toggle_stream(snap);
                        }

                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 4.0;
                                let display_device = if snap.running
                                    || snap.device_name != "Not streaming"
                                {
                                    snap.device_name.clone()
                                } else if self.draft.test_tone {
                                    "Synthetic Test Tone".to_string()
                                } else if let Some(dev_q) = &self.draft.device {
                                    self.devices
                                        .iter()
                                        .find(|d| &d.id == dev_q || &d.name == dev_q)
                                        .map(|d| d.name.clone())
                                        .unwrap_or_else(|| dev_q.clone())
                                } else {
                                    "Default Playback Device".to_string()
                                };
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&display_device)
                                            .size(17.0)
                                            .strong()
                                            .color(t.fg),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(&display_device);

                                let (source_sub, sub_col) = if !snap.running {
                                    ("WASAPI loopback · Ready to stream".to_string(), t.fg_muted)
                                } else if snap.fell_back_to_localhost {
                                    (
                                        "WASAPI loopback · Localhost only (unreachable)"
                                            .to_string(),
                                        t.warning_fg,
                                    )
                                } else if display_device.contains("Test Tone") {
                                    (
                                        format!(
                                            "Synthetic stereo source · Streaming {}",
                                            format_uptime(snap.uptime_secs)
                                        ),
                                        t.fg_muted,
                                    )
                                } else {
                                    (
                                        format!(
                                            "WASAPI loopback · Streaming {}",
                                            format_uptime(snap.uptime_secs)
                                        ),
                                        t.fg_muted,
                                    )
                                };
                                ui.label(egui::RichText::new(source_sub).size(12.0).color(sub_col));
                            });
                        });
                    });
                });
            });
        draw_h_rule(ui, t.border);

        // Band 2: Full-Width Recessed Signal Band (Spec Strip + Timeline + L/R Peak Meters)
        egui::Frame::new()
            .fill(t.background)
            .inner_margin(egui::Margin::symmetric(20, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    let codec_val = if snap.usb_mode
                        || (!snap.https_serve_enabled && !snap.lan_https_enabled)
                    {
                        "PCM16"
                    } else {
                        "Opus"
                    };
                    for (k, v) in [
                        ("Format", format!("{} · Stereo", format_sample_rate(sr))),
                        ("Codec", codec_val.to_string()),
                        ("Frame", format!("{fm} ms")),
                    ] {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            ui.label(egui::RichText::new(k).size(12.0).color(t.fg_subtle));
                            ui.label(
                                egui::RichText::new(v)
                                    .monospace()
                                    .size(12.0)
                                    .color(t.fg),
                            );
                        });
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let silence_gate_on = if snap.running {
                            self.controller
                                .active_settings()
                                .map(|s| s.silence_gate)
                                .unwrap_or(self.draft.silence_gate)
                        } else {
                            self.draft.silence_gate
                        };
                        let dtx_val = if silence_gate_on {
                            "DTX On"
                        } else {
                            "DTX Off"
                        };
                        ui.label(
                            egui::RichText::new(dtx_val)
                                .monospace()
                                .size(12.0)
                                .color(t.fg_muted),
                        );
                        ui.label(
                            egui::RichText::new("Silence Gate")
                                .size(12.0)
                                .color(t.fg_subtle),
                        );
                    });
                });

                ui.add_space(8.0);
                let timeline_h = if has_banner { 102.0 } else { 130.0 };
                draw_acoustic_timeline(
                    ui,
                    t,
                    snap.running,
                    snap.levels.is_silent,
                    &self.timeline,
                    self.disp_l,
                    self.disp_r,
                    self.peak_hold_l,
                    self.peak_hold_r,
                    timeline_h,
                );
            });
        draw_h_rule(ui, t.border);

        // Band 3: Pairing Band (QR + URL/Controls separated by 1px hairline)
        let show_usb_block_panel = (self.bind_mode == BindMode::IphoneUsb || snap.usb_mode)
            && self.usb_needs_block(snap);
        egui::Frame::new()
            .fill(t.surface)
            .inner_margin(egui::Margin::ZERO)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if show_usb_block_panel {
                    let active_hijack =
                        snap.usb.ipv4_hijacking_internet || snap.usb.ipv6_hijacking_internet;
                    let (panel_bg, title_col, title_txt) = if active_hijack {
                        (
                            t.danger_soft,
                            t.danger_fg,
                            "PC internet is using iPhone USB",
                        )
                    } else {
                        (
                            t.warning_soft,
                            t.warning_fg,
                            "PC internet may use iPhone data",
                        )
                    };
                    egui::Frame::new()
                        .fill(panel_bg)
                        .inner_margin(egui::Margin::symmetric(20, 16))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 8.0;
                            ui.label(
                                egui::RichText::new(title_txt)
                                    .size(14.0)
                                    .strong()
                                    .color(title_col),
                            );
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(
                                        "Disable internet routing on the iPhone USB adapter so your PC stays on Wi-Fi or Ethernet. USB streaming stays locked until this is done.",
                                    )
                                    .size(12.5)
                                    .color(t.fg),
                                )
                                .wrap(),
                            );
                            ui.add_space(2.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                if snap.usb_configuring {
                                    ui.spinner();
                                    ui.label(
                                        egui::RichText::new("Applying...")
                                            .size(12.5)
                                            .color(t.fg_muted),
                                    );
                                } else {
                                    let block_btn = egui::Button::new(
                                        egui::RichText::new("Block USB Internet")
                                            .strong()
                                            .size(12.5)
                                            .color(egui::Color32::WHITE),
                                    )
                                    .fill(t.accent)
                                    .stroke(egui::Stroke::NONE)
                                    .corner_radius(4.0)
                                    .min_size(egui::vec2(138.0, 30.0));
                                    if ui
                                        .add(block_btn)
                                        .on_hover_text(
                                            "Needs Windows admin approval once — keeps USB audio local and blocks cellular data",
                                        )
                                        .clicked()
                                    {
                                        self.trigger_block_usb_internet(true);
                                    }

                                    let ref_btn = secondary_button(t, "Refresh")
                                        .min_size(egui::vec2(72.0, 30.0));
                                    if ui
                                        .add_enabled(!snap.refreshing_tailscale, ref_btn)
                                        .clicked()
                                    {
                                        self.controller.request_refresh_tailscale();
                                    }

                                    let ts_btn = secondary_button(t, "Use Tailscale")
                                        .min_size(egui::vec2(96.0, 30.0));
                                    if ui.add_enabled(!snap.transitioning, ts_btn).clicked() {
                                        self.bind_mode = BindMode::TailscaleAuto;
                                        self.start_or_restart();
                                    }
                                }
                            });
                        });
                } else if snap.running && snap.fell_back_to_localhost {
                    egui::Frame::new()
                        .fill(t.warning_soft)
                        .inner_margin(egui::Margin::symmetric(20, 16))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 8.0;
                            if snap.usb_mode {
                                ui.label(
                                    egui::RichText::new("iPhone USB not detected")
                                        .size(14.0)
                                        .strong()
                                        .color(t.warning_fg),
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(
                                            "Plug in your iPhone via USB, turn on Personal Hotspot (USB), and make sure Apple Devices / iTunes USB drivers are installed.",
                                        )
                                        .size(12.5)
                                        .color(t.fg),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(2.0);
                                ui.horizontal(|ui| {
                                    let retry_lbl = if snap.refreshing_tailscale || snap.transitioning {
                                        "Retrying..."
                                    } else {
                                        "Retry USB"
                                    };
                                    let retry_btn = secondary_button(t, retry_lbl);
                                    if ui
                                        .add_enabled(
                                            !snap.refreshing_tailscale && !snap.transitioning,
                                            retry_btn,
                                        )
                                        .clicked()
                                    {
                                        self.bind_mode = BindMode::IphoneUsb;
                                        self.start_or_restart();
                                    }

                                    let ts_btn = secondary_button(t, "Use Tailscale");
                                    if ui.add_enabled(!snap.transitioning, ts_btn).clicked() {
                                        self.bind_mode = BindMode::TailscaleAuto;
                                        self.start_or_restart();
                                    }
                                });
                            } else if snap.lan_mode {
                                ui.label(
                                    egui::RichText::new("No local Wi-Fi or Ethernet network detected")
                                        .size(14.0)
                                        .strong()
                                        .color(t.warning_fg),
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(
                                            "Connect your PC to your home Wi-Fi or Ethernet router, or switch to Tailscale / iPhone USB.",
                                        )
                                        .size(12.5)
                                        .color(t.fg),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(2.0);
                                ui.horizontal(|ui| {
                                    let retry_lbl = if snap.refreshing_tailscale || snap.transitioning {
                                        "Retrying..."
                                    } else {
                                        "Retry Wi-Fi"
                                    };
                                    let retry_btn = secondary_button(t, retry_lbl);
                                    if ui
                                        .add_enabled(
                                            !snap.refreshing_tailscale && !snap.transitioning,
                                            retry_btn,
                                        )
                                        .clicked()
                                    {
                                        self.bind_mode = BindMode::LocalWifi;
                                        self.start_or_restart();
                                    }

                                    let ts_btn = secondary_button(t, "Use Tailscale");
                                    if ui.add_enabled(!snap.transitioning, ts_btn).clicked() {
                                        self.bind_mode = BindMode::TailscaleAuto;
                                        self.start_or_restart();
                                    }
                                });
                            } else {
                                ui.label(
                                    egui::RichText::new("Tailscale not reachable")
                                        .size(14.0)
                                        .strong()
                                        .color(t.warning_fg),
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(
                                            "Bound to localhost (127.0.0.1). Make sure Tailscale is running and signed in, or switch to Local Wi-Fi.",
                                        )
                                        .size(12.5)
                                        .color(t.fg),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(2.0);
                                ui.horizontal(|ui| {
                                    let retry_lbl = if snap.refreshing_tailscale || snap.transitioning {
                                        "Retrying..."
                                    } else {
                                        "Retry Tailscale"
                                    };
                                    let retry_btn = secondary_button(t, retry_lbl);
                                    if ui
                                        .add_enabled(
                                            !snap.refreshing_tailscale && !snap.transitioning,
                                            retry_btn,
                                        )
                                        .on_hover_text("Attempt to bind to your Tailscale IP again")
                                        .clicked()
                                    {
                                        self.bind_mode = BindMode::TailscaleAuto;
                                        self.start_or_restart();
                                    }

                                    let lan_btn = secondary_button(t, "Use Local Wi-Fi");
                                    if ui
                                        .add_enabled(!snap.transitioning, lan_btn)
                                        .on_hover_text(
                                            "Stream over your local Wi-Fi network instead of Tailscale",
                                        )
                                        .clicked()
                                    {
                                        self.bind_mode = BindMode::LocalWifi;
                                        self.start_or_restart();
                                    }
                                });
                                ui.add_space(4.0);
                                ui.add(egui::Hyperlink::from_label_and_url(
                                    egui::RichText::new("Open Tailscale DNS Settings")
                                        .size(12.0)
                                        .color(t.warning_fg),
                                    "https://login.tailscale.com/admin/dns",
                                ));
                            }
                        });
                } else {
                    let band_rect = ui.available_rect_before_wrap();
                    let qr_col_w = 180.0;
                    let right_col_w = (band_rect.width() - qr_col_w - 1.0).max(200.0);
                    let resp = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        // Left QR column
                        ui.allocate_ui(egui::vec2(qr_col_w, 164.0), |ui| {
                            egui::Frame::new()
                                .inner_margin(egui::Margin::symmetric(16, 12))
                                .show(ui, |ui| {
                                    ui.vertical_centered(|ui| {
                                        let qr_size = 140.0;
                                        let qr_bg = if t.is_dark {
                                            egui::Color32::from_rgb(236, 234, 227)
                                        } else {
                                            egui::Color32::WHITE
                                        };
                                        if snap.running {
                                            if let Some(tex) = &self.qr_texture {
                                                ui.allocate_ui(
                                                    egui::vec2(qr_size, qr_size),
                                                    |ui| {
                                                        egui::Frame::new()
                                                            .fill(qr_bg)
                                                            .corner_radius(4.0)
                                                            .inner_margin(egui::Margin::same(7))
                                                            .show(ui, |ui| {
                                                                ui.add(
                                                                    egui::Image::new(tex)
                                                                        .alt_text(format!(
                                                                            "QR code for stream URL {}",
                                                                            qr_target.as_deref().unwrap_or("")
                                                                        ))
                                                                        .fit_to_exact_size(
                                                                            egui::vec2(
                                                                                qr_size - 14.0,
                                                                                qr_size - 14.0,
                                                                            ),
                                                                        ),
                                                                );
                                                            });
                                                    },
                                                );
                                            }
                                        } else {
                                            let (rect, _) = ui.allocate_exact_size(
                                                egui::vec2(qr_size, qr_size),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().rect_filled(
                                                rect,
                                                4.0,
                                                t.surface_secondary,
                                            );
                                            ui.painter().text(
                                                rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                "Click Start Stream\nto generate QR",
                                                egui::FontId::proportional(12.0),
                                                t.fg_muted,
                                            );
                                        }
                                    });
                                });
                        });

                        ui.add_space(1.0);

                        // Right Pair controls column
                        ui.allocate_ui(egui::vec2(right_col_w, 164.0), |ui| {
                            egui::Frame::new()
                                .inner_margin(egui::Margin::symmetric(20, 14))
                                .show(ui, |ui| {
                                    ui.vertical(|ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0;
                                            ui.label(
                                                egui::RichText::new("Pair Device")
                                                    .size(14.5)
                                                    .strong()
                                                    .color(t.fg),
                                            );
                                            if snap.running {
                                                let (pill_bg, pill_fg, pill_txt) = if snap.clients == 0 {
                                                    (
                                                        t.surface_secondary,
                                                        t.fg_muted,
                                                        "0 listeners".to_string(),
                                                    )
                                                } else if snap.clients == 1 {
                                                    (
                                                        t.success_soft,
                                                        t.success_fg,
                                                        "1 listener".to_string(),
                                                    )
                                                } else {
                                                    (
                                                        t.success_soft,
                                                        t.success_fg,
                                                        format!("{} listeners", snap.clients),
                                                    )
                                                };
                                                egui::Frame::new()
                                                    .fill(pill_bg)
                                                    .corner_radius(3.0)
                                                    .inner_margin(egui::Margin::symmetric(6, 2))
                                                    .show(ui, |ui| {
                                                        ui.label(
                                                            egui::RichText::new(pill_txt)
                                                                .size(12.0)
                                                                .color(pill_fg),
                                                        );
                                                    })
                                                    .response
                                                    .on_hover_text(
                                                        "Active browser listeners connected to this stream",
                                                    );
                                            }
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    ui.spacing_mut().item_spacing.x = 6.0;
                                                    let ref_lbl = if snap.refreshing_tailscale {
                                                        "Refreshing..."
                                                    } else {
                                                        "Refresh"
                                                    };
                                                    let ref_btn = secondary_button(t, ref_lbl)
                                                        .min_size(egui::vec2(64.0, 26.0));
                                                    if ui
                                                        .add_enabled(
                                                            !snap.refreshing_tailscale,
                                                            ref_btn,
                                                        )
                                                        .on_hover_text("Re-check network interfaces and streaming addresses")
                                                        .clicked()
                                                    {
                                                        self.controller.request_refresh_tailscale();
                                                    }
                                                    if snap.lan_mode
                                                        && snap.lan_https_enabled
                                                        && snap.lan_setup_url.is_some()
                                                    {
                                                        let cert_lbl = if self.show_lan_cert_qr {
                                                            "Stream QR"
                                                        } else {
                                                            "HTTPS Cert"
                                                        };
                                                        let cert_btn = secondary_button(t, cert_lbl)
                                                            .min_size(egui::vec2(76.0, 26.0));
                                                        if ui
                                                            .add(cert_btn)
                                                            .on_hover_text(
                                                                "Show one-time Local CA certificate QR for iPhone HTTPS (Opus + PulsyxUDP)",
                                                            )
                                                            .clicked()
                                                        {
                                                            self.show_lan_cert_qr =
                                                                !self.show_lan_cert_qr;
                                                        }
                                                    }
                                                },
                                            );
                                        });

                                        ui.add_space(4.0);
                                        ui.horizontal(|ui| {
                                            if snap.usb_mode || self.bind_mode == BindMode::IphoneUsb {
                                                if snap.usb.is_internet_protected() {
                                                    transport_status_label(
                                                        ui,
                                                        "iPhone USB · Wired (TCP)",
                                                        true,
                                                        t.success,
                                                        t.success_fg,
                                                    );
                                                } else if snap.usb.is_connected() {
                                                    transport_status_label(
                                                        ui,
                                                        "iPhone USB · Gateway Active",
                                                        false,
                                                        t.warning,
                                                        t.warning_fg,
                                                    );
                                                } else {
                                                    transport_status_label(
                                                        ui,
                                                        "iPhone USB · Not plugged in",
                                                        false,
                                                        t.warning,
                                                        t.warning_fg,
                                                    );
                                                }
                                            } else if snap.lan_mode
                                                || self.bind_mode == BindMode::LocalWifi
                                            {
                                                let adapter = snap
                                                    .lan
                                                    .adapter_alias
                                                    .as_deref()
                                                    .unwrap_or(if snap.lan.is_wifi {
                                                        "Wi-Fi"
                                                    } else {
                                                        "LAN"
                                                    });
                                                if snap.lan.ipv4.is_none() {
                                                    transport_status_label(
                                                        ui,
                                                        "Local Wi-Fi · No router connection",
                                                        false,
                                                        t.warning,
                                                        t.warning_fg,
                                                    );
                                                } else if snap.lan_https_enabled {
                                                    transport_status_label(
                                                        ui,
                                                        &format!(
                                                            "Local Wi-Fi · HTTPS + HTTP ({adapter})"
                                                        ),
                                                        true,
                                                        t.success,
                                                        t.success_fg,
                                                    );
                                                } else {
                                                    transport_status_label(
                                                        ui,
                                                        &format!(
                                                            "Local Wi-Fi · HTTP WSTCP ({adapter})"
                                                        ),
                                                        true,
                                                        t.fg_muted,
                                                        t.fg_muted,
                                                    );
                                                }
                                            } else if snap.tailscale.ipv4.is_some() {
                                                if snap.https_serve_enabled {
                                                    transport_status_label(
                                                        ui,
                                                        "Tailscale HTTPS",
                                                        true,
                                                        t.fg_muted,
                                                        t.fg_muted,
                                                    );
                                                } else {
                                                    transport_status_label(
                                                        ui,
                                                        "Tailscale HTTP",
                                                        false,
                                                        t.warning,
                                                        t.warning_fg,
                                                    );
                                                }
                                            } else {
                                                transport_status_label(
                                                    ui,
                                                    "Localhost",
                                                    false,
                                                    t.warning,
                                                    t.warning_fg,
                                                );
                                            }
                                        });

                                        ui.add_space(8.0);
                                        if let Some(primary) = qr_target {
                                            let is_copied = self
                                                .copied_until
                                                .is_some_and(|until| Instant::now() < until);
                                            if !self.show_lan_cert_qr && snap.urls.len() > 1 {
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 8.0;
                                                    let row_h = 28.0;
                                                    let copy_w = 58.0;
                                                    let combo_w =
                                                        (ui.available_width() - copy_w - 8.0).max(100.0);
                                                    ui.allocate_ui(
                                                        egui::vec2(combo_w, row_h),
                                                        |ui| {
                                                            ui.set_max_width(combo_w);
                                                            apply_combo_field_style(ui, t, row_h);
                                                            egui::ComboBox::from_id_salt("url-combo")
                                                                .selected_text(
                                                                    egui::RichText::new(&primary)
                                                                        .monospace()
                                                                        .size(12.0)
                                                                        .color(t.fg),
                                                                )
                                                                .icon(move |ui, rect, _vis, open| {
                                                                    draw_combo_chevron(
                                                                        ui.painter(),
                                                                        rect.center(),
                                                                        open,
                                                                        t.fg_muted,
                                                                    );
                                                                })
                                                                .truncate()
                                                                .width(combo_w)
                                                                .show_ui(ui, |ui| {
                                                                    ui.spacing_mut().item_spacing.y = 4.0;
                                                                    ui.spacing_mut().button_padding =
                                                                        egui::vec2(10.0, 6.0);
                                                                    for url in &snap.urls {
                                                                        if ui
                                                                            .selectable_label(
                                                                                url == &primary,
                                                                                egui::RichText::new(url)
                                                                                    .monospace()
                                                                                    .size(12.0),
                                                                            )
                                                                            .clicked()
                                                                        {
                                                                            self.selected_url =
                                                                                Some(url.clone());
                                                                        }
                                                                    }
                                                                })
                                                                .response
                                                                .on_hover_text(&primary);
                                                        },
                                                    );

                                                    let copy_btn = if is_copied {
                                                        egui::Button::new(
                                                            egui::RichText::new("Copied")
                                                                .size(12.0)
                                                                .color(t.success_fg),
                                                        )
                                                        .fill(t.success_soft)
                                                        .stroke(egui::Stroke::NONE)
                                                        .corner_radius(4.0)
                                                        .min_size(egui::vec2(copy_w, row_h))
                                                    } else {
                                                        secondary_button(t, "Copy")
                                                            .corner_radius(4.0)
                                                            .min_size(egui::vec2(copy_w, row_h))
                                                    };
                                                    if ui.add(copy_btn).clicked() {
                                                        ui.ctx().copy_text(primary.clone());
                                                        self.copied_until = Some(
                                                            Instant::now() + Duration::from_secs(2),
                                                        );
                                                    }
                                                });
                                            } else if hero_snippet(ui, t, &primary, is_copied) {
                                                ui.ctx().copy_text(primary.clone());
                                                self.copied_until =
                                                    Some(Instant::now() + Duration::from_secs(2));
                                            }

                                            ui.add_space(8.0);
                                            if snap.usb_mode {
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(
                                                            "PC internet stays on Wi-Fi / Ethernet · USB audio is local-only.",
                                                        )
                                                        .size(12.0)
                                                        .color(t.fg_muted),
                                                    )
                                                    .wrap(),
                                                );
                                            } else if self.show_lan_cert_qr {
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(
                                                            "Scan once on iPhone to install Pulsyx Local CA, then enable Full Trust in Settings → About → Certificate Trust Settings.",
                                                        )
                                                        .size(12.0)
                                                        .color(t.fg_muted),
                                                    )
                                                    .wrap(),
                                                );
                                            } else if snap.lan_mode {
                                                if snap.lan_configuring {
                                                    ui.horizontal(|ui| {
                                                        ui.spinner();
                                                        ui.label(
                                                            egui::RichText::new("Updating Windows Firewall...")
                                                                .size(12.0)
                                                                .color(t.fg_muted),
                                                        );
                                                    });
                                                } else if snap.lan.firewall_allowed == Some(false) {
                                                    ui.horizontal(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 8.0;
                                                        let fw_btn = secondary_button(t, "Allow Firewall")
                                                            .min_size(egui::vec2(100.0, 26.0));
                                                        if ui
                                                            .add(fw_btn)
                                                            .on_hover_text(
                                                                "Add Private LocalSubnet firewall rule (needs admin once) so phones on your Wi-Fi can connect",
                                                            )
                                                            .clicked()
                                                        {
                                                            let port = snap
                                                                .local_addr
                                                                .map(|a| a.port())
                                                                .unwrap_or(self.draft.port);
                                                            self.controller
                                                                .request_allow_wifi_firewall(port);
                                                        }
                                                        ui.label(
                                                            egui::RichText::new(if snap.lan_https_enabled {
                                                                "Click HTTPS Cert once for Opus"
                                                            } else {
                                                                "Private Wi-Fi TCP blocked?"
                                                            })
                                                            .size(12.0)
                                                            .color(t.fg_muted),
                                                        );
                                                    });
                                                } else {
                                                    let hint_txt = if snap.lan_https_enabled {
                                                        "Same Wi-Fi router · HTTP works in 1 tap, or click HTTPS Cert once for Opus + PulsyxUDP."
                                                    } else {
                                                        "Scan the QR code with your phone on the same Wi-Fi — no app needed."
                                                    };
                                                    ui.add(
                                                        egui::Label::new(
                                                            egui::RichText::new(hint_txt)
                                                                .size(12.0)
                                                                .color(t.fg_muted),
                                                        )
                                                        .wrap(),
                                                    );
                                                }
                                            } else if snap.tailscale.dns_name.is_some()
                                                && (snap.https_busy || !snap.https_serve_enabled)
                                            {
                                                ui.horizontal(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 8.0;
                                                    if snap.https_busy {
                                                        ui.spinner();
                                                        let busy_lbl = if snap.https_enabling {
                                                            "Enabling HTTPS..."
                                                        } else {
                                                            "Disabling HTTPS..."
                                                        };
                                                        ui.label(
                                                            egui::RichText::new(busy_lbl)
                                                                .size(12.0)
                                                                .color(t.fg_muted),
                                                        );
                                                    } else {
                                                        let https_btn = secondary_button(t, "Enable HTTPS")
                                                            .min_size(egui::vec2(92.0, 28.0));
                                                        if ui
                                                            .add(https_btn)
                                                            .on_hover_text("Enable Tailscale HTTPS certificate for AudioWorklet + Opus streaming")
                                                            .clicked()
                                                        {
                                                            let port = snap
                                                                .local_addr
                                                                .map(|a| a.port())
                                                                .unwrap_or(self.draft.port);
                                                            self.draft.prefer_https = true;
                                                            self.controller
                                                                .request_tailscale_https(true, port);
                                                            self.persist_now();
                                                        }
                                                    }
                                                });
                                            } else {
                                                ui.add(
                                                    egui::Label::new(
                                                        egui::RichText::new(
                                                            "Scan the QR code with your phone camera or open the link — no app needed.",
                                                        )
                                                        .size(12.0)
                                                        .color(t.fg_muted),
                                                    )
                                                    .wrap(),
                                                );
                                            }
                                        } else {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(
                                                        "No client app needed — scan QR or open the URL on your phone once started.",
                                                    )
                                                    .size(12.0)
                                                    .color(t.fg_muted),
                                                )
                                                .wrap(),
                                            );
                                        }
                                    });
                                });
                        });
                    });
                    draw_v_rule(
                        ui.painter(),
                        resp.response.rect.left() + qr_col_w,
                        resp.response.rect.top(),
                        resp.response.rect.bottom(),
                        t.border,
                    );
                }
            });
    }

    fn render_stats_view(&mut self, ui: &mut egui::Ui, snap: &StreamSnapshot, t: HeroTheme) {
        let (sr, fm) = if snap.running {
            (snap.sample_rate, snap.frame_ms)
        } else {
            (self.draft.sample_rate, self.draft.frame_ms)
        };
        let diag_tx = snap
            .client_diagnostics
            .as_ref()
            .map(|d| d.transport.as_str())
            .unwrap_or("");
        let transport_str = if !snap.running {
            "--"
        } else if snap.usb_mode {
            "HTTP · WSTCP (iPhone USB)"
        } else if snap.lan_mode {
            match (diag_tx, snap.lan_https_enabled) {
                ("webrtc-dc", true) => "Local Wi-Fi · HTTPS · WebRTC (UDP Fast)",
                ("webrtc", true) => "Local Wi-Fi · HTTPS · WebRTC (UDP NetEQ)",
                (_, true) => "Local Wi-Fi · HTTPS + HTTP",
                (_, false) => "Local Wi-Fi · HTTP (WSTCP)",
            }
        } else if diag_tx == "webrtc-dc" {
            if snap.https_serve_enabled {
                "HTTPS · WebRTC (UDP Fast)"
            } else {
                "HTTP · WebRTC (UDP Fast)"
            }
        } else if diag_tx == "webrtc" {
            if snap.https_serve_enabled {
                "HTTPS · WebRTC (UDP · NetEQ)"
            } else {
                "HTTP · WebRTC (UDP · NetEQ)"
            }
        } else if snap.https_serve_enabled {
            "HTTPS · WSS (Opus)"
        } else {
            "HTTP · WS (PCM16)"
        };
        let ct = snap.client_telemetry;
        let lat_str = ct
            .map(|c| format!("{} ms", c.latency_ms))
            .unwrap_or_else(|| "-- ms".to_string());
        let rtt_str = ct
            .map(|c| format!("{} ms", c.rtt_ms))
            .unwrap_or_else(|| "-- ms".to_string());
        let buf_str = ct
            .map(|c| format!("{} ms", c.buffer_ms))
            .unwrap_or_else(|| "-- ms".to_string());
        let kbps_str = ct
            .map(|c| format!("{} kbps", c.bitrate_kbps))
            .unwrap_or_else(|| "-- kbps".to_string());
        let drops_str = ct
            .map(|c| format_u64_commas(c.drops))
            .unwrap_or_else(|| "0".to_string());
        let listeners_str = if snap.running {
            snap.clients.to_string()
        } else {
            "--".to_string()
        };
        let frames_str = if snap.running {
            format_u64_commas(snap.levels.frames_sent)
        } else {
            "--".to_string()
        };
        let pkt_rate_str = if !snap.running {
            "--".to_string()
        } else if snap.levels.is_silent {
            "5 pkt/s (DTX)".to_string()
        } else {
            format!("{} pkt/s", 1000 / fm.max(1))
        };
        let uptime_str = if snap.running {
            format_uptime(snap.uptime_secs)
        } else {
            "--".to_string()
        };

        // Band 1: Header Band
        egui::Frame::new()
            .fill(t.surface)
            .inner_margin(egui::Margin::symmetric(20, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(
                            egui::RichText::new("Stats")
                                .size(17.0)
                                .strong()
                                .color(t.fg),
                        );
                        ui.label(
                            egui::RichText::new(
                                "Live client transport telemetry and host diagnostics",
                            )
                            .size(12.0)
                            .color(t.fg_muted),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        let copied = self
                            .stats_copied_until
                            .is_some_and(|until| Instant::now() < until);
                        let copy_btn = if copied {
                            egui::Button::new(
                                egui::RichText::new("Copied")
                                    .size(12.0)
                                    .color(t.success_fg),
                            )
                            .fill(t.success_soft)
                            .stroke(egui::Stroke::NONE)
                            .corner_radius(4.0)
                        } else {
                            secondary_button(t, "Copy Summary")
                        };
                        if ui.add(copy_btn).clicked() {
                            let mut summary = format!(
                                "Pulsyx Stream Stats\nLatency: {}\nRTT: {}\nBuffer: {}\nBitrate: {}\nDrops: {}\nListeners: {}\nFrames Sent: {}\nPacket Rate: {}\nUptime: {}\nDevice: {}\nFormat: {} Stereo {} ms\nTransport: {}\nBind: {}\nTailscale IP: {}\nMagicDNS: {}",
                                lat_str,
                                rtt_str,
                                buf_str,
                                kbps_str,
                                drops_str,
                                listeners_str,
                                frames_str,
                                pkt_rate_str,
                                uptime_str,
                                snap.device_name,
                                format_sample_rate(sr),
                                fm,
                                transport_str,
                                snap.local_addr
                                    .map(|a| a.to_string())
                                    .unwrap_or_else(|| "--".to_string()),
                                snap.tailscale
                                    .ipv4
                                    .map(|ip| ip.to_string())
                                    .unwrap_or_else(|| "None".to_string()),
                                snap.tailscale.dns_name.as_deref().unwrap_or("None"),
                            );
                            if let Some(lan_ip) = snap.lan.ipv4 {
                                let adapter = snap
                                    .lan
                                    .adapter_alias
                                    .as_deref()
                                    .unwrap_or(if snap.lan.is_wifi { "Wi-Fi" } else { "LAN" });
                                summary.push_str(&format!("\nLAN IP: {lan_ip} ({adapter})"));
                            }
                            if let Some(lan_https) = &snap.lan_https_url {
                                summary.push_str(&format!("\nLocal HTTPS: {lan_https}"));
                            }
                            if let Some(usb_ip) = snap.usb.ipv4 {
                                let usb_status = if snap.usb.is_internet_protected() {
                                    "local-only"
                                } else {
                                    "gateway active"
                                };
                                summary.push_str(&format!("\nUSB IP: {usb_ip} ({usb_status})"));
                            }
                            if let Some(d) = &snap.client_diagnostics {
                                let adaptive_lbl = if d.adaptive {
                                    format!("On (effective target {} ms)", d.effective_target_ms)
                                } else {
                                    format!("Off (fixed {} ms)", d.effective_target_ms)
                                };
                                let net_lbl = if d.net_type.is_empty() {
                                    "unknown"
                                } else {
                                    d.net_type.as_str()
                                };
                                let tx_lbl = match d.transport.as_str() {
                                    "webrtc-dc" => "webrtc-dc (UDP Fast)",
                                    "webrtc" => "webrtc (UDP NetEQ)",
                                    "ws" => "ws (TCP)",
                                    "" => "ws (TCP)",
                                    other => other,
                                };
                                let buffer_session_lbl = if d.transport == "webrtc" {
                                    format!(
                                        "avg {} ms | peak {} ms | NetEQ target {} ms (min {} ms)",
                                        d.avg_buffer_ms,
                                        d.peak_buffer_ms,
                                        d.effective_target_ms,
                                        d.neteq_min_ms,
                                    )
                                } else {
                                    format!(
                                        "avg {} ms | peak {} ms",
                                        d.avg_buffer_ms,
                                        d.peak_buffer_ms,
                                    )
                                };
                                summary.push_str(&format!(
                                    "\n--- Mobile & Drop Diagnostics ---\nTransport: {} | Adaptive Buffer: {}\nBuffer (Session): {}\nJitter Peak: {} ms | Max Arrival Gap: {} ms (Peak {} ms) | Peak RTT: {} ms | Host Capture Gap: peak {} ms\nDrop Breakdown: underruns={} overflows={} seq={} decoder={} server_lag={} reconnects={}\nClient Encoding: {} kbps · {} ms frames | Network: {}",
                                    tx_lbl,
                                    adaptive_lbl,
                                    buffer_session_lbl,
                                    d.jitter_peak_ms,
                                    d.max_arrival_gap_ms,
                                    d.peak_arrival_gap_ms,
                                    d.peak_rtt_ms,
                                    snap.levels.peak_capture_gap_ms,
                                    d.underruns,
                                    d.overflows,
                                    d.seq_drops,
                                    d.decoder_drops,
                                    d.server_lagged,
                                    d.reconnects,
                                    d.opus_bitrate_kbps,
                                    d.opus_frame_ms,
                                    net_lbl,
                                ));
                            }
                            ui.ctx().copy_text(summary);
                            self.stats_copied_until =
                                Some(Instant::now() + Duration::from_secs(2));
                        }
                    });
                });
            });
        draw_h_rule(ui, t.border);

        // Band 2: Client Transport Telemetry Grid (2 rows x 3 hairline-divided cells)
        for (row_idx, cells) in [
            [
                ("Latency", lat_str),
                ("RTT", rtt_str),
                ("Buffer", buf_str),
            ],
            [
                ("Bitrate", kbps_str),
                ("Drops", drops_str),
                ("Listeners", listeners_str),
            ],
        ]
        .into_iter()
        .enumerate()
        {
            egui::Frame::new()
                .fill(t.background)
                .inner_margin(egui::Margin::ZERO)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let row_rect = ui.available_rect_before_wrap();
                    let band_top = row_rect.top();
                    ui.columns(3, |mcols| {
                        for (idx, (lbl, val)) in cells.into_iter().enumerate() {
                            egui::Frame::new()
                                .inner_margin(egui::Margin::symmetric(20, 14))
                                .show(&mut mcols[idx], |ui| {
                                    metric_cell(ui, t, lbl, &val);
                                });
                        }
                    });
                    let band_bottom = ui.cursor().top();
                    let col_w = row_rect.width() / 3.0;
                    for i in 1..3 {
                        draw_v_rule(
                            ui.painter(),
                            row_rect.left() + col_w * i as f32,
                            band_top,
                            band_bottom,
                            t.border,
                        );
                    }
                });
            if row_idx == 0 {
                draw_h_rule(ui, t.border);
            }
        }
        draw_h_rule(ui, t.border);

        // Band 3: 2-Column Host & Network Diagnostics
        let diag_rect = ui.available_rect_before_wrap();
        ui.columns(2, |cols| {
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(20, 14))
                .show(&mut cols[0], |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.label(
                        egui::RichText::new("Audio & Stream")
                            .size(13.5)
                            .strong()
                            .color(t.fg),
                    );
                    stat_kv_row(ui, t, "Device", &snap.device_name);
                    stat_kv_row(
                        ui,
                        t,
                        "Format",
                        &format!("{} · Stereo · 16-bit", format_sample_rate(sr)),
                    );
                    stat_kv_row(
                        ui,
                        t,
                        "Frame Size",
                        &format!("{fm} ms ({} smp/ch)", sr * fm / 1000),
                    );
                    stat_kv_row(ui, t, "Frames Sent", &frames_str);
                    stat_kv_row(ui, t, "Packet Rate", &pkt_rate_str);
                    stat_kv_row(ui, t, "Uptime", &uptime_str);
                });

            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(20, 14))
                .show(&mut cols[1], |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 8.0;
                    ui.label(
                        egui::RichText::new("Network & Transport")
                            .size(13.5)
                            .strong()
                            .color(t.fg),
                    );
                    stat_kv_row(ui, t, "Transport", transport_str);
                    let bind_sock = snap
                        .local_addr
                        .map(|a| a.to_string())
                        .unwrap_or_else(|| "--".to_string());
                    stat_kv_row(ui, t, "Bind Socket", &bind_sock);
                    let ts_ip = snap
                        .tailscale
                        .ipv4
                        .map(|ip| ip.to_string())
                        .unwrap_or_else(|| "Not detected".to_string());
                    stat_kv_row(ui, t, "Tailscale IP", &ts_ip);
                    let dns = snap
                        .tailscale
                        .dns_name
                        .as_deref()
                        .unwrap_or("None");
                    stat_kv_row(ui, t, "MagicDNS", dns);
                    if let Some(lan_ip) = snap.lan.ipv4 {
                        let adapter = snap
                            .lan
                            .adapter_alias
                            .as_deref()
                            .unwrap_or(if snap.lan.is_wifi { "Wi-Fi" } else { "LAN" });
                        stat_kv_row(ui, t, "LAN IP", &format!("{lan_ip} ({adapter})"));
                    }
                    if let Some(usb_ip) = snap.usb.ipv4 {
                        let usb_lbl = if snap.usb.is_internet_protected() {
                            format!("{usb_ip} (Local-only)")
                        } else {
                            format!("{usb_ip} (Gateway active)")
                        };
                        stat_kv_row(ui, t, "iPhone USB", &usb_lbl);
                    }
                    stat_kv_row(
                        ui,
                        t,
                        "Silence Gate",
                        if self.draft.silence_gate {
                            "Enabled (DTX)"
                        } else {
                            "Disabled"
                        },
                    );
                });
        });
        let diag_bottom = ui.cursor().top();
        draw_v_rule(
            ui.painter(),
            diag_rect.center().x,
            diag_rect.top(),
            diag_bottom,
            t.border,
        );
    }

    fn render_preferences_view(&mut self, ui: &mut egui::Ui, snap: &StreamSnapshot, t: HeroTheme) {
        // Header Band
        egui::Frame::new()
            .fill(t.surface)
            .inner_margin(egui::Margin::symmetric(20, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 3.0;
                        ui.label(
                            egui::RichText::new("Preferences")
                                .size(17.0)
                                .strong()
                                .color(t.fg),
                        );
                        ui.label(
                            egui::RichText::new(
                                "Playback device, network access, and stream tuning",
                            )
                            .size(12.0)
                            .color(t.fg_muted),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if snap.running && self.has_pending_changes() {
                            let apply_usb_blocked = self.bind_mode == BindMode::IphoneUsb
                                && self.usb_needs_block(snap);
                            let apply_btn = egui::Button::new(
                                egui::RichText::new("Apply & Restart")
                                    .strong()
                                    .size(12.5)
                                    .color(egui::Color32::WHITE),
                            )
                            .fill(t.accent)
                            .stroke(egui::Stroke::NONE)
                            .corner_radius(4.0)
                            .min_size(egui::vec2(126.0, 32.0));
                            let apply_resp = ui.add_enabled(
                                !snap.transitioning
                                    && !snap.usb_configuring
                                    && !self.has_validation_errors()
                                    && !apply_usb_blocked,
                                apply_btn,
                            );
                            if apply_usb_blocked {
                                apply_resp.clone().on_hover_text(
                                    "Click Block USB Internet first so PC traffic stays on Wi-Fi or Ethernet",
                                );
                            }
                            if apply_resp.clicked() {
                                self.start_or_restart();
                            }

                            let discard_btn = secondary_button(t, "Discard")
                                .min_size(egui::vec2(72.0, 32.0));
                            if ui.add(discard_btn).clicked() {
                                self.discard_draft_changes();
                            }
                        }

                        let reset_btn = secondary_button(t, "Reset to Defaults")
                            .min_size(egui::vec2(120.0, 32.0));
                        if ui.add(reset_btn).clicked() {
                            self.draft = StreamSettings::default();
                            self.bind_mode = BindMode::TailscaleAuto;
                            self.custom_ip.clear();
                            self.port_str = self.draft.port.to_string();
                            self.ui_scale = UiScale::Auto;
                            self.persist_now();
                        }
                    });
                });
            });
        draw_h_rule(ui, t.border);

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Everyday 2-Column Band separated by 1px vertical hairline
                let row_rect = ui.available_rect_before_wrap();
                ui.columns(2, |cols| {
                    // Left: Everyday Audio Source
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(20, 16))
                        .show(&mut cols[0], |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 8.0;
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("Audio Source")
                                        .size(14.5)
                                        .strong()
                                        .color(t.fg),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let ref_btn = secondary_button(t, "Refresh");
                                        if ui
                                            .add(ref_btn)
                                            .on_hover_text(
                                                "Scan for newly connected audio playback devices",
                                            )
                                            .clicked()
                                        {
                                            self.devices =
                                                audio::list_devices().unwrap_or_default();
                                        }
                                    },
                                );
                            });

                            ui.label(
                                egui::RichText::new("Playback Device")
                                    .size(12.0)
                                    .color(t.fg_muted),
                            );

                            let selected_label = if self.draft.test_tone {
                                "Synthetic Test Tone".to_string()
                            } else if let Some(dev_q) = &self.draft.device {
                                self.devices
                                    .iter()
                                    .find(|d| &d.id == dev_q || &d.name == dev_q)
                                    .map(|d| d.name.clone())
                                    .unwrap_or_else(|| dev_q.clone())
                            } else {
                                "Default Playback Device".to_string()
                            };

                            ui.scope(|ui| {
                                apply_combo_field_style(ui, t, 30.0);
                                egui::ComboBox::from_id_salt("device-combo")
                                    .selected_text(
                                        egui::RichText::new(selected_label)
                                            .size(12.5)
                                            .color(t.fg),
                                    )
                                    .icon(move |ui, rect, _vis, open| {
                                        draw_combo_chevron(
                                            ui.painter(),
                                            rect.center(),
                                            open,
                                            t.fg_muted,
                                        );
                                    })
                                    .truncate()
                                    .width(ui.available_width())
                                    .show_ui(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 4.0;
                                        ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
                                        if ui
                                            .selectable_label(
                                                !self.draft.test_tone && self.draft.device.is_none(),
                                                "Default Playback Device",
                                            )
                                            .clicked()
                                        {
                                            self.draft.test_tone = false;
                                            self.draft.device = None;
                                        }
                                        for dev in &self.devices {
                                            let tag = if dev.is_default {
                                                format!("{} (Default)", dev.name)
                                            } else {
                                                dev.name.clone()
                                            };
                                            let is_sel = !self.draft.test_tone
                                                && self.draft.device.as_deref()
                                                    == Some(dev.id.as_str());
                                            if ui.selectable_label(is_sel, tag).clicked() {
                                                self.draft.test_tone = false;
                                                self.draft.device = Some(dev.id.clone());
                                            }
                                        }
                                        if ui
                                            .selectable_label(
                                                self.draft.test_tone,
                                                "Synthetic Test Tone",
                                            )
                                            .clicked()
                                        {
                                            self.draft.test_tone = true;
                                            self.draft.device = None;
                                        }
                                    });
                            });

                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(
                                        "Captures audio played through this Windows output.",
                                    )
                                    .size(12.0)
                                    .color(t.fg_subtle),
                                )
                                .wrap(),
                            );
                        });

                    // Right: Network Access
                    egui::Frame::new()
                        .inner_margin(egui::Margin::symmetric(20, 16))
                        .show(&mut cols[1], |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 8.0;
                            ui.label(
                                egui::RichText::new("Network Access")
                                    .size(14.5)
                                    .strong()
                                    .color(t.fg),
                            );

                            ui.label(
                                egui::RichText::new("Allowed Interfaces")
                                    .size(12.0)
                                    .color(t.fg_muted),
                            );

                            ui.scope(|ui| {
                                apply_combo_field_style(ui, t, 30.0);
                                egui::ComboBox::from_id_salt("bind-combo")
                                    .selected_text(
                                        egui::RichText::new(self.bind_mode.label())
                                            .size(12.5)
                                            .color(t.fg),
                                    )
                                    .icon(move |ui, rect, _vis, open| {
                                        draw_combo_chevron(
                                            ui.painter(),
                                            rect.center(),
                                            open,
                                            t.fg_muted,
                                        );
                                    })
                                    .truncate()
                                    .width(ui.available_width())
                                    .show_ui(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 4.0;
                                        ui.spacing_mut().button_padding = egui::vec2(10.0, 6.0);
                                        for mode in [
                                            BindMode::TailscaleAuto,
                                            BindMode::IphoneUsb,
                                            BindMode::LocalWifi,
                                            BindMode::AllInterfaces,
                                            BindMode::Localhost,
                                            BindMode::Custom,
                                        ] {
                                            if ui
                                                .selectable_label(
                                                    self.bind_mode == mode,
                                                    mode.label(),
                                                )
                                                .clicked()
                                            {
                                                self.bind_mode = mode;
                                            }
                                        }
                                    });
                            });

                            if self.bind_mode == BindMode::Custom {
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.custom_ip)
                                        .desired_width(ui.available_width())
                                        .hint_text("100.x.y.z"),
                                );
                                if let Some(err) = self.validate_custom_ip() {
                                    ui.label(
                                        egui::RichText::new(err)
                                            .size(12.0)
                                            .color(t.danger_fg),
                                    );
                                }
                            }

                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(
                                        "Choose which network interfaces can reach Pulsyx.",
                                    )
                                    .size(12.0)
                                    .color(t.fg_subtle),
                                )
                                .wrap(),
                            );

                            if self.bind_mode == BindMode::LocalWifi {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if snap.lan_configuring {
                                        ui.spinner();
                                        ui.label(
                                            egui::RichText::new("Updating Windows Firewall...")
                                                .size(12.0)
                                                .color(t.fg_muted),
                                        );
                                    } else if let Some(lan_ip) = snap.lan.ipv4 {
                                        let adapter = snap
                                            .lan
                                            .adapter_alias
                                            .as_deref()
                                            .unwrap_or("LAN");
                                        ui.label(
                                            egui::RichText::new(format!("{lan_ip} ({adapter})"))
                                                .monospace()
                                                .size(12.0)
                                                .color(t.fg_muted),
                                        );
                                        if snap.lan.firewall_allowed == Some(false) {
                                            let fw_btn = secondary_button(t, "Allow Firewall")
                                                .min_size(egui::vec2(96.0, 26.0));
                                            if ui
                                                .add(fw_btn)
                                                .on_hover_text(
                                                    "Add Private LocalSubnet firewall rule (needs admin once)",
                                                )
                                                .clicked()
                                            {
                                                self.controller
                                                    .request_allow_wifi_firewall(self.draft.port);
                                            }
                                        } else if snap.lan.firewall_allowed == Some(true) {
                                            ui.label(
                                                egui::RichText::new("Firewall OK")
                                                    .size(12.0)
                                                    .color(t.success_fg),
                                            );
                                        }
                                    } else {
                                        ui.label(
                                            egui::RichText::new("No local Wi-Fi / LAN detected")
                                                .size(12.0)
                                                .color(t.warning_fg),
                                        );
                                    }
                                });
                            } else if self.bind_mode == BindMode::IphoneUsb || snap.usb.is_connected() {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if snap.usb_configuring {
                                        ui.spinner();
                                        ui.label(
                                            egui::RichText::new("Updating USB adapter...")
                                                .size(12.0)
                                                .color(t.fg_muted),
                                        );
                                    } else if self.usb_needs_block(snap) {
                                        let block_btn = egui::Button::new(
                                            egui::RichText::new("Block USB Internet")
                                                .strong()
                                                .size(12.0)
                                                .color(egui::Color32::WHITE),
                                        )
                                        .fill(t.accent)
                                        .stroke(egui::Stroke::NONE)
                                        .corner_radius(4.0)
                                        .min_size(egui::vec2(130.0, 28.0));
                                        if ui
                                            .add(block_btn)
                                            .on_hover_text(
                                                "Disable internet routing on Apple USB Ethernet (needs admin once)",
                                            )
                                            .clicked()
                                        {
                                            self.trigger_block_usb_internet(
                                                self.bind_mode == BindMode::IphoneUsb,
                                            );
                                        }
                                    } else if snap.usb.is_internet_protected() {
                                        ui.label(
                                            egui::RichText::new("USB local-only · PC internet safe")
                                                .size(12.0)
                                                .color(t.success_fg),
                                        );
                                        let reset_btn = secondary_button(t, "Reset USB Adapter")
                                            .min_size(egui::vec2(118.0, 26.0));
                                        if ui
                                            .add(reset_btn)
                                            .on_hover_text(
                                                "Restore DHCP and normal iPhone USB tethering (needs admin)",
                                            )
                                            .clicked()
                                        {
                                            self.controller.request_reset_usb_adapter();
                                        }
                                    } else {
                                        ui.label(
                                            egui::RichText::new("Plug in iPhone + enable Personal Hotspot")
                                                .size(12.0)
                                                .color(t.fg_muted),
                                        );
                                    }
                                });
                            }
                        });
                });
                let cols_bottom = ui.cursor().top();
                draw_v_rule(
                    ui.painter(),
                    row_rect.center().x,
                    row_rect.top(),
                    cols_bottom,
                    t.border,
                );
                draw_h_rule(ui, t.border);

                // Interface Scale Band (HiDPI / 1440p 100% readability)
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(20, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            ui.label(
                                egui::RichText::new("Interface Scale")
                                    .size(12.5)
                                    .color(t.fg_muted),
                            );
                            let prev_scale = self.ui_scale;
                            hero_segmented(
                                ui,
                                t,
                                &mut self.ui_scale,
                                &[
                                    (UiScale::Auto, "Auto"),
                                    (UiScale::Scale100, "100%"),
                                    (UiScale::Scale115, "115%"),
                                    (UiScale::Scale125, "125%"),
                                    (UiScale::Scale140, "140%"),
                                ],
                            );
                            if self.ui_scale != prev_scale {
                                self.persist_now();
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let active_pct = (self.applied_zoom * 100.0).round() as u32;
                                    let hint = if self.ui_scale == UiScale::Auto {
                                        format!("Active {active_pct}% · Ctrl +/-")
                                    } else {
                                        "Ctrl +/- · Ctrl 0 Auto".to_string()
                                    };
                                    ui.label(
                                        egui::RichText::new(hint)
                                            .size(12.0)
                                            .color(t.fg_subtle),
                                    );
                                },
                            );
                        });
                    });
                draw_h_rule(ui, t.border);

                // Advanced Toggle Band
                let port_err = self.validate_port();
                egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(20, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let prefix = if self.show_advanced { "- " } else { "+ " };
                            let adv_btn =
                                secondary_button(t, format!("{prefix}Advanced Audio & Network"))
                                    .min_size(egui::vec2(210.0, 30.0));
                            if ui.add(adv_btn).clicked() {
                                self.show_advanced = !self.show_advanced;
                            }
                            if !self.show_advanced && port_err.is_some() {
                                ui.label(
                                    egui::RichText::new("Invalid port")
                                        .size(12.0)
                                        .color(t.warning_fg),
                                );
                            }
                        });
                    });

                if self.show_advanced {
                    draw_h_rule(ui, t.border);
                    let adv_rect = ui.available_rect_before_wrap();
                    ui.columns(2, |cols| {
                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(20, 14))
                            .show(&mut cols[0], |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 8.0;
                                ui.label(
                                    egui::RichText::new("Sample Rate")
                                        .size(12.5)
                                        .color(t.fg_muted),
                                );
                                hero_segmented(
                                    ui,
                                    t,
                                    &mut self.draft.sample_rate,
                                    &[(48000, "48 kHz"), (44100, "44.1 kHz")],
                                );
                                ui.label(
                                    egui::RichText::new("48 kHz recommended for Windows and Opus")
                                        .size(12.0)
                                        .color(t.fg_subtle),
                                );

                                ui.add_space(2.0);
                                ui.label(
                                    egui::RichText::new("Audio Buffer Frame")
                                        .size(12.5)
                                        .color(t.fg_muted),
                                );
                                hero_segmented(
                                    ui,
                                    t,
                                    &mut self.draft.frame_ms,
                                    &[(5, "5 ms"), (10, "10 ms"), (20, "20 ms")],
                                );
                                ui.label(
                                    egui::RichText::new(
                                        "5 ms lowest latency · 10 ms balanced · 20 ms most stable",
                                    )
                                    .size(12.0)
                                    .color(t.fg_subtle),
                                );
                            });

                        egui::Frame::new()
                            .inner_margin(egui::Margin::symmetric(20, 14))
                            .show(&mut cols[1], |ui| {
                                ui.set_width(ui.available_width());
                                ui.spacing_mut().item_spacing.y = 8.0;
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new("Port")
                                            .size(12.5)
                                            .color(t.fg_muted),
                                    );
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.port_str)
                                            .desired_width(68.0)
                                            .hint_text("8765"),
                                    );
                                    ui.label(
                                        egui::RichText::new("1-65535")
                                            .size(12.0)
                                            .color(t.fg_subtle),
                                    );
                                });
                                if let Some(err) = &port_err {
                                    ui.label(
                                        egui::RichText::new(*err)
                                            .size(12.0)
                                            .color(t.danger_fg),
                                    );
                                }

                                ui.separator();
                                hero_switch_row(
                                    ui,
                                    t,
                                    "Silence Suppression (DTX)",
                                    "Saves phone battery when quiet",
                                    &mut self.draft.silence_gate,
                                );

                                ui.separator();
                                hero_switch_row(
                                    ui,
                                    t,
                                    "HTTPS by Default",
                                    "Tailscale HTTPS or Local Wi-Fi HTTPS (Opus + PulsyxUDP)",
                                    &mut self.draft.prefer_https,
                                );
                            });
                    });
                    let adv_bottom = ui.cursor().top();
                    draw_v_rule(
                        ui.painter(),
                        adv_rect.center().x,
                        adv_rect.top(),
                        adv_bottom,
                        t.border,
                    );
                }
            });
    }

    fn render_logs_view(&mut self, ui: &mut egui::Ui, entries: &[LogEntry], t: HeroTheme) {
        egui::Frame::new()
            .fill(t.surface)
            .inner_margin(egui::Margin::symmetric(20, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Event Log")
                            .size(17.0)
                            .strong()
                            .color(t.fg),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let clear_btn = secondary_button(t, "Clear");
                        if ui.add_enabled(!entries.is_empty(), clear_btn).clicked() {
                            self.controller.clear_logs();
                        }

                        let copied = self
                            .logs_copied_until
                            .is_some_and(|until| Instant::now() < until);
                        let copy_btn = if copied {
                            egui::Button::new(
                                egui::RichText::new("Copied")
                                    .size(12.0)
                                    .color(t.success_fg),
                            )
                            .fill(t.success_soft)
                            .stroke(egui::Stroke::NONE)
                            .corner_radius(4.0)
                        } else {
                            secondary_button(t, "Copy All")
                        };
                        if ui.add_enabled(!entries.is_empty(), copy_btn).clicked() {
                            let text = entries
                                .iter()
                                .map(|e| format!("[{}] {}", e.timestamp, e.message))
                                .collect::<Vec<_>>()
                                .join("\n");
                            ui.ctx().copy_text(text);
                            self.logs_copied_until = Some(Instant::now() + Duration::from_secs(2));
                        }

                        ui.label(
                            egui::RichText::new(format!("{} events", entries.len()))
                                .size(12.0)
                                .color(t.fg_subtle),
                        );
                    });
                });
            });
        draw_h_rule(ui, t.border);

        let scroll_h = ui.available_height().max(160.0);
        egui::Frame::new()
            .fill(t.background)
            .inner_margin(egui::Margin::symmetric(20, 14))
            .show(ui, |ui| {
                ui.set_min_height((scroll_h - 28.0).max(120.0));
                egui::ScrollArea::vertical()
                    .max_height((scroll_h - 28.0).max(120.0))
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if entries.is_empty() {
                            ui.label(
                                egui::RichText::new("No events recorded yet.")
                                    .size(12.0)
                                    .color(t.fg_muted),
                            );
                        } else {
                            for entry in entries {
                                let col = match entry.level {
                                    LogLevel::Info => t.fg_muted,
                                    LogLevel::Warn => t.warning_fg,
                                    LogLevel::Error => t.danger_fg,
                                };
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "[{}] {}",
                                            entry.timestamp, entry.message
                                        ))
                                        .monospace()
                                        .size(12.0)
                                        .color(col),
                                    )
                                    .selectable(true),
                                );
                            }
                        }
                    });
            });
    }

    fn has_pending_changes(&self) -> bool {
        let Some(active) = self.controller.active_settings() else {
            return false;
        };
        let port_match = self.port_str.trim().parse::<u16>().ok() == Some(active.port);
        let bind_match = self.bind_mode.to_bind_string(&self.custom_ip) == active.bind;

        !port_match
            || !bind_match
            || self.draft.device != active.device
            || self.draft.sample_rate != active.sample_rate
            || self.draft.frame_ms != active.frame_ms
            || self.draft.silence_gate != active.silence_gate
            || self.draft.test_tone != active.test_tone
            || self.draft.prefer_https != active.prefer_https
    }

    fn discard_draft_changes(&mut self) {
        if let Some(active) = self.controller.active_settings() {
            let (bind_mode, custom_ip) = BindMode::from_str(&active.bind);
            self.bind_mode = bind_mode;
            self.custom_ip = custom_ip;
            self.port_str = active.port.to_string();
            self.draft = active;
        }
    }

    fn toggle_stream(&mut self, snap: &StreamSnapshot) {
        if snap.transitioning {
            return;
        }
        if snap.running {
            let confirm_armed = self
                .stop_confirm_until
                .is_some_and(|until| Instant::now() < until);
            if snap.clients > 0 && !confirm_armed {
                self.stop_confirm_until = Some(Instant::now() + Duration::from_secs(3));
            } else {
                self.stop_confirm_until = None;
                self.controller.request_stop();
            }
        } else if !self.has_validation_errors() {
            self.start_or_restart();
        }
    }

    pub fn render_with_snapshot(&mut self, ui: &mut egui::Ui, snap: &StreamSnapshot) {
        let t = self.theme();
        let entries = self.controller.log_entries();

        if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
            self.status_banner = None;
            self.stop_confirm_until = None;
            self.controller.clear_error();
        }

        if !ui.ctx().egui_wants_keyboard_input() {
            let (tab_shortcut, refresh_ts, toggle_stream, copy_url, zoom_in, zoom_out, zoom_reset) =
                ui.ctx().input(|i| {
                    let cmd = i.modifiers.command;
                    let tab = if cmd && i.key_pressed(egui::Key::Num1) {
                        Some(GuiTab::Broadcast)
                    } else if cmd && i.key_pressed(egui::Key::Num2) {
                        Some(GuiTab::Stats)
                    } else if cmd && i.key_pressed(egui::Key::Num3) {
                        Some(GuiTab::Preferences)
                    } else if cmd && i.key_pressed(egui::Key::Num4) {
                        Some(GuiTab::Logs)
                    } else {
                        None
                    };
                    (
                        tab,
                        i.key_pressed(egui::Key::F5),
                        cmd && i.key_pressed(egui::Key::Enter),
                        cmd && i.modifiers.shift && i.key_pressed(egui::Key::C),
                        cmd && (i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals)),
                        cmd && i.key_pressed(egui::Key::Minus),
                        cmd && i.key_pressed(egui::Key::Num0),
                    )
                });
            if let Some(tab) = tab_shortcut {
                self.active_tab = tab;
            }
            if zoom_in {
                self.ui_scale = self.ui_scale.step_up(self.applied_zoom);
                self.persist_now();
            } else if zoom_out {
                self.ui_scale = self.ui_scale.step_down(self.applied_zoom);
                self.persist_now();
            } else if zoom_reset {
                self.ui_scale = UiScale::Auto;
                self.persist_now();
            }
            if refresh_ts && !snap.refreshing_tailscale {
                self.controller.request_refresh_tailscale();
            }
            if toggle_stream {
                self.toggle_stream(snap);
            }
            if copy_url && snap.running {
                let url = self
                    .selected_url
                    .as_ref()
                    .filter(|u| snap.urls.contains(u))
                    .cloned()
                    .or_else(|| snap.primary_url.clone());
                if let Some(url) = url {
                    ui.ctx().copy_text(url);
                    self.copied_until = Some(Instant::now() + Duration::from_secs(2));
                }
            }
        }

        egui::Panel::left("command_rail")
            .exact_size(188.0)
            .frame(
                egui::Frame::new()
                    .fill(t.rail_bg)
                    .stroke(egui::Stroke::NONE)
                    .inner_margin(egui::Margin::symmetric(16, 18)),
            )
            .show(ui, |ui| {
                let rail_rect = ui.max_rect();
                self.render_command_rail(ui, snap, t);
                let x = rail_rect.right() + 15.5;
                ui.painter().line_segment(
                    [
                        egui::pos2(x, rail_rect.top() - 18.0),
                        egui::pos2(x, rail_rect.bottom() + 18.0),
                    ],
                    egui::Stroke::new(1.0, t.rail_border),
                );
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::central_panel(ui.style())
                    .inner_margin(egui::Margin::ZERO)
                    .fill(t.surface),
            )
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);

                let suppress_fallback_alert =
                    self.active_tab == GuiTab::Broadcast && snap.running && snap.fell_back_to_localhost;
                let banner = self
                    .status_banner
                    .clone()
                    .or_else(|| snap.last_error.clone().map(|e| (e, true)))
                    .filter(|(msg, _)| {
                        !(suppress_fallback_alert
                            && (msg.contains("Tailscale") || msg.contains("HTTPS")))
                    });
                let has_banner = banner.is_some();
                if let Some((msg, is_err)) = banner {
                    let act = hero_alert(ui, t, &msg, is_err, self.active_tab != GuiTab::Logs);
                    if act.copy {
                        ui.ctx().copy_text(msg);
                    }
                    if act.open_logs {
                        self.active_tab = GuiTab::Logs;
                    }
                    if act.dismiss {
                        self.status_banner = None;
                        self.controller.clear_error();
                    }
                }

                match self.active_tab {
                    GuiTab::Broadcast => self.render_broadcast_view(ui, snap, t, has_banner),
                    GuiTab::Stats => self.render_stats_view(ui, snap, t),
                    GuiTab::Preferences => self.render_preferences_view(ui, snap, t),
                    GuiTab::Logs => self.render_logs_view(ui, &entries, t),
                }
            });
    }
    fn sync_ui_scale(&mut self, ctx: &egui::Context) {
        let (native_ppp, current_ppp, monitor_size_pts, inner_rect) = ctx.input(|i| {
            let vp = i.viewport();
            (
                vp.native_pixels_per_point.unwrap_or(1.0),
                i.pixels_per_point,
                vp.monitor_size,
                vp.inner_rect,
            )
        });
        let monitor_phys_px = monitor_size_pts.map(|s| s * current_ppp);
        let target_zoom = self.ui_scale.resolve(native_ppp, monitor_phys_px);

        if (target_zoom - self.applied_zoom).abs() > 0.005 {
            let desired_logical = inner_rect
                .map(|r| r.size())
                .unwrap_or(egui::vec2(780.0, 500.0))
                .max(egui::vec2(780.0, 500.0));
            ctx.set_zoom_factor(target_zoom);
            self.applied_zoom = target_zoom;
            self.pending_window_size = Some(desired_logical);
            ctx.request_repaint();
            return;
        }

        if let Some(desired_logical) = self.pending_window_size {
            if (ctx.zoom_factor() - self.applied_zoom).abs() <= 0.005 {
                let mut target = desired_logical;
                if let Some(mon) = monitor_size_pts {
                    let max_w = (mon.x - 48.0).max(700.0);
                    let max_h = (mon.y - 72.0).max(460.0);
                    target = egui::vec2(target.x.min(max_w), target.y.min(max_h));
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(
                    700.0, 460.0,
                )));
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(target));
                self.pending_window_size = None;
            } else {
                ctx.request_repaint();
            }
        }
    }
}

impl eframe::App for PulsyxGuiApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.sync_ui_scale(ui.ctx());
        let snap = self.controller.snapshot();

        let repaint_interval = if snap.running
            || snap.transitioning
            || snap.refreshing_tailscale
            || snap.https_busy
            || snap.usb_configuring
        {
            Duration::from_millis(33)
        } else {
            Duration::from_millis(500)
        };
        ui.ctx().request_repaint_after(repaint_interval);

        self.render_with_snapshot(ui, &snap);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.persist_now();
        self.controller.stop();
    }
}

#[derive(Debug, Clone, Copy)]
enum RailIcon {
    Broadcast,
    Stats,
    Preferences,
    Logs,
    Sun,
    Moon,
}

fn draw_rail_icon(
    painter: &egui::Painter,
    center: egui::Pos2,
    kind: RailIcon,
    color: egui::Color32,
    bg: egui::Color32,
) {
    let stroke = egui::Stroke::new(1.5, color);
    match kind {
        RailIcon::Broadcast => {
            painter.circle_filled(center, 1.8, color);
            let wave_stroke = egui::Stroke::new(1.3, color);
            for radius in [4.2_f32, 6.8_f32] {
                for base_angle in [0.0_f32, std::f32::consts::PI] {
                    let steps = 6usize;
                    let span = 0.72_f32;
                    let pts: Vec<egui::Pos2> = (0..=steps)
                        .map(|i| {
                            let frac = i as f32 / steps as f32;
                            let a = base_angle - span + frac * span * 2.0;
                            egui::pos2(center.x + radius * a.cos(), center.y + radius * a.sin())
                        })
                        .collect();
                    painter.add(egui::Shape::line(pts, wave_stroke));
                }
            }
        }
        RailIcon::Stats => {
            let base_y = center.y + 5.5;
            painter.line_segment(
                [
                    egui::pos2(center.x - 6.0, base_y),
                    egui::pos2(center.x + 6.0, base_y),
                ],
                egui::Stroke::new(1.2, color),
            );
            for (dx, h) in [(-4.0_f32, 4.5_f32), (0.0, 9.0), (4.0, 6.5)] {
                let r = egui::Rect::from_min_size(
                    egui::pos2(center.x + dx - 1.2, base_y - h - 1.0),
                    egui::vec2(2.4, h),
                );
                painter.rect_filled(r, 0.5, color);
            }
        }
        RailIcon::Preferences => {
            for (dy, knob_dx) in [(-4.0_f32, -2.0_f32), (0.0, 2.5), (4.0, -1.0)] {
                let y = center.y + dy;
                painter.line_segment(
                    [egui::pos2(center.x - 5.5, y), egui::pos2(center.x + 5.5, y)],
                    egui::Stroke::new(1.3, color),
                );
                painter.rect_filled(
                    egui::Rect::from_center_size(
                        egui::pos2(center.x + knob_dx, y),
                        egui::vec2(3.0, 3.0),
                    ),
                    0.5,
                    color,
                );
            }
        }
        RailIcon::Logs => {
            for (dy, w) in [(-3.8_f32, 11.0_f32), (0.0, 8.5), (3.8, 6.0)] {
                let y = center.y + dy;
                painter.line_segment(
                    [
                        egui::pos2(center.x - 5.5, y),
                        egui::pos2(center.x - 5.5 + w, y),
                    ],
                    stroke,
                );
            }
        }
        RailIcon::Sun => {
            painter.circle_stroke(center, 3.0, stroke);
            for (dx, dy) in [
                (0.0, -5.5),
                (0.0, 5.5),
                (-5.5, 0.0),
                (5.5, 0.0),
                (-4.0, -4.0),
                (4.0, 4.0),
                (-4.0, 4.0),
                (4.0, -4.0),
            ] {
                let p0 = egui::pos2(center.x + dx * 0.72, center.y + dy * 0.72);
                let p1 = egui::pos2(center.x + dx, center.y + dy);
                painter.line_segment([p0, p1], egui::Stroke::new(1.2, color));
            }
        }
        RailIcon::Moon => {
            painter.circle_filled(center, 5.2, color);
            painter.circle_filled(egui::pos2(center.x + 2.7, center.y - 1.8), 4.5, bg);
        }
    }
}

fn draw_speaker_icon(
    painter: &egui::Painter,
    center: egui::Pos2,
    muted: bool,
    color: egui::Color32,
) {
    let cx = center.x;
    let cy = center.y;
    let body = egui::Rect::from_min_max(
        egui::pos2(cx - 6.5, cy - 2.4),
        egui::pos2(cx - 3.5, cy + 2.4),
    );
    painter.rect_filled(body, 0.5, color);
    painter.add(egui::Shape::convex_polygon(
        vec![
            egui::pos2(cx - 3.8, cy - 2.4),
            egui::pos2(cx + 0.2, cy - 5.6),
            egui::pos2(cx + 0.2, cy + 5.6),
            egui::pos2(cx - 3.8, cy + 2.4),
        ],
        color,
        egui::Stroke::NONE,
    ));

    let wave_stroke = egui::Stroke::new(1.4, color);
    if muted {
        painter.line_segment(
            [egui::pos2(cx + 2.4, cy - 2.6), egui::pos2(cx + 6.8, cy + 2.0)],
            wave_stroke,
        );
        painter.line_segment(
            [egui::pos2(cx + 6.8, cy - 2.6), egui::pos2(cx + 2.4, cy + 2.0)],
            wave_stroke,
        );
    } else {
        for radius in [3.3_f32, 5.7_f32] {
            let steps = 6usize;
            let span = 0.72_f32;
            let pts: Vec<egui::Pos2> = (0..=steps)
                .map(|i| {
                    let frac = i as f32 / steps as f32;
                    let a = -span + frac * span * 2.0;
                    egui::pos2(cx + 0.8 + radius * a.cos(), cy + radius * a.sin())
                })
                .collect();
            painter.add(egui::Shape::line(pts, wave_stroke));
        }
    }
}

fn draw_combo_chevron(
    painter: &egui::Painter,
    center: egui::Pos2,
    is_open: bool,
    color: egui::Color32,
) {
    let stroke = egui::Stroke::new(1.4, color);
    let dx = 3.8;
    let dy = 2.0;
    let (p0, mid, p1) = if is_open {
        (
            egui::pos2(center.x - dx, center.y + dy),
            egui::pos2(center.x, center.y - dy),
            egui::pos2(center.x + dx, center.y + dy),
        )
    } else {
        (
            egui::pos2(center.x - dx, center.y - dy),
            egui::pos2(center.x, center.y + dy),
            egui::pos2(center.x + dx, center.y - dy),
        )
    };
    painter.line_segment([p0, mid], stroke);
    painter.line_segment([mid, p1], stroke);
}

fn apply_combo_field_style(ui: &mut egui::Ui, t: HeroTheme, height: f32) {
    ui.spacing_mut().interact_size.y = height;
    ui.spacing_mut().button_padding = egui::vec2(10.0, 5.0);
    ui.spacing_mut().icon_spacing = 8.0;

    let (field_bg, field_hover, hover_stroke) = if t.is_dark {
        (
            egui::Color32::from_rgb(17, 17, 16),
            egui::Color32::from_rgb(24, 24, 22),
            egui::Color32::from_rgb(84, 84, 77),
        )
    } else {
        (
            egui::Color32::WHITE,
            egui::Color32::from_rgb(250, 249, 246),
            egui::Color32::from_rgb(175, 170, 156),
        )
    };
    let w = &mut ui.visuals_mut().widgets;
    w.inactive.bg_fill = field_bg;
    w.inactive.weak_bg_fill = field_bg;
    w.inactive.bg_stroke = egui::Stroke::new(1.0, t.border_strong);
    w.hovered.bg_fill = field_hover;
    w.hovered.weak_bg_fill = field_hover;
    w.hovered.bg_stroke = egui::Stroke::new(1.0, hover_stroke);
    w.active.bg_fill = field_hover;
    w.active.weak_bg_fill = field_hover;
    w.active.bg_stroke = egui::Stroke::new(1.2, t.accent);
}

fn secondary_button<'a>(t: HeroTheme, label: impl Into<String>) -> egui::Button<'a> {
    egui::Button::new(egui::RichText::new(label.into()).size(12.0).color(t.fg))
        .fill(t.surface_secondary)
        .stroke(egui::Stroke::new(1.0, t.border_strong))
        .corner_radius(4.0)
        .min_size(egui::vec2(0.0, 26.0))
}

fn rail_signal_badge(ui: &mut egui::Ui, t: HeroTheme, snap: &StreamSnapshot) {
    let (label, bg, dot, fg, tooltip) = if !snap.running {
        (
            "Idle",
            t.rail_surface,
            t.rail_fg_muted,
            t.rail_fg_muted,
            "Ready to stream",
        )
    } else if snap.fell_back_to_localhost {
        (
            "Local",
            egui::Color32::from_rgb(44, 32, 16),
            t.rail_warning,
            egui::Color32::from_rgb(224, 178, 102),
            "Localhost Only (Unreachable) — phones cannot reach 127.0.0.1",
        )
    } else if snap.levels.is_silent {
        (
            "DTX",
            egui::Color32::from_rgb(44, 32, 16),
            t.rail_warning,
            egui::Color32::from_rgb(224, 178, 102),
            "Silent (DTX) — silence suppression active",
        )
    } else {
        (
            "Live",
            egui::Color32::from_rgb(20, 40, 29),
            egui::Color32::from_rgb(45, 143, 88),
            egui::Color32::from_rgb(138, 198, 160),
            "Live Signal — streaming audio",
        )
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), egui::FontId::proportional(12.0), fg);
    let w = 6.0 + 6.0 + 4.5 + galley.size().x + 6.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 20.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3.0, bg);
    ui.painter()
        .circle_filled(egui::pos2(rect.left() + 9.0, rect.center().y), 2.8, dot);
    ui.painter().galley(
        egui::pos2(rect.left() + 16.5, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, tooltip));
    resp.on_hover_text(tooltip);
}

fn transport_status_label(
    ui: &mut egui::Ui,
    text: &str,
    locked: bool,
    icon_color: egui::Color32,
    fg_color: egui::Color32,
) {
    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let (rect, _) = ui.allocate_exact_size(egui::vec2(11.0, 12.0), egui::Sense::hover());
        let p = ui.painter();
        let cx = rect.center().x;
        let cy = rect.center().y;
        let stroke = egui::Stroke::new(1.2, icon_color);
        let body = egui::Rect::from_center_size(egui::pos2(cx, cy + 2.2), egui::vec2(8.0, 5.6));
        p.rect_stroke(body, 1.5, stroke, egui::StrokeKind::Inside);

        let shackle_cx = if locked { cx } else { cx + 2.2 };
        let shackle_cy = if locked { cy - 1.0 } else { cy - 2.0 };
        let r = 2.4_f32;
        let pts: Vec<egui::Pos2> = (0..=6)
            .map(|i| {
                let frac = i as f32 / 6.0;
                let a = std::f32::consts::PI * (1.0 - frac);
                egui::pos2(shackle_cx + r * a.cos(), shackle_cy - r * a.sin())
            })
            .collect();
        p.add(egui::Shape::line(pts, stroke));
        if locked {
            p.line_segment(
                [
                    egui::pos2(shackle_cx - r, shackle_cy),
                    egui::pos2(shackle_cx - r, body.top() + 0.5),
                ],
                stroke,
            );
            p.line_segment(
                [
                    egui::pos2(shackle_cx + r, shackle_cy),
                    egui::pos2(shackle_cx + r, body.top() + 0.5),
                ],
                stroke,
            );
        } else {
            p.line_segment(
                [
                    egui::pos2(shackle_cx - r, shackle_cy),
                    egui::pos2(shackle_cx - r, body.top() + 0.5),
                ],
                stroke,
            );
        }

        ui.label(egui::RichText::new(text).size(12.0).color(fg_color));
    });
}

fn hero_snippet(ui: &mut egui::Ui, t: HeroTheme, text: &str, copied: bool) -> bool {
    let mut clicked = false;
    egui::Frame::new()
        .fill(t.background)
        .stroke(egui::Stroke::new(1.0, t.border))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_height(26.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let btn = if copied {
                    egui::Button::new(
                        egui::RichText::new("Copied")
                            .size(12.0)
                            .color(t.success_fg),
                    )
                    .fill(t.success_soft)
                    .stroke(egui::Stroke::NONE)
                    .corner_radius(4.0)
                    .min_size(egui::vec2(0.0, 26.0))
                } else {
                    secondary_button(t, "Copy")
                };
                if ui.add(btn).clicked() {
                    clicked = true;
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let lbl_resp = ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(text)
                                    .monospace()
                                    .size(12.0)
                                    .color(t.fg),
                            )
                            .truncate()
                            .sense(egui::Sense::click()),
                        )
                        .on_hover_text(text);
                    if lbl_resp.clicked() {
                        clicked = true;
                    }
                });
            });
        });
    clicked
}

struct AlertAction {
    copy: bool,
    open_logs: bool,
    dismiss: bool,
}

fn draw_h_rule(ui: &mut egui::Ui, color: egui::Color32) {
    let w = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 1.0), egui::Sense::hover());
    ui.painter().line_segment(
        [
            egui::pos2(rect.left(), rect.center().y),
            egui::pos2(rect.right(), rect.center().y),
        ],
        egui::Stroke::new(1.0, color),
    );
}

fn draw_v_rule(painter: &egui::Painter, x: f32, top: f32, bottom: f32, color: egui::Color32) {
    painter.line_segment(
        [egui::pos2(x, top), egui::pos2(x, bottom)],
        egui::Stroke::new(1.0, color),
    );
}

fn hero_alert(
    ui: &mut egui::Ui,
    t: HeroTheme,
    msg: &str,
    is_err: bool,
    show_logs_btn: bool,
) -> AlertAction {
    let mut act = AlertAction {
        copy: false,
        open_logs: false,
        dismiss: false,
    };
    let (bg, fg) = if is_err {
        (t.danger_soft, t.danger_fg)
    } else {
        (t.warning_soft, t.warning_fg)
    };
    egui::Frame::new()
        .fill(bg)
        .stroke(egui::Stroke::NONE)
        .corner_radius(0.0)
        .inner_margin(egui::Margin::symmetric(20, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let btn = secondary_button(t, "Dismiss");
                    if ui.add(btn).clicked() {
                        act.dismiss = true;
                    }
                    if show_logs_btn {
                        let logs_btn = secondary_button(t, "Logs");
                        if ui.add(logs_btn).clicked() {
                            act.open_logs = true;
                        }
                    }
                    let copy_btn = secondary_button(t, "Copy");
                    if ui.add(copy_btn).clicked() {
                        act.copy = true;
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(egui::RichText::new(msg).size(12.0).color(fg)).wrap());
                    });
                });
            });
        });
    draw_h_rule(ui, t.border);
    act
}

fn metric_cell(ui: &mut egui::Ui, t: HeroTheme, label: &str, value: &str) {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.label(egui::RichText::new(label).size(12.0).color(t.fg_subtle));
        ui.label(
            egui::RichText::new(value)
                .monospace()
                .size(13.5)
                .color(t.fg),
        );
    });
}

fn hero_segmented<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    t: HeroTheme,
    current: &mut T,
    items: &[(T, &str)],
) {
    egui::Frame::new()
        .fill(t.background)
        .stroke(egui::Stroke::new(1.0, t.border))
        .corner_radius(4.0)
        .inner_margin(egui::Margin::same(3))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for &(val, label) in items {
                    let active = *current == val;
                    let fill = if active {
                        t.accent
                    } else {
                        egui::Color32::TRANSPARENT
                    };
                    let fg = if active {
                        egui::Color32::WHITE
                    } else {
                        t.fg_muted
                    };
                    let btn = egui::Button::new(egui::RichText::new(label).size(12.0).color(fg))
                        .fill(fill)
                        .stroke(egui::Stroke::NONE)
                        .corner_radius(3.0);
                    if ui.add(btn).clicked() {
                        *current = val;
                    }
                }
            });
        });
}

fn hero_switch_row(
    ui: &mut egui::Ui,
    t: HeroTheme,
    title: &str,
    subtitle: &str,
    value: &mut bool,
) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(
                egui::RichText::new(title)
                    .size(13.0)
                    .strong()
                    .color(t.fg),
            );
            ui.label(egui::RichText::new(subtitle).size(12.0).color(t.fg_muted));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            hero_switch(ui, t, value);
        });
    });
}

fn hero_switch(ui: &mut egui::Ui, t: HeroTheme, on: &mut bool) -> egui::Response {
    let desired = egui::vec2(42.0, 22.0);
    let (rect, mut response) = ui.allocate_exact_size(desired, egui::Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
        let track_color = if *on {
            t.accent
        } else {
            t.surface_tertiary
        };
        let radius = rect.height() * 0.5;
        ui.painter().rect_filled(rect, radius, track_color);
        let circle_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        ui.painter().circle_filled(
            egui::pos2(circle_x, rect.center().y),
            radius - 3.0,
            egui::Color32::WHITE,
        );
    }
    response
}

fn stat_kv_row(ui: &mut egui::Ui, t: HeroTheme, key: &str, val: &str) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(key).size(12.0).color(t.fg_subtle));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(val)
                        .monospace()
                        .size(12.0)
                        .color(t.fg),
                )
                .truncate(),
            )
            .on_hover_text(val);
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_acoustic_timeline(
    ui: &mut egui::Ui,
    t: HeroTheme,
    running: bool,
    is_silent: bool,
    timeline: &VecDeque<(f32, bool, bool)>,
    rms_l: f32,
    rms_r: f32,
    peak_l: f32,
    peak_r: f32,
    height: f32,
) {
    let desired = egui::vec2(ui.available_width(), height);
    let (rect, resp) = ui.allocate_exact_size(desired, egui::Sense::hover());
    let timeline_a11y = if !running {
        "Audio signal timeline: stream offline"
    } else if is_silent {
        "Audio signal timeline: silent (DTX active)"
    } else {
        "Audio signal timeline: live audio signal"
    };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, timeline_a11y));
    resp.on_hover_text(
        "4-second audio history · Green: live signal · Amber: silence (DTX) · Red: peak clip",
    );
    let painter = ui.painter();

    let pad_top = 8.0;
    let pad_bottom = 20.0;
    let plot_h = (rect.height() - pad_top - pad_bottom).max(36.0);
    let mid_y = rect.top() + pad_top + plot_h * 0.5;

    let split_x = rect.left() + rect.width() * 0.74;
    let timeline_w = (split_x - rect.left() - 16.0).max(40.0);

    // Vertical gridlines (-4s, -2s, NOW)
    for (frac, lbl, align) in [
        (0.0_f32, "-4s", egui::Align2::LEFT_BOTTOM),
        (0.5_f32, "-2s", egui::Align2::CENTER_BOTTOM),
        (1.0_f32, "NOW", egui::Align2::RIGHT_BOTTOM),
    ] {
        let gx = rect.left() + 4.0 + frac * (timeline_w - 8.0);
        painter.line_segment(
            [
                egui::pos2(gx, rect.top() + pad_top),
                egui::pos2(gx, rect.top() + pad_top + plot_h),
            ],
            egui::Stroke::new(1.0, t.border),
        );
        painter.text(
            egui::pos2(gx, rect.bottom() - 2.0),
            align,
            lbl,
            egui::FontId::monospace(12.0),
            t.fg_subtle,
        );
    }

    // Zero-axis hairline
    painter.line_segment(
        [
            egui::pos2(rect.left() + 4.0, mid_y),
            egui::pos2(rect.left() + timeline_w - 4.0, mid_y),
        ],
        egui::Stroke::new(1.0, t.surface_tertiary),
    );

    // Real 4-second acoustic history ring buffer (48 slots)
    let slots = 48usize;
    let step = (timeline_w - 8.0) / slots as f32;
    let bar_w = (step * 0.56).max(2.0);
    let max_half_h = plot_h * 0.44;
    let offset = slots.saturating_sub(timeline.len());

    for i in 0..slots {
        let x = rect.left() + 4.0 + i as f32 * step + (step - bar_w) * 0.5;
        let sample = if running && i >= offset {
            timeline.get(i - offset).copied()
        } else {
            None
        };
        let (level, is_silent, is_onset) = sample.unwrap_or((0.06, false, false));
        let half_h = (max_half_h * level).max(2.0);
        let bar_rect = egui::Rect::from_min_size(
            egui::pos2(x, mid_y - half_h),
            egui::vec2(bar_w, half_h * 2.0),
        );

        let color = if sample.is_none() {
            t.surface_tertiary
        } else if is_onset {
            t.accent
        } else if is_silent {
            t.warning
        } else {
            t.success
        };
        painter.rect_filled(bar_rect, 1.0, color);
        if sample.is_some() && is_onset {
            let marker = egui::Rect::from_min_size(
                egui::pos2(x, rect.top() + pad_top),
                egui::vec2(bar_w, 3.0),
            );
            painter.rect_filled(marker, 0.5, t.accent);
        }
    }

    // Vertical hairline divider
    painter.line_segment(
        [
            egui::pos2(split_x, rect.top() + 2.0),
            egui::pos2(split_x, rect.bottom() - 2.0),
        ],
        egui::Stroke::new(1.0, t.border),
    );

    // Instant L / R vertical peak meters
    let meter_area_x = split_x + 14.0;
    let meter_area_w = (rect.right() - 4.0 - meter_area_x).max(24.0);
    let col_gap = 10.0;
    let col_w = ((meter_area_w - col_gap) * 0.5).min(24.0);
    let start_x = meter_area_x + ((meter_area_w - (col_w * 2.0 + col_gap)) * 0.5).max(0.0);

    for (idx, (lbl, lvl, pk)) in [("L", rms_l, peak_l), ("R", rms_r, peak_r)]
        .into_iter()
        .enumerate()
    {
        let cx = start_x + idx as f32 * (col_w + col_gap);
        let track = egui::Rect::from_min_size(
            egui::pos2(cx, rect.top() + pad_top),
            egui::vec2(col_w, plot_h),
        );
        painter.rect_filled(track, 1.0, t.surface);

        let fill_h = if running {
            (lvl * 2.4).clamp(0.05, 1.0) * plot_h
        } else {
            3.0
        };
        let fill_rect = egui::Rect::from_min_size(
            egui::pos2(cx + 2.0, track.bottom() - fill_h),
            egui::vec2((col_w - 4.0).max(2.0), fill_h),
        );
        let col = if !running {
            t.surface_tertiary
        } else if lvl * 2.4 > 0.85 {
            t.accent
        } else {
            t.success
        };
        painter.rect_filled(fill_rect, 1.0, col);

        if running && pk > 0.05 {
            let py = (track.bottom() - (pk * 1.4).clamp(0.05, 1.0) * plot_h).max(track.top());
            let cap = egui::Rect::from_min_size(egui::pos2(cx, py), egui::vec2(col_w, 2.0));
            painter.rect_filled(cap, 0.5, t.fg_muted);
        }

        painter.text(
            egui::pos2(cx + col_w * 0.5, rect.bottom() - 2.0),
            egui::Align2::CENTER_BOTTOM,
            lbl,
            egui::FontId::monospace(12.0),
            t.fg_subtle,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_rate_formatting_preserves_44_1_khz() {
        assert_eq!(format_sample_rate(48000), "48 kHz");
        assert_eq!(format_sample_rate(44100), "44.1 kHz");
    }

    #[test]
    fn uptime_formatting_human_readable() {
        assert_eq!(format_uptime(0), "0s");
        assert_eq!(format_uptime(59), "59s");
        assert_eq!(format_uptime(60), "1m 00s");
        assert_eq!(format_uptime(125), "2m 05s");
        assert_eq!(format_uptime(3661), "1h 01m");
    }

    #[test]
    fn dbfs_and_count_formatting() {
        assert_eq!(format_u64_commas(42), "42");
        assert_eq!(format_u64_commas(1240), "1,240");
        assert_eq!(format_u64_commas(1_000_000), "1,000,000");
    }

    #[test]
    fn persisted_config_roundtrip() {
        let cfg = PersistedGuiConfig {
            dark_mode: false,
            ui_scale: UiScale::Scale125,
            volume: 65,
            muted: true,
            settings: StreamSettings {
                port: 9001,
                ..StreamSettings::default()
            },
        };
        let json = serde_json::to_string(&cfg).expect("serialize");
        let parsed: PersistedGuiConfig = serde_json::from_str(&json).expect("deserialize");
        assert!(!parsed.dark_mode);
        assert_eq!(parsed.ui_scale, UiScale::Scale125);
        assert_eq!(parsed.volume, 65);
        assert!(parsed.muted);
        assert_eq!(parsed.settings.port, 9001);
    }

    #[test]
    fn ui_scale_auto_boosts_1440p_and_4k_at_100_percent_without_double_scaling() {
        // 1080p @ 100% -> 1.0
        assert!((UiScale::Auto.resolve(1.0, Some(egui::vec2(1920.0, 1080.0))) - 1.0).abs() < 0.001);
        // 1440p @ 100% -> 1.25
        assert!((UiScale::Auto.resolve(1.0, Some(egui::vec2(2560.0, 1440.0))) - 1.25).abs() < 0.001);
        // 3440x1440 ultrawide @ 100% -> 1.25 (not 1.40)
        assert!((UiScale::Auto.resolve(1.0, Some(egui::vec2(3440.0, 1440.0))) - 1.25).abs() < 0.001);
        // 4K @ 100% -> 1.40
        assert!((UiScale::Auto.resolve(1.0, Some(egui::vec2(3840.0, 2160.0))) - 1.40).abs() < 0.001);
        // 1440p @ 125% Windows scale -> 1.0 (no double-scaling)
        assert!((UiScale::Auto.resolve(1.25, Some(egui::vec2(2560.0, 1440.0))) - 1.0).abs() < 0.001);
        // Manual override always wins
        assert!((UiScale::Scale115.resolve(1.0, Some(egui::vec2(2560.0, 1440.0))) - 1.15).abs() < 0.001);
    }
}
