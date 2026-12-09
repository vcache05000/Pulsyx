# Pulsyx

Stream your Windows PC's system audio to a phone, tablet, or laptop browser over **Local Wi-Fi / LAN**, **iPhone USB**, or **Tailscale**.

<table>
  <thead>
    <tr>
      <th width="72%">Windows</th>
      <th width="28%">Client</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td>
        <img src="screenshots/pc_broadcast.png" alt="Pulsyx Windows host app on the Broadcast view, with live levels and a pairing QR code" width="100%" />
      </td>
      <td>
        <img src="screenshots/web_mobile.PNG" alt="Pulsyx web player on a phone" width="100%" />
      </td>
    </tr>
  </tbody>
</table>

## Quick start

Download **`pulsyx.exe`** from **Releases** and run it. *(If Windows SmartScreen warns, click **More info → Run anyway**.)*

| Mode | Best for |
| --- | --- |
| **Local Wi-Fi / LAN** | Home router, no Tailscale needed |
| **iPhone USB** | Wired lossless, ultra-low latency |
| **Tailscale** | Shared, public, or insecure networks | 

### Local Wi-Fi / LAN

1. Connect your PC (Ethernet or Wi-Fi) and your phone to the same router.
2. In Pulsyx, go to **Preferences → Allowed Interfaces**, pick **Local Wi-Fi / LAN (HTTP + HTTPS)**, and click **Apply & Restart**.
3. If your phone can't load the page, click **Allow Firewall** once (adds a Private `LocalSubnet`-only rule).
4. **Local HTTPS (recommended - unlocks PulsyxUDP Rapid Audio):** click **HTTPS Cert**, scan the QR code in iPhone Safari to install the profile (**Settings → Profile Downloaded → Install**), then enable **Pulsyx Local CA** under **Settings → General → About → Certificate Trust Settings**, and open the `https://` link. *(One-time setup — the CA stays saved on your PC.)*
5. **Plain HTTP (skip cert):** pick the `http://` link in the URL dropdown, scan the QR code, and tap **Listen** (`WSTCP`, ADPCM/PCM16).

### iPhone USB

1. **Install Apple Devices (one-time):** open the **Microsoft Store** on Windows, search **Apple Devices** (by **Apple Inc.**), and click **Install**. *(Skip if you already have **iTunes** installed.)*
2. **Connect & trust:** plug your iPhone in via USB. If prompted **"Trust This Computer?"**, tap **Trust** and enter your passcode.
3. **Turn on Personal Hotspot:** on iPhone, go to **Settings → Personal Hotspot** and enable **Allow Others to Join**.
4. **Select USB mode:** in Pulsyx, go to **Preferences → Allowed Interfaces**, pick **iPhone USB (Wired · TCP)**, and click **Apply & Restart**.
5. **Block USB internet (one-time):** click **Block USB Internet** and approve Windows UAC so your PC stays strictly on Ethernet/Wi-Fi and never uses iPhone cellular data. *(Use **Reset USB Adapter** in Preferences anytime to restore normal USB tethering.)*
6. **Listen:** scan the QR code with your iPhone camera and tap **Listen** for lossless **PCM16** over the cable.

### Tailscale

1. Install **Tailscale** on your PC and phone ([tailscale.com/download](https://tailscale.com/download)) and sign in to the same account on both.
2. In the [Tailscale admin console → DNS](https://login.tailscale.com/admin/dns), enable **MagicDNS** and **HTTPS Certificates** once. *(Plain HTTP via **WSTCP** works without it; Opus and **PulsyxUDP** require HTTPS.)*
3. In Pulsyx, ensure **Preferences → Allowed Interfaces** is set to **Tailscale Only (Auto)**. *(First run can take up to 30s to issue a cert.)*
4. Scan the QR code on your phone and tap **Listen**.

> Audio keeps playing with your phone screen locked. Switch the captured Windows output in **Preferences → Playback Device** (supports Voicemeeter / virtual cables) and monitor latency or drops in **Stats**.

## Listening profiles

| Profile | Codec | Channels | Buffer | Transport |
| --- | --- | --- | --- | --- |
| **Studio** *(Lossless)* | PCM16 | Stereo | Auto adaptive (40 ms min · 25 ms on USB) | WSTCP |
| **Balanced** *(Default)* | Opus 128k · 10 ms *(ADPCM on HTTP)* | Stereo | Auto adaptive (0 ms NetEQ min) | PulsyxUDP *(WSTCP fallback)* |

Open **Audio Settings** on the web player to switch **PulsyxUDP / WSTCP** or tune Opus (64–256 kbps, 10/20 ms frames, RED loss protection). *iPhone USB uses **Studio** automatically.*

## Local development

Requires **Rust 1.88+**.

```powershell
# Windows native (MSVC) -> target\release\pulsyx.exe
cargo build --release
```

```bash
# Cross-compile Windows exe from Linux -> dist/pulsyx.exe
./scripts/build_windows.sh

# Tests & checks
cargo test
cargo clippy --all-targets -- -D warnings
cargo clippy --target x86_64-pc-windows-msvc -- -D warnings
cargo run -- --headless --test-tone --bind localhost --http-only
```

`tests/gui_visual.rs` needs a Vulkan driver. On headless Linux, install `mesa-vulkan-drivers` and run:

```bash
VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json cargo test
```

Run `scripts/capture_ui.sh` to regenerate the screenshots.

## License

MIT — see [LICENSE](LICENSE). Bundled Inter and JetBrains Mono fonts use SIL OFL 1.1 (`assets/fonts/OFL.txt`).
