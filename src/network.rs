use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use qrcode::render::unicode;
use qrcode::{Color, QrCode};
use serde::Deserialize;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TailscaleInfo {
    pub ipv4: Option<Ipv4Addr>,
    pub ipv6: Option<Ipv6Addr>,
    pub dns_name: Option<String>,
}

/// Returns true if `ip` falls in Tailscale's CGNAT range (`100.64.0.0/10`).
pub fn is_tailscale_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    octets[0] == 100 && (octets[1] & 0b1100_0000) == 64
}

/// Returns true if `ip` falls in Tailscale's ULA IPv6 range (`fd7a:115c:a1e0::/48`).
pub fn is_tailscale_ipv6(ip: Ipv6Addr) -> bool {
    let segments = ip.segments();
    segments[0] == 0xfd7a && segments[1] == 0x115c && segments[2] == 0xa1e0
}

#[derive(Debug, Deserialize)]
struct TailscaleStatusJson {
    #[serde(rename = "Self")]
    self_node: Option<TailscaleSelfNode>,
}

#[derive(Debug, Deserialize)]
struct TailscaleSelfNode {
    #[serde(rename = "DNSName")]
    dns_name: Option<String>,
    #[serde(rename = "TailscaleIPs")]
    tailscale_ips: Option<Vec<String>>,
}

/// Discovers local Tailscale IP addresses and MagicDNS name if Tailscale is running.
pub async fn discover_tailscale() -> TailscaleInfo {
    let mut info = TailscaleInfo::default();

    if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
        for (_name, ip) in ifaces {
            match ip {
                IpAddr::V4(v4) if is_tailscale_ipv4(v4) && info.ipv4.is_none() => {
                    info.ipv4 = Some(v4);
                }
                IpAddr::V6(v6) if is_tailscale_ipv6(v6) && info.ipv6.is_none() => {
                    info.ipv6 = Some(v6);
                }
                _ => {}
            }
        }
    }

    if let Some(cli_info) = query_tailscale_cli().await {
        if info.ipv4.is_none() {
            info.ipv4 = cli_info.ipv4;
        }
        if info.ipv6.is_none() {
            info.ipv6 = cli_info.ipv6;
        }
        info.dns_name = cli_info.dns_name;
    }

    info
}

fn resolve_tailscale_program() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        const WIN_DEFAULT: &str = r"C:\Program Files\Tailscale\tailscale.exe";
        if std::path::Path::new(WIN_DEFAULT).exists() {
            // Prefer PATH if available, otherwise fall back to standard install path
            return "tailscale";
        }
    }
    "tailscale"
}

fn tailscale_command(args: &[&str]) -> tokio::process::Command {
    let prog = resolve_tailscale_program();
    let mut cmd = tokio::process::Command::new(prog);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(target_os = "windows")]
    {
        // CREATE_NO_WINDOW prevents GUI-subsystem apps from stalling or flashing a console
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

async fn run_tailscale_output(args: &[&str], timeout_secs: u64) -> Result<std::process::Output> {
    let first = tokio::time::timeout(
        Duration::from_secs(timeout_secs),
        tailscale_command(args).output(),
    )
    .await;

    match first {
        Ok(Ok(out)) => Ok(out),
        Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => {
            #[cfg(target_os = "windows")]
            {
                const WIN_DEFAULT: &str = r"C:\Program Files\Tailscale\tailscale.exe";
                if std::path::Path::new(WIN_DEFAULT).exists() {
                    let mut cmd = tokio::process::Command::new(WIN_DEFAULT);
                    cmd.args(args)
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::piped())
                        .kill_on_drop(true)
                        .creation_flags(0x0800_0000);
                    return tokio::time::timeout(Duration::from_secs(timeout_secs), cmd.output())
                        .await
                        .map_err(|_| anyhow!("`tailscale {}` timed out after {timeout_secs}s", args.join(" ")))?
                        .context("failed to execute Tailscale CLI");
                }
            }
            Err(err).context("failed to execute `tailscale` CLI (is Tailscale installed?)")
        }
        Ok(Err(err)) => Err(err).context("failed to execute `tailscale` CLI"),
        Err(_) => Err(anyhow!(
            "`tailscale {}` timed out after {timeout_secs}s",
            args.join(" ")
        )),
    }
}

