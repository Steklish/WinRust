//! Procedural scene configuration, 3 distinct presets, and atomic persistence for cyber-bg.
use std::{fs, path::PathBuf};

/// Settings for the full-screen desktop-switch progressive chevron FX in `cyber-bg`.
#[derive(Clone, Debug, PartialEq)]
pub struct SwapFxConfig {
    pub enabled: bool,      // master toggle
    pub opacity: u32,       // 0..=100 (%)
    pub duration_ms: u32,   // 250..=1500 (ms)
    pub scale: u32,         // 30..=140 (%) screen height coverage
    pub trails: u32,        // 0..=4 trailing thin chevrons
    pub style: u32,         // 0 Solid, 1 Screentone, 2 Outline, 3 Glow
    pub color_mode: u32,    // 0 Accent, 1 Foreground, 2 Secondary, 3 Blend
    pub thickness: u32,     // 20..=120 (%)
    pub invert_dir: bool,   // mirror left/right sweep direction
    pub anim_kind: u32,     // 0 Chevrons, 1 Organic Wave, 2 Screentone Wave, 3 Glitch Slice, 4 Displace Wave
    pub affect_windows: bool, // capture desktop via DXGI and displace/overlay open windows during swap
    pub disp_strength: u32, // 10..=200 (%) bend / tear strength for Displacement Wave & Glitch Slice
    pub edge_bias: u32,     // 0..=100 (%) 0 = uniform wave, 84 = calm center/strong edges, 100 = frozen center
}

impl Default for SwapFxConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            opacity: 42,
            duration_ms: 560,
            scale: 92,
            trails: 3,
            style: 0,
            color_mode: 0,
            thickness: 75,
            invert_dir: false,
            anim_kind: 0,
            affect_windows: false,
            disp_strength: 100,
            edge_bias: 84,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    // --- Identity / Preset ---
    pub preset: u32, // 0..4 procedural, 5..7 GPU sims, 8..9 image-media hybrid (SHRINE, SIGNAL)
    pub seed: u32,   // 1..=999

    // --- Media Image Layer (0 = Off, 1 = shrine.png, 2 = signal.png) ---
    pub media_slot: u32,     // 0 Off, 1 Shrine, 2 Signal
    pub media_opacity: u32,  // 0..=100 (%)
    pub media_blend: u32,    // 0 Under, 1 Framed, 2 Multiply, 3 Screen
    pub media_parallax: u32, // 0..=200 (%)

    // --- Tab 1: Scene & Frame (strict geometry + chunked erosion) ---
    pub frame_layout: u32,   // 0 Mono, 1 Split, 2 Aper, 3 Grid, 4 Open, 5 Band, 6 Poster, 7 Cross Slabs, 8 Offset Bars
    pub frame_scale: u32,    // 25..=100 (%)
    pub frame_thick: u32,    // 0..=100 (%)
    pub frame_chamfer: u32,  // 0..=100 (%)
    pub frame_offset_x: i32, // -40..=40 (%)
    pub frame_offset_y: i32, // -40..=40 (%)
    pub frame_erosion: u32,  // 0..=100 (%)  chunk/grunge bite on strict geometry
    pub chunk_size: u32,     // 8..=120 (px)
    pub grid_density: u32,   // 0..=100 (%)  hairline background/frame grid
    pub ticks_amount: u32,     // 0..=100 (%)  ruler ticks & mark opacity
    pub clip_mode: u32,        // 0 Hard Clip, 1 Soft Bleed, 2 Overflow, 3 XOR Invert, 4 Split Lens
    pub edge_softness: u32,    // 0..=100 (%)  GLOBAL consistent hard↔soft edge falloff for ALL primitives/marks
    pub corner_style: u32,     // 0 Off, 1 Cross, 2 Bracket, 3 Dot, 4 Target, 5 Index
    pub show_ticks: bool,      // side ruler ticks toggle
    pub show_border: bool,     // frame border outline toggle
    pub show_frame_fill: bool, // subtle frame interior tint toggle
    pub show_accent_mark: bool,// signature bar / seal / dot toggle
    // --- Custom Image Mask (Frame tab) ---
    pub mask_enabled: bool,
    pub mask_invert: bool,
    pub mask_mode: u32,        // 0 Multiply with frame, 1 Replace frame, 2 Cutout
    pub mask_nonce: u32,       // bumped whenever mask.png is loaded/cleared

    // --- Tab 2: Dynamic Strict Shapes (floating objects independent of frame) ---
    pub dyn_shape_type: u32,    // 0 Off, 1 Bars, 2 Rings, 3 Blocks, 4 Chevrons, 5 Mix
    pub dyn_shape_count: u32,   // 1..=10
    pub dyn_shape_size: u32,    // 20..=200 (%)
    pub dyn_shape_speed: u32,   // 0..=200 (%)
    pub dyn_shape_mode: u32,    // 0 Solid, 1 Outline, 2 XOR Invert, 3 Accent
    pub dyn_shape_rot: u32,     // 0..=200 (%)
    pub dyn_shape_thick: u32,   // 10..=100 (%)
    pub dyn_shape_opacity: u32, // 0..=100 (%)

    // --- Tab 3: Blobs & Noise ---
    pub sim_mode: u32,        // 0 Ink, 1 Contour, 2 Curl, 3 Meta, 4 Strata, 5 Gray-Scott RD, 6 Wave PDE, 7 Cyclic CA
    pub blob_scale: u32,      // 15..=200 (%) big-scale noise size (higher = larger blobs)
    pub blob_threshold: u32,  // 10..=90 (%)
    pub blob_softness: u32,   // 0..=100 (%)  0 = crisp ink cut, 100 = misty
    pub blob_warp: u32,       // 0..=200 (%)  domain warp amount
    pub blob_octaves: u32,    // 1..=5
    pub sim_speed: u32,       // 0..=200 (%)
    pub breath_amp: u32,      // 0..=100 (%)
    pub contour_density: u32, // 0..=100 (%)  isolines / topographic rings
    pub sort_bleed: u32,      // 0..=100 (%)  vertical pixel-sort streak bleed

    // --- Tab 4: GPU Sim Lab (real math controls for GS / Wave / CA) ---
    pub sim_substeps: u32,    // 1..=12 substeps per frame (GS/Wave)
    pub gs_feed: u32,         // 14..=70 (x0.001 = Gray-Scott f)
    pub gs_kill: u32,         // 45..=70 (x0.001 = Gray-Scott k)
    pub wave_damp: u32,       // 900..=998 (x0.001 damping)
    pub wave_drop: u32,       // 0..=100 (%) ambient drop frequency
    pub wave_refract: u32,    // 0..=200 (%) optical refraction strength
    pub ca_states: u32,       // 4..=16 Cyclic CA states
    pub ca_thresh: u32,       // 1..=4 Cyclic CA neighbor threshold
    pub ca_cadence: u32,      // 1..=12 frames per CA tick
    pub sim_reset_nonce: u32, // bumped by "Reseed Sim" button

    // --- Tab 3: Ink, Screentones & ASCII ---
    pub tone_style: u32,    // 0 Off, 1 Halftone 45°, 2 Crosshatch, 3 Line Screen, 4 Combined
    pub tone_scale: u32,    // 20..=200 (%)
    pub tone_strength: u32, // 0..=100 (%)
    pub ink_edge: u32,      // 0..=100 (%)  ink pooling / dry-brush edge outline
    pub ascii_mode: u32,    // 0 Off, 1 Inside Blobs, 2 Frame Cuts, 3 Edge Trace, 4 Full Grid
    pub ascii_cell: u32,    // 8..=40 (px)
    pub ascii_opacity: u32, // 0..=100 (%)
    pub glyph_set: u32,     // 0 Blocks, 1 Tech, 2 Katakana, 3 Dense Mono
    pub grunge_amount: u32, // 0..=100 (%)  paper fiber / grunge overlay
    pub grunge_scale: u32,  // 25..=200 (%)

    // --- Tab 4: Color & Optics ---
    pub bg_rgb: u32,           // 0xRRGGBB
    pub fg_rgb: u32,           // 0xRRGGBB  primary blob / ink
    pub accent_rgb: u32,       // 0xRRGGBB  highlight / rim / marks
    pub secondary_rgb: u32,    // 0xRRGGBB  screentone / glyphs / secondary
    pub frame_border_rgb: u32, // 0xRRGGBB  independent frame border outline
    pub frame_fill_rgb: u32,   // 0xRRGGBB  independent frame interior tint fill
    pub frame_fill_alpha: u32, // 0..=100 (%) opacity of frame interior tint
    pub marks_rgb: u32,        // 0xRRGGBB  independent corner marks & ruler ticks
    pub hue_shift: i32,      // -180..=180 (deg)
    pub saturation: u32,     // 0..=200 (%)
    pub contrast: u32,       // 50..=180 (%)
    pub exposure: u32,       // 50..=160 (%)
    pub invert: bool,        // invert dark/light polarity
    pub barrel_distort: i32, // -50..=50 (%) negative=pincushion, positive=barrel
    pub chroma_ab: u32,      // 0..=200 (%)
    pub vignette: u32,       // 0..=200 (%)
    pub scanlines: u32,      // 0..=100 (%)
    pub grain: u32,          // 0..=100 (%)
    pub glitch_freq: u32,    // 0..=100 (%)
    pub glitch_amount: u32,  // 0..=100 (%)
    pub glitch_block: u32,   // 8..=96 (px)
    pub bloom: u32,          // 0..=150 (%)

    // --- Tab 5: Live & Real-World Coupling ---
    pub parallax: u32,       // 0..=200 (%)
    pub cursor_force: i32,   // -100..=100 (%)  repel/attract blobs around cursor
    pub idle_drift: u32,     // 0..=100 (%)
    pub world_coupling: u32, // 0..=100 (%) master real-world signal weight
    pub cpu_bind: bool,      // CPU load → glitch energy & pulse
    pub ram_bind: bool,      // RAM usage → blob coverage/pressure
    pub solar_bind: bool,    // Local clock → circadian tint/drift phase
    pub battery_bind: bool,  // Battery % / AC → breathing rhythm
    pub show_hud: bool,      // Subtle corner telemetry glyph strip
    pub target_fps: u32,     // 30, 60, 120, 144
    pub pause_covered: bool, // 0% CPU/GPU behind fullscreen/maximized apps
    pub prefer_igpu: bool,   // keep GTX 1650 Ti asleep on desktop
    // --- Tab 8: Desktop Swap Chevron FX ---
    pub swap_fx: SwapFxConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self::monolith()
    }
}

