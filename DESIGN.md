---
name: "Pulsyx"
description: "Kyoto High-Craft Audio Utility — committed Obsidian Command Rail paired with hairline-ruled dark/light studio surfaces and Utility Vermilion live action."
colors:
  vermilion: "#c9331a"
  vermilion-hover: "#b22c15"
  vermilion-soft: "rgba(201, 51, 26, 0.18)"
  vermilion-fg: "#ff846b"
  obsidian-rail: "#141413"
  obsidian-rail-light: "#181816"
  obsidian-rail-surface: "#1e1e1c"
  obsidian-rail-hover: "#282825"
  obsidian-rail-border: "#2c2c28"
  obsidian-bg: "#0e0e0d"
  obsidian-surface: "#161614"
  obsidian-surface-elevated: "#1f1f1c"
  obsidian-border: "#2c2c28"
  obsidian-border-strong: "#3e3e38"
  washi-paper-bg: "#f2f0ea"
  washi-surface: "#f9f8f4"
  washi-surface-sunken: "#eae7df"
  washi-border: "#d4d0c5"
  washi-border-strong: "#b8b3a6"
  ink-primary-dark: "#f4f2ec"
  ink-muted-dark: "#b8b3a8"
  ink-subtle-dark: "#9e998e"
  ink-primary-light: "#161614"
  ink-muted-light: "#4a4842"
  ink-subtle-light: "#5c5951"
  pine-live: "#1f9d55"
  pine-live-light: "#15803d"
  amber-dtx: "#d97706"
  crimson-danger: "#dc2626"
typography:
  headline:
    fontFamily: '"Segoe UI Variable", "Segoe UI", -apple-system, BlinkMacSystemFont, system-ui, sans-serif'
    fontSize: "1.375rem"
    fontWeight: 700
    lineHeight: 1.2
    letterSpacing: "-0.025em"
  title:
    fontFamily: '"Segoe UI Variable", "Segoe UI", -apple-system, BlinkMacSystemFont, system-ui, sans-serif'
    fontSize: "1.0625rem"
    fontWeight: 700
    lineHeight: 1.3
    letterSpacing: "-0.02em"
  body:
    fontFamily: '"Segoe UI Variable", "Segoe UI", -apple-system, BlinkMacSystemFont, system-ui, sans-serif'
    fontSize: "0.875rem"
    fontWeight: 400
    lineHeight: 1.4
    letterSpacing: "0em"
  label:
    fontFamily: '"Segoe UI Variable", "Segoe UI", -apple-system, BlinkMacSystemFont, system-ui, sans-serif'
    fontSize: "0.75rem"
    fontWeight: 600
    lineHeight: 1.3
    letterSpacing: "0em"
  mono:
    fontFamily: 'ui-monospace, "Cascadia Mono", SFMono-Regular, Menlo, Consolas, monospace'
    fontSize: "0.8125rem"
    fontWeight: 600
    lineHeight: 1.35
    letterSpacing: "0em"
rounded:
  xs: "1px"
  sm: "3px"
  md: "4px"
  sheet-mobile: "10px 10px 0 0"
spacing:
  xs: "4px"
  sm: "8px"
  md: "12px"
  lg: "20px"
  xl: "28px"
