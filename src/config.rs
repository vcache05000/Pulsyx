use clap::Parser;

#[derive(Parser, Debug, Clone)]
#[command(
    name = "pulsyx",
    version,
    about = "Capture Windows system audio and stream with low latency over Tailscale, local Wi-Fi, or iPhone USB to any web browser"
)]
pub struct Cli {
    /// Interface or IP to bind: "auto" (Tailscale IPv4 or 127.0.0.1), "wifi" (local LAN), "usb" (iPhone USB), "all" (0.0.0.0), "localhost", or an explicit IP
    #[arg(long, default_value = "auto")]
    pub bind: String,

    /// TCP port for the HTTP + WebSocket server
    #[arg(long, default_value_t = 8765)]
    pub port: u16,

    /// Windows playback device name (substring) or ID to capture in loopback mode
    #[arg(long)]
    pub device: Option<String>,

    /// List available audio playback devices and exit
    #[arg(long)]
    pub list_devices: bool,

    /// Audio sample rate in Hz (44100 or 48000)
    #[arg(long, default_value_t = 48000, value_parser = parse_sample_rate)]
    pub sample_rate: u32,

    /// Audio packet frame duration in milliseconds (5..=40)
    #[arg(long, default_value_t = 10, value_parser = parse_frame_ms)]
    pub frame_ms: u32,

    /// Disable DTX silence suppression (always send full PCM/ADPCM frames during silence)
    #[arg(long)]
    pub no_silence_gate: bool,

    /// Disable printing the terminal QR code on startup
    #[arg(long)]
    pub no_qr: bool,

    /// Use a synthetic stereo test tone instead of WASAPI loopback (default on non-Windows)
    #[arg(long)]
    pub test_tone: bool,

    /// Run in headless terminal mode without opening the desktop GUI
    #[arg(long)]
    pub headless: bool,

    /// Open the desktop GUI without automatically starting the audio stream
    #[arg(long)]
    pub no_autostart: bool,

    /// Disable automatic HTTPS (Tailscale serve / Local Wi-Fi TLS) and use plain HTTP only
    #[arg(long)]
    pub http_only: bool,
}

fn parse_sample_rate(s: &str) -> Result<u32, String> {
    let rate: u32 = s
        .parse()
        .map_err(|_| format!("invalid sample rate '{s}', expected 44100 or 48000"))?;
    match rate {
        44100 | 48000 => Ok(rate),
        _ => Err(format!(
            "unsupported sample rate {rate}; supported values are 44100 and 48000"
        )),
    }
}

fn parse_frame_ms(s: &str) -> Result<u32, String> {
    let ms: u32 = s
        .parse()
        .map_err(|_| format!("invalid frame duration '{s}', expected 5..=40"))?;
    if (5..=40).contains(&ms) {
        Ok(ms)
    } else {
        Err(format!("frame-ms must be between 5 and 40 (got {ms})"))
    }
}
