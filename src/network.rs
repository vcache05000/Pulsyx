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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IphoneUsbInfo {
    pub ipv4: Option<Ipv4Addr>,
    pub adapter_alias: Option<String>,
    pub ipv4_hijacking_internet: bool,
    pub ipv6_hijacking_internet: bool,
    pub has_default_gateway: bool,
    pub internet_ipv4: Option<Ipv4Addr>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanInfo {
    pub ipv4: Option<Ipv4Addr>,
    pub all_ipv4s: Vec<Ipv4Addr>,
    pub adapter_alias: Option<String>,
    pub is_wifi: bool,
    pub firewall_allowed: Option<bool>,
}

pub fn https_port_for(http_port: u16) -> u16 {
    if http_port == 0 {
        0
    } else if http_port == u16::MAX {
        u16::MAX - 1
    } else {
        http_port + 1
    }
}

/// Returns true if `ip` is a real RFC 1918 LAN IPv4 (excluding iPhone USB, Tailscale CGNAT, loopback, link-local).
pub fn is_private_lan_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_private()
        && !is_iphone_usb_ipv4(ip)
        && !is_tailscale_ipv4(ip)
        && !ip.is_loopback()
        && !ip.is_link_local()
}

/// Returns true for common virtual/VPN/hypervisor adapter names that should not be picked as primary Wi-Fi/LAN.
pub fn is_virtual_adapter_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    const VIRTUAL_TOKENS: &[&str] = &[
        "vethernet",
        "wsl",
        "hyper-v",
        "docker",
        "vmware",
        "virtualbox",
        "vbox",
        "tailscale",
        "zerotier",
        "loopback",
        "npcap",
        "nordlynx",
        "utun",
        "wg",
        "tun",
        "tap",
    ];
    VIRTUAL_TOKENS.iter().any(|tok| lower.contains(tok))
}

impl IphoneUsbInfo {
    pub fn is_connected(&self) -> bool {
        self.ipv4.is_some() || self.adapter_alias.is_some()
    }

    pub fn is_internet_protected(&self) -> bool {
        self.is_connected()
            && !self.ipv4_hijacking_internet
            && !self.ipv6_hijacking_internet
            && !self.has_default_gateway
    }
}

/// Returns true if `ip` is a host address in iOS Personal Hotspot's `172.20.10.0/28` subnet (`172.20.10.2..=14`).
pub fn is_iphone_usb_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 172 && o[1] == 20 && o[2] == 10 && (2..=14).contains(&o[3])
}

/// Probes the OS IPv4 routing table (without sending any packets) to see whether default internet
/// traffic currently leaves via an iPhone USB interface (`172.20.10.2..=14`).
pub fn probe_usb_internet_hijack() -> (bool, Option<Ipv4Addr>) {
    let Ok(sock) = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) else {
        return (false, None);
    };
    if sock.connect((Ipv4Addr::new(1, 1, 1, 1), 53)).is_err() {
        return (false, None);
    }
    match sock.local_addr().ok().map(|a| a.ip()) {
        Some(IpAddr::V4(v4)) => (is_iphone_usb_ipv4(v4), Some(v4)),
        _ => (false, None),
    }
}

fn probe_usb_ipv6_hijack(usb_ipv6s: &[Ipv6Addr]) -> bool {
    if usb_ipv6s.is_empty() {
        return false;
    }
    let Ok(sock) = std::net::UdpSocket::bind((Ipv6Addr::UNSPECIFIED, 0)) else {
        return false;
    };
    let target: SocketAddr = "[2606:4700:4700::1111]:53".parse().unwrap();
    if sock.connect(target).is_err() {
        return false;
    }
    match sock.local_addr().ok().map(|a| a.ip()) {
        Some(IpAddr::V6(v6)) => usb_ipv6s.contains(&v6),
        _ => false,
    }
}

#[cfg(target_os = "windows")]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WinUsbAdapterJson {
    alias: Option<String>,
    ipv4: Option<String>,
    has_gateway: Option<bool>,
}