components:
  button-primary:
    backgroundColor: "{colors.vermilion}"
    textColor: "#ffffff"
    typography: "{typography.title}"
    rounded: "{rounded.md}"
    padding: "0 22px"
    height: "50px"
  button-primary-active:
    backgroundColor: "{colors.ink-primary-dark}"
    textColor: "{colors.obsidian-rail}"
    typography: "{typography.title}"
    rounded: "{rounded.md}"
    padding: "0 22px"
    height: "50px"
  button-rail:
    backgroundColor: "{colors.obsidian-rail-surface}"
    textColor: "{colors.ink-primary-dark}"
    typography: "{typography.body}"
    rounded: "{rounded.md}"
    padding: "0 12px"
    height: "38px"
  button-profile:
    backgroundColor: "{colors.obsidian-bg}"
    textColor: "{colors.ink-muted-dark}"
    typography: "{typography.body}"
    rounded: "{rounded.md}"
    padding: "11px 10px"
  button-profile-active:
    backgroundColor: "{colors.obsidian-surface-elevated}"
    textColor: "{colors.ink-primary-dark}"
    typography: "{typography.body}"
    rounded: "{rounded.md}"
    padding: "11px 10px"
  input-pin:
    backgroundColor: "{colors.obsidian-bg}"
    textColor: "{colors.ink-primary-dark}"
    typography: "{typography.mono}"
    rounded: "{rounded.md}"
    padding: "0 12px"
    height: "50px"
    width: "132px"
  chip-status:
    backgroundColor: "{colors.obsidian-rail-surface}"
    textColor: "{colors.ink-muted-dark}"
    typography: "{typography.label}"
    rounded: "{rounded.sm}"
    padding: "4px 9px"
---

# Design System: Pulsyx

## Overview

**Creative North Star: "Kyoto High-Craft Audio Utility"**

Pulsyx is a dual-surface Tailscale audio utility spanning a zero-install Web Client (`web/`) and a native Windows PC Console (`src/gui.rs`). Its visual world pairs a permanently dark, matte **Obsidian Command Rail** with a hairline-ruled workspace that shifts cleanly between **Obsidian Lacquer** (nocturnal dark mode) and **Warm Architectural Paper** (daylight light mode). Depth comes from `1px` structural hairlines and subtle tonal stepping rather than drop shadows or frosted glass.

Every interaction is built for zero-hunt operation: verifying the active Windows audio device and Tailscale HTTPS lock at a glance, committing to playback with a single **Utility Vermilion** action block that reverses its full surface when live, and reading 4-second acoustic history alongside tabular-numeral telemetry. Functional text never drops below `12px` (`0.75rem`) on either surface.

**Key Characteristics:**
- **Committed Obsidian Command Rail**: Always-dark matte anchor (`#141413` dark / `#181816` light) on the left edge (`232px` desktop web, `188px` Windows PC), collapsing to a compact top strip under `860px` on web.
- **Hairline Architectural Grid**: `1px` structural borders (`#2c2c28` dark, `#d4d0c5` light) divide bands and telemetry cells with zero floating cards.
- **Utility Vermilion Dominance**: A single high-craft vermilion (`#c9331a`) reserved for the primary Listen/Start trigger, active focus markers, onset ticks, and peak meter clips.
- **Full-Surface Live Reversal**: Active playback flips the primary action button across its entire surface (`#f4f2ec` / `#141413` in dark; `#181816` / `#f7f6f2` in light) so live vs. idle state is unmistakable.
- **Nocturnal & Washi Dual Theme**: Low-glare warm obsidian in dark mode and warm washi paper in light mode, synced across Web and `eframe`/`egui` PC console.

## Colors

The palette is anchored by warm neutral ink and lacquer/paper surfaces, disciplined by a single Utility Vermilion accent and restrained semantic transport indicators.

### Primary
- **Utility Vermilion** (`#c9331a`, hover `#b22c15` dark / `#a82914` light): Primary Listen / Start Stream action block, active square dot indicators on navigation tabs and listening profiles, active fader fill, onset tick marks on the 4-second acoustic timeline, and `> 85%` peak meter clip.
- **Vermilion Soft & Foreground** (`rgba(201, 51, 26, 0.18)` / `#ff846b` dark; `#fbe7e3` / `#a62712` light): Active mute button fill, selected jitter-buffer chip, and inline monospace value pills.