impl Config {
    /// Preset 0: MONOLITH — Marathon × Acid Ink Brutalism
    /// Dark matte obsidian + bone + acid chartreuse-lime. Strict vertical monolith frame eroded by
    /// chunk noise, big-scale domain-warped ink blobs, 45° halftone midtones, vertical sort bleed.
    pub fn monolith() -> Self {
        Self {
            preset: 0,
            seed: 17,
            media_slot: 0,
            media_opacity: 85,
            media_blend: 0,
            media_parallax: 45,
            frame_layout: 0, // Monolith
            frame_scale: 78,
            frame_thick: 28,
            frame_chamfer: 30,
            frame_offset_x: 0,
            frame_offset_y: 0,
            frame_erosion: 32,
            chunk_size: 28,
            grid_density: 26,
            ticks_amount: 65,
            clip_mode: 0, // Hard Clip
            edge_softness: 0,
            corner_style: 2, // Bracket crop marks (crisp & modern!)
            show_ticks: true,
            show_border: true,
            show_frame_fill: true,
            show_accent_mark: true,
            dyn_shape_type: 5, // Mix
            dyn_shape_count: 3,
            dyn_shape_size: 85,
            dyn_shape_speed: 55,
            dyn_shape_mode: 1, // Outline
            dyn_shape_rot: 35,
            dyn_shape_thick: 32,
            dyn_shape_opacity: 42,
            sim_mode: 0,  // Ink Advect
            blob_scale: 158,
            blob_threshold: 52,
            blob_softness: 8,
            blob_warp: 82,
            blob_octaves: 3,
            sim_speed: 52,
            breath_amp: 30,
            contour_density: 22,
            sort_bleed: 42,
            sim_substeps: 6,
            gs_feed: 37,
            gs_kill: 60,
            wave_damp: 989,
            wave_drop: 55,
            wave_refract: 100,
            ca_states: 8,
            ca_thresh: 3,
            ca_cadence: 3,
            sim_reset_nonce: 0,
            tone_style: 1, // Halftone 45°
            tone_scale: 86,
            tone_strength: 66,
            ink_edge: 82,
            ascii_mode: 2, // Frame & Cuts
            ascii_cell: 18,
            ascii_opacity: 48,
            glyph_set: 1, // Tech
            grunge_amount: 32,
            grunge_scale: 95,
            bg_rgb: 0x0B0E0C,
            fg_rgb: 0x263226,
            accent_rgb: 0xB8EC4A,
            secondary_rgb: 0xDCE0D2,
            frame_border_rgb: 0x9FA599,
            frame_fill_rgb: 0x111612,
            frame_fill_alpha: 72,
            marks_rgb: 0x8A9084,
            hue_shift: 0,
            saturation: 105,
            contrast: 112,
            exposure: 102,
            invert: false,
            barrel_distort: 6,
            chroma_ab: 45,
            vignette: 42,
            scanlines: 12,
            grain: 34,
            glitch_freq: 28,
            glitch_amount: 40,
            glitch_block: 24,
            bloom: 58,
            parallax: 85,
            cursor_force: 42,
            idle_drift: 48,
            world_coupling: 65,
            cpu_bind: true,
            ram_bind: true,
            solar_bind: true,
            battery_bind: true,
            show_hud: false,
            target_fps: 60,
            pause_covered: true,
            prefer_igpu: true,
            swap_fx: SwapFxConfig::default(),
            mask_enabled: false,
            mask_invert: false,
            mask_mode: 0,
            mask_nonce: 0,
        }
    }

    /// Preset 1: SUMI — Manga Ink × Warm Washi Paper & Vermilion Seal
    /// Asymmetric manga editorial panels with clean white gutters, ridged topographic wave contours,
    /// crosshatch & Ben-Day screentones, dry-brush ink pooling, subtle katakana stamps & print shift.
    pub fn sumi() -> Self {
        Self {
            preset: 1,
            seed: 108,
            media_slot: 0,
            media_opacity: 85,
            media_blend: 0,
            media_parallax: 45,
            frame_layout: 1, // Split Panels
            frame_scale: 82,
            frame_thick: 38,
            frame_chamfer: 0,
            frame_offset_x: 0,
            frame_offset_y: 0,
            frame_erosion: 18,
            chunk_size: 18,
            grid_density: 12,
            ticks_amount: 48,
            clip_mode: 0, // Hard Clip
            edge_softness: 0,
            corner_style: 2, // Print crop brackets
            show_ticks: false,
            show_border: true,
            show_frame_fill: true,
            show_accent_mark: true,
            dyn_shape_type: 0, // Clean calm manga page
            dyn_shape_count: 2,
            dyn_shape_size: 80,
            dyn_shape_speed: 35,
            dyn_shape_mode: 2,
            dyn_shape_rot: 20,
            dyn_shape_thick: 30,
            dyn_shape_opacity: 40,
            sim_mode: 1,  // Contour Rings
            blob_scale: 165,
            blob_threshold: 58,
            blob_softness: 6,
            blob_warp: 70,
            blob_octaves: 3,
            sim_speed: 38,
            breath_amp: 24,
            contour_density: 62,
            sort_bleed: 8,
            sim_substeps: 6,
            gs_feed: 37,
            gs_kill: 60,
            wave_damp: 989,
            wave_drop: 55,
            wave_refract: 100,
            ca_states: 8,
            ca_thresh: 3,
            ca_cadence: 3,
            sim_reset_nonce: 0,
            tone_style: 4, // Combined halftone + crosshatch
            tone_scale: 80,
            tone_strength: 72,
            ink_edge: 88,
            ascii_mode: 1, // Inside Blobs
            ascii_cell: 24,
            ascii_opacity: 26,
            glyph_set: 2, // Katakana
            grunge_amount: 62,
            grunge_scale: 120,
            bg_rgb: 0xE7E1D3,
            fg_rgb: 0x161513,
            accent_rgb: 0xD63B2F,
            secondary_rgb: 0x585349,
            frame_border_rgb: 0x3D3A34,
            frame_fill_rgb: 0xC6C0B4,
            frame_fill_alpha: 72,
            marks_rgb: 0x585349,
            hue_shift: 0,
            saturation: 100,
            contrast: 108,
            exposure: 100,
            invert: false,
            barrel_distort: 2,
            chroma_ab: 32,
            vignette: 26,
            scanlines: 0,
            grain: 42,
            glitch_freq: 10,
            glitch_amount: 20,
            glitch_block: 36,
            bloom: 14,
            parallax: 70,
            cursor_force: -35,
            idle_drift: 38,
            world_coupling: 60,
            cpu_bind: true,
            ram_bind: true,
            solar_bind: true,
            battery_bind: true,
            show_hud: false,
            target_fps: 60,
            pause_covered: true,
            prefer_igpu: true,
            swap_fx: SwapFxConfig::default(),
            mask_enabled: false,
            mask_invert: false,
            mask_mode: 0,
            mask_nonce: 0,
        }
    }

