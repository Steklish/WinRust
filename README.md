<div align="center">

<img src="assets/logo.svg" alt="WinRust Logo" width="84">

# WinRust · Graph Style Edition

**A native Windows 11 shell rebuilt in Rust — extended with organic liquid-ink metaballs, 45° Ben-Day halftone screentones, physics-driven controls, GPU procedural wallpapers, DXGI window displacement waves, and a custom terminal.**

[![Rust](https://img.shields.io/badge/built%20with-Rust%202024-9E7060?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org)
[![Windows](https://img.shields.io/badge/Windows-10%20%7C%2011%20x64-1C1718?style=for-the-badge&logo=windows&logoColor=ECE9E6)](https://github.com/Steklish/WinRust/tree/custom)
[![Branch](https://img.shields.io/badge/branch-custom-9E7060?style=for-the-badge&logo=github)](https://github.com/Steklish/WinRust/tree/custom)
[![License](https://img.shields.io/badge/license-MIT%20%7C%20Apache--2.0-3A3132?style=for-the-badge)](LICENSE-MIT)

[Overview](#highlights) · [Screenshots](#screenshots) · [Features](#features) · [Settings Guide](#grouped-settings) · [Build & Run](#build--run) · [Architecture](#repository-map) · [Credits](#credits)

</div>

<br>

<p align="center">
  <img src="docs/screenshots/custom/hero-desktop.png" alt="WinRust Graph Style Edition desktop showcase" width="100%">
</p>
<p align="center"><sub><b>Graph Style Edition</b> — Dynamic Island, Graph Search with fuzzy suggestions, physics-driven Graph Quick Settings, and seamless full-envelope floating Taskbar over procedural <code>cyber-bg</code> contours.</sub></p>

> [!NOTE]
> This is a heavily customized personal edition forked from **[The-Rustceeans/WinRust](https://github.com/The-Rustceeans/WinRust)** on the **`custom`** branch (`main` remains synced cleanly with upstream). All visual previews below are rendered using the exact SDF metaball, fluid warp, and 45° Ben-Day halftone formulas from the Rust source code — alongside a real live Windows 11 desktop capture.

---

## Highlights

| Pillar | What's new in this edition |
| :--- | :--- |
| **Graph Style UI System** | Unified organic liquid-ink aesthetic across **Search (`Win`)**, **Quick Settings (`Win+A`)**, **Taskbar**, and **Dynamic Island** — switch each individually between `Current` and `Graph` |
| **45° Ben-Day Screentones** | Outward alpha-dissolving halftone dot aprons rendered via per-pixel-alpha `UpdateLayeredWindow` canvases with zero rectangular clipping |
| **2D Physics & Constellation Links** | Quick Settings tile orbs drift organically, push each other away with Coulomb repulsion, ripple on click, brake on hover, and rewire random glowing links |
| **GPU Wallpaper & DXGI Overlay** | `cyber-bg` (`wgpu` / WGSL) procedural manga/cyberpunk scenes + D3D11/DXGI `IDXGIOutputDuplication` screen-wide displacement waves & pulses over live windows |
| **Native Terminal** | `winrust-term` — custom theme-aware Windows terminal with ConPTY, VT parser, syntax highlighting, and command suggestions |
| **Shell & Explorer Upgrades** | Fuzzy path autocomplete & typo correction in `rust-explorer`, Steam library indexing, metaball Multitasking View drag-to-desktop, and flicker-free software Acrylic |

---

## Screenshots

### Real Live Desktop Capture

<p align="center">
  <img src="docs/screenshots/custom/live-graph-search.jpg" alt="Live capture of Graph Search over cyber-bg procedural contour wallpaper" width="88%">
</p>
<p align="center"><sub><b>Live Windows 11 capture</b> — Graph Search start blob with dissolving 45° halftone dots over the procedural <code>cyber-bg</code> manga contour wallpaper, with the Dynamic Island at top.</sub></p>

### Graph Quick Settings (`Win+A`)

<p align="center">
  <img src="docs/screenshots/custom/graph-quick-settings.png" alt="Graph Quick Settings showcase with physics orbs, constellation links, sliders, and media strip" width="100%">
</p>
<p align="center"><sub><b>Graph Quick Settings</b> (<code>plugins/topbar/src/graph_quick.rs</code>) — sculpted metaball silhouette, 2D repulsion physics, evolving random links with traveling pulse dots, pulsing Wi-Fi connecting ring, sliders, output switcher, media player, battery, and gear button.</sub></p>

### Graph Search (`Win`)

<p align="center">
  <img src="docs/screenshots/custom/graph-search.png" alt="Graph Search start blob and active letter node graph with fuzzy suggestions" width="100%">
</p>
<p align="center"><sub><b>Graph Search</b> (<code>plugins/topbar/src/graph_search.rs</code>) — organic start blob with SDF lens and pulse rings (left), chained letter-node metaballs with glowing edges and typo-correcting suggestions card (right).</sub></p>

### Dynamic Island & Floating Taskbar

<p align="center">
  <img src="docs/screenshots/custom/graph-taskbar-island.png" alt="Graph-style Dynamic Island and seamless floating Taskbar dock" width="100%">
</p>
<p align="center"><sub><b>Graph Island & Taskbar</b> (<code>plugins/topbar/src/graph_edge.rs</code>) — smooth low-frequency dual-sine liquid-ink silhouettes with unclipped 45° halftone dissolve aprons. All buttons, icons, tray items, and clocks stay 100% stationary.</sub></p>

### `cyber-bg` Desktop Switch FX & Window Displacement

<p align="center">
  <img src="docs/screenshots/custom/cyber-bg-fx.png" alt="Five desktop switch FX modes including UV displacement wave" width="100%">
</p>
<p align="center"><sub><b>5 Desktop Switch FX modes</b> (<code>plugins/cyber-bg/src/screen_fx.hlsl</code> & <code>shader.wgsl</code>) — synced between the live wallpaper, Dynamic Island, and DXGI click-through window overlay.</sub></p>

---

## Features

### 1. Unified Graph Style (`Opt::GraphSearch`, `Opt::GraphQuick`, `Opt::GraphBar`, `Opt::GraphIsland`)
Every major shell surface can toggle independently between its classic appearance and the organic liquid-ink style while sharing one global control panel:
- **Graph Search** (`plugins/topbar/src/graph_search.rs`):
  - Typing grows a living metaball node graph; each character can follow a **fixed deterministic direction** or a **random screen-fitting direction**.
  - Start blob before typing with customizable size, center SDF icon (`Lens`, `Pulse`, `Reticle`, `Cursor`, `None`), pulse rings, and caption.
  - Extensive line styling: `Solid`, `Dashed`, `Dotted`, `Double`, `Wave`, `Tapered`, `Arrow`, `Flow`, custom line color picker, core mode (`Bright core`, `Pure color`, `Aura only`), thickness, glow radius, and growing tip spark.
  - Suggestions card anchored around the active tip with connector line, icon rings, screentone rim, fuzzy typo matching (`Tab` to accept), and **SteamLibrary** game discovery.
  - Triggers a crisp single **entry pulse wave** underneath the start blob via shared memory (`Local\winrust-graph-pulse`) through `cyber-bg`'s DXGI overlay.
  - Clicking the taskbar Start logo launches Graph Search directly when enabled.
- **Graph Quick Settings** (`plugins/topbar/src/graph_quick.rs`):
  - Opens **centered on the active monitor** with a `60 fps` elastic **liquid bloom** animation (`ease_out_back`), or anchored cleanly beneath the Dynamic Island when detached.
  - **2D physics simulation**: pairwise Coulomb repulsion pushes drifting orbs apart, soft home tethers keep the 3×3 grid readable, hover braking steadies the target orb while nudging neighbors away, and clicking emits a radial ripple (`pulse_from`).
  - **Evolving random constellation**: rewires random links every `1.8–4.0 s` with smooth fade transitions, weak spring coupling, and traveling pulse dots gliding across active-to-active edges.
  - **Fixed Wi-Fi radio state** (`quick::wifi_on()` + `fly::wifi_is_on()`): distinguishes `On`, `Connecting…` (with a live pulsing accent ring), `Not connected`, and `Off` — and correctly turns Wi-Fi off even before association completes.
  - Reuses 100% of `fly`'s backend: Brightness & Volume capsule sliders, Mute, Mixer (`SndVol.exe`), Audio Output switcher, Media controls, Night Light kelvin menu (right-click), Wi-Fi/BT submenus (`>` or right-click), Hotspot, Accessibility, Energy saver, Live captions, Project, VPN, and Battery.
- **Graph Taskbar** (`plugins/topbar/src/graph_edge.rs`, `paint.rs`, `placement.rs`):
  - Full-envelope organic metaball halo placed strictly **behind** `bar_hwnd` (`SetWindowPos(hw, bar_hwnd, ...)`).
  - Suppresses the taskbar's DWM border (`DWMWA_COLOR_NONE`) and top hairline so both docked bars and centered floating pills melt seamlessly into the matte ink core with zero gap and zero clipped dots.
  - Buttons, icons, tray items, and clocks stay **100% stationary**.
- **Graph Dynamic Island** (`plugins/topbar/src/island.rs`, `graph_edge.rs`):
  - Smooth dual-sine hanging liquid-ink silhouette with generous outer dissolve aprons (`pad_x`, `pad_bot`, flush top edge in notch mode).
  - All clock, desktop-label, equalizer, seek bar, and action buttons stay crisp and stationary on top of the matte ink core.
  - Emits a **frozen concentric pulse lens** (`Local\winrust-island-lens`) under the expanded island via `cyber-bg` until collapsed again; desktop-switch animation can be toggled off independently (`Opt::IslandNoDeskAnim`).

### 2. Shared 45° Ben-Day Halftone Screentone & Software Acrylic
- **`common/src/screentone.rs` & `plugins/topbar/src/screentone.rs`**:
  - Supports surface overlays (`Dots 45°`, `Contour Rings 45°`, `Gradient 45°`) and outward alpha `Dissolve` across taskbar, tabs, island, explorer, task manager, and settings.
  - Shared `GraphStBand` (Tight / Normal / Wide / Dramatic), `GraphStScale`, and `GraphStTint` controls sync across all Graph surfaces instantly.
- **`plugins/topbar/src/acrylic.rs`**:
  - Flicker-free software Acrylic & Blur engine eliminating DWM drop/flash glitches during virtual-desktop switches.

### 3. `cyber-bg` — Procedural GPU Wallpaper & DXGI Window FX
Located in [`plugins/cyber-bg`](plugins/cyber-bg):
- Built with **`wgpu` (DX12 / WGSL)** + procedural simulation shaders (`shader.wgsl`, `sim.wgsl`) with configurable presets, white-noise grunge, image-mask framing, manual color controls, slot saving, and vignette range.
- **Optimization & baking**: disables zero-value/off passes cleanly and bakes static layers when parameters finalize.
- **Live DXGI window-content FX** (`screen_fx.rs`, `screen_fx.hlsl`):
  - Click-through topmost D3D11 overlay using `IDXGIOutputDuplication` and `WDA_EXCLUDEFROMCAPTURE` (automatically skips exclusive fullscreen games).
  - 5 selectable switch animations: `0: Chevrons`, `1: Organic`, `2: Halftone`, `3: Glitch`, `4: Displace` (UV refraction wave).
  - Opacity scales from **0% to 100%** with `edge_bias` control keeping the center calm while distorting edges/corners more strongly.
  - **Dynamic Tab 8** in `cyber-bg` settings shows only controls relevant to the currently selected FX mode and persists settings atomically (syncing `swap_fx.anim_kind` with `topbar`).
  - Elevation-safe z-order helper (`keep_above_screenfx`) handles UIPI cleanly when `topbar` runs elevated and `cyber-bg` runs medium integrity.

### 4. Multitasking View, Virtual Desktops & Gestures
- **`plugins/topbar/src/switcher.rs`**:
  - Drag windows directly onto bottom workspace zones to move them between virtual desktops — rendered with a simplified organic **metaball merge blob** + global screentone + smooth hover pull toward the target desktop.
  - Switching virtual desktops while Multitasking View is open refreshes the grid automatically (`sw_refresh`) to show the new desktop's apps.
  - Workspace switch triggers synced animations on both the Dynamic Island (with smooth fade-in/out travel) and `cyber-bg`.
  - Raw Input Precision Touchpad gestures (3- and 4-finger swipes) trigger the same animations and multitasking actions.

### 5. `winrust-term` — Custom Themed Terminal
Located in [`plugins/winrust-term`](plugins/winrust-term):
- ConPTY backend (`pty.rs`), full VT parser (`vt.rs`), syntax highlighting (`highlight.rs`), command suggestions (`suggest.rs`), custom header, and theme-synced styling.

### 6. `rust-explorer`, `rust-settings`, `rtaskmgr-win32` & More
- **`rust-explorer`**: file/folder selection, layout & scale controls (`prefs.rs`), screentone accents synced to global theme, and keyboard-driven **fuzzy address bar autocomplete** with typo correction (`addr_complete.rs`).
- **`rust-settings` & `topbar` settings**: standalone tiles for system tweaks and cleaner grouped layout; global chained acrylic, corner radius, and color controls.
- **`rtaskmgr-win32`**: updated to follow the active WinRust theme and screentone accents.
- **`common/src/apps.rs`**: indexes games from `D:\SteamLibrary\` and adds Levenshtein/fuzzy typo suggestions in search.

---

## Grouped Settings

Bar Settings (`plugins/topbar/src/settings.rs`) is organized into **12 clean sections**:

| Section | Contents |
| :--- | :--- |
| **Graph Style** (`sec 9`) | Central hub: toggle **Search (`Win`)**, **Quick Settings (`Win+A`)**, **Taskbar**, and **Dynamic Island** between `Current` / `Graph`, preview buttons, shared **Liquid Ink & Halftone FX** (screentone toggle, band width, dot size, tint, fill style, opacity), and **Wave & Motion** (warp strength, speed, spring bounce). |
| **Graph Search** (`sec 10`) | Graph Search–specific settings: direction mode, edge length, node size & spread, letter case, font, tip highlight, start blob, edge pattern/color/thickness/glow, suggestions card placement/size/border, and backdrop dim. |
| **Dynamic Island** (`sec 5`) | Size, notch/organic ears, clock styles, stats, desktop-switch FX style, push-out lens toggle & strength, and fullscreen hiding. |
| **Theme & Colors / Saved Looks** | Global chained acrylic, corner radius, palette overrides, and saved presets. |
| **Position, Buttons, Windows, Gestures, Screenshots, Language, Reset** | All core taskbar, monitor, Raw Input gesture, screenshot, and localization controls. |

---

## Key Shortcuts

| Shortcut | Action |
| :--- | :--- |
| `Win` / Start logo | Open **Graph Search** (or Start menu when Classic is selected) |
| `Win + A` / Tray click | Open **Graph Quick Settings** (or Classic Quick Settings) |
| `Win + Tab` / 4-finger up | Open **Multitasking View** with drag-to-desktop metaball merge |
| `Ctrl + Win + Left/Right` | Switch virtual desktop (triggers synced Island + `cyber-bg` FX) |
| `Win + V` | Custom clipboard history menu |
| `Win + N` | Calendar & notifications flyout |
| `Esc` / click outside | Close Graph Search or Graph Quick Settings |
| `Tab` (in Graph Search) | Accept fuzzy typo suggestion |
| Right-click Night Light / Wi-Fi / BT | Open kelvin presets / submenus directly |

---

## Build & Run

**Prerequisites**: Windows 10/11 x64, Rust toolchain (`edition = "2024"`).

```powershell
# Clone the custom branch
git clone -b custom https://github.com/Steklish/WinRust.git
cd WinRust

# Build individual components (release profile uses LTO + strip)
cargo build --release -p topbar
cargo build --release -p cyber-bg
cargo build --release -p winrust-term
cargo build --release -p rust-explorer

# Run targeted unit tests (topbar full test run stalls after workarea::)
cargo test -p topbar -- graph_edge:: graph_quick:: graph_search:: quick:: settings:: screentone:: switcher:: --test-threads=1
cargo test -p cyber-bg
```

---

## Repository Map

```text
WinRust/
├── common/src/
│   ├── apps.rs            # App indexing + SteamLibrary + fuzzy typo matching
│   ├── screentone.rs      # Shared 45° Ben-Day halftone screentone helpers
│   └── style.rs           # Global theme palette, acrylic, and font tokens
├── plugins/
│   ├── topbar/src/
│   │   ├── graph_search.rs  # Organic node-graph Search overlay & shared math
│   │   ├── graph_quick.rs   # Physics-driven Graph Quick Settings overlay
│   │   ├── graph_edge.rs    # Full-envelope Graph Taskbar halo & Island frame
│   │   ├── island.rs        # Dynamic Island (clock, media, FX, lens pulse)
│   │   ├── island_morph.rs  # Organic detach morph animation
│   │   ├── switcher.rs      # Multitasking View + metaball drag-to-desktop
│   │   ├── acrylic.rs       # Flicker-free software Acrylic & Blur engine
│   │   ├── screentone.rs    # Taskbar/island screentone overlays & dissolve
│   │   ├── settings.rs      # 12-section grouped Bar Settings UI
│   │   ├── fly.rs           # Shared flyout & Quick Settings backend bridge
│   │   └── quick.rs         # WinRT radio (Wi-Fi/BT/Hotspot/VPN) & media
│   ├── cyber-bg/src/        # wgpu/WGSL procedural wallpaper + DXGI screen FX
│   ├── winrust-term/src/    # Custom ConPTY terminal + VT + syntax highlights
│   ├── rust-explorer/src/   # Explorer + selection + prefs + fuzzy path bar
│   ├── rust-settings/src/   # Global settings hub
│   └── rtaskmgr-win32/src/  # Theme-synced Task Manager
└── docs/screenshots/custom/ # README showcase images & live capture
```

---

## Credits

- Upstream project: **[The-Rustceeans/WinRust](https://github.com/The-Rustceeans/WinRust)** (MIT OR Apache-2.0).
- Custom Graph Style, `cyber-bg`, `winrust-term`, screentones, physics Quick Settings, and shell refinements maintained on **[Steklish/WinRust (`custom`)](https://github.com/Steklish/WinRust/tree/custom)**.

<details>
<summary><b>Regenerate or inspect license</b></summary>

Dual-licensed under **[MIT](LICENSE-MIT)** or **[Apache-2.0](LICENSE-APACHE)** at your option, matching upstream WinRust.

</details>