### Neutral
- **Obsidian Command Rail** (`#141413` dark / `#181816` light, surface `#1e1e1c` / `#252521`, border `#2c2c28` / `#32322d`): Committed dark navigation and status rail across both themes.
- **Obsidian Lacquer Surfaces (Dark Mode)** (`#0e0e0d` canvas/signal band, `#161614` workspace surface, `#1f1f1c` elevated/active cell, `#2c2c28` hairline border, `#3e3e38` strong border): Nocturnal low-glare workspace layers.
- **Warm Architectural Paper Surfaces (Light Mode)** (`#f2f0ea` canvas/signal band, `#f9f8f4` workspace surface, `#eae7df` sunken/active cell, `#d4d0c5` hairline border, `#b8b3a6` strong border): Daylight washi-inspired workspace layers.
- **Warm Ink Hierarchy**: `#f4f2ec` primary, `#b8b3a8` muted, `#9e998e` subtle on dark; `#161614` primary, `#4a4842` muted, `#5c5951` subtle on light.

### Semantic Transport & Signal
- **Deep Pine (Live / Tailscale HTTPS)** (`#1f9d55` dark / `#15803d` light): Active broadcast/stream indicator dot, Tailscale HTTPS secure chip, and live acoustic timeline bars.
- **Amber-Ochre (DTX Silence / HTTP Fallback)** (`#d97706` dark / `#b45309` light): Silence suppression (DTX) bars on the acoustic timeline and plain-HTTP fallback banner.
- **Signal Crimson (Error / Drop)** (`#dc2626` dark / `#b91c1c` light): Transport error banner and error state dot.

### Named Rules
**The One-Accent Vermilion Rule.** Utility Vermilion (`#c9331a`) is reserved exclusively for the primary Listen/Start trigger, active selection dots, fader fill, and acoustic onset/clip markers. Never flood secondary buttons or background panels with vermilion.

**The Committed Obsidian Rail Rule.** The left Command Rail remains dark matte obsidian in both dark and light themes (`#141413` / `#181816`), anchoring the application shell while only the main workspace transitions to Warm Architectural Paper.

## Typography

**Display & UI Font:** `"Segoe UI Variable", "Segoe UI", -apple-system, BlinkMacSystemFont, system-ui, sans-serif` (native proportional in `egui` on Windows).
**Monospace Telemetry Font:** `ui-monospace, "Cascadia Mono", SFMono-Regular, Menlo, Consolas, monospace` (native monospace in `egui`).

**Character:** Zero external CDN fonts; relies on crisp native system UI sans paired with tabular-numeral monospace (`font-variant-numeric: tabular-nums`) so live latency, RTT, buffer, and bitrate readouts never jitter horizontally.

### Hierarchy
- **Headline** (`700`, `1.375rem` / `22px` desktop web, `1.1875rem` / `19px` mobile, `1.2` line-height, `-0.025em` tracking): Active Windows audio source title in the top action band.
- **Title** (`700`, `1.0625rem` / `17px`, `1.3` line-height, `-0.02em` tracking): Brand wordmark (`Pulsyx`), drawer header, and primary Listen/Stop action label (`1rem` / `16px`).
- **Body** (`400–600`, `0.8125rem–0.875rem` / `13px–14px`, `1.4` line-height): Navigation rail buttons, profile labels, route headers, and settings notes.
- **Label** (`600`, `0.75rem` / `12px`, `1.3` line-height): Transport chips, engine badges, telemetry field labels, and axis markers.
- **Mono** (`600`, `0.75rem–0.9375rem` / `12px–15px`, `tabular-nums`): Stream format metadata, volume readout, profile sub-specs, PIN input, and 6-column telemetry ledger values.

### Named Rules
**The 12px Functional Floor Rule.** No functional label, badge, telemetry caption, or axis tick on either Web or Windows PC may render smaller than `12px` (`0.75rem`).

**The Tabular Telemetry Rule.** Every live numeric readout (latency, RTT, buffer, bitrate, volume percentage, format sample rate) uses monospace with `tabular-nums` so numbers align cleanly and never shift layout during 30fps updates.

## Layout