#[cfg(target_os = "windows")]
async fn query_windows_iphone_usb() -> Option<WinUsbAdapterJson> {
    let script = r#"
$ErrorActionPreference = 'SilentlyContinue'
$ad = Get-NetAdapter | Where-Object { $_.InterfaceDescription -like '*Apple Mobile Device Ethernet*' -and $_.Status -ne 'Not Present' } | Select-Object -First 1
if (-not $ad) {
  $ipObj = Get-NetIPAddress -AddressFamily IPv4 | Where-Object { $_.IPAddress -like '172.20.10.*' } | Select-Object -First 1
  if ($ipObj) { $ad = Get-NetAdapter -InterfaceIndex $ipObj.InterfaceIndex }
}
if ($ad) {
  $idx = $ad.ifIndex
  $v4 = (Get-NetIPAddress -InterfaceIndex $idx -AddressFamily IPv4 | Where-Object { $_.IPAddress -like '172.20.10.*' } | Select-Object -First 1).IPAddress
  $gw = @(Get-NetRoute -InterfaceIndex $idx -DestinationPrefix '0.0.0.0/0','::/0').Count -gt 0
  [PSCustomObject]@{ alias = $ad.Name; ipv4 = $v4; hasGateway = $gw } | ConvertTo-Json -Compress
}
"#;
    let mut cmd = tokio::process::Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        script,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true)
    .creation_flags(0x0800_0000);

    let out = tokio::time::timeout(Duration::from_secs(4), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    serde_json::from_str::<WinUsbAdapterJson>(trimmed).ok()
}

/// Discovers the iPhone USB Ethernet interface (`172.20.10.0/28`) and checks whether Windows
/// default internet routing is safely isolated from it.
pub async fn discover_iphone_usb() -> IphoneUsbInfo {
    let mut info = IphoneUsbInfo::default();
    let mut usb_iface_name: Option<String> = None;
    let mut usb_ipv6s: Vec<Ipv6Addr> = Vec::new();

    if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
        for (name, ip) in &ifaces {
            if let IpAddr::V4(v4) = ip {
                if is_iphone_usb_ipv4(*v4) && info.ipv4.is_none() {
                    info.ipv4 = Some(*v4);
                    usb_iface_name = Some(name.clone());
                }
            }
        }
        if let Some(target_name) = &usb_iface_name {
            for (name, ip) in &ifaces {
                if name == target_name {
                    if let IpAddr::V6(v6) = ip {
                        usb_ipv6s.push(*v6);
                    }
                }
            }
        }
    }

    let (v4_hijack, inet_v4) = probe_usb_internet_hijack();
    info.ipv4_hijacking_internet = v4_hijack;
    info.internet_ipv4 = inet_v4;
    info.ipv6_hijacking_internet = probe_usb_ipv6_hijack(&usb_ipv6s);

    #[cfg(target_os = "windows")]
    {
        if let Some(win) = query_windows_iphone_usb().await {
            if info.adapter_alias.is_none() {
                info.adapter_alias = win.alias;
            }
            if info.ipv4.is_none() {
                if let Some(raw_ip) = win.ipv4 {
                    if let Ok(v4) = raw_ip.parse::<Ipv4Addr>() {
                        if is_iphone_usb_ipv4(v4) {
                            info.ipv4 = Some(v4);
                        }
                    }
                }
            }
            info.has_default_gateway = win.has_gateway.unwrap_or(false);
        } else if info.ipv4.is_some() {
            // If adapter was detected by IPv4 but PowerShell couldn't verify routes, treat as unprotected.
            info.has_default_gateway = true;
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        if info.ipv4.is_some() {
            info.adapter_alias = usb_iface_name;
            info.has_default_gateway = info.ipv4_hijacking_internet || info.ipv6_hijacking_internet;
        }
    }

    info
}