    /// Preset 2: VECTOR — ASCII Terminal × Optical Aperture Simulation
    /// Deep blueprint slate-navy, phosphor cyan & amber telemetry. Chamfered circular aperture
    /// framing a real-time curl-flow ASCII density field, CRT scanlines, radial lens optics.
    pub fn vector() -> Self {
        Self {
            preset: 2,
            seed: 404,
            media_slot: 0,
            media_opacity: 85,
            media_blend: 0,
            media_parallax: 45,
            frame_layout: 2, // Aperture
            frame_scale: 74,
            frame_thick: 24,
            frame_chamfer: 45,
            frame_offset_x: 0,
            frame_offset_y: 0,
            frame_erosion: 24,
            chunk_size: 20,
            grid_density: 38,
            ticks_amount: 82,
            clip_mode: 0, // Hard Clip inside aperture
            edge_softness: 0,
            corner_style: 4, // Target reticles
            show_ticks: true,
            show_border: true,
            show_frame_fill: true,
            show_accent_mark: true,
            dyn_shape_type: 2, // Orbiting rings
            dyn_shape_count: 3,
            dyn_shape_size: 95,
            dyn_shape_speed: 65,
            dyn_shape_mode: 1, // Outline
            dyn_shape_rot: 60,
            dyn_shape_thick: 24,
            dyn_shape_opacity: 48,
            sim_mode: 2,  // Curl Flow
            blob_scale: 145,
            blob_threshold: 44,
            blob_softness: 32,
            blob_warp: 118,
            blob_octaves: 3,
            sim_speed: 74,
            breath_amp: 36,
            contour_density: 40,
            sort_bleed: 18,
            sim_substeps: 6,
            gs_feed: 37,
            gs_kill: 60,
            wave_damp: 989,
            wave_drop: 55,
            wave_refract: 100,
            ca_states: 8,
            ca_thresh: 3,
            ca_cadence: 3,
            sim_reset_nonce: 0,
            tone_style: 3, // Line Screen
            tone_scale: 105,
            tone_strength: 28,
            ink_edge: 45,
            ascii_mode: 4, // Full Grid (strictly gated by aperture!)
            ascii_cell: 16,
            ascii_opacity: 84,
            glyph_set: 3, // Dense Mono
            grunge_amount: 22,
            grunge_scale: 80,
            bg_rgb: 0x090E15,
            fg_rgb: 0x163244,
            accent_rgb: 0x2AF0D6,
            secondary_rgb: 0xFF7D36,
            frame_border_rgb: 0xAD623B,
            frame_fill_rgb: 0x0C151D,
            frame_fill_alpha: 72,
            marks_rgb: 0x9C4F28,
            hue_shift: 0,
            saturation: 112,
            contrast: 115,
            exposure: 104,
            invert: false,
            barrel_distort: 18,
            chroma_ab: 78,
            vignette: 56,
            scanlines: 42,
            grain: 28,
            glitch_freq: 36,
            glitch_amount: 46,
            glitch_block: 18,
            bloom: 82,
            parallax: 105,
            cursor_force: 64,
            idle_drift: 55,
            world_coupling: 80,
            cpu_bind: true,
            ram_bind: true,
            solar_bind: true,
            battery_bind: true,
            show_hud: true,
            target_fps: 60,
            pause_covered: true,
            prefer_igpu: true,
            swap_fx: SwapFxConfig::default(),
            mask_enabled: false,
            mask_invert: false,
            mask_mode: 0,
            mask_nonce: 0,
        }
    }

    /// Preset 3: STRATA — Moebius × Brutalist Survey Map (Wide Horizon Bands)
    /// Dusty twilight slate, warm sandstone/bone sediment layers, solar coral horizon line.
    /// Wide cinematic letterbox band flanked by slim offset survey strips & layered wave strata.
    pub fn strata() -> Self {
        Self {
            preset: 3,
            seed: 256,
            media_slot: 0,
            media_opacity: 85,
            media_blend: 0,
            media_parallax: 45,
            frame_layout: 5, // Strata Band
            frame_scale: 88,
            frame_thick: 24,
            frame_chamfer: 18,
            frame_offset_x: 0,
            frame_offset_y: 2,
            frame_erosion: 22,
            chunk_size: 24,
            grid_density: 22,
            ticks_amount: 76,
            clip_mode: 0, // Hard Clip
            edge_softness: 0,
            corner_style: 5, // Index L-blocks
            show_ticks: true,
            show_border: true,
            show_frame_fill: true,
            show_accent_mark: true,
            dyn_shape_type: 1, // Sleek bars
            dyn_shape_count: 3,
            dyn_shape_size: 90,
            dyn_shape_speed: 40,
            dyn_shape_mode: 1,
            dyn_shape_rot: 0,
            dyn_shape_thick: 24,
            dyn_shape_opacity: 42,
            sim_mode: 4,  // Strata Wave
            blob_scale: 138,
            blob_threshold: 48,
            blob_softness: 12,
            blob_warp: 95,
            blob_octaves: 4,
            sim_speed: 42,
            breath_amp: 28,
            contour_density: 68,
            sort_bleed: 16,
            sim_substeps: 6,
            gs_feed: 37,
            gs_kill: 60,
            wave_damp: 989,
            wave_drop: 55,
            wave_refract: 100,
            ca_states: 8,
            ca_thresh: 3,
            ca_cadence: 3,
            sim_reset_nonce: 0,
            tone_style: 2, // Crosshatch
            tone_scale: 88,
            tone_strength: 52,
            ink_edge: 72,
            ascii_mode: 3, // Edge Trace
            ascii_cell: 18,
            ascii_opacity: 44,
            glyph_set: 0, // Blocks
            grunge_amount: 46,
            grunge_scale: 115,
            bg_rgb: 0x161B23,
            fg_rgb: 0xDFD1B8,
            accent_rgb: 0xFF5D3A,
            secondary_rgb: 0x7BA3A8,
            frame_border_rgb: 0x9EB2AE,
            frame_fill_rgb: 0x36383B,
            frame_fill_alpha: 72,
            marks_rgb: 0x627D82,
            hue_shift: 0,
            saturation: 104,
            contrast: 108,
            exposure: 100,
            invert: false,
            barrel_distort: 4,
            chroma_ab: 36,
            vignette: 38,
            scanlines: 8,
            grain: 38,
            glitch_freq: 14,
            glitch_amount: 24,
            glitch_block: 32,
            bloom: 32,
            parallax: 82,
            cursor_force: 48,
            idle_drift: 44,
            world_coupling: 72,
            cpu_bind: true,
            ram_bind: true,
            solar_bind: true,
            battery_bind: true,
            show_hud: true,
            target_fps: 60,
            pause_covered: true,
            prefer_igpu: true,
            swap_fx: SwapFxConfig::default(),
            mask_enabled: false,
            mask_invert: false,
            mask_mode: 0,
            mask_nonce: 0,
        }
    }

    /// Preset 4: ORBIT — Swiss Poster × Cobalt Liquid Metaballs
    /// Gallery cobalt blue, crisp bone white liquid blobs, electric signal yellow rim & registration dot.
    /// Off-center poster circle paired with a tall index strip & golden-ratio hairline axes.
    pub fn orbit() -> Self {
        Self {
            preset: 4,
            seed: 77,
            media_slot: 0,
            media_opacity: 85,
            media_blend: 0,
            media_parallax: 45,
            frame_layout: 6, // Swiss Poster
            frame_scale: 80,
            frame_thick: 32,
            frame_chamfer: 0,
            frame_offset_x: 0,
            frame_offset_y: 0,
            frame_erosion: 14,
            chunk_size: 22,
            grid_density: 16,
            ticks_amount: 64,
            clip_mode: 0, // Hard Clip
            edge_softness: 0,
            corner_style: 3, // Minimal Swiss dots
            show_ticks: false,
            show_border: true,
            show_frame_fill: true,
            show_accent_mark: true,
            dyn_shape_type: 2, // Orbiting rings
            dyn_shape_count: 2,
            dyn_shape_size: 75,
            dyn_shape_speed: 48,
            dyn_shape_mode: 3, // Accent
            dyn_shape_rot: 45,
            dyn_shape_thick: 20,
            dyn_shape_opacity: 52,
            sim_mode: 3,  // Metaball Drift
            blob_scale: 112,
            blob_threshold: 64,
            blob_softness: 4,
            blob_warp: 55,
            blob_octaves: 2,
            sim_speed: 52,
            breath_amp: 24,
            contour_density: 32,
            sort_bleed: 6,
            sim_substeps: 6,
            gs_feed: 37,
            gs_kill: 60,
            wave_damp: 989,
            wave_drop: 55,
            wave_refract: 100,
            ca_states: 8,
            ca_thresh: 3,
            ca_cadence: 3,
            sim_reset_nonce: 0,
            tone_style: 3, // Line Screen
            tone_scale: 115,
            tone_strength: 42,
            ink_edge: 88,
            ascii_mode: 2, // Frame & Cuts
            ascii_cell: 18,
            ascii_opacity: 44,
            glyph_set: 2, // Katakana
            grunge_amount: 26,
            grunge_scale: 105,
            bg_rgb: 0x0E2448,
            fg_rgb: 0xDCE3EC,
            accent_rgb: 0xF4D03F,
            secondary_rgb: 0x8AA6CC,
            frame_border_rgb: 0xA8BCD7,
            frame_fill_rgb: 0x2F4262,
            frame_fill_alpha: 72,
            marks_rgb: 0x6A84AA,
            hue_shift: 0,
            saturation: 104,
            contrast: 108,
            exposure: 95,
            invert: false,
            barrel_distort: 2,
            chroma_ab: 30,
            vignette: 30,
            scanlines: 0,
            grain: 28,
            glitch_freq: 8,
            glitch_amount: 16,
            glitch_block: 42,
            bloom: 6,
            parallax: 90,
            cursor_force: -52,
            idle_drift: 50,
            world_coupling: 65,
            cpu_bind: true,
            ram_bind: true,
            solar_bind: true,
            battery_bind: true,
            show_hud: false,
            target_fps: 60,
            pause_covered: true,
            prefer_igpu: true,
            swap_fx: SwapFxConfig::default(),
            mask_enabled: false,
            mask_invert: false,
            mask_mode: 0,
            mask_nonce: 0,
        }
    }