async fn query_tailscale_cli() -> Option<TailscaleInfo> {
    let output = run_tailscale_output(&["status", "--json"], 4).await.ok()?;

    if !output.status.success() {
        return None;
    }

    let parsed: TailscaleStatusJson = serde_json::from_slice(&output.stdout).ok()?;
    let self_node = parsed.self_node?;

    let mut info = TailscaleInfo::default();
    if let Some(dns) = self_node.dns_name {
        let trimmed = dns.trim_end_matches('.').to_string();
        if !trimmed.is_empty() {
            info.dns_name = Some(trimmed);
        }
    }
    if let Some(ips) = self_node.tailscale_ips {
        for raw in ips {
            if let Ok(ip) = raw.parse::<IpAddr>() {
                match ip {
                    IpAddr::V4(v4) if is_tailscale_ipv4(v4) && info.ipv4.is_none() => {
                        info.ipv4 = Some(v4);
                    }
                    IpAddr::V6(v6) if is_tailscale_ipv6(v6) && info.ipv6.is_none() => {
                        info.ipv6 = Some(v6);
                    }
                    _ => {}
                }
            }
        }
    }

    Some(info)
}

/// Resolves the socket address to bind, printable URLs, and whether it fell back to localhost.
pub fn resolve_bind_addr(
    bind: &str,
    port: u16,
    ts: &TailscaleInfo,
) -> Result<(SocketAddr, Vec<String>, bool)> {
    let trimmed = bind.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "auto" | "tailscale" => {
            if let Some(v4) = ts.ipv4 {
                let addr = SocketAddr::new(IpAddr::V4(v4), port);
                let mut urls = vec![format!("http://{v4}:{port}")];
                if let Some(dns) = &ts.dns_name {
                    urls.push(format!("http://{dns}:{port}"));
                }
                Ok((addr, urls, false))
            } else {
                let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
                let urls = vec![format!("http://127.0.0.1:{port}")];
                Ok((addr, urls, true))
            }
        }
        "all" | "0.0.0.0" => {
            let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), port);
            let mut urls = Vec::new();
            if let Some(v4) = ts.ipv4 {
                urls.push(format!("http://{v4}:{port}"));
            }
            if let Some(dns) = &ts.dns_name {
                urls.push(format!("http://{dns}:{port}"));
            }
            if urls.is_empty() {
                urls.push(format!("http://127.0.0.1:{port}"));
            }
            Ok((addr, urls, false))
        }
        "localhost" | "127.0.0.1" => {
            let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
            Ok((addr, vec![format!("http://127.0.0.1:{port}")], false))
        }
        _ => {
            let ip: IpAddr = trimmed
                .parse()
                .with_context(|| format!("invalid --bind IP address '{trimmed}'"))?;
            let addr = SocketAddr::new(ip, port);
            let url = match ip {
                IpAddr::V4(v4) => format!("http://{v4}:{port}"),
                IpAddr::V6(v6) => format!("http://[{v6}]:{port}"),
            };
            let mut urls = vec![url];
            if let (IpAddr::V4(v4), Some(ts_v4), Some(dns)) = (ip, ts.ipv4, &ts.dns_name) {
                if v4 == ts_v4 {
                    urls.push(format!("http://{dns}:{port}"));
                }
            }
            if addr.port() != port {
                return Err(anyhow!("port mismatch"));
            }
            Ok((addr, urls, false))
        }
    }
}

/// Renders a compact Unicode QR code suitable for terminals.
pub fn render_qr_terminal(url: &str) -> Option<String> {
    let code = QrCode::new(url.as_bytes()).ok()?;
    Some(
        code.render::<unicode::Dense1x2>()
            .quiet_zone(true)
            .dark_color(unicode::Dense1x2::Light)
            .light_color(unicode::Dense1x2::Dark)
            .build(),
    )
}

/// Renders a QR code with a 4-module quiet zone as tightly packed RGBA pixels.
pub fn render_qr_rgba(url: &str, scale: usize) -> Option<(usize, usize, Vec<u8>)> {
    let code = QrCode::new(url.as_bytes()).ok()?;
    let scale = scale.max(1);
    let quiet = 4usize;
    let modules = code.width();
    let total_modules = modules + quiet * 2;
    let dim = total_modules * scale;
    let mut rgba = vec![255u8; dim * dim * 4];

    for y in 0..modules {
        for x in 0..modules {
            let color = match code[(x, y)] {
                Color::Dark => [15u8, 23, 42, 255],
                Color::Light => [255u8, 255, 255, 255],
            };
            let px0 = (x + quiet) * scale;
            let py0 = (y + quiet) * scale;
            for dy in 0..scale {
                let row = (py0 + dy) * dim;
                for dx in 0..scale {
                    let off = (row + px0 + dx) * 4;
                    rgba[off..off + 4].copy_from_slice(&color);
                }
            }
        }
    }

    Some((dim, dim, rgba))
}