#[cfg(target_os = "windows")]
async fn run_elevated_powershell(tag: &str, script_body: &str) -> Result<()> {
    let pid = std::process::id();
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let temp_dir = std::env::temp_dir();
    let ps1_path = temp_dir.join(format!("pulsyx-{tag}-{pid}-{ts}.ps1"));
    let out_path = temp_dir.join(format!("pulsyx-{tag}-{pid}-{ts}.out"));

    let out_str = out_path.to_string_lossy().replace('\'', "''");
    let full_script = format!(
        "$ErrorActionPreference = 'Stop'\r\ntry {{\r\n{script_body}\r\n  Set-Content -Path '{out_str}' -Value 'OK' -Encoding UTF8\r\n}} catch {{\r\n  Set-Content -Path '{out_str}' -Value ('ERR:' + $_.Exception.Message) -Encoding UTF8\r\n  exit 1\r\n}}\r\n"
    );
    std::fs::write(&ps1_path, full_script).context("failed to write temporary USB setup script")?;

    let ps1_arg = ps1_path.to_string_lossy().replace('\'', "''");
    let launcher = format!(
        "$p = Start-Process -FilePath 'powershell.exe' -Verb RunAs -WindowStyle Hidden -Wait -PassThru -ArgumentList @('-NoProfile','-ExecutionPolicy','Bypass','-File','{ps1_arg}'); exit $p.ExitCode"
    );

    let mut cmd = tokio::process::Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        &launcher,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true)
    .creation_flags(0x0800_0000);

    let exec_res = tokio::time::timeout(Duration::from_secs(60), cmd.output()).await;
    let out_content = std::fs::read_to_string(&out_path).ok();
    let _ = std::fs::remove_file(&ps1_path);
    let _ = std::fs::remove_file(&out_path);

    let output = exec_res
        .map_err(|_| anyhow!("Timed out waiting for Windows admin approval"))?
        .context("failed to launch elevated PowerShell")?;

    if let Some(res_text) = out_content {
        let trimmed = res_text.trim();
        if trimmed == "OK" {
            return Ok(());
        }
        if let Some(err_msg) = trimmed.strip_prefix("ERR:") {
            return Err(anyhow!("{}", err_msg.trim()));
        }
    }

    if !output.status.success() {
        return Err(anyhow!("Windows admin approval was cancelled or failed"));
    }
    Ok(())
}

/// Configures the Windows `Apple Mobile Device Ethernet` adapter for local-only USB audio:
/// static IPv4 (`172.20.10.x/28`) with no default gateway or DNS, IPv6 disabled, metric 9999,
/// and a scoped inbound TCP firewall rule for `172.20.10.0/28`.
pub async fn block_iphone_usb_internet(port: u16, preferred_ip: Option<Ipv4Addr>) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        let target_ip = preferred_ip
            .filter(|ip| is_iphone_usb_ipv4(*ip))
            .unwrap_or(Ipv4Addr::new(172, 20, 10, 5));
        let body = format!(
            r#"
  $ad = Get-NetAdapter | Where-Object {{ $_.InterfaceDescription -like '*Apple Mobile Device Ethernet*' -and $_.Status -ne 'Not Present' }} | Select-Object -First 1
  if (-not $ad) {{
    $ipObj = Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object {{ $_.IPAddress -like '172.20.10.*' }} | Select-Object -First 1
    if ($ipObj) {{ $ad = Get-NetAdapter -InterfaceIndex $ipObj.InterfaceIndex }}
  }}
  if (-not $ad) {{ throw 'iPhone USB adapter not found. Plug in your iPhone via USB and turn on Personal Hotspot.' }}
  $idx = $ad.ifIndex
  $alias = $ad.Name
  Disable-NetAdapterBinding -Name $alias -ComponentID ms_tcpip6 -ErrorAction SilentlyContinue
  Set-NetIPInterface -InterfaceIndex $idx -AddressFamily IPv4 -Dhcp Disabled -AutomaticMetric Disabled -InterfaceMetric 9999 -ErrorAction SilentlyContinue
  Get-NetRoute -InterfaceIndex $idx -DestinationPrefix '0.0.0.0/0','::/0' -ErrorAction SilentlyContinue | Remove-NetRoute -Confirm:$false -ErrorAction SilentlyContinue
  Get-NetIPAddress -InterfaceIndex $idx -AddressFamily IPv4 -ErrorAction SilentlyContinue | Remove-NetIPAddress -Confirm:$false -ErrorAction SilentlyContinue
  New-NetIPAddress -InterfaceIndex $idx -IPAddress '{target_ip}' -PrefixLength 28 -ErrorAction Stop | Out-Null
  Set-DnsClientServerAddress -InterfaceIndex $idx -ResetServerAddresses -ErrorAction SilentlyContinue
  Get-NetFirewallRule -DisplayName 'Pulsyx iPhone USB' -ErrorAction SilentlyContinue | Remove-NetFirewallRule -ErrorAction SilentlyContinue
  New-NetFirewallRule -DisplayName 'Pulsyx iPhone USB' -Direction Inbound -Protocol TCP -LocalPort {port} -RemoteAddress 172.20.10.0/28 -Action Allow -ErrorAction SilentlyContinue | Out-Null
"#
        );
        run_elevated_powershell("usb-block", &body).await
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (port, preferred_ip);
        Err(anyhow!(
            "iPhone USB adapter configuration is only available on Windows"
        ))
    }
}

