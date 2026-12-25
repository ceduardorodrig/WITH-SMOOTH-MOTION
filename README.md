# WITH-SMOOTH-MOTION

[![Crates.io](https://img.shields.io/badge/crates.io-v0.2.0-orange)](https://github.com/ceduardorodrig/WITH-SMOOTH-MOTION)
[![License](https://img.shields.io/badge/license-GPL--3.0-blue)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-2024%20edition-informational)](https://www.rust-lang.org/)
[![Wayland](https://img.shields.io/badge/wayland-Hyprland%20%7C%20Umbriel-blueviolet)](https://hyprland.org)

An adaptive, lightweight Wayland direct scanout manager and process wrapper written in pure Rust for running games with **NVIDIA Smooth Motion** (`NVPRESENT_ENABLE_SMOOTH_MOTION=1` via `VK_LAYER_NV_present`).

---

## 🎯 The Problem

When running Linux gaming setups on Wayland compositors (such as **Hyprland** or **Umbriel**) paired with modern NVIDIA RTX graphics cards (RTX 40 / 50 series):

1. **Direct Scanout Bypass:** By default, compositors enable direct scanout (`render.direct_scanout = 2` on Hyprland, or per-output `direct_scanout` on Umbriel) when a fullscreen game starts, passing the KMS pageflip straight from the GPU to the display to minimize input latency.
2. **NVIDIA Smooth Motion Requirement:** NVIDIA's Vulkan Frame Interpolation layer (`VK_LAYER_NV_present`) **strictly requires compositor composition** to inject generated/interpolated frames into the presentation swapchain.
3. **The Collision:** When a game launches in fullscreen with direct scanout active, the presentation cadence collapses into an ABAB pacing loop, locking framerate to **half refresh rate** (e.g. 30 FPS on 60/72 Hz monitors) and causing severe input lag with minimal GPU utilization (~15%).
4. **The Flawed Workarounds:**
   - *Disabling direct scanout globally* in `hyprland.conf`: Ruins the latency benefits for the other 95% of games in your library.
   - *Running inside `gamescope`*: Introduces nested micro-compositor overhead and causes "elastic" frametime jitter when in-game VSync is disabled.

---

## ⚡ How `with-smooth-motion` Solves It

`with-smooth-motion` acts as an **adaptive compositor governor**:

```mermaid
flowchart TD
    A[Launch Game via with-smooth-motion] --> B[1. Records user default scanout & creates /tmp/with-smooth-motion.active]
    B --> C[2. Disables direct scanout via compositor IPC]
    C --> D[3. Spawns Child with NVPRESENT_ENABLE_SMOOTH_MOTION=1]
    D --> E[4. Background Watchdog: checks every 2s]
    E -->|Workspace switch or external reload alters scanout| F[Auto-reapplies disabled direct scanout]
    D --> G[Game Running: 100% Fluid Frame Generation]
    G --> H[Game Exits / Signal Received / Panic]
    H --> I[5. RAII ScanoutGuard: removes active flag & restores user default scanout]
```

- **Transparent Composition:** Detects the active Wayland compositor and disables direct scanout while the targeted game runs:
  - **Umbriel** (`UMBRIEL_SOCKET`): enumerates outputs via `umbriel outputs` and runs `umbriel config set output.<name>.direct_scanout false`.
  - **Hyprland** (`HYPRLAND_INSTANCE_SIGNATURE`): sets `hl.config({ render = { direct_scanout = 0 } })` via `hyprctl`.
- **Dynamic State Coordination:** Creates `/tmp/with-smooth-motion.active` with PID tracking. Allows compositor configs (such as `misc.lua`) to inspect session state so background events (e.g. wallpaper engine rotations or theme syncs) do not revert scanout mid-match.
- **Restores User Custom Default:** Reads and stores the user's pre-launch `render.direct_scanout` (Hyprland) or per-output `output.<name>.direct_scanout` (Umbriel) setting at startup, ensuring that whatever custom value you had beforehand is faithfully restored (or `umbriel config unset output.<name>.direct_scanout` if previously unset) upon game exit.
- **Dead-Man Switch & Anti-Zombie Guarantee:** Implements full RAII cleanup, a custom panic hook, and signal interception (`SIGINT`, `SIGTERM`, `SIGHUP`). In the event of unexpected termination, `/proc/<pid>` liveness validation prevents stale lockfile persistence.
- **Dual-Layer Redundant Watchdog:** An asynchronous watchdog thread polls compositor state every 2 seconds as a secondary line of defense, ensuring instantaneous re-application if external interventions occur.
- **Zero Overhead:** Native Wayland presentation via Proton (`winewayland.drv`) with no nested micro-compositors.
- **Compositor Agnostic Fallback:** If launched outside Hyprland or Umbriel (e.g. KDE Plasma or Sway), it sets the NVIDIA environment variables and launches without failing.

---

## 🛠️ Installation

### Build from source

Requires a standard Rust toolchain (MSRV: Rust 1.85+ / 2024 edition):

```bash
git clone https://github.com/ceduardorodrig/WITH-SMOOTH-MOTION.git
cd WITH-SMOOTH-MOTION
cargo build --release
sudo cp target/release/with-smooth-motion /usr/local/bin/with-smooth-motion
sudo chmod 755 /usr/local/bin/with-smooth-motion
sudo ln -sf /usr/local/bin/with-smooth-motion /usr/bin/with-smooth-motion
```

---

## 🎮 Steam Integration

### Standard Steam Game

In your Steam Game Properties → **Launch Options**:

```bash
PROTON_ENABLE_WAYLAND=1 /usr/local/bin/with-smooth-motion %command%
```

Or with CachyOS `game-performance` / power profile governor:

```bash
PROTON_ENABLE_WAYLAND=1 systemd-run --user --scope game-performance /usr/local/bin/with-smooth-motion %command%
```

### Modded Game with Custom Wrapper (e.g. Valheim via r2modman)

```bash
WINEDLLOVERRIDES="winhttp,version=n,b" PROTON_ENABLE_WAYLAND=1 systemd-run --user --scope game-performance /usr/local/bin/with-smooth-motion "/path/to/web_start_wrapper.sh" %command%
```

### In-Game Recommendations:
1. **In-game VSync:** **OFF** (prevents FIFO queue collisions with NVIDIA's present layer).
2. **In-game FPS Limiter:** **OFF / Unlimited**.
3. **Steam Overlay:** If experiencing assertion crashes when Alt-Tabbing on Wayland, toggle **Enable the Steam Overlay while in-game** to **OFF** in Steam game properties.

---

## 🔍 Telemetry & Logging

`with-smooth-motion` outputs real-time timestamped events to `/tmp/with-smooth-motion.log`:

```text
[1790145900] Starting command with Smooth Motion: [...]
[1790145900] render:direct_scanout set to 0
[1790145900] Child process started with PID 318079
[1790146860] Watchdog detected scanout reverted to 2. Re-applying 0...
[1790146860] render:direct_scanout set to 0
[1790147012] Child process finished with status: ExitStatus(0)
[1790147012] render:direct_scanout set to 2
[1790147012] ScanoutGuard drop: scanout restored to 2
```

---

## 📄 License

This project is licensed under the [GNU General Public License v3.0 (GPL-3.0)](LICENSE).

---

<div align="center">

### 🛡️ Human-in-the-Loop Agentic Engineering

Developed by [Carlos Eduardo Rodrigues](https://github.com/ceduardorodrig) with AI coding agents.
Every change is verified by the deterministic quality gate [StenioSentinel](https://github.com/ceduardorodrig/STENIO-SENTINEL).

</div>