/// Checks whether `tailscale serve` is already proxying to `127.0.0.1:<port>` or `localhost:<port>`.
pub async fn check_tailscale_serve_active(port: u16) -> bool {
    let Ok(output) = run_tailscale_output(&["serve", "status", "--json"], 4).await else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let needle_ip = format!("127.0.0.1:{port}");
    let needle_host = format!("localhost:{port}");
    text.contains(&needle_ip) || text.contains(&needle_host)
}

/// Runs `tailscale serve --bg http://127.0.0.1:<port>` so browsers can connect over HTTPS (`AudioWorklet` + Opus).
pub async fn enable_tailscale_serve(port: u16) -> Result<()> {
    if check_tailscale_serve_active(port).await {
        return Ok(());
    }
    let target = format!("http://127.0.0.1:{port}");
    let output = run_tailscale_output(&["serve", "--bg", &target], 30).await?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let msg = if !stderr.is_empty() && !stdout.is_empty() {
            format!("{stderr} ({stdout})")
        } else if !stderr.is_empty() {
            stderr
        } else {
            stdout
        };
        return Err(anyhow!("`tailscale serve --bg {target}` failed: {msg}"));
    }
    Ok(())
}

/// Disables `tailscale serve` HTTPS proxy.
pub async fn disable_tailscale_serve() -> Result<()> {
    let output = run_tailscale_output(&["serve", "--https=443", "off"], 15).await?;
    if output.status.success() {
        return Ok(());
    }
    let fallback = run_tailscale_output(&["serve", "off"], 15).await?;
    if fallback.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&fallback.stderr).trim().to_string();
    let stdout = String::from_utf8_lossy(&fallback.stdout).trim().to_string();
    let msg = if !stderr.is_empty() { stderr } else { stdout };
    Err(anyhow!("`tailscale serve off` failed: {msg}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tailscale_ipv4_detection() {
        assert!(is_tailscale_ipv4(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(is_tailscale_ipv4(Ipv4Addr::new(100, 100, 42, 7)));
        assert!(is_tailscale_ipv4(Ipv4Addr::new(100, 127, 255, 254)));
        assert!(!is_tailscale_ipv4(Ipv4Addr::new(100, 63, 255, 255)));
        assert!(!is_tailscale_ipv4(Ipv4Addr::new(100, 128, 0, 1)));
        assert!(!is_tailscale_ipv4(Ipv4Addr::new(192, 168, 1, 10)));
        assert!(!is_tailscale_ipv4(Ipv4Addr::new(127, 0, 0, 1)));
    }

    #[test]
    fn tailscale_ipv6_detection() {
        assert!(is_tailscale_ipv6("fd7a:115c:a1e0::1".parse().unwrap()));
        assert!(is_tailscale_ipv6(
            "fd7a:115c:a1e0:ab12:4843:cd96:6251:1234".parse().unwrap()
        ));
        assert!(!is_tailscale_ipv6("fe80::1".parse().unwrap()));
        assert!(!is_tailscale_ipv6("::1".parse().unwrap()));
    }

    #[test]
    fn resolve_bind_auto_with_and_without_tailscale() {
        let with_ts = TailscaleInfo {
            ipv4: Some(Ipv4Addr::new(100, 99, 10, 5)),
            ipv6: None,
            dns_name: Some("gaming-pc.tailnet.ts.net".into()),
        };
        let (addr, urls, fallback) = resolve_bind_addr("auto", 8765, &with_ts).unwrap();
        assert_eq!(addr, "100.99.10.5:8765".parse::<SocketAddr>().unwrap());
        assert!(!fallback);
        assert_eq!(
            urls,
            vec![
                "http://100.99.10.5:8765".to_string(),
                "http://gaming-pc.tailnet.ts.net:8765".to_string()
            ]
        );

        let without_ts = TailscaleInfo::default();
        let (addr, urls, fallback) = resolve_bind_addr("auto", 8765, &without_ts).unwrap();
        assert_eq!(addr, "127.0.0.1:8765".parse::<SocketAddr>().unwrap());
        assert!(fallback);
        assert_eq!(urls, vec!["http://127.0.0.1:8765".to_string()]);
    }

    #[test]
    fn qr_renders_non_empty() {
        let qr = render_qr_terminal("http://100.99.10.5:8765").expect("QR should render");
        assert!(qr.lines().count() > 8);
    }

    #[test]
    fn qr_rgba_dimensions_match_buffer() {
        let (w, h, rgba) = render_qr_rgba("http://100.99.10.5:8765", 4).expect("QR RGBA");
        assert_eq!(w, h);
        assert!(w >= 100);
        assert_eq!(rgba.len(), w * h * 4);
    }
}