/// Restores DHCP, automatic metric, and IPv6 on the Windows `Apple Mobile Device Ethernet` adapter.
pub async fn reset_iphone_usb_adapter() -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        let body = r#"
  $ad = Get-NetAdapter | Where-Object { $_.InterfaceDescription -like '*Apple Mobile Device Ethernet*' -and $_.Status -ne 'Not Present' } | Select-Object -First 1
  if (-not $ad) {
    $ipObj = Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object { $_.IPAddress -like '172.20.10.*' } | Select-Object -First 1
    if ($ipObj) { $ad = Get-NetAdapter -InterfaceIndex $ipObj.InterfaceIndex }
  }
  if (-not $ad) { throw 'iPhone USB adapter not found.' }
  $idx = $ad.ifIndex
  $alias = $ad.Name
  Enable-NetAdapterBinding -Name $alias -ComponentID ms_tcpip6 -ErrorAction SilentlyContinue
  Get-NetIPAddress -InterfaceIndex $idx -AddressFamily IPv4 -ErrorAction SilentlyContinue | Remove-NetIPAddress -Confirm:$false -ErrorAction SilentlyContinue
  Set-NetIPInterface -InterfaceIndex $idx -AddressFamily IPv4 -Dhcp Enabled -AutomaticMetric Enabled -ErrorAction SilentlyContinue
  Set-DnsClientServerAddress -InterfaceIndex $idx -ResetServerAddresses -ErrorAction SilentlyContinue
  Get-NetFirewallRule -DisplayName 'Pulsyx iPhone USB' -ErrorAction SilentlyContinue | Remove-NetFirewallRule -ErrorAction SilentlyContinue
  Restart-NetAdapter -Name $alias -ErrorAction SilentlyContinue
"#;
        run_elevated_powershell("usb-reset", body).await
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err(anyhow!(
            "iPhone USB adapter reset is only available on Windows"
        ))
    }
}

fn probe_primary_lan_ipv4() -> Option<Ipv4Addr> {
    let sock = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    sock.connect((Ipv4Addr::new(1, 1, 1, 1), 53)).ok()?;
    match sock.local_addr().ok().map(|a| a.ip()) {
        Some(IpAddr::V4(v4)) if is_private_lan_ipv4(v4) => Some(v4),
        _ => None,
    }
}

#[cfg(target_os = "windows")]
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WinLanInfoJson {
    alias: Option<String>,
    is_wifi: Option<bool>,
    firewall_allowed: Option<bool>,
}

