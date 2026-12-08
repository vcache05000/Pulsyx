# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Everyday PC users streaming Windows system audio (games, videos, music, calls) to their phone, tablet, or secondary laptop over Tailscale without installing a native client app.

## Product Purpose

Let a Windows PC broadcast its system audio with low latency over a private Tailscale network to any mobile or desktop browser, with effortless pairing (QR code + URL) and reliable background/lock-screen playback.

## Positioning

A single standalone Windows executable (`pulsyx.exe`) paired with a zero-install web player that works out of the box over Tailscale HTTPS (`tailscale serve`), combining pure-Rust WASAPI loopback + Opus/PCM16/ADPCM streaming with native browser WebCodecs and `AudioWorklet` playback.

## Operating Context

- **Host**: Windows PC running the native `pulsyx.exe` desktop console (`eframe`/`egui` studio workspace) with four views (`Broadcast`, `Stats`, `Preferences`, `Logs`), WASAPI loopback capture, QR pairing, live client transport telemetry aggregated from connected browsers, device/network preferences, and one-click Tailscale HTTPS setup.
- **Client**: Mobile (iOS Safari, Android Chrome) or desktop web browser opening the Tailscale HTTPS (or HTTP fallback) URL, focused on listening controls, live acoustic signal, compact stream specs (`Format`, `Codec`, `Buffer`, `Frame`), and background/lock-screen playback via `MediaSession` and `MediaStreamAudioDestinationNode`, while reporting raw transport telemetry to the PC host's `Stats` view.

## Capabilities and Constraints

- **Zero-install web client**: Works directly in the browser with no app store install; supports `AudioWorklet` + WebCodecs Opus on HTTPS/localhost and automatic `AudioBufferSourceNode` fallback on plain HTTP.
- **Single standalone Windows binary**: Pure Rust (`pulsyx.exe`) with no external DLLs, C/FFI toolchains, or WebView2 runtime required.
- **Tailscale-first security & transport**: Auto-detects Tailscale IPv4/MagicDNS, defaults to Tailscale HTTPS (`tailscale serve`), and uses DTX silence suppression.
- **Host-side telemetry aggregation**: Connected web clients report live transport telemetry (latency, RTT, buffer, bitrate, drops) over WebSocket to the Windows host's `Stats` view alongside host audio/stream and network diagnostics.
- **Two surfaces in scope**: Both the embedded Web Client (`web/`) and the Windows PC App (`src/gui.rs`).

## Brand Commitments

- Name: **Pulsyx**
- Dual-surface consistency: Both the Windows host app and the web player share a cohesive visual language and dark/light theme support.

## Product Principles

- **Zero friction to listen**: Scan a QR code or open a link and tap Listen—no client app, no account, no PIN, and no setup wizard on the phone.
- **Low-latency clarity**: Surface connection status, audio signal, and compact audio specs cleanly on the web player while keeping detailed transport telemetry (latency, RTT, buffer, bitrate, drops) on the PC host's `Stats` view.
- **Battery and network respect**: Suppress silence (DTX), offer one-tap listening profiles (Studio, Balanced, Saver), and keep background playback reliable when the screen locks.
- **Private by default**: Bind to Tailscale rather than public LAN unless explicitly configured.