    /// Preset 5: REACTION — Real Gray-Scott Reaction-Diffusion (Ping-Pong Rgba16Float PDE)
    /// Organic Turing coral/labyrinth patterns intersecting strict brutalist cross-slabs with XOR polarity inversion.
    pub fn reaction() -> Self {
        Self {
            preset: 5,
            seed: 314,
            media_slot: 0,
            media_opacity: 85,
            media_blend: 0,
            media_parallax: 45,
            frame_layout: 7, // Cross Slabs
            frame_scale: 84,
            frame_thick: 20,
            frame_chamfer: 0,
            frame_offset_x: 0,
            frame_offset_y: 0,
            frame_erosion: 28,
            chunk_size: 26,
            grid_density: 18,
            ticks_amount: 60,
            clip_mode: 3, // XOR Invert (combined with geometry!)
            edge_softness: 0,
            corner_style: 2, // Crop brackets
            show_ticks: true,
            show_border: true,
            show_frame_fill: true,
            show_accent_mark: true,
            dyn_shape_type: 3, // Floating XOR blocks!
            dyn_shape_count: 3,
            dyn_shape_size: 70,
            dyn_shape_speed: 45,
            dyn_shape_mode: 2, // XOR Invert
            dyn_shape_rot: 30,
            dyn_shape_thick: 28,
            dyn_shape_opacity: 72,
            sim_mode: 5,  // Gray-Scott RD
            blob_scale: 120,
            blob_threshold: 36,
            blob_softness: 8,
            blob_warp: 80,
            blob_octaves: 3,
            sim_speed: 100,
            breath_amp: 18,
            contour_density: 42,
            sort_bleed: 8,
            sim_substeps: 6,
            gs_feed: 37,
            gs_kill: 60,
            wave_damp: 989,
            wave_drop: 55,
            wave_refract: 100,
            ca_states: 8,
            ca_thresh: 3,
            ca_cadence: 3,
            sim_reset_nonce: 0,
            tone_style: 1, // Halftone 45°
            tone_scale: 92,
            tone_strength: 54,
            ink_edge: 82,
            ascii_mode: 3, // Edge Trace
            ascii_cell: 16,
            ascii_opacity: 40,
            glyph_set: 1, // Tech
            grunge_amount: 32,
            grunge_scale: 110,
            bg_rgb: 0x111214,
            fg_rgb: 0xE8E4DA,
            accent_rgb: 0xFF4D2A,
            secondary_rgb: 0x6A757D,
            frame_border_rgb: 0x979DA1,
            frame_fill_rgb: 0x333333,
            frame_fill_alpha: 72,
            marks_rgb: 0x565E64,
            hue_shift: 0,
            saturation: 105,
            contrast: 112,
            exposure: 100,
            invert: false,
            barrel_distort: 2,
            chroma_ab: 36,
            vignette: 34,
            scanlines: 0,
            grain: 32,
            glitch_freq: 14,
            glitch_amount: 22,
            glitch_block: 28,
            bloom: 18,
            parallax: 75,
            cursor_force: 65,
            idle_drift: 40,
            world_coupling: 75,
            cpu_bind: true,
            ram_bind: true,
            solar_bind: true,
            battery_bind: true,
            show_hud: true,
            target_fps: 60,
            pause_covered: true,
            prefer_igpu: true,
            swap_fx: SwapFxConfig::default(),
            mask_enabled: false,
            mask_invert: false,
            mask_mode: 0,
            mask_nonce: 0,
        }
    }

    /// Preset 6: CAUSTICS — Real 2D Wave-Equation Ripple PDE + Optical Refraction
    /// Interfering water/glass waves driven by cursor, solar pulse & CPU load, refracting strict geometry beneath.
    pub fn caustics() -> Self {
        Self {
            preset: 6,
            seed: 512,
            media_slot: 0,
            media_opacity: 85,
            media_blend: 0,
            media_parallax: 45,
            frame_layout: 8, // Offset Bars
            frame_scale: 88,
            frame_thick: 24,
            frame_chamfer: 10,
            frame_offset_x: 0,
            frame_offset_y: 0,
            frame_erosion: 14,
            chunk_size: 20,
            grid_density: 46,
            ticks_amount: 70,
            clip_mode: 4, // Split Lens (refraction/inversion combine!)
            edge_softness: 0,
            corner_style: 0, // Off (pure glass aesthetic!)
            show_ticks: true,
            show_border: true,
            show_frame_fill: true,
            show_accent_mark: true,
            dyn_shape_type: 2, // Glass rings
            dyn_shape_count: 2,
            dyn_shape_size: 85,
            dyn_shape_speed: 35,
            dyn_shape_mode: 1,
            dyn_shape_rot: 25,
            dyn_shape_thick: 20,
            dyn_shape_opacity: 40,
            sim_mode: 6,  // Wave PDE
            blob_scale: 120,
            blob_threshold: 62,
            blob_softness: 32,
            blob_warp: 110,
            blob_octaves: 2,
            sim_speed: 95,
            breath_amp: 20,
            contour_density: 32,
            sort_bleed: 0,
            sim_substeps: 2,
            gs_feed: 37,
            gs_kill: 60,
            wave_damp: 989,
            wave_drop: 58,
            wave_refract: 110,
            ca_states: 8,
            ca_thresh: 3,
            ca_cadence: 3,
            sim_reset_nonce: 0,
            tone_style: 3, // Line Screen
            tone_scale: 110,
            tone_strength: 20,
            ink_edge: 45,
            ascii_mode: 0, // Off (clean glass optics!)
            ascii_cell: 16,
            ascii_opacity: 0,
            glyph_set: 0,
            grunge_amount: 18,
            grunge_scale: 95,
            bg_rgb: 0x071316,
            fg_rgb: 0x1A3942,
            accent_rgb: 0x3EF2B6,
            secondary_rgb: 0x3F7680,
            frame_border_rgb: 0x32626B,
            frame_fill_rgb: 0x0A1A1F,
            frame_fill_alpha: 72,
            marks_rgb: 0x34626A,
            hue_shift: 0,
            saturation: 112,
            contrast: 116,
            exposure: 96,
            invert: false,
            barrel_distort: 8,
            chroma_ab: 76,
            vignette: 44,
            scanlines: 8,
            grain: 22,
            glitch_freq: 6,
            glitch_amount: 14,
            glitch_block: 24,
            bloom: 36,
            parallax: 90,
            cursor_force: 80,
            idle_drift: 36,
            world_coupling: 80,
            cpu_bind: true,
            ram_bind: true,
            solar_bind: true,
            battery_bind: true,
            show_hud: false,
            target_fps: 60,
            pause_covered: true,
            prefer_igpu: true,
            swap_fx: SwapFxConfig::default(),
            mask_enabled: false,
            mask_invert: false,
            mask_mode: 0,
            mask_nonce: 0,
        }
    }

    /// Preset 7: AUTOMATA — Real 16-State Cyclic Cellular Automaton (Spiral Waves)
    /// Emergent self-organizing spiral waves combined with offset brutalist bars via XOR polarity slicing.
    pub fn automata() -> Self {
        Self {
            preset: 7,
            seed: 808,
            media_slot: 0,
            media_opacity: 85,
            media_blend: 0,
            media_parallax: 45,
            frame_layout: 8, // Offset Bars
            frame_scale: 82,
            frame_thick: 28,
            frame_chamfer: 0,
            frame_offset_x: 0,
            frame_offset_y: 0,
            frame_erosion: 32,
            chunk_size: 24,
            grid_density: 24,
            ticks_amount: 64,
            clip_mode: 3, // XOR Invert
            edge_softness: 0,
            corner_style: 5, // Index blocks
            show_ticks: true,
            show_border: true,
            show_frame_fill: true,
            show_accent_mark: true,
            dyn_shape_type: 4, // Chevrons
            dyn_shape_count: 4,
            dyn_shape_size: 72,
            dyn_shape_speed: 55,
            dyn_shape_mode: 2, // XOR
            dyn_shape_rot: 40,
            dyn_shape_thick: 28,
            dyn_shape_opacity: 68,
            sim_mode: 7,  // Cyclic CA
            blob_scale: 100,
            blob_threshold: 50,
            blob_softness: 6,
            blob_warp: 60,
            blob_octaves: 2,
            sim_speed: 85,
            breath_amp: 12,
            contour_density: 28,
            sort_bleed: 12,
            sim_substeps: 1,
            gs_feed: 37,
            gs_kill: 60,
            wave_damp: 989,
            wave_drop: 55,
            wave_refract: 100,
            ca_states: 8,
            ca_thresh: 3,
            ca_cadence: 3,
            sim_reset_nonce: 0,
            tone_style: 1, // Halftone 45°
            tone_scale: 84,
            tone_strength: 38,
            ink_edge: 64,
            ascii_mode: 1, // Inside Blobs (state → crisp blocks inside spirals!)
            ascii_cell: 16,
            ascii_opacity: 42,
            glyph_set: 0, // Blocks
            grunge_amount: 24,
            grunge_scale: 100,
            bg_rgb: 0x120E18,
            fg_rgb: 0x3A264A,
            accent_rgb: 0xE6397A,
            secondary_rgb: 0xD4A843,
            frame_border_rgb: 0x9F7B46,
            frame_fill_rgb: 0x181220,
            frame_fill_alpha: 72,
            marks_rgb: 0x9B7B35,
            hue_shift: 0,
            saturation: 108,
            contrast: 112,
            exposure: 100,
            invert: false,
            barrel_distort: 4,
            chroma_ab: 44,
            vignette: 38,
            scanlines: 18,
            grain: 30,
            glitch_freq: 18,
            glitch_amount: 28,
            glitch_block: 22,
            bloom: 32,
            parallax: 70,
            cursor_force: 75,
            idle_drift: 32,
            world_coupling: 75,
            cpu_bind: true,
            ram_bind: true,
            solar_bind: true,
            battery_bind: true,
            show_hud: false,
            target_fps: 60,
            pause_covered: true,
            prefer_igpu: true,
            swap_fx: SwapFxConfig::default(),
            mask_enabled: false,
            mask_invert: false,
            mask_mode: 0,
            mask_nonce: 0,
        }
    }

