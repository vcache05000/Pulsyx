# Pulsyx

Pulsyx streams whatever your Windows PC is playing to a phone, tablet, or laptop browser on your Tailscale network, so you can listen on another device without installing an app on it.

## Screenshots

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

1. **Install Tailscale** on your Windows PC and on the device you want to listen on (phone, tablet, laptop): [tailscale.com/download](https://tailscale.com/download). Sign in to the same account on both.
2. **Turn on HTTPS for your tailnet.** In the [Tailscale admin console → DNS](https://login.tailscale.com/admin/dns), enable **MagicDNS** and **HTTPS Certificates**. You only do this once. If you skip it, Pulsyx still works over plain HTTP via **WSTCP**, though Opus and **PulsyxUDP** (WebRTC UDP) require HTTPS.
3. **Download `pulsyx.exe`** from the Releases page. It's a single file with nothing to install. If Windows SmartScreen warns about an unrecognized app, click **More info → Run anyway** (the binary isn't code-signed).
4. **Run `pulsyx.exe`.** It starts streaming your PC's audio right away and shows a QR code. The first run can take up to 30 seconds while Tailscale issues an HTTPS certificate.
5. **On your phone, scan the QR code** with the camera (or open the link shown under it), then tap **Listen**.

Play something on the PC and you should hear it on the phone, including with the screen locked. To pick a different output device, or to stop or restart the stream, use **Preferences** and the **Stop Stream** button in the PC app.

## Listening profiles

On the web player, the **Listening Profile** buttons configure codec, channels, and adaptive buffer targets together. In **Audio Settings**, you can choose **PulsyxUDP** or **WSTCP** transport and, when **Opus** is selected, customize 64–256 kbps bitrate, 10/20 ms framing, and RED packet loss protection:

| Profile | Codec | Channels | Buffer | Transport |
| --- | --- | --- | --- | --- |
| Studio (Lossless) | PCM16 | Stereo | Auto adaptive (40 ms min) | WSTCP |
| Balanced (Daily, default) | Opus 128 kbps · 10 ms (64–256 kbps selectable; ADPCM fallback) | Stereo | Auto adaptive (0 ms NetEQ min) | PulsyxUDP (auto WSTCP fallback) |
| Saver (Data saver) | Opus 64 kbps · 20 ms (ADPCM fallback) | Mono | Auto adaptive (100 ms min) | PulsyxUDP (auto WSTCP fallback) |

## Local development

You need Rust **1.88+** (the code uses `slice::as_chunks`). To build the Windows release binary, use the MSVC toolchain:

```powershell
cargo build --release   # -> target\release\pulsyx.exe, no DLLs or WebView2 runtime needed
```

Or cross-compile `pulsyx.exe` from Linux / the dev container via `cargo-xwin`:

```bash
./scripts/build_windows.sh   # -> dist/pulsyx.exe
```

Tests and checks:

```bash
cargo test
cargo clippy --all-targets -- -D warnings
cargo clippy --target x86_64-pc-windows-msvc -- -D warnings   # check the WASAPI code from Linux
cargo run -- --headless --test-tone --bind localhost --http-only
```

The GUI snapshot test (`tests/gui_visual.rs`) needs a Vulkan driver. On a headless Linux box, install `mesa-vulkan-drivers` and run it with `VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json cargo test`. `scripts/capture_ui.sh` regenerates the screenshots above.

## License

MIT — see [LICENSE](LICENSE).