- **Desktop Web (`>= 860px`)**: Two-column CSS Grid (`232px minmax(0, 1fr)`) spanning `100dvh`. The left `232px` Obsidian Command Rail stacks brand, transport/engine chips, and bottom-pinned Audio Settings + Theme toggle. The main workspace stacks full-bleed hairline-divided bands:
  1. **Action Band** (`24px 28px` padding): Source title + status pill on the left, optional PIN input (`132px`) + primary Listen/Stop button (`min-width: 196px`) on the right.
  2. **Signal Band** (`18px 28px` padding, `--bg` canvas): Route header + codec/buffer/link specs above the `164px`-tall 4-second 64-bar Acoustic Timeline (`74%` width) and instant stereo L/R peak columns (`26%` width).
  3. **Controls Band**: Asymmetric 2-column grid (`1fr` Volume Fader & horizontal L/R meters | `1.25fr` 3-column Listening Profile selector, `20px 28px` padding).
  4. **Telemetry Ledger Band**: Flat 6-column hairline grid (`Latency`, `RTT`, `Buffer`, `Bitrate`, `Drops`, `Listeners`, `16px 18px` cell padding).
- **Mobile Web (`< 860px`)**: Collapses to a single-column flex stack. The Command Rail becomes a compact `10px 14px` top bar (hiding `.engine-badge`, `.rail-note`, and `.rail-btn-label` to keep `34px x 34px` icon actions), Action Band stacks full-width with a `48px` full-width Listen button, Signal Band tightens to `116px` canvas height, and Telemetry Ledger reflows into a `3x2` hairline grid.
- **Windows PC Console (`src/gui.rs`)**: `780x500` default viewport (`700x460` minimum) with a `188px` left Obsidian Command Rail (`16px` inner margin) housing brand, Broadcasting/Offline chip, `Broadcast` / `Preferences` / `Logs` tabs, and bottom-pinned Theme toggle + `Start Stream` / `Stop Stream` CTA beside a `16px`-margined CentralPanel.

## Elevation & Depth

This system is **flat and hairline-divided** at rest. Depth is conveyed through `1px` structural borders (`#2c2c28` dark / `#d4d0c5` light) and controlled tonal stepping between canvas (`#0e0e0d` / `#f2f0ea`), workspace surface (`#161614` / `#f9f8f4`), and elevated active cells (`#1f1f1c` / `#eae7df`).

### Shadow Vocabulary
- **Drawer Overlay (Dark)** (`box-shadow: -8px 0 28px rgba(0, 0, 0, 0.45)`): Applied exclusively to the slide-over Audio Settings drawer (`max-width: 380px`).
- **Drawer Overlay (Light)** (`box-shadow: -8px 0 28px rgba(22, 22, 20, 0.14)`): Applied exclusively to the slide-over Audio Settings drawer in light mode.

### Named Rules
**The Flat-Workspace Rule.** Workspace bands, telemetry cells, profile tabs, and PC console panels carry zero `box-shadow` and zero backdrop blur. Only the modal Audio Settings drawer casts a directional shadow over its dimmed backdrop (`rgba(10, 10, 9, 0.62)`).

## Shapes

- **Crisp Architectural Corners (`4px`)**: Buttons, inputs, brand mark, segmented controls, and desktop drawers use a tight `4px` radius (`egui::CornerRadius::same(4)` on Windows PC).
- **Micro Indicators (`1px–3px`)**: Status pulse dots (`7px x 7px`), profile active dots (`6px x 6px`), meter tracks (`5px` tall), and fader thumbs (`12px x 22px`) use `1px–2px` radii; chips and badges use `3px`.
- **Mobile Bottom Sheet Exception**: Below `860px`, the Audio Settings drawer docks to the bottom edge with `10px 10px 0 0` top corners and a centered `36px x 4px` grab handle.

## Components