    /// Preset 8: SHRINE — Bespoke Manga-Ink Architecture Artwork × Subtle Contours & Crop Framing
    /// Uses generated `shrine.png` combined with delicate drifting ink wisps, outer print frame, white-noise paper grit & vermilion seal.
    pub fn shrine() -> Self {
        Self {
            preset: 8,
            seed: 121,
            media_slot: 1, // shrine.png
            media_opacity: 96,
            media_blend: 0, // Under (full atmospheric art canvas!)
            media_parallax: 50,
            frame_layout: 0, // Clean outer Monolith gallery frame around the shrine!
            frame_scale: 90,
            frame_thick: 14,
            frame_chamfer: 0,
            frame_offset_x: 0,
            frame_offset_y: 0,
            frame_erosion: 14,
            chunk_size: 22,
            grid_density: 0,
            ticks_amount: 46,
            clip_mode: 0, // Hard clip — crisp print framing without dimming the artwork!
            edge_softness: 0,
            corner_style: 2, // Print crop brackets
            show_ticks: false,
            show_border: true,
            show_frame_fill: false,
            show_accent_mark: true,
            dyn_shape_type: 1, // Delicate floating minimal bars
            dyn_shape_count: 2,
            dyn_shape_size: 62,
            dyn_shape_speed: 20,
            dyn_shape_mode: 1, // Outline
            dyn_shape_rot: 0,
            dyn_shape_thick: 14,
            dyn_shape_opacity: 22,
            sim_mode: 1, // Contour Rings (ultra-sparse subtle ink wisps)
            blob_scale: 168,
            blob_threshold: 86,
            blob_softness: 30,
            blob_warp: 45,
            blob_octaves: 2,
            sim_speed: 24,
            breath_amp: 16,
            contour_density: 12,
            sort_bleed: 4,
            sim_substeps: 2,
            gs_feed: 37,
            gs_kill: 60,
            wave_damp: 989,
            wave_drop: 40,
            wave_refract: 65,
            ca_states: 8,
            ca_thresh: 3,
            ca_cadence: 3,
            sim_reset_nonce: 0,
            tone_style: 1, // Subtle 45° halftone accent
            tone_scale: 112,
            tone_strength: 10,
            ink_edge: 16,
            ascii_mode: 2, // Tiny katakana glyphs only on eroded frame cuts
            ascii_cell: 20,
            ascii_opacity: 34,
            glyph_set: 2, // Katakana
            grunge_amount: 16,
            grunge_scale: 100,
            bg_rgb: 0xE8E2D6,
            fg_rgb: 0x171614,
            accent_rgb: 0xD63B2F,
            secondary_rgb: 0x5E5950,
            frame_border_rgb: 0x2C2924,
            frame_fill_rgb: 0xDCD5C7,
            frame_fill_alpha: 12,
            marks_rgb: 0x4A463E,
            hue_shift: 0,
            saturation: 102,
            contrast: 104,
            exposure: 100,
            invert: false,
            barrel_distort: 1,
            chroma_ab: 14,
            vignette: 16,
            scanlines: 0,
            grain: 14,
            glitch_freq: 4,
            glitch_amount: 8,
            glitch_block: 36,
            bloom: 6,
            parallax: 64,
            cursor_force: 22,
            idle_drift: 28,
            world_coupling: 48,
            cpu_bind: true,
            ram_bind: true,
            solar_bind: true,
            battery_bind: true,
            show_hud: false,
            target_fps: 60,
            pause_covered: true,
            prefer_igpu: true,
            swap_fx: SwapFxConfig::default(),
            mask_enabled: false,
            mask_invert: false,
            mask_mode: 0,
            mask_nonce: 0,
        }
    }

    /// Preset 9: SIGNAL — Bespoke Brutalist Sci-Fi Spire Artwork × Optical Telemetry & Offset Framing
    /// Uses generated `signal.png` combined with sleek offset bars, sparse edge cuts, subtle rings & CRT optics.
    pub fn signal() -> Self {
        Self {
            preset: 9,
            seed: 909,
            media_slot: 2, // signal.png
            media_opacity: 98,
            media_blend: 0, // Under (full moody obsidian canvas!)
            media_parallax: 60,
            frame_layout: 8, // Offset Bars framing the monolith cleanly in the center strip!
            frame_scale: 88,
            frame_thick: 14,
            frame_chamfer: 0,
            frame_offset_x: 0,
            frame_offset_y: 0,
            frame_erosion: 12,
            chunk_size: 24,
            grid_density: 6,
            ticks_amount: 58,
            clip_mode: 0, // Hard clip keeps the dark negative space pure & dramatic!
            edge_softness: 0,
            corner_style: 5, // Marathon index blocks
            show_ticks: true,
            show_border: true,
            show_frame_fill: false,
            show_accent_mark: true,
            dyn_shape_type: 2, // Sleek thin orbiting reticle rings
            dyn_shape_count: 2,
            dyn_shape_size: 84,
            dyn_shape_speed: 32,
            dyn_shape_mode: 1, // Outline
            dyn_shape_rot: 32,
            dyn_shape_thick: 14,
            dyn_shape_opacity: 30,
            sim_mode: 2, // Curl Flow (ultra-sparse quiet energy wisps)
            blob_scale: 175,
            blob_threshold: 82,
            blob_softness: 20,
            blob_warp: 65,
            blob_octaves: 2,
            sim_speed: 38,
            breath_amp: 18,
            contour_density: 10,
            sort_bleed: 8,
            sim_substeps: 2,
            gs_feed: 37,
            gs_kill: 60,
            wave_damp: 989,
            wave_drop: 50,
            wave_refract: 90,
            ca_states: 8,
            ca_thresh: 3,
            ca_cadence: 3,
            sim_reset_nonce: 0,
            tone_style: 3, // Very fine line screen
            tone_scale: 128,
            tone_strength: 6,
            ink_edge: 16,
            ascii_mode: 2, // Crisp tech glyphs strictly on frame cuts & borders!
            ascii_cell: 18,
            ascii_opacity: 42,
            glyph_set: 1, // Tech
            grunge_amount: 12,
            grunge_scale: 100,
            bg_rgb: 0x090C10,
            fg_rgb: 0x18222B,
            accent_rgb: 0x3CF0C5,
            secondary_rgb: 0x8BA5B2,
            frame_border_rgb: 0x4E727D,
            frame_fill_rgb: 0x0E161C,
            frame_fill_alpha: 14,
            marks_rgb: 0x4D6D76,
            hue_shift: 0,
            saturation: 104,
            contrast: 106,
            exposure: 102,
            invert: false,
            barrel_distort: 2,
            chroma_ab: 26,
            vignette: 26,
            scanlines: 10,
            grain: 14,
            glitch_freq: 10,
            glitch_amount: 14,
            glitch_block: 24,
            bloom: 22,
            parallax: 74,
            cursor_force: 36,
            idle_drift: 32,
            world_coupling: 64,
            cpu_bind: true,
            ram_bind: true,
            solar_bind: true,
            battery_bind: true,
            show_hud: true,
            target_fps: 60,
            pause_covered: true,
            prefer_igpu: true,
            swap_fx: SwapFxConfig::default(),
            mask_enabled: false,
            mask_invert: false,
            mask_mode: 0,
            mask_nonce: 0,
        }
    }

