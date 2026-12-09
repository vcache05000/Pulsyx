#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use anyhow::Result;
use clap::Parser;
use tracing_subscriber::EnvFilter;

use pulsyx::audio;
use pulsyx::config::Cli;
use pulsyx::controller::{StreamController, StreamSettings};
use pulsyx::gui;
use pulsyx::network;

fn main() -> Result<()> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("pulsyx=info"));
    tracing_subscriber::fmt().with_env_filter(filter).init();

    let cli = Cli::parse();

    if cli.list_devices {
        let devices = audio::list_devices()?;
        println!("Available audio playback devices:");
        for dev in devices {
            let marker = if dev.is_default { "*" } else { " " };
            println!("  [{marker}] {}  (id: {})", dev.name, dev.id);
        }
        return Ok(());
    }

    if cli.headless {
        run_headless(cli)
    } else {
        gui::run_gui(cli)
    }
}

fn run_headless(cli: Cli) -> Result<()> {
    let mut controller = StreamController::new()?;
    let mut settings = StreamSettings::from(&cli);
    let is_lan_or_usb = matches!(
        settings.bind.trim().to_ascii_lowercase().as_str(),
        "wifi" | "lan" | "local" | "usb" | "iphone-usb"
    );
    // In headless Tailscale mode, handle HTTPS setup synchronously after start so the URL/QR reflects HTTPS.
    let want_ts_https = settings.prefer_https && !is_lan_or_usb;
    if want_ts_https {
        settings.prefer_https = false;
    }
    controller.start(settings)?;
    if want_ts_https {
        let port = controller
            .snapshot()
            .local_addr
            .map(|a| a.port())
            .unwrap_or(cli.port);
        if let Err(err) = controller.ensure_tailscale_https_blocking(port) {
            eprintln!("  Note: Tailscale HTTPS setup skipped ({err:#})");
        }
    }
    let snap = controller.snapshot();

    println!();
    println!(
        "  Pulsyx v{} — Low-Latency System Audio (Headless)",
        env!("CARGO_PKG_VERSION")
    );
    println!("  ------------------------------------------------");
    if let Some(addr) = snap.local_addr {
        println!("  Listening on : {addr}");
    }
    println!(
        "  Audio format : {} Hz, stereo, {} ms frames",
        cli.sample_rate, cli.frame_ms
    );
    for u in &snap.urls {
        println!("  Open on phone: {u}");
    }
    if snap.fell_back_to_localhost {
        println!("  Note: Target interface not detected; bound to 127.0.0.1.");
        println!("        Connect Tailscale or pass --bind wifi / --bind usb / --bind all.");
    } else {
        println!(
            "  HTTPS tip    : run `tailscale serve --bg {}` for AudioWorklet mode",
            cli.port
        );
    }
    if !cli.no_qr {
        if let Some(primary) = &snap.primary_url {
            if let Some(qr) = network::render_qr_terminal(primary) {
                println!("\n{qr}");
            }
        }
    }
    println!("  Press Ctrl+C to stop.\n");

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let _ = tokio::signal::ctrl_c().await;
    });
    controller.stop();
    Ok(())
}