### Primary Listen / Start Action
Crisp, unmistakable commitment block with full-surface inverse state reversal when live.
- **Shape:** `4px` radius, `50px` height (`min-width: 196px` desktop web, `100%` mobile, `38px` height in PC rail).
- **Idle:** Utility Vermilion (`#c9331a`) fill, `#ffffff` bold text (`1rem` / `16px`), `1px` vermilion border; hovers to `#b22c15` (`#a82914` light).
- **Active (Live Reversal):** Flips full surface to `#f4f2ec` bg / `#141413` text (dark) or `#181816` bg / `#f7f6f2` text (light) with `1px` strong border and vermilion stop-square icon.
- **Focus:** `2px solid #c9331a` outline with `2px` offset.

### Command Rail Buttons & Tabs
Tactile dark-surface controls anchored inside the Obsidian Command Rail.
- **Shape:** `4px` radius, `38px` height (`34px` on mobile web / PC tabs).
- **Colors:** `#1e1e1c` fill, `#2c2c28` border, `#f5f3ee` text; hovers to `#282825`. PC active tab uses `#282825` fill with a `6px` vermilion square indicator dot.
- **Focus:** High-contrast `#f4f2ec` `2px` outline on the dark rail.

### Listening Profile Selector
3-column flat architectural selector (`Studio`, `Balanced`, `Saver`) with zero card shadows.
- **Shape:** `4px` radius, `11px 10px` padding, `1px` border.
- **Idle / Active:** `--bg` fill with `--fg-muted` text at rest; transitions to `--surface-2` with `--border-strong`, `--fg`, and a `6px` vermilion square dot when active.

### Volume Fader & Stereo Meters
Precision horizontal fader paired with dual `5px` L/R signal tracks.
- **Fader Track:** `4px` height, `1px` radius, linear fill from `--accent` up to `--val` then `--surface-3`.
- **Fader Thumb:** `12px x 22px` vertical architectural block (`2px` radius) in `--fg` with `--border-strong` border.
- **Meters:** `5px`-tall tracks with `1px` border and green-to-amber-to-vermilion signal gradient.

### Inputs & Segmented Controls
- **Stream PIN Input:** `132px` wide (`100%` mobile), `50px` high, `4px` radius, `--bg` fill, `--border-strong` stroke, centered monospace text with vermilion caret.
- **Segmented Controls & Preset Chips:** `4px` radius container (`3px` inner padding) with `3px` inner buttons; active preset chips use `--accent-soft` fill, `--accent` border, and `--accent-fg` monospace text.

### Status Chips & Live Pill
- **Transport & Engine Chips:** `3px` radius, `4px 9px` padding, `0.75rem` (`12px`) `600` weight. Secure Tailscale HTTPS uses Deep Pine tint (`rgba(31, 157, 85, 0.16)` / `#86efac`); HTTP fallback uses Amber-Ochre tint (`rgba(217, 119, 6, 0.16)` / `#fcd34d`).

## Do's and Don'ts

### Do:
- **Do** keep the Obsidian Command Rail dark (`#141413` / `#181816`) in both dark and light modes.
- **Do** use `1px` hairline borders (`#2c2c28` dark / `#d4d0c5` light) and `4px` corners for all workspace bands, controls, and PC panels.
- **Do** flip the Listen/Start button across its full surface on active playback (`--stop-bg` / `--stop-fg`) with a vermilion stop icon.
- **Do** enforce the `12px` (`0.75rem`) minimum text floor and `tabular-nums` monospace on all telemetry and format readouts.
- **Do** pair Web (`web/styles.css`) and Windows PC (`src/gui.rs`) color and radius tokens 1:1.

### Don't:
- **Don't** add `box-shadow`, glassmorphism (`backdrop-filter`), or floating rounded cards to workspace bands or telemetry cells.
- **Don't** use Utility Vermilion (`#c9331a`) on secondary buttons, backgrounds, or decorative borders—keep it exclusive to primary action, active dots, fader fill, and acoustic onset/clip markers.
- **Don't** render any label, badge, or axis tick below `12px`.
- **Don't** introduce external CDN fonts or icon font packages; use native system UI/monospace stacks and inline SVGs.