    pub fn from_preset(idx: u32) -> Self {
        match idx {
            1 => Self::sumi(),
            2 => Self::vector(),
            3 => Self::strata(),
            4 => Self::orbit(),
            5 => Self::reaction(),
            6 => Self::caustics(),
            7 => Self::automata(),
            8 => Self::shrine(),
            9 => Self::signal(),
            _ => Self::monolith(),
        }
    }

    pub fn preset_name(idx: u32) -> &'static str {
        match idx {
            1 => "02 · SUMI",
            2 => "03 · VECTOR",
            3 => "04 · STRATA",
            4 => "05 · ORBIT",
            5 => "06 · REACTION",
            6 => "07 · CAUSTICS",
            7 => "08 · AUTOMATA",
            8 => "09 · SHRINE",
            9 => "10 · SIGNAL",
            _ => "01 · MONOLITH",
        }
    }

    pub fn preset_sub(idx: u32) -> &'static str {
        match idx {
            1 => "Manga Ink · Panels",
            2 => "ASCII · Aperture · CRT",
            3 => "Bands · Dunes · Coral",
            4 => "Cobalt · Meta · Poster",
            5 => "Gray-Scott PDE · XOR",
            6 => "2D Wave PDE · Optics",
            7 => "Cyclic CA · Spirals",
            8 => "Art · Ink Shrine",
            9 => "Art · Sci-Fi Spire",
            _ => "Brutal · Halftone · Sort",
        }
    }

    pub fn preset_swatches(idx: u32) -> [u32; 4] {
        let c = Self::from_preset(idx);
        [c.bg_rgb, c.fg_rgb, c.accent_rgb, c.secondary_rgb]
    }

    pub fn to_text(&self) -> String {
        let b = u32::from;
        [
            format!("preset={}", self.preset),
            format!("seed={}", self.seed),
            format!("media_slot={}", self.media_slot),
            format!("media_opacity={}", self.media_opacity),
            format!("media_blend={}", self.media_blend),
            format!("media_parallax={}", self.media_parallax),
            format!("frame_layout={}", self.frame_layout),
            format!("frame_scale={}", self.frame_scale),
            format!("frame_thick={}", self.frame_thick),
            format!("frame_chamfer={}", self.frame_chamfer),
            format!("frame_offset_x={}", self.frame_offset_x),
            format!("frame_offset_y={}", self.frame_offset_y),
            format!("frame_erosion={}", self.frame_erosion),
            format!("chunk_size={}", self.chunk_size),
            format!("grid_density={}", self.grid_density),
            format!("ticks_amount={}", self.ticks_amount),
            format!("clip_mode={}", self.clip_mode),
            format!("edge_softness={}", self.edge_softness),
            format!("corner_style={}", self.corner_style),
            format!("show_ticks={}", b(self.show_ticks)),
            format!("show_border={}", b(self.show_border)),
            format!("show_frame_fill={}", b(self.show_frame_fill)),
            format!("show_accent_mark={}", b(self.show_accent_mark)),
            format!("dyn_shape_type={}", self.dyn_shape_type),
            format!("dyn_shape_count={}", self.dyn_shape_count),
            format!("dyn_shape_size={}", self.dyn_shape_size),
            format!("dyn_shape_speed={}", self.dyn_shape_speed),
            format!("dyn_shape_mode={}", self.dyn_shape_mode),
            format!("dyn_shape_rot={}", self.dyn_shape_rot),
            format!("dyn_shape_thick={}", self.dyn_shape_thick),
            format!("dyn_shape_opacity={}", self.dyn_shape_opacity),
            format!("sim_mode={}", self.sim_mode),
            format!("blob_scale={}", self.blob_scale),
            format!("blob_threshold={}", self.blob_threshold),
            format!("blob_softness={}", self.blob_softness),
            format!("blob_warp={}", self.blob_warp),
            format!("blob_octaves={}", self.blob_octaves),
            format!("sim_speed={}", self.sim_speed),
            format!("breath_amp={}", self.breath_amp),
            format!("contour_density={}", self.contour_density),
            format!("sort_bleed={}", self.sort_bleed),
            format!("sim_substeps={}", self.sim_substeps),
            format!("gs_feed={}", self.gs_feed),
            format!("gs_kill={}", self.gs_kill),
            format!("wave_damp={}", self.wave_damp),
            format!("wave_drop={}", self.wave_drop),
            format!("wave_refract={}", self.wave_refract),
            format!("ca_states={}", self.ca_states),
            format!("ca_thresh={}", self.ca_thresh),
            format!("ca_cadence={}", self.ca_cadence),
            format!("sim_reset_nonce={}", self.sim_reset_nonce),
            format!("tone_style={}", self.tone_style),
            format!("tone_scale={}", self.tone_scale),
            format!("tone_strength={}", self.tone_strength),
            format!("ink_edge={}", self.ink_edge),
            format!("ascii_mode={}", self.ascii_mode),
            format!("ascii_cell={}", self.ascii_cell),
            format!("ascii_opacity={}", self.ascii_opacity),
            format!("glyph_set={}", self.glyph_set),
            format!("grunge_amount={}", self.grunge_amount),
            format!("grunge_scale={}", self.grunge_scale),
            format!("bg_rgb={:06X}", self.bg_rgb & 0xFF_FFFF),
            format!("fg_rgb={:06X}", self.fg_rgb & 0xFF_FFFF),
            format!("accent_rgb={:06X}", self.accent_rgb & 0xFF_FFFF),
            format!("secondary_rgb={:06X}", self.secondary_rgb & 0xFF_FFFF),
            format!("frame_border_rgb={:06X}", self.frame_border_rgb & 0xFF_FFFF),
            format!("frame_fill_rgb={:06X}", self.frame_fill_rgb & 0xFF_FFFF),
            format!("frame_fill_alpha={}", self.frame_fill_alpha),
            format!("marks_rgb={:06X}", self.marks_rgb & 0xFF_FFFF),
            format!("hue_shift={}", self.hue_shift),
            format!("saturation={}", self.saturation),
            format!("contrast={}", self.contrast),
            format!("exposure={}", self.exposure),
            format!("invert={}", b(self.invert)),
            format!("barrel_distort={}", self.barrel_distort),
            format!("chroma_ab={}", self.chroma_ab),
            format!("vignette={}", self.vignette),
            format!("scanlines={}", self.scanlines),
            format!("grain={}", self.grain),
            format!("glitch_freq={}", self.glitch_freq),
            format!("glitch_amount={}", self.glitch_amount),
            format!("glitch_block={}", self.glitch_block),
            format!("bloom={}", self.bloom),
            format!("parallax={}", self.parallax),
            format!("cursor_force={}", self.cursor_force),
            format!("idle_drift={}", self.idle_drift),
            format!("world_coupling={}", self.world_coupling),
            format!("cpu_bind={}", b(self.cpu_bind)),
            format!("ram_bind={}", b(self.ram_bind)),
            format!("solar_bind={}", b(self.solar_bind)),
            format!("battery_bind={}", b(self.battery_bind)),
            format!("show_hud={}", b(self.show_hud)),
            format!("target_fps={}", self.target_fps),
            format!("pause_covered={}", b(self.pause_covered)),
            format!("prefer_igpu={}", b(self.prefer_igpu)),
            format!("swap_fx_enabled={}", b(self.swap_fx.enabled)),
            format!("swap_fx_opacity={}", self.swap_fx.opacity),
            format!("swap_fx_duration={}", self.swap_fx.duration_ms),
            format!("swap_fx_scale={}", self.swap_fx.scale),
            format!("swap_fx_trails={}", self.swap_fx.trails),
            format!("swap_fx_style={}", self.swap_fx.style),
            format!("swap_fx_color={}", self.swap_fx.color_mode),
            format!("swap_fx_thickness={}", self.swap_fx.thickness),
            format!("swap_fx_invert={}", b(self.swap_fx.invert_dir)),
            format!("swap_fx_anim={}", self.swap_fx.anim_kind),
            format!("swap_fx_windows={}", b(self.swap_fx.affect_windows)),
            format!("swap_fx_strength={}", self.swap_fx.disp_strength),
            format!("swap_fx_edge_bias={}", self.swap_fx.edge_bias),
            format!("mask_enabled={}", b(self.mask_enabled)),
            format!("mask_invert={}", b(self.mask_invert)),
            format!("mask_mode={}", self.mask_mode),
            format!("mask_nonce={}", self.mask_nonce),
        ]
        .join("\n")
            + "\n"
    }

    /// True when the scene uses real-world telemetry (CPU/RAM/battery/solar) or corner telemetry HUD.
    pub fn needs_world(&self) -> bool {
        self.show_hud
            || (self.world_coupling > 0
                && (self.cpu_bind || self.ram_bind || self.solar_bind || self.battery_bind))
    }

    /// True when cursor position affects parallax, magnetic force, or media parallax.
    pub fn needs_cursor(&self) -> bool {
        self.parallax > 0
            || self.cursor_force != 0
            || (self.media_slot > 0 && self.media_parallax > 0)
    }

    /// True when every animated/dynamic input is off or zero, so the entire wallpaper can be
    /// rendered once, baked to GPU + PNG, and presented with 0% CPU/GPU while idle.
    pub fn is_fully_static(&self) -> bool {
        let pde_active = self.sim_mode >= 5 && (self.sim_speed > 0 || self.wave_drop > 0 || self.cursor_force != 0);
        let dyn_moving = self.dyn_shape_type > 0 && self.dyn_shape_opacity > 0 && (self.dyn_shape_speed > 0 || self.dyn_shape_rot > 0);
        let glitch_active = self.glitch_amount > 0 && (self.glitch_freq > 0 || (self.world_coupling > 0 && self.cpu_bind));
        let grain_moving = self.grain > 0;
        let sim_moving = self.sim_mode < 5 && (self.sim_speed > 0 || self.breath_amp > 0);
        let world_moving = self.world_coupling > 0 && (self.cpu_bind || self.ram_bind || self.solar_bind || self.battery_bind);
        !pde_active
            && !dyn_moving
            && !glitch_active
            && !grain_moving
            && !sim_moving
            && !world_moving
            && !self.needs_cursor()
            && self.idle_drift == 0
            && !self.show_hud
    }

    pub fn parse(s: &str) -> Self {
        let mut c = Self::monolith();
        for line in s.trim_start_matches('\u{feff}').lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            let nu = || v.parse::<u32>().ok();
            let ni = || v.parse::<i32>().ok();
            let hx = || u32::from_str_radix(v.trim_start_matches('#').trim_start_matches("0x"), 16).ok();
            let fl = || v != "0" && !v.eq_ignore_ascii_case("false");
            match k {
                "preset" => if let Some(n) = nu() { c.preset = n.min(9) },
                "seed" => if let Some(n) = nu() { c.seed = n.clamp(1, 999) },
                "media_slot" => if let Some(n) = nu() { c.media_slot = n.min(2) },
                "media_opacity" => if let Some(n) = nu() { c.media_opacity = n.min(100) },
                "media_blend" => if let Some(n) = nu() { c.media_blend = n.min(3) },
                "media_parallax" => if let Some(n) = nu() { c.media_parallax = n.min(200) },
                "frame_layout" => if let Some(n) = nu() { c.frame_layout = n.min(8) },
                "frame_scale" => if let Some(n) = nu() { c.frame_scale = n.clamp(25, 100) },
                "frame_thick" => if let Some(n) = nu() { c.frame_thick = n.min(100) },
                "frame_chamfer" => if let Some(n) = nu() { c.frame_chamfer = n.min(100) },
                "frame_offset_x" => if let Some(n) = ni() { c.frame_offset_x = n.clamp(-40, 40) },
                "frame_offset_y" => if let Some(n) = ni() { c.frame_offset_y = n.clamp(-40, 40) },
                "frame_erosion" => if let Some(n) = nu() { c.frame_erosion = n.min(100) },
                "chunk_size" => if let Some(n) = nu() { c.chunk_size = n.clamp(8, 120) },
                "grid_density" => if let Some(n) = nu() { c.grid_density = n.min(100) },
                "ticks_amount" => if let Some(n) = nu() { c.ticks_amount = n.min(100) },
                "clip_mode" => if let Some(n) = nu() { c.clip_mode = n.min(4) },
                "edge_softness" => if let Some(n) = nu() { c.edge_softness = n.min(100) },
                "corner_style" => if let Some(n) = nu() { c.corner_style = n.min(5) },
                "show_ticks" => c.show_ticks = fl(),
                "show_border" => c.show_border = fl(),
                "show_frame_fill" => c.show_frame_fill = fl(),
                "show_accent_mark" => c.show_accent_mark = fl(),
                "dyn_shape_type" => if let Some(n) = nu() { c.dyn_shape_type = n.min(5) },
                "dyn_shape_count" => if let Some(n) = nu() { c.dyn_shape_count = n.clamp(1, 10) },
                "dyn_shape_size" => if let Some(n) = nu() { c.dyn_shape_size = n.clamp(20, 200) },
                "dyn_shape_speed" => if let Some(n) = nu() { c.dyn_shape_speed = n.min(200) },
                "dyn_shape_mode" => if let Some(n) = nu() { c.dyn_shape_mode = n.min(3) },
                "dyn_shape_rot" => if let Some(n) = nu() { c.dyn_shape_rot = n.min(200) },
                "dyn_shape_thick" => if let Some(n) = nu() { c.dyn_shape_thick = n.clamp(10, 100) },
                "dyn_shape_opacity" => if let Some(n) = nu() { c.dyn_shape_opacity = n.min(100) },
                "sim_mode" => if let Some(n) = nu() { c.sim_mode = n.min(7) },
                "blob_scale" => if let Some(n) = nu() { c.blob_scale = n.clamp(15, 200) },
                "blob_threshold" => if let Some(n) = nu() { c.blob_threshold = n.clamp(10, 90) },
                "blob_softness" => if let Some(n) = nu() { c.blob_softness = n.min(100) },
                "blob_warp" => if let Some(n) = nu() { c.blob_warp = n.min(200) },
                "blob_octaves" => if let Some(n) = nu() { c.blob_octaves = n.clamp(1, 5) },
                "sim_speed" => if let Some(n) = nu() { c.sim_speed = n.min(200) },
                "breath_amp" => if let Some(n) = nu() { c.breath_amp = n.min(100) },
                "contour_density" => if let Some(n) = nu() { c.contour_density = n.min(100) },
                "sort_bleed" => if let Some(n) = nu() { c.sort_bleed = n.min(100) },
                "sim_substeps" => if let Some(n) = nu() { c.sim_substeps = n.clamp(1, 12) },
                "gs_feed" => if let Some(n) = nu() { c.gs_feed = n.clamp(14, 70) },
                "gs_kill" => if let Some(n) = nu() { c.gs_kill = n.clamp(45, 70) },
                "wave_damp" => if let Some(n) = nu() { c.wave_damp = n.clamp(900, 998) },
                "wave_drop" => if let Some(n) = nu() { c.wave_drop = n.min(100) },
                "wave_refract" => if let Some(n) = nu() { c.wave_refract = n.min(200) },
                "ca_states" => if let Some(n) = nu() { c.ca_states = n.clamp(4, 16) },
                "ca_thresh" => if let Some(n) = nu() { c.ca_thresh = n.clamp(1, 4) },
                "ca_cadence" => if let Some(n) = nu() { c.ca_cadence = n.clamp(1, 12) },
                "sim_reset_nonce" => if let Some(n) = nu() { c.sim_reset_nonce = n },
                "tone_style" => if let Some(n) = nu() { c.tone_style = n.min(4) },
                "tone_scale" => if let Some(n) = nu() { c.tone_scale = n.clamp(20, 200) },
                "tone_strength" => if let Some(n) = nu() { c.tone_strength = n.min(100) },
                "ink_edge" => if let Some(n) = nu() { c.ink_edge = n.min(100) },
                "ascii_mode" => if let Some(n) = nu() { c.ascii_mode = n.min(4) },
                "ascii_cell" => if let Some(n) = nu() { c.ascii_cell = n.clamp(8, 40) },
                "ascii_opacity" => if let Some(n) = nu() { c.ascii_opacity = n.min(100) },
                "glyph_set" => if let Some(n) = nu() { c.glyph_set = n.min(3) },
                "grunge_amount" => if let Some(n) = nu() { c.grunge_amount = n.min(100) },
                "grunge_scale" => if let Some(n) = nu() { c.grunge_scale = n.clamp(25, 200) },
                "bg_rgb" => if let Some(n) = hx() { c.bg_rgb = n & 0xFF_FFFF },
                "fg_rgb" => if let Some(n) = hx() { c.fg_rgb = n & 0xFF_FFFF },
                "accent_rgb" => if let Some(n) = hx() { c.accent_rgb = n & 0xFF_FFFF },
                "secondary_rgb" => if let Some(n) = hx() { c.secondary_rgb = n & 0xFF_FFFF },
                "frame_border_rgb" => if let Some(n) = hx() { c.frame_border_rgb = n & 0xFF_FFFF },
                "frame_fill_rgb" => if let Some(n) = hx() { c.frame_fill_rgb = n & 0xFF_FFFF },
                "frame_fill_alpha" => if let Some(n) = nu() { c.frame_fill_alpha = n.min(100) },
                "marks_rgb" => if let Some(n) = hx() { c.marks_rgb = n & 0xFF_FFFF },
                "hue_shift" => if let Some(n) = ni() { c.hue_shift = n.clamp(-180, 180) },
                "saturation" => if let Some(n) = nu() { c.saturation = n.min(200) },
                "contrast" => if let Some(n) = nu() { c.contrast = n.clamp(50, 180) },
                "exposure" => if let Some(n) = nu() { c.exposure = n.clamp(50, 160) },
                "invert" => c.invert = fl(),
                "barrel_distort" => if let Some(n) = ni() { c.barrel_distort = n.clamp(-50, 50) },
                "chroma_ab" => if let Some(n) = nu() { c.chroma_ab = n.min(200) },
                "vignette" => if let Some(n) = nu() { c.vignette = n.min(200) },
                "scanlines" => if let Some(n) = nu() { c.scanlines = n.min(100) },
                "grain" => if let Some(n) = nu() { c.grain = n.min(100) },
                "glitch_freq" => if let Some(n) = nu() { c.glitch_freq = n.min(100) },
                "glitch_amount" => if let Some(n) = nu() { c.glitch_amount = n.min(100) },
                "glitch_block" => if let Some(n) = nu() { c.glitch_block = n.clamp(8, 96) },
                "bloom" => if let Some(n) = nu() { c.bloom = n.min(150) },
                "parallax" => if let Some(n) = nu() { c.parallax = n.min(200) },
                "cursor_force" => if let Some(n) = ni() { c.cursor_force = n.clamp(-100, 100) },
                "idle_drift" => if let Some(n) = nu() { c.idle_drift = n.min(100) },
                "world_coupling" => if let Some(n) = nu() { c.world_coupling = n.min(100) },
                "cpu_bind" => c.cpu_bind = fl(),
                "ram_bind" => c.ram_bind = fl(),
                "solar_bind" => c.solar_bind = fl(),
                "battery_bind" => c.battery_bind = fl(),
                "show_hud" => c.show_hud = fl(),
                "target_fps" => if let Some(n) = nu() { c.target_fps = match n { 0..=45 => 30, 46..=90 => 60, 91..=132 => 120, _ => 144 } },
                "pause_covered" => c.pause_covered = fl(),
                "prefer_igpu" => c.prefer_igpu = fl(),
                "swap_fx_enabled" => c.swap_fx.enabled = fl(),
                "swap_fx_opacity" => if let Some(n) = nu() { c.swap_fx.opacity = n.min(100) },
                "swap_fx_duration" => if let Some(n) = nu() { c.swap_fx.duration_ms = n.clamp(250, 1500) },
                "swap_fx_scale" => if let Some(n) = nu() { c.swap_fx.scale = n.clamp(30, 140) },
                "swap_fx_trails" => if let Some(n) = nu() { c.swap_fx.trails = n.min(4) },
                "swap_fx_style" => if let Some(n) = nu() { c.swap_fx.style = n.min(3) },
                "swap_fx_color" => if let Some(n) = nu() { c.swap_fx.color_mode = n.min(3) },
                "swap_fx_thickness" => if let Some(n) = nu() { c.swap_fx.thickness = n.clamp(20, 120) },
                "swap_fx_invert" => c.swap_fx.invert_dir = fl(),
                "swap_fx_anim" => if let Some(n) = nu() { c.swap_fx.anim_kind = n.min(4) },
                "swap_fx_windows" => c.swap_fx.affect_windows = fl(),
                "swap_fx_strength" => if let Some(n) = nu() { c.swap_fx.disp_strength = n.clamp(10, 200) },
                "swap_fx_edge_bias" => if let Some(n) = nu() { c.swap_fx.edge_bias = n.min(100) },
                "mask_enabled" => c.mask_enabled = fl(),
                "mask_invert" => c.mask_invert = fl(),
                "mask_mode" => if let Some(n) = nu() { c.mask_mode = n.min(2) },
                "mask_nonce" => if let Some(n) = nu() { c.mask_nonce = n },
                _ => {}
            }
        }
        c
    }
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Temp"));
    base.join("cyber-bg")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.txt")
}