#[cfg(target_os = "windows")]
async fn query_windows_lan_info(target_ip: Option<Ipv4Addr>) -> Option<WinLanInfoJson> {
    let ip_str = target_ip.map(|ip| ip.to_string()).unwrap_or_default();
    let script = format!(
        r#"
$ErrorActionPreference = 'SilentlyContinue'
$targetIp = '{ip_str}'
$ad = $null
if ($targetIp) {{
  $ipObj = Get-NetIPAddress -AddressFamily IPv4 | Where-Object {{ $_.IPAddress -eq $targetIp }} | Select-Object -First 1
  if ($ipObj) {{ $ad = Get-NetAdapter -InterfaceIndex $ipObj.InterfaceIndex }}
}}
if (-not $ad) {{
  $ad = Get-NetAdapter | Where-Object {{ $_.Status -eq 'Up' -and ($_.PhysicalMediaType -eq 'Native 802.11' -or $_.Name -like '*Wi-Fi*' -or $_.Name -like '*Ethernet*') }} | Select-Object -First 1
}}
$tcpRule = Get-NetFirewallRule -DisplayName 'Pulsyx Local Wi-Fi (TCP)' -ErrorAction SilentlyContinue | Select-Object -First 1
$udpRule = Get-NetFirewallRule -DisplayName 'Pulsyx Local Wi-Fi (UDP)' -ErrorAction SilentlyContinue | Select-Object -First 1
$fwOk = [bool]($tcpRule -and $udpRule -and $tcpRule.Enabled -eq 'True' -and $udpRule.Enabled -eq 'True')
$isWifi = $false
$alias = $null
if ($ad) {{
  $alias = $ad.Name
  $isWifi = ($ad.PhysicalMediaType -eq 'Native 802.11') -or ($ad.Name -like '*Wi-Fi*') -or ($ad.InterfaceDescription -like '*Wi-Fi*' -or $ad.InterfaceDescription -like '*Wireless*' -or $ad.InterfaceDescription -like '*802.11*')
}}
[PSCustomObject]@{{ alias = $alias; isWifi = $isWifi; firewallAllowed = $fwOk }} | ConvertTo-Json -Compress
"#
    );
    let mut cmd = tokio::process::Command::new("powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        &script,
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true)
    .creation_flags(0x0800_0000);

    let out = tokio::time::timeout(Duration::from_secs(4), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    serde_json::from_str::<WinLanInfoJson>(trimmed).ok()
}

/// Discovers the PC's primary Wi-Fi / LAN IPv4 address (excluding virtual, Tailscale, and USB adapters)
/// and checks Private-network firewall rules on Windows.
pub async fn discover_lan(http_port: u16) -> LanInfo {
    let _ = http_port;
    let mut info = LanInfo::default();
    let primary_probe = probe_primary_lan_ipv4();
    if let Some(ip) = primary_probe {
        info.ipv4 = Some(ip);
        info.all_ipv4s.push(ip);
    }

    let mut fallback_alias: Option<String> = None;
    if let Ok(ifaces) = local_ip_address::list_afinet_netifas() {
        for (name, ip) in ifaces {
            if is_virtual_adapter_name(&name) {
                continue;
            }
            if let IpAddr::V4(v4) = ip {
                if !is_private_lan_ipv4(v4) {
                    continue;
                }
                if Some(v4) == primary_probe && fallback_alias.is_none() {
                    fallback_alias = Some(name.clone());
                }
                if !info.all_ipv4s.contains(&v4) {
                    info.all_ipv4s.push(v4);
                }
                if info.ipv4.is_none() {
                    info.ipv4 = Some(v4);
                    fallback_alias = Some(name);
                }
            }
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(win) = query_windows_lan_info(info.ipv4).await {
            info.adapter_alias = win.alias.or(fallback_alias);
            info.is_wifi = win.is_wifi.unwrap_or(false);
            info.firewall_allowed = win.firewall_allowed;
        } else {
            info.adapter_alias = fallback_alias;
        }
    }

    #[cfg(not(target_os = "windows"))]
    {
        info.adapter_alias = fallback_alias.clone();
        if let Some(alias) = fallback_alias {
            let lower = alias.to_ascii_lowercase();
            info.is_wifi = lower.starts_with("wl") || lower.contains("wifi") || lower.contains("wlan");
        }
    }

    info
}

/// Adds scoped Private-network LocalSubnet inbound firewall rules for Pulsyx HTTP, HTTPS, and WebRTC UDP.
pub async fn allow_wifi_firewall(http_port: u16) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        let https_port = https_port_for(http_port);
        let exe_path = std::env::current_exe()
            .context("failed to determine current executable path")?;
        let exe_escaped = exe_path.to_string_lossy().replace('\'', "''");
        let port_list = if https_port != 0 && https_port != http_port {
            format!("{http_port},{https_port}")
        } else {
            http_port.to_string()
        };
        let body = format!(
            r#"
  Get-NetFirewallRule -DisplayName 'Pulsyx Local Wi-Fi (TCP)' -ErrorAction SilentlyContinue | Remove-NetFirewallRule -ErrorAction SilentlyContinue
  Get-NetFirewallRule -DisplayName 'Pulsyx Local Wi-Fi (UDP)' -ErrorAction SilentlyContinue | Remove-NetFirewallRule -ErrorAction SilentlyContinue
  New-NetFirewallRule -DisplayName 'Pulsyx Local Wi-Fi (TCP)' -Direction Inbound -Protocol TCP -LocalPort @({port_list}) -Profile Private -RemoteAddress LocalSubnet -Action Allow -ErrorAction Stop | Out-Null
  New-NetFirewallRule -DisplayName 'Pulsyx Local Wi-Fi (UDP)' -Direction Inbound -Protocol UDP -Program '{exe_escaped}' -Profile Private -RemoteAddress LocalSubnet -Action Allow -ErrorAction Stop | Out-Null
"#
        );
        run_elevated_powershell("wifi-fw", &body).await
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = http_port;
        Err(anyhow!(
            "Windows Firewall configuration is only available on Windows"
        ))
    }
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
    usb: &IphoneUsbInfo,
    lan: &LanInfo,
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
        "wifi" | "lan" | "local" => {
            if let Some(v4) = lan.ipv4 {
                let addr = SocketAddr::new(IpAddr::V4(v4), port);
                let mut urls = Vec::new();
                urls.push(format!("http://{v4}:{port}"));
                for &extra in &lan.all_ipv4s {
                    if extra != v4 {
                        urls.push(format!("http://{extra}:{port}"));
                    }
                }
                Ok((addr, urls, false))
            } else {
                let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port);
                let urls = vec![format!("http://127.0.0.1:{port}")];
                Ok((addr, urls, true))
            }
        }
        "usb" | "iphone-usb" => {
            if let Some(v4) = usb.ipv4 {
                let addr = SocketAddr::new(IpAddr::V4(v4), port);
                let urls = vec![format!("http://{v4}:{port}")];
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
            if let Some(v4) = lan.ipv4 {
                urls.push(format!("http://{v4}:{port}"));
            }
            if let Some(v4) = usb.ipv4 {
                urls.push(format!("http://{v4}:{port}"));
            }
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
        let no_usb = IphoneUsbInfo::default();
        let no_lan = LanInfo::default();
        let with_ts = TailscaleInfo {
            ipv4: Some(Ipv4Addr::new(100, 99, 10, 5)),
            ipv6: None,
            dns_name: Some("gaming-pc.tailnet.ts.net".into()),
        };
        let (addr, urls, fallback) =
            resolve_bind_addr("auto", 8765, &with_ts, &no_usb, &no_lan).unwrap();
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
        let (addr, urls, fallback) =
            resolve_bind_addr("auto", 8765, &without_ts, &no_usb, &no_lan).unwrap();
        assert_eq!(addr, "127.0.0.1:8765".parse::<SocketAddr>().unwrap());
        assert!(fallback);
        assert_eq!(urls, vec!["http://127.0.0.1:8765".to_string()]);
    }

    #[test]
    fn iphone_usb_detection_and_bind_resolution() {
        assert!(is_iphone_usb_ipv4(Ipv4Addr::new(172, 20, 10, 2)));
        assert!(is_iphone_usb_ipv4(Ipv4Addr::new(172, 20, 10, 5)));
        assert!(is_iphone_usb_ipv4(Ipv4Addr::new(172, 20, 10, 14)));
        assert!(!is_iphone_usb_ipv4(Ipv4Addr::new(172, 20, 10, 1)));
        assert!(!is_iphone_usb_ipv4(Ipv4Addr::new(172, 20, 10, 15)));
        assert!(!is_iphone_usb_ipv4(Ipv4Addr::new(192, 168, 1, 5)));

        let protected = IphoneUsbInfo {
            ipv4: Some(Ipv4Addr::new(172, 20, 10, 5)),
            adapter_alias: Some("Ethernet 3".into()),
            ipv4_hijacking_internet: false,
            ipv6_hijacking_internet: false,
            has_default_gateway: false,
            internet_ipv4: Some(Ipv4Addr::new(192, 168, 1, 20)),
        };
        assert!(protected.is_connected());
        assert!(protected.is_internet_protected());

        let unsafe_gw = IphoneUsbInfo {
            has_default_gateway: true,
            ..protected.clone()
        };
        assert!(!unsafe_gw.is_internet_protected());

        let ts = TailscaleInfo::default();
        let no_lan = LanInfo::default();
        let (addr, urls, fallback) =
            resolve_bind_addr("usb", 8765, &ts, &protected, &no_lan).unwrap();
        assert_eq!(addr, "172.20.10.5:8765".parse::<SocketAddr>().unwrap());
        assert!(!fallback);
        assert_eq!(urls, vec!["http://172.20.10.5:8765".to_string()]);

        let (fb_addr, _fb_urls, fb) =
            resolve_bind_addr("usb", 8765, &ts, &IphoneUsbInfo::default(), &no_lan).unwrap();
        assert_eq!(fb_addr, "127.0.0.1:8765".parse::<SocketAddr>().unwrap());
        assert!(fb);
    }

    #[test]
    fn lan_ipv4_filtering_and_wifi_bind_resolution() {
        assert!(is_private_lan_ipv4(Ipv4Addr::new(192, 168, 1, 42)));
        assert!(is_private_lan_ipv4(Ipv4Addr::new(10, 0, 0, 12)));
        assert!(is_private_lan_ipv4(Ipv4Addr::new(172, 16, 4, 8)));
        assert!(!is_private_lan_ipv4(Ipv4Addr::new(172, 20, 10, 5)));
        assert!(!is_private_lan_ipv4(Ipv4Addr::new(100, 99, 10, 5)));
        assert!(!is_private_lan_ipv4(Ipv4Addr::new(127, 0, 0, 1)));
        assert!(!is_private_lan_ipv4(Ipv4Addr::new(169, 254, 1, 1)));

        assert!(is_virtual_adapter_name("vEthernet (WSL)"));
        assert!(is_virtual_adapter_name("DockerNAT"));
        assert!(is_virtual_adapter_name("Tailscale Tunnel"));
        assert!(!is_virtual_adapter_name("Wi-Fi"));
        assert!(!is_virtual_adapter_name("Ethernet"));

        assert_eq!(https_port_for(8765), 8766);
        assert_eq!(https_port_for(0), 0);

        let lan = LanInfo {
            ipv4: Some(Ipv4Addr::new(192, 168, 1, 50)),
            all_ipv4s: vec![Ipv4Addr::new(192, 168, 1, 50)],
            adapter_alias: Some("Wi-Fi".into()),
            is_wifi: true,
            firewall_allowed: Some(true),
        };
        let ts = TailscaleInfo {
            ipv4: Some(Ipv4Addr::new(100, 99, 10, 5)),
            ipv6: None,
            dns_name: Some("gaming-pc.tailnet.ts.net".into()),
        };
        let (addr, urls, fallback) =
            resolve_bind_addr("wifi", 8765, &ts, &IphoneUsbInfo::default(), &lan).unwrap();
        assert_eq!(addr, "192.168.1.50:8765".parse::<SocketAddr>().unwrap());
        assert!(!fallback);
        assert_eq!(urls, vec!["http://192.168.1.50:8765".to_string()]);

        let (fb_addr, _, fb) = resolve_bind_addr(
            "wifi",
            8765,
            &ts,
            &IphoneUsbInfo::default(),
            &LanInfo::default(),
        )
        .unwrap();
        assert_eq!(fb_addr, "127.0.0.1:8765".parse::<SocketAddr>().unwrap());
        assert!(fb);

        let (_, all_urls, _) =
            resolve_bind_addr("all", 8765, &ts, &IphoneUsbInfo::default(), &lan).unwrap();
        assert!(all_urls.contains(&"http://192.168.1.50:8765".to_string()));
        assert!(all_urls.contains(&"http://100.99.10.5:8765".to_string()));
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