pub fn media_dir() -> PathBuf {
    data_dir().join("media")
}

pub fn baked_dir() -> PathBuf {
    data_dir().join("baked")
}

pub fn baked_png_path() -> PathBuf {
    baked_dir().join("scene.png")
}

pub fn media_path(slot: u32) -> Option<PathBuf> {
    match slot {
        1 => Some(media_dir().join("shrine.png")),
        2 => Some(media_dir().join("signal.png")),
        _ => None,
    }
}

pub fn mask_path() -> PathBuf {
    data_dir().join("mask.png")
}

pub fn slot_path(idx: u32) -> PathBuf {
    data_dir().join("presets").join(format!("slot_{}.txt", idx.min(9)))
}

pub fn slot_exists(idx: u32) -> bool {
    slot_path(idx).is_file()
}

pub fn clear_slot(idx: u32) -> std::io::Result<()> {
    let p = slot_path(idx);
    if p.is_file() {
        fs::remove_file(p)?;
    }
    Ok(())
}

/// Reads compact swatch colors + short description for a saved user slot without loading full state.
pub fn peek_slot_summary(idx: u32) -> Option<([u32; 4], String)> {
    let text = fs::read_to_string(slot_path(idx)).ok()?;
    let c = Config::parse(&text);
    const SIM_TAGS: [&str; 8] = ["Ink", "Ring", "Curl", "Meta", "Wave", "GS", "PDE", "CA"];
    const FRM_TAGS: [&str; 9] = ["Mn", "Sp", "Ap", "Gr", "Op", "Bn", "Ps", "Sl", "Br"];
    let s = SIM_TAGS.get(c.sim_mode as usize).copied().unwrap_or("Sim");
    let f = FRM_TAGS.get(c.frame_layout as usize).copied().unwrap_or("Fr");
    Some(([c.bg_rgb, c.fg_rgb, c.accent_rgb, c.secondary_rgb], format!("{s} · {f} · #{}", c.seed)))
}

fn atomic_write(path: &PathBuf, content: &str) -> std::io::Result<()> {
    if let Some(d) = path.parent() {
        fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("txt.tmp");
    fs::write(&tmp, content)?;
    for attempt in 0..4 {
        match fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(_) if attempt < 3 => std::thread::sleep(std::time::Duration::from_millis(8)),
            Err(_) => {
                // Fallback direct write if rename hits a transient reader lock on Windows.
                let r = fs::write(path, content);
                let _ = fs::remove_file(&tmp);
                return r;
            }
        }
    }
    Ok(())
}

/// Writes the shared desktop-swap animation style ID so Dynamic Island stays synced with `cyber-bg`.
pub fn sync_swap_anim_to_island(anim_kind: u32) {
    if let Some(base) = std::env::var_os("APPDATA") {
        let p = PathBuf::from(base).join("topbar-island-swap-style.txt");
        let _ = atomic_write(&p, &format!("{}\n", anim_kind.min(4)));
    }
}

pub fn load() -> Config {
    fs::read_to_string(config_path()).map_or_else(|_| Config::monolith(), |s| Config::parse(&s))
}

pub fn load_slot(idx: u32) -> Config {
    fs::read_to_string(slot_path(idx)).map_or_else(|_| Config::from_preset(idx), |s| Config::parse(&s))
}

pub fn save_slot(idx: u32, cfg: &Config) -> std::io::Result<()> {
    atomic_write(&slot_path(idx), &cfg.to_text())
}

/// Atomic write (temp + rename with retry) so the live renderer never reads a partial config or drops a save.
pub fn save(cfg: &Config) -> std::io::Result<()> {
    atomic_write(&config_path(), &cfg.to_text())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_presets_round_trip_and_differ() {
        let all = [
            Config::monolith(),
            Config::sumi(),
            Config::vector(),
            Config::strata(),
            Config::orbit(),
            Config::reaction(),
            Config::caustics(),
            Config::automata(),
            Config::shrine(),
            Config::signal(),
        ];
        for c in &all {
            assert_eq!(Config::parse(&c.to_text()), *c);
        }
        for i in 0..all.len() {
            for j in (i + 1)..all.len() {
                assert_ne!(all[i].bg_rgb, all[j].bg_rgb);
            }
        }
        assert_eq!(Config::reaction().sim_mode, 5);
        assert_eq!(Config::caustics().sim_mode, 6);
        assert_eq!(Config::automata().sim_mode, 7);
    }

    #[test]
    fn parser_clamps_out_of_range() {
        let c = Config::parse("frame_scale=999\nframe_offset_x=-999\nhue_shift=500\ntarget_fps=240\nvignette=260\nswap_fx_anim=9\nswap_fx_strength=999\nswap_fx_opacity=0\nswap_fx_edge_bias=999\nmask_mode=9\n");
        assert_eq!(c.frame_scale, 100);
        assert_eq!(c.frame_offset_x, -40);
        assert_eq!(c.hue_shift, 180);
        assert_eq!(c.target_fps, 144);
        assert_eq!(c.vignette, 200);
        assert_eq!(c.swap_fx.anim_kind, 4);
        assert_eq!(c.swap_fx.disp_strength, 200);
        assert_eq!(c.swap_fx.opacity, 0);
        assert_eq!(c.swap_fx.edge_bias, 100);
        assert_eq!(c.mask_mode, 2);
    }

    #[test]
    fn static_detection_tracks_all_dynamic_flags() {
        let mut c = Config::monolith();
        assert!(!c.is_fully_static());
        c.sim_speed = 0;
        c.breath_amp = 0;
        c.dyn_shape_type = 0;
        c.glitch_amount = 0;
        c.grain = 0;
        c.world_coupling = 0;
        c.parallax = 0;
        c.cursor_force = 0;
        c.media_parallax = 0;
        c.idle_drift = 0;
        c.show_hud = false;
        assert!(c.is_fully_static());
        assert!(!c.needs_world());
        assert!(!c.needs_cursor());
        c.grain = 1;
        assert!(!c.is_fully_static());
    }
}
