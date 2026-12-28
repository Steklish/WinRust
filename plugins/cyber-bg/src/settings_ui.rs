//! WinRust-themed Acrylic tabbed Settings Lab for cyber-bg v3 (`cyber-bg --settings`).
//! 10 distinct preset cards + 8 parameter tabs covering primitives, dynamic shapes, simulations,
//! GPU PDEs, screentone, ASCII, image media, color/optics, and real-world telemetry — all live-applied!
#![allow(unsafe_op_in_unsafe_fn)]
use crate::{
    config::{self, Config},
    render, telemetry,
};
use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    result::Result::Ok,
};
use winrust_common::{dwrite, style};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{
        Dwm::{DwmExtendFrameIntoClientArea, DwmSetWindowAttribute},
        Gdi::*,
        GdiPlus::*,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::MARGINS,
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{ReleaseCapture, SetCapture, VK_ESCAPE},
        WindowsAndMessaging::*,
    },
};

const W_LOG: i32 = 990;
const H_LOG: i32 = 804;
const TIMER_SAVE: usize = 1;
const TIMER_TICK: usize = 2;
const TIMER_PREVIEW: usize = 3;

#[repr(C)]
struct ChooseColorWStruct {
    l_struct_size: u32,
    hwnd_owner: HWND,
    h_instance: HWND,
    rgb_result: u32,
    lp_cust_colors: *mut u32,
    flags: u32,
    l_cust_data: LPARAM,
    lpfn_hook: usize,
    lp_template_name: *const u16,
}

#[repr(C)]
struct OpenFileNameW {
    l_struct_size: u32,
    hwnd_owner: HWND,
    h_instance: HWND,
    lpstr_filter: *const u16,
    lpstr_custom_filter: *mut u16,
    n_max_cust_filter: u32,
    n_filter_index: u32,
    lpstr_file: *mut u16,
    n_max_file: u32,
    lpstr_file_title: *mut u16,
    n_max_file_title: u32,
    lpstr_initial_dir: *const u16,
    lpstr_title: *const u16,
    flags: u32,
    n_file_offset: u16,
    n_file_extension: u16,
    lpstr_def_ext: *const u16,
    l_cust_data: LPARAM,
    lpfn_hook: usize,
    lp_template_name: *const u16,
    pv_reserved: *mut std::ffi::c_void,
    dw_reserved: u32,
    flags_ex: u32,
}

#[link(name = "comdlg32")]
unsafe extern "system" {
    fn ChooseColorW(cc: *mut ChooseColorWStruct) -> i32;
    fn GetOpenFileNameW(ofn: *mut OpenFileNameW) -> i32;
}

unsafe fn open_image_dialog(hwnd: HWND) -> Option<std::path::PathBuf> {
    let mut buf = vec![0u16; 520];
    let filter: Vec<u16> = "Images (*.png;*.jpg;*.jpeg;*.bmp;*.webp)\0*.png;*.jpg;*.jpeg;*.bmp;*.webp\0All files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title = wide("Load Custom Frame Mask");
    let mut ofn: OpenFileNameW = std::mem::zeroed();
    ofn.l_struct_size = size_of::<OpenFileNameW>() as u32;
    ofn.hwnd_owner = hwnd;
    ofn.lpstr_filter = filter.as_ptr();
    ofn.lpstr_file = buf.as_mut_ptr();
    ofn.n_max_file = buf.len() as u32;
    ofn.lpstr_title = title.as_ptr();
    ofn.flags = 0x0000_1000 | 0x0000_0800 | 0x0000_0008; // OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR
    if GetOpenFileNameW(&mut ofn) != 0 {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(std::path::PathBuf::from(String::from_utf16_lossy(&buf[..len])))
    } else {
        None
    }
}

unsafe fn open_color_dialog(hwnd: HWND, rgb: u32) -> Option<u32> {
    let mut cust = [0x0020_2020u32; 16];
    let bgr = rgb_to_bgr(rgb);
    let mut cc = ChooseColorWStruct {
        l_struct_size: size_of::<ChooseColorWStruct>() as u32,
        hwnd_owner: hwnd,
        h_instance: null_mut(),
        rgb_result: bgr,
        lp_cust_colors: cust.as_mut_ptr(),
        flags: 0x0000_0001 | 0x0000_0002, // CC_RGBINIT | CC_FULLOPEN
        l_cust_data: 0,
        lpfn_hook: 0,
        lp_template_name: null(),
    };
    if ChooseColorW(&mut cc) != 0 {
        let r = cc.rgb_result & 0xFF;
        let g = (cc.rgb_result >> 8) & 0xFF;
        let b = (cc.rgb_result >> 16) & 0xFF;
        Some((r << 16) | (g << 8) | b)
    } else {
        None
    }
}

fn hsl_to_rgb(h_deg: f32, s: f32, l: f32) -> u32 {
    let h = h_deg.rem_euclid(360.0) / 60.0;
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match h as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c * 0.5;
    let q = |v: f32| ((v + m).clamp(0.0, 1.0) * 255.0).round() as u32;
    (q(r1) << 16) | (q(g1) << 8) | q(b1)
}

/// Randomizes every visual & interactive parameter across all 5 tabs for the active preset,
/// keeping only engine/safety settings (`preset`, `target_fps`, `pause_covered`, `prefer_igpu`) intact.
fn randomize_all(cfg: &mut Config, entropy: u64) {
    let mut s = entropy ^ 0x9E37_79B9_7F4A_7C15;
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    let range_u = |n: &mut dyn FnMut() -> u64, lo: u32, hi: u32| lo + (n() as u32 % (hi - lo + 1));
    let range_i = |n: &mut dyn FnMut() -> u64, lo: i32, hi: i32| lo + ((n() as i32).rem_euclid(hi - lo + 1));
    let chance = |n: &mut dyn FnMut() -> u64, pct: u32| (n() % 100) < pct as u64;

    // Tab 0: Scene & Frame
    cfg.seed = range_u(&mut next, 1, 999);
    cfg.frame_layout = range_u(&mut next, 0, 8);
    cfg.frame_scale = range_u(&mut next, 58, 94);
    cfg.frame_thick = range_u(&mut next, 12, 58);
    cfg.frame_chamfer = range_u(&mut next, 0, 80);
    cfg.frame_offset_x = range_i(&mut next, -18, 18);
    cfg.frame_offset_y = range_i(&mut next, -12, 12);
    cfg.frame_erosion = range_u(&mut next, 0, 56);
    cfg.chunk_size = range_u(&mut next, 12, 54);
    cfg.grid_density = range_u(&mut next, 0, 62);
    cfg.ticks_amount = range_u(&mut next, 15, 95);
    cfg.clip_mode = range_u(&mut next, 0, 4);
    cfg.edge_softness = if chance(&mut next, 65) { 0 } else { range_u(&mut next, 12, 62) };
    cfg.corner_style = range_u(&mut next, 0, 5);
    cfg.show_ticks = chance(&mut next, 70);
    cfg.show_border = chance(&mut next, 85);
    cfg.show_frame_fill = chance(&mut next, 80);
    cfg.show_accent_mark = chance(&mut next, 80);

    // Tab 1: Dynamic Strict Shapes
    cfg.dyn_shape_type = range_u(&mut next, 0, 5);
    cfg.dyn_shape_count = range_u(&mut next, 1, 7);
    cfg.dyn_shape_size = range_u(&mut next, 50, 145);
    cfg.dyn_shape_speed = range_u(&mut next, 15, 110);
    cfg.dyn_shape_mode = range_u(&mut next, 0, 3);
    cfg.dyn_shape_rot = range_u(&mut next, 0, 110);
    cfg.dyn_shape_thick = range_u(&mut next, 15, 65);
    cfg.dyn_shape_opacity = range_u(&mut next, 30, 88);

    // Tab 2: Blobs & Noise
    cfg.sim_mode = range_u(&mut next, 0, 7);
    cfg.blob_scale = range_u(&mut next, 82, 185);
    cfg.blob_threshold = range_u(&mut next, 34, 68);
    cfg.blob_softness = range_u(&mut next, 2, 42);
    cfg.blob_warp = range_u(&mut next, 35, 165);
    cfg.blob_octaves = range_u(&mut next, 1, 5);
    cfg.sim_speed = range_u(&mut next, 25, 140);
    cfg.breath_amp = range_u(&mut next, 10, 60);
    cfg.contour_density = range_u(&mut next, 0, 85);
    cfg.sort_bleed = range_u(&mut next, 0, 58);

    // Tab 3: GPU Sim Lab
    cfg.sim_substeps = range_u(&mut next, 2, 9);
    cfg.gs_feed = range_u(&mut next, 24, 52);
    cfg.gs_kill = range_u(&mut next, 54, 65);
    cfg.wave_damp = range_u(&mut next, 965, 995);
    cfg.wave_drop = range_u(&mut next, 20, 85);
    cfg.wave_refract = range_u(&mut next, 55, 165);
    cfg.ca_states = range_u(&mut next, 5, 12);
    cfg.ca_thresh = range_u(&mut next, 2, 3);
    cfg.ca_cadence = range_u(&mut next, 2, 6);
    cfg.sim_reset_nonce = cfg.sim_reset_nonce.wrapping_add(1);

    // Tab 2: Ink & ASCII
    cfg.tone_style = range_u(&mut next, 0, 4);
    cfg.tone_scale = range_u(&mut next, 55, 145);
    cfg.tone_strength = range_u(&mut next, 15, 82);
    cfg.ink_edge = range_u(&mut next, 25, 96);
    cfg.ascii_mode = range_u(&mut next, 0, 4);
    cfg.ascii_cell = range_u(&mut next, 12, 28);
    cfg.ascii_opacity = range_u(&mut next, 20, 88);
    cfg.glyph_set = range_u(&mut next, 0, 3);
    cfg.grunge_amount = range_u(&mut next, 12, 68);
    cfg.grunge_scale = range_u(&mut next, 60, 150);

    // Tab 5: Image Media (keep active preset's media_slot if it's a media preset, otherwise vary subtly)
    cfg.media_opacity = range_u(&mut next, 48, 96);
    cfg.media_blend = range_u(&mut next, 0, 3);
    cfg.media_parallax = range_u(&mut next, 20, 115);

    // Tab 6: Harmonic Color Palette & Optics (always keeps crisp figure/ground contrast!)
    let base_hue = range_u(&mut next, 0, 359) as f32;
    let light_paper = chance(&mut next, 26); // ~1 in 4 chance of bright manga/editorial paper!
    let accent_hue = base_hue + match range_u(&mut next, 0, 2) {
        0 => 150.0, // split-complementary
        1 => 120.0, // triadic
        _ => 35.0,  // analogous bold
    };
    let sec_hue = base_hue + 210.0;
    if light_paper {
        cfg.bg_rgb = hsl_to_rgb(base_hue, 0.16, 0.88);
        cfg.fg_rgb = hsl_to_rgb(base_hue + 15.0, 0.14, 0.12);
        cfg.accent_rgb = hsl_to_rgb(accent_hue, 0.82, 0.50);
        cfg.secondary_rgb = hsl_to_rgb(sec_hue, 0.18, 0.36);
        cfg.frame_border_rgb = hsl_to_rgb(base_hue + 12.0, 0.15, 0.24);
        cfg.frame_fill_rgb = hsl_to_rgb(base_hue, 0.14, 0.78);
        cfg.marks_rgb = cfg.secondary_rgb;
    } else {
        cfg.bg_rgb = hsl_to_rgb(base_hue, 0.28, 0.06);
        cfg.fg_rgb = if chance(&mut next, 50) {
            hsl_to_rgb(base_hue + 10.0, 0.18, 0.86) // high-contrast light ink on dark bg
        } else {
            hsl_to_rgb(base_hue + 8.0, 0.24, 0.22)  // moody dark-on-dark sculptural form
        };
        cfg.accent_rgb = hsl_to_rgb(accent_hue, 0.88, 0.58);
        cfg.secondary_rgb = hsl_to_rgb(sec_hue, 0.36, 0.68);
        cfg.frame_border_rgb = hsl_to_rgb(sec_hue, 0.28, 0.62);
        cfg.frame_fill_rgb = hsl_to_rgb(base_hue, 0.24, 0.11);
        cfg.marks_rgb = hsl_to_rgb(sec_hue, 0.26, 0.52);
    }
    cfg.frame_fill_alpha = range_u(&mut next, 35, 85);
    cfg.hue_shift = 0;
    cfg.saturation = range_u(&mut next, 85, 130);
    cfg.contrast = range_u(&mut next, 96, 128);
    cfg.exposure = range_u(&mut next, 92, 112);
    cfg.invert = false;
    cfg.barrel_distort = range_i(&mut next, -12, 22);
    cfg.chroma_ab = range_u(&mut next, 12, 95);
    cfg.vignette = range_u(&mut next, 18, 62);
    cfg.scanlines = if chance(&mut next, 55) { range_u(&mut next, 6, 42) } else { 0 };
    cfg.grain = range_u(&mut next, 16, 52);
    cfg.glitch_freq = range_u(&mut next, 4, 48);
    cfg.glitch_amount = range_u(&mut next, 10, 58);
    cfg.glitch_block = range_u(&mut next, 12, 56);
    cfg.bloom = range_u(&mut next, 8, 72);

    // Tab 4: Live & Real-World Coupling (keeps target_fps, pause_covered, prefer_igpu untouched)
    cfg.parallax = range_u(&mut next, 40, 140);
    cfg.cursor_force = range_i(&mut next, -80, 85);
    cfg.idle_drift = range_u(&mut next, 20, 75);
    cfg.world_coupling = range_u(&mut next, 35, 95);
    cfg.cpu_bind = chance(&mut next, 85);
    cfg.ram_bind = chance(&mut next, 80);
    cfg.solar_bind = chance(&mut next, 80);
    cfg.battery_bind = chance(&mut next, 70);
    cfg.show_hud = chance(&mut next, 40);
}

const COLOR_SLOT_NAMES: [&str; 7] = [
    "Background",
    "Blob / Ink",
    "Accent",
    "Secondary",
    "Frame Border",
    "Frame Fill",
    "Marks",
];

fn slot_rgb(cfg: &Config, slot: usize) -> u32 {
    match slot {
        1 => cfg.fg_rgb,
        2 => cfg.accent_rgb,
        3 => cfg.secondary_rgb,
        4 => cfg.frame_border_rgb,
        5 => cfg.frame_fill_rgb,
        6 => cfg.marks_rgb,
        _ => cfg.bg_rgb,
    }
}

fn set_slot_rgb(cfg: &mut Config, slot: usize, rgb: u32) {
    let v = rgb & 0xFF_FFFF;
    match slot {
        1 => cfg.fg_rgb = v,
        2 => cfg.accent_rgb = v,
        3 => cfg.secondary_rgb = v,
        4 => cfg.frame_border_rgb = v,
        5 => cfg.frame_fill_rgb = v,
        6 => cfg.marks_rgb = v,
        _ => cfg.bg_rgb = v,
    }
}

fn sync_frame_colors(cfg: &mut Config) {
    let mix_rgb = |a: u32, b: u32, t: f32| {
        let ch = |s: u32| ((((a >> s) & 255) as f32 * (1.0 - t) + ((b >> s) & 255) as f32 * t).round() as u32) << s;
        ch(16) | ch(8) | ch(0)
    };
    cfg.frame_border_rgb = mix_rgb(cfg.fg_rgb, cfg.secondary_rgb, 0.65);
    cfg.frame_fill_rgb = mix_rgb(cfg.bg_rgb, cfg.fg_rgb, 0.16);
    cfg.marks_rgb = cfg.secondary_rgb;
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn read_appdata_u32(name: &str) -> u32 {
    std::env::var_os("APPDATA")
        .and_then(|a| std::fs::read_to_string(std::path::PathBuf::from(a).join(name)).ok())
        .and_then(|s| s.trim_start_matches('\u{feff}').trim().parse().ok())
        .unwrap_or(0)
}

fn acrylic_on() -> bool {
    read_appdata_u32("topbar-explorer-acrylic.txt") == 1 && !style::style().square()
}

fn tint_alpha() -> u32 {
    match read_appdata_u32("topbar-explorer-tint.txt") {
        p @ 1..=95 => 255 * p / 100,
        _ => 190,
    }
}

fn corner_pref() -> i32 {
    match read_appdata_u32("topbar-explorer-corners.txt") {
        1 => 1,
        2 => 2,
        _ => if style::style().square() { 1 } else { 2 },
    }
}

fn rgb_to_bgr(rgb: u32) -> u32 {
    ((rgb & 0xFF) << 16) | (rgb & 0xFF00) | ((rgb >> 16) & 0xFF)
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |s: u32| (((a >> s) & 255) as f32 * (1.0 - t) + ((b >> s) & 255) as f32 * t) as u32;
    ch(0) | (ch(8) << 8) | (ch(16) << 16)
}

const TABS: [&str; 9] = ["Frame", "Objects", "Blobs", "Sim Lab", "Ink/ASCII", "Media", "Color", "Live", "Swap FX"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum CtrlId {
    // Tab 0: Frame
    FrameLayout,
    FrameScale,
    FrameThick,
    FrameChamfer,
    FrameOffX,
    FrameOffY,
    FrameErosion,
    ChunkSize,
    GridDensity,
    TicksAmount,
    ClipMode,
    Seed,
    EdgeSoftness,
    CornerStyle,
    ShowTicks,
    ShowBorder,
    ShowFrameFill,
    FrameFillAlpha,
    ShowAccentMark,
    // Tab 1: Dynamic Objects
    DynType,
    DynCount,
    DynSize,
    DynSpeed,
    DynMode,
    DynRot,
    DynThick,
    DynOpacity,
    // Tab 2: Blobs
    SimMode,
    BlobScale,
    BlobThresh,
    BlobSoft,
    BlobWarp,
    BlobOct,
    SimSpeed,
    BreathAmp,
    ContourDens,
    SortBleed,
    // Tab 3: Sim Lab
    SimSubsteps,
    GsFeed,
    GsKill,
    WaveDamp,
    WaveDrop,
    WaveRefract,
    CaStates,
    CaThresh,
    CaCadence,
    // Tab 4: Ink & ASCII
    ToneStyle,
    ToneScale,
    ToneStrength,
    InkEdge,
    AsciiMode,
    AsciiCell,
    AsciiOpacity,
    GlyphSet,
    GrungeAmt,
    GrungeScale,
    // Tab 5: Image Media
    MediaSlot,
    MediaBlend,
    MediaOpacity,
    MediaParallax,
    // Tab 6: Color & Optics
    ColorPalette,
    HueShift,
    Saturation,
    Contrast,
    Exposure,
    Invert,
    BarrelDistort,
    ChromaAb,
    Vignette,
    Scanlines,
    Grain,
    GlitchFreq,
    GlitchAmt,
    GlitchBlock,
    Bloom,
    // Tab 6: Live & World
    Parallax,
    CursorForce,
    IdleDrift,
    WorldCoupling,
    CpuBind,
    RamBind,
    SolarBind,
    BatteryBind,
    ShowHud,
    TargetFps,
    PauseCovered,
    PreferIgpu,
    // Tab 8: Desktop Swap FX
    SwapEnabled,
    SwapAffectWindows,
    SwapOpacity,
    SwapDuration,
    SwapScale,
    SwapStrength,
    SwapEdgeBias,
    SwapTrails,
    SwapStyle,
    SwapColor,
    SwapThickness,
    SwapAnimKind,
    // Actions
    BtnClose,
    BtnBake,
    BtnToggleRun,
    BtnRandSeed,
    BtnReset,
    BtnClearSlot,
    BtnRevert,
    BtnSaveSlot,
}

enum Control {
    Slider { tab: usize, id: CtrlId, label: &'static str, min: i32, max: i32, suffix: &'static str, col: usize, row: usize },
    Chips { tab: usize, id: CtrlId, label: &'static str, items: &'static [(i32, &'static str)], col: usize, row: usize },
    Toggle { tab: usize, id: CtrlId, label: &'static str, col: usize, row: usize },
}

const CONTROLS: &[Control] = &[
    // --- TAB 0: Frame ---
    Control::Chips { tab: 0, id: CtrlId::FrameLayout, label: "Frame layout", items: &[(0, "Mn"), (1, "Sp"), (2, "Ap"), (3, "Gr"), (4, "Op"), (5, "Bn"), (6, "Ps"), (7, "Sl"), (8, "Br")], col: 0, row: 0 },
    Control::Slider { tab: 0, id: CtrlId::FrameScale, label: "Frame scale", min: 25, max: 100, suffix: "%", col: 0, row: 1 },
    Control::Slider { tab: 0, id: CtrlId::FrameThick, label: "Border weight", min: 0, max: 100, suffix: "%", col: 0, row: 2 },
    Control::Slider { tab: 0, id: CtrlId::FrameChamfer, label: "Corner chamfer", min: 0, max: 100, suffix: "%", col: 0, row: 3 },
    Control::Slider { tab: 0, id: CtrlId::FrameOffX, label: "Offset X", min: -40, max: 40, suffix: "%", col: 0, row: 4 },
    Control::Slider { tab: 0, id: CtrlId::FrameOffY, label: "Offset Y", min: -40, max: 40, suffix: "%", col: 0, row: 5 },
    Control::Chips { tab: 0, id: CtrlId::CornerStyle, label: "Corner marks", items: &[(0, "Off"), (1, "+"), (2, "Brk"), (3, "Dot"), (4, "Tgt"), (5, "Idx")], col: 0, row: 6 },
    Control::Slider { tab: 0, id: CtrlId::EdgeSoftness, label: "Edge softness", min: 0, max: 100, suffix: "%", col: 0, row: 7 },
    Control::Toggle { tab: 0, id: CtrlId::ShowBorder, label: "Show frame border", col: 0, row: 8 },
    Control::Slider { tab: 0, id: CtrlId::FrameErosion, label: "Chunk erosion", min: 0, max: 100, suffix: "%", col: 1, row: 0 },
    Control::Slider { tab: 0, id: CtrlId::ChunkSize, label: "Chunk block size", min: 8, max: 120, suffix: "px", col: 1, row: 1 },
    Control::Slider { tab: 0, id: CtrlId::GridDensity, label: "Arch grid density", min: 0, max: 100, suffix: "%", col: 1, row: 2 },
    Control::Slider { tab: 0, id: CtrlId::TicksAmount, label: "Marks opacity", min: 0, max: 100, suffix: "%", col: 1, row: 3 },
    Control::Chips { tab: 0, id: CtrlId::ClipMode, label: "Combine mode", items: &[(0, "Hrd"), (1, "Sft"), (2, "All"), (3, "XOR"), (4, "Lns")], col: 1, row: 4 },
    Control::Slider { tab: 0, id: CtrlId::Seed, label: "Layout seed", min: 1, max: 999, suffix: "", col: 1, row: 5 },
    Control::Toggle { tab: 0, id: CtrlId::ShowTicks, label: "Show side ruler ticks", col: 1, row: 6 },
    Control::Toggle { tab: 0, id: CtrlId::ShowFrameFill, label: "Show frame tint fill", col: 1, row: 7 },
    Control::Toggle { tab: 0, id: CtrlId::ShowAccentMark, label: "Show accent mark / seal", col: 1, row: 8 },
    Control::Slider { tab: 0, id: CtrlId::FrameFillAlpha, label: "Frame tint opacity", min: 0, max: 100, suffix: "%", col: 1, row: 9 },

    // --- TAB 1: Dynamic Objects ---
    Control::Chips { tab: 1, id: CtrlId::DynType, label: "Strict shapes", items: &[(0, "Off"), (1, "Bar"), (2, "Rng"), (3, "Blk"), (4, "Chv"), (5, "Mix")], col: 0, row: 0 },
    Control::Slider { tab: 1, id: CtrlId::DynCount, label: "Object count", min: 1, max: 10, suffix: "", col: 0, row: 1 },
    Control::Slider { tab: 1, id: CtrlId::DynSize, label: "Object size", min: 20, max: 200, suffix: "%", col: 0, row: 2 },
    Control::Slider { tab: 1, id: CtrlId::DynSpeed, label: "Drift speed", min: 0, max: 200, suffix: "%", col: 0, row: 3 },
    Control::Chips { tab: 1, id: CtrlId::DynMode, label: "Blend mode", items: &[(0, "Sol"), (1, "Out"), (2, "XOR"), (3, "Acc")], col: 1, row: 0 },
    Control::Slider { tab: 1, id: CtrlId::DynRot, label: "Rotation speed", min: 0, max: 200, suffix: "%", col: 1, row: 1 },
    Control::Slider { tab: 1, id: CtrlId::DynThick, label: "Stroke weight", min: 10, max: 100, suffix: "%", col: 1, row: 2 },
    Control::Slider { tab: 1, id: CtrlId::DynOpacity, label: "Object opacity", min: 0, max: 100, suffix: "%", col: 1, row: 3 },

    // --- TAB 2: Blobs ---
    Control::Chips { tab: 2, id: CtrlId::SimMode, label: "Simulation", items: &[(0, "Ik"), (1, "Rg"), (2, "Cl"), (3, "Mt"), (4, "St"), (5, "GS"), (6, "Wv"), (7, "CA")], col: 0, row: 0 },
    Control::Slider { tab: 2, id: CtrlId::BlobScale, label: "Blob scale", min: 15, max: 200, suffix: "%", col: 0, row: 1 },
    Control::Slider { tab: 2, id: CtrlId::BlobThresh, label: "Blob threshold", min: 10, max: 90, suffix: "%", col: 0, row: 2 },
    Control::Slider { tab: 2, id: CtrlId::BlobSoft, label: "Blob softness", min: 0, max: 100, suffix: "%", col: 0, row: 3 },
    Control::Slider { tab: 2, id: CtrlId::BlobWarp, label: "Domain warp", min: 0, max: 200, suffix: "%", col: 0, row: 4 },
    Control::Chips { tab: 2, id: CtrlId::BlobOct, label: "Noise octaves", items: &[(1, "1"), (2, "2"), (3, "3"), (4, "4"), (5, "5")], col: 1, row: 0 },
    Control::Slider { tab: 2, id: CtrlId::SimSpeed, label: "Drift speed", min: 0, max: 200, suffix: "%", col: 1, row: 1 },
    Control::Slider { tab: 2, id: CtrlId::BreathAmp, label: "Breathing amp", min: 0, max: 100, suffix: "%", col: 1, row: 2 },
    Control::Slider { tab: 2, id: CtrlId::ContourDens, label: "Contour rings", min: 0, max: 100, suffix: "%", col: 1, row: 3 },
    Control::Slider { tab: 2, id: CtrlId::SortBleed, label: "Sort streak bleed", min: 0, max: 100, suffix: "%", col: 1, row: 4 },

    // --- TAB 3: GPU Sim Lab ---
    Control::Slider { tab: 3, id: CtrlId::SimSubsteps, label: "PDE substeps/fr", min: 1, max: 12, suffix: "", col: 0, row: 0 },
    Control::Slider { tab: 3, id: CtrlId::GsFeed, label: "GS feed rate (f)", min: 14, max: 70, suffix: "‰", col: 0, row: 1 },
    Control::Slider { tab: 3, id: CtrlId::GsKill, label: "GS kill rate (k)", min: 45, max: 70, suffix: "‰", col: 0, row: 2 },
    Control::Slider { tab: 3, id: CtrlId::WaveDamp, label: "Wave damping", min: 900, max: 998, suffix: "‰", col: 0, row: 3 },
    Control::Slider { tab: 3, id: CtrlId::WaveDrop, label: "Wave rain rate", min: 0, max: 100, suffix: "%", col: 1, row: 0 },
    Control::Slider { tab: 3, id: CtrlId::WaveRefract, label: "Wave refraction", min: 0, max: 200, suffix: "%", col: 1, row: 1 },
    Control::Slider { tab: 3, id: CtrlId::CaStates, label: "CA spiral states", min: 4, max: 16, suffix: "", col: 1, row: 2 },
    Control::Slider { tab: 3, id: CtrlId::CaThresh, label: "CA neighbor thr", min: 1, max: 4, suffix: "", col: 1, row: 3 },
    Control::Slider { tab: 3, id: CtrlId::CaCadence, label: "CA tick cadence", min: 1, max: 12, suffix: "fr", col: 1, row: 4 },

    // --- TAB 4: Ink & ASCII ---
    Control::Chips { tab: 4, id: CtrlId::ToneStyle, label: "Screentone", items: &[(0, "Off"), (1, "Dot"), (2, "X"), (3, "Line"), (4, "Mix")], col: 0, row: 0 },
    Control::Slider { tab: 4, id: CtrlId::ToneScale, label: "Tone frequency", min: 20, max: 200, suffix: "%", col: 0, row: 1 },
    Control::Slider { tab: 4, id: CtrlId::ToneStrength, label: "Tone strength", min: 0, max: 100, suffix: "%", col: 0, row: 2 },
    Control::Slider { tab: 4, id: CtrlId::InkEdge, label: "Ink edge pooling", min: 0, max: 100, suffix: "%", col: 0, row: 3 },
    Control::Slider { tab: 4, id: CtrlId::GrungeAmt, label: "Paper grunge", min: 0, max: 100, suffix: "%", col: 0, row: 4 },
    Control::Chips { tab: 4, id: CtrlId::AsciiMode, label: "ASCII layer", items: &[(0, "Off"), (1, "In"), (2, "Cut"), (3, "Edge"), (4, "All")], col: 1, row: 0 },
    Control::Slider { tab: 4, id: CtrlId::AsciiCell, label: "Glyph cell size", min: 8, max: 40, suffix: "px", col: 1, row: 1 },
    Control::Slider { tab: 4, id: CtrlId::AsciiOpacity, label: "Glyph opacity", min: 0, max: 100, suffix: "%", col: 1, row: 2 },
    Control::Chips { tab: 4, id: CtrlId::GlyphSet, label: "Glyph alphabet", items: &[(0, "Blk"), (1, "Tech"), (2, "Kana"), (3, "Mono")], col: 1, row: 3 },
    Control::Slider { tab: 4, id: CtrlId::GrungeScale, label: "Grunge scale", min: 25, max: 200, suffix: "%", col: 1, row: 4 },

    // --- TAB 5: Image Media ---
    Control::Chips { tab: 5, id: CtrlId::MediaSlot, label: "Media image", items: &[(0, "Off"), (1, "Shrine"), (2, "Signal")], col: 0, row: 0 },
    Control::Slider { tab: 5, id: CtrlId::MediaOpacity, label: "Media opacity", min: 0, max: 100, suffix: "%", col: 0, row: 1 },
    Control::Chips { tab: 5, id: CtrlId::MediaBlend, label: "Blend mode", items: &[(0, "Und"), (1, "Frm"), (2, "Mul"), (3, "Scr")], col: 1, row: 0 },
    Control::Slider { tab: 5, id: CtrlId::MediaParallax, label: "Media parallax", min: 0, max: 200, suffix: "%", col: 1, row: 1 },

    // --- TAB 6: Color & Optics (14 clean rows leaving spacious manual color editor below!) ---
    Control::Slider { tab: 6, id: CtrlId::HueShift, label: "Hue shift", min: -180, max: 180, suffix: "°", col: 0, row: 0 },
    Control::Slider { tab: 6, id: CtrlId::Saturation, label: "Saturation", min: 0, max: 200, suffix: "%", col: 0, row: 1 },
    Control::Slider { tab: 6, id: CtrlId::Contrast, label: "Contrast", min: 50, max: 180, suffix: "%", col: 0, row: 2 },
    Control::Slider { tab: 6, id: CtrlId::Exposure, label: "Exposure", min: 50, max: 160, suffix: "%", col: 0, row: 3 },
    Control::Slider { tab: 6, id: CtrlId::Bloom, label: "Bloom / phosphor", min: 0, max: 150, suffix: "%", col: 0, row: 4 },
    Control::Slider { tab: 6, id: CtrlId::GlitchBlock, label: "Glitch block size", min: 8, max: 96, suffix: "px", col: 0, row: 5 },
    Control::Toggle { tab: 6, id: CtrlId::Invert, label: "Invert light / dark", col: 0, row: 6 },
    Control::Slider { tab: 6, id: CtrlId::BarrelDistort, label: "Lens distortion", min: -50, max: 50, suffix: "%", col: 1, row: 0 },
    Control::Slider { tab: 6, id: CtrlId::ChromaAb, label: "Chroma / print", min: 0, max: 200, suffix: "%", col: 1, row: 1 },
    Control::Slider { tab: 6, id: CtrlId::Vignette, label: "Vignette", min: 0, max: 200, suffix: "%", col: 1, row: 2 },
    Control::Slider { tab: 6, id: CtrlId::Scanlines, label: "CRT scanlines", min: 0, max: 100, suffix: "%", col: 1, row: 3 },
    Control::Slider { tab: 6, id: CtrlId::Grain, label: "Film grain", min: 0, max: 100, suffix: "%", col: 1, row: 4 },
    Control::Slider { tab: 6, id: CtrlId::GlitchFreq, label: "Glitch frequency", min: 0, max: 100, suffix: "%", col: 1, row: 5 },
    Control::Slider { tab: 6, id: CtrlId::GlitchAmt, label: "Glitch slice tear", min: 0, max: 100, suffix: "%", col: 1, row: 6 },

    // --- TAB 7: Live & World ---
    Control::Slider { tab: 7, id: CtrlId::Parallax, label: "Cursor parallax", min: 0, max: 200, suffix: "%", col: 0, row: 0 },
    Control::Slider { tab: 7, id: CtrlId::CursorForce, label: "Cursor magnetic", min: -100, max: 100, suffix: "%", col: 0, row: 1 },
    Control::Slider { tab: 7, id: CtrlId::IdleDrift, label: "Idle breathing", min: 0, max: 100, suffix: "%", col: 0, row: 2 },
    Control::Slider { tab: 7, id: CtrlId::WorldCoupling, label: "Real-world weight", min: 0, max: 100, suffix: "%", col: 0, row: 3 },
    Control::Chips { tab: 7, id: CtrlId::TargetFps, label: "Target FPS", items: &[(30, "30"), (60, "60"), (120, "120"), (144, "144")], col: 0, row: 4 },
    Control::Toggle { tab: 7, id: CtrlId::ShowHud, label: "Corner telemetry bars", col: 0, row: 5 },
    Control::Toggle { tab: 7, id: CtrlId::CpuBind, label: "CPU → Glitch & warp", col: 1, row: 0 },
    Control::Toggle { tab: 7, id: CtrlId::RamBind, label: "RAM → Blob pressure", col: 1, row: 1 },
    Control::Toggle { tab: 7, id: CtrlId::SolarBind, label: "Solar time → Drift phase", col: 1, row: 2 },
    Control::Toggle { tab: 7, id: CtrlId::BatteryBind, label: "Battery → Tempo", col: 1, row: 3 },
    Control::Toggle { tab: 7, id: CtrlId::PauseCovered, label: "Pause when covered (0%)", col: 1, row: 4 },
    Control::Toggle { tab: 7, id: CtrlId::PreferIgpu, label: "Prefer AMD iGPU", col: 1, row: 5 },
];

// Dynamic Tab 8 (Swap FX) layouts: only shows controls that actually affect the selected FX type!
const SWAP_FX_CHEVRONS: &[Control] = &[
    Control::Toggle { tab: 8, id: CtrlId::SwapEnabled, label: "Enable swap FX", col: 0, row: 0 },
    Control::Toggle { tab: 8, id: CtrlId::SwapAffectWindows, label: "Affect open windows", col: 0, row: 1 },
    Control::Chips { tab: 8, id: CtrlId::SwapAnimKind, label: "FX type", items: &[(0, "Chv"), (1, "Org"), (2, "Tone"), (3, "Glt"), (4, "Disp")], col: 1, row: 0 },
    Control::Slider { tab: 8, id: CtrlId::SwapDuration, label: "Sweep duration", min: 250, max: 1500, suffix: "ms", col: 1, row: 1 },
    Control::Slider { tab: 8, id: CtrlId::SwapScale, label: "Arrow height", min: 30, max: 140, suffix: "%", col: 0, row: 2 },
    Control::Slider { tab: 8, id: CtrlId::SwapThickness, label: "Arrow thickness", min: 20, max: 120, suffix: "%", col: 0, row: 3 },
    Control::Slider { tab: 8, id: CtrlId::SwapOpacity, label: "Arrow opacity", min: 0, max: 100, suffix: "%", col: 0, row: 4 },
    Control::Chips { tab: 8, id: CtrlId::SwapTrails, label: "Trailing arrows", items: &[(0, "0"), (1, "1"), (2, "2"), (3, "3"), (4, "4")], col: 1, row: 2 },
    Control::Chips { tab: 8, id: CtrlId::SwapStyle, label: "Arrow style", items: &[(0, "Solid"), (1, "Tone"), (2, "Line"), (3, "Glow")], col: 1, row: 3 },
    Control::Chips { tab: 8, id: CtrlId::SwapColor, label: "Color source", items: &[(0, "Accent"), (1, "Ink"), (2, "Sec"), (3, "Blend")], col: 1, row: 4 },
];

const SWAP_FX_ORGANIC: &[Control] = &[
    Control::Toggle { tab: 8, id: CtrlId::SwapEnabled, label: "Enable swap FX", col: 0, row: 0 },
    Control::Toggle { tab: 8, id: CtrlId::SwapAffectWindows, label: "Affect open windows", col: 0, row: 1 },
    Control::Chips { tab: 8, id: CtrlId::SwapAnimKind, label: "FX type", items: &[(0, "Chv"), (1, "Org"), (2, "Tone"), (3, "Glt"), (4, "Disp")], col: 1, row: 0 },
    Control::Slider { tab: 8, id: CtrlId::SwapDuration, label: "Sweep duration", min: 250, max: 1500, suffix: "ms", col: 1, row: 1 },
    Control::Slider { tab: 8, id: CtrlId::SwapScale, label: "Wave height", min: 30, max: 140, suffix: "%", col: 0, row: 2 },
    Control::Slider { tab: 8, id: CtrlId::SwapThickness, label: "Wave width", min: 20, max: 120, suffix: "%", col: 0, row: 3 },
    Control::Slider { tab: 8, id: CtrlId::SwapOpacity, label: "Wave opacity", min: 0, max: 100, suffix: "%", col: 0, row: 4 },
    Control::Chips { tab: 8, id: CtrlId::SwapTrails, label: "Trailing droplets", items: &[(0, "0"), (1, "1"), (2, "2"), (3, "3"), (4, "4")], col: 1, row: 2 },
    Control::Chips { tab: 8, id: CtrlId::SwapStyle, label: "Surface style", items: &[(0, "Solid"), (1, "Tone"), (2, "Line"), (3, "Glow")], col: 1, row: 3 },
    Control::Chips { tab: 8, id: CtrlId::SwapColor, label: "Color source", items: &[(0, "Accent"), (1, "Ink"), (2, "Sec"), (3, "Blend")], col: 1, row: 4 },
];

const SWAP_FX_SCREENTONE: &[Control] = &[
    Control::Toggle { tab: 8, id: CtrlId::SwapEnabled, label: "Enable swap FX", col: 0, row: 0 },
    Control::Toggle { tab: 8, id: CtrlId::SwapAffectWindows, label: "Affect open windows", col: 0, row: 1 },
    Control::Chips { tab: 8, id: CtrlId::SwapAnimKind, label: "FX type", items: &[(0, "Chv"), (1, "Org"), (2, "Tone"), (3, "Glt"), (4, "Disp")], col: 1, row: 0 },
    Control::Slider { tab: 8, id: CtrlId::SwapDuration, label: "Sweep duration", min: 250, max: 1500, suffix: "ms", col: 1, row: 1 },
    Control::Slider { tab: 8, id: CtrlId::SwapThickness, label: "Band width & dots", min: 20, max: 120, suffix: "%", col: 0, row: 2 },
    Control::Slider { tab: 8, id: CtrlId::SwapOpacity, label: "Dot opacity", min: 0, max: 100, suffix: "%", col: 0, row: 3 },
    Control::Chips { tab: 8, id: CtrlId::SwapColor, label: "Color source", items: &[(0, "Accent"), (1, "Ink"), (2, "Sec"), (3, "Blend")], col: 1, row: 2 },
];

const SWAP_FX_GLITCH: &[Control] = &[
    Control::Toggle { tab: 8, id: CtrlId::SwapEnabled, label: "Enable swap FX", col: 0, row: 0 },
    Control::Toggle { tab: 8, id: CtrlId::SwapAffectWindows, label: "Affect open windows", col: 0, row: 1 },
    Control::Chips { tab: 8, id: CtrlId::SwapAnimKind, label: "FX type", items: &[(0, "Chv"), (1, "Org"), (2, "Tone"), (3, "Glt"), (4, "Disp")], col: 1, row: 0 },
    Control::Slider { tab: 8, id: CtrlId::SwapDuration, label: "Sweep duration", min: 250, max: 1500, suffix: "ms", col: 1, row: 1 },
    Control::Slider { tab: 8, id: CtrlId::SwapScale, label: "Shift spread", min: 30, max: 140, suffix: "%", col: 0, row: 2 },
    Control::Slider { tab: 8, id: CtrlId::SwapThickness, label: "Slice width", min: 20, max: 120, suffix: "%", col: 0, row: 3 },
    Control::Slider { tab: 8, id: CtrlId::SwapOpacity, label: "Slice opacity", min: 0, max: 100, suffix: "%", col: 0, row: 4 },
    Control::Slider { tab: 8, id: CtrlId::SwapStrength, label: "Window tear", min: 10, max: 200, suffix: "%", col: 1, row: 2 },
    Control::Chips { tab: 8, id: CtrlId::SwapColor, label: "Color source", items: &[(0, "Accent"), (1, "Ink"), (2, "Sec"), (3, "Blend")], col: 1, row: 3 },
];

const SWAP_FX_DISPLACE: &[Control] = &[
    Control::Toggle { tab: 8, id: CtrlId::SwapEnabled, label: "Enable swap FX", col: 0, row: 0 },
    Control::Toggle { tab: 8, id: CtrlId::SwapAffectWindows, label: "Affect open windows", col: 0, row: 1 },
    Control::Chips { tab: 8, id: CtrlId::SwapAnimKind, label: "FX type", items: &[(0, "Chv"), (1, "Org"), (2, "Tone"), (3, "Glt"), (4, "Disp")], col: 1, row: 0 },
    Control::Slider { tab: 8, id: CtrlId::SwapDuration, label: "Sweep duration", min: 250, max: 1500, suffix: "ms", col: 1, row: 1 },
    Control::Slider { tab: 8, id: CtrlId::SwapStrength, label: "Bend strength", min: 10, max: 200, suffix: "%", col: 0, row: 2 },
    Control::Slider { tab: 8, id: CtrlId::SwapThickness, label: "Wave width", min: 20, max: 120, suffix: "%", col: 0, row: 3 },
    Control::Slider { tab: 8, id: CtrlId::SwapOpacity, label: "Crest opacity", min: 0, max: 100, suffix: "%", col: 0, row: 4 },
    Control::Slider { tab: 8, id: CtrlId::SwapEdgeBias, label: "Edge bias (calm mid)", min: 0, max: 100, suffix: "%", col: 0, row: 5 },
    Control::Chips { tab: 8, id: CtrlId::SwapTrails, label: "Ripple echoes", items: &[(0, "0"), (1, "1"), (2, "2"), (3, "3"), (4, "4")], col: 1, row: 2 },
    Control::Chips { tab: 8, id: CtrlId::SwapStyle, label: "Crest style", items: &[(0, "Solid"), (1, "Tone"), (2, "Line"), (3, "Glow")], col: 1, row: 3 },
    Control::Chips { tab: 8, id: CtrlId::SwapColor, label: "Crest color", items: &[(0, "Accent"), (1, "Ink"), (2, "Sec"), (3, "Blend")], col: 1, row: 4 },
];

fn swap_fx_controls(anim_kind: u32) -> &'static [Control] {
    match anim_kind {
        1 => SWAP_FX_ORGANIC,
        2 => SWAP_FX_SCREENTONE,
        3 => SWAP_FX_GLITCH,
        4 => SWAP_FX_DISPLACE,
        _ => SWAP_FX_CHEVRONS,
    }
}

fn active_controls(tab: usize, anim_kind: u32) -> &'static [Control] {
    if tab == 8 { swap_fx_controls(anim_kind) } else { CONTROLS }
}

fn swap_fx_name(anim_kind: u32) -> &'static str {
    match anim_kind {
        1 => "Organic Wave",
        2 => "Screentone Wave",
        3 => "Glitch Slice",
        4 => "Displacement Wave",
        _ => "Chevrons",
    }
}

fn swap_fx_hint(cfg: &Config) -> &'static str {
    match (cfg.swap_fx.anim_kind, cfg.swap_fx.affect_windows) {
        (4, true) => "Bends open windows + wallpaper via DXGI capture (0% idle)",
        (4, false) => "Wallpaper only · turn on 'Affect open windows' to bend apps",
        (3, true) => "Tears open window strips + scanline sweep via DXGI capture",
        (3, false) => "Horizontal slice wipe on wallpaper · enable windows to tear apps",
        (2, _) => "45° Ben-Day dot wave · tighter width = denser dot screen",
        (1, _) => "Viscous metaball wave with trailing droplets",
        _ => "Kinetic stacked chevrons synced with Dynamic Island",
    }
}

fn apply_quick_palette(cfg: &mut Config, idx: i32) {
    let (bg, fg, ac, sc) = match idx {
        1 => (0xE7E1D3, 0x161513, 0xD63B2F, 0x585349), // Sumi paper + vermilion
        2 => (0x090E15, 0x163244, 0x2AF0D6, 0xFF7D36), // Vector cyan + amber
        3 => (0x161B23, 0xDFD1B8, 0xFF5D3A, 0x7BA3A8), // Strata dusk + coral
        4 => (0x0E2448, 0xDCE3EC, 0xF4D03F, 0x8AA6CC), // Cobalt poster + yellow
        _ => (0x0B0E0C, 0x263226, 0xB8EC4A, 0xDCE0D2), // Acid / Marathon lime
    };
    cfg.bg_rgb = bg;
    cfg.fg_rgb = fg;
    cfg.accent_rgb = ac;
    cfg.secondary_rgb = sc;
    sync_frame_colors(cfg);
}

fn current_palette_idx(cfg: &Config) -> i32 {
    match cfg.bg_rgb {
        0xE7E1D3 => 1,
        0x090E15 => 2,
        0x161B23 => 3,
        0x0E2448 => 4,
        _ => 0,
    }
}

fn get_val(cfg: &Config, id: CtrlId) -> i32 {
    match id {
        CtrlId::FrameLayout => cfg.frame_layout as i32,
        CtrlId::FrameScale => cfg.frame_scale as i32,
        CtrlId::FrameThick => cfg.frame_thick as i32,
        CtrlId::FrameChamfer => cfg.frame_chamfer as i32,
        CtrlId::FrameOffX => cfg.frame_offset_x,
        CtrlId::FrameOffY => cfg.frame_offset_y,
        CtrlId::FrameErosion => cfg.frame_erosion as i32,
        CtrlId::ChunkSize => cfg.chunk_size as i32,
        CtrlId::GridDensity => cfg.grid_density as i32,
        CtrlId::TicksAmount => cfg.ticks_amount as i32,
        CtrlId::ClipMode => cfg.clip_mode as i32,
        CtrlId::Seed => cfg.seed as i32,
        CtrlId::EdgeSoftness => cfg.edge_softness as i32,
        CtrlId::CornerStyle => cfg.corner_style as i32,
        CtrlId::ShowTicks => i32::from(cfg.show_ticks),
        CtrlId::ShowBorder => i32::from(cfg.show_border),
        CtrlId::ShowFrameFill => i32::from(cfg.show_frame_fill),
        CtrlId::FrameFillAlpha => cfg.frame_fill_alpha as i32,
        CtrlId::ShowAccentMark => i32::from(cfg.show_accent_mark),
        CtrlId::DynType => cfg.dyn_shape_type as i32,
        CtrlId::DynCount => cfg.dyn_shape_count as i32,
        CtrlId::DynSize => cfg.dyn_shape_size as i32,
        CtrlId::DynSpeed => cfg.dyn_shape_speed as i32,
        CtrlId::DynMode => cfg.dyn_shape_mode as i32,
        CtrlId::DynRot => cfg.dyn_shape_rot as i32,
        CtrlId::DynThick => cfg.dyn_shape_thick as i32,
        CtrlId::DynOpacity => cfg.dyn_shape_opacity as i32,
        CtrlId::SimMode => cfg.sim_mode as i32,
        CtrlId::SimSubsteps => cfg.sim_substeps as i32,
        CtrlId::GsFeed => cfg.gs_feed as i32,
        CtrlId::GsKill => cfg.gs_kill as i32,
        CtrlId::WaveDamp => cfg.wave_damp as i32,
        CtrlId::WaveDrop => cfg.wave_drop as i32,
        CtrlId::WaveRefract => cfg.wave_refract as i32,
        CtrlId::CaStates => cfg.ca_states as i32,
        CtrlId::CaThresh => cfg.ca_thresh as i32,
        CtrlId::CaCadence => cfg.ca_cadence as i32,
        CtrlId::BlobScale => cfg.blob_scale as i32,
        CtrlId::BlobThresh => cfg.blob_threshold as i32,
        CtrlId::BlobSoft => cfg.blob_softness as i32,
        CtrlId::BlobWarp => cfg.blob_warp as i32,
        CtrlId::BlobOct => cfg.blob_octaves as i32,
        CtrlId::SimSpeed => cfg.sim_speed as i32,
        CtrlId::BreathAmp => cfg.breath_amp as i32,
        CtrlId::ContourDens => cfg.contour_density as i32,
        CtrlId::SortBleed => cfg.sort_bleed as i32,
        CtrlId::ToneStyle => cfg.tone_style as i32,
        CtrlId::ToneScale => cfg.tone_scale as i32,
        CtrlId::ToneStrength => cfg.tone_strength as i32,
        CtrlId::InkEdge => cfg.ink_edge as i32,
        CtrlId::AsciiMode => cfg.ascii_mode as i32,
        CtrlId::AsciiCell => cfg.ascii_cell as i32,
        CtrlId::AsciiOpacity => cfg.ascii_opacity as i32,
        CtrlId::GlyphSet => cfg.glyph_set as i32,
        CtrlId::GrungeAmt => cfg.grunge_amount as i32,
        CtrlId::GrungeScale => cfg.grunge_scale as i32,
        CtrlId::MediaSlot => cfg.media_slot as i32,
        CtrlId::MediaBlend => cfg.media_blend as i32,
        CtrlId::MediaOpacity => cfg.media_opacity as i32,
        CtrlId::MediaParallax => cfg.media_parallax as i32,
        CtrlId::ColorPalette => current_palette_idx(cfg),
        CtrlId::HueShift => cfg.hue_shift,
        CtrlId::Saturation => cfg.saturation as i32,
        CtrlId::Contrast => cfg.contrast as i32,
        CtrlId::Exposure => cfg.exposure as i32,
        CtrlId::Invert => i32::from(cfg.invert),
        CtrlId::BarrelDistort => cfg.barrel_distort,
        CtrlId::ChromaAb => cfg.chroma_ab as i32,
        CtrlId::Vignette => cfg.vignette as i32,
        CtrlId::Scanlines => cfg.scanlines as i32,
        CtrlId::Grain => cfg.grain as i32,
        CtrlId::GlitchFreq => cfg.glitch_freq as i32,
        CtrlId::GlitchAmt => cfg.glitch_amount as i32,
        CtrlId::GlitchBlock => cfg.glitch_block as i32,
        CtrlId::Bloom => cfg.bloom as i32,
        CtrlId::Parallax => cfg.parallax as i32,
        CtrlId::CursorForce => cfg.cursor_force,
        CtrlId::IdleDrift => cfg.idle_drift as i32,
        CtrlId::WorldCoupling => cfg.world_coupling as i32,
        CtrlId::CpuBind => i32::from(cfg.cpu_bind),
        CtrlId::RamBind => i32::from(cfg.ram_bind),
        CtrlId::SolarBind => i32::from(cfg.solar_bind),
        CtrlId::BatteryBind => i32::from(cfg.battery_bind),
        CtrlId::ShowHud => i32::from(cfg.show_hud),
        CtrlId::TargetFps => cfg.target_fps as i32,
        CtrlId::PauseCovered => i32::from(cfg.pause_covered),
        CtrlId::PreferIgpu => i32::from(cfg.prefer_igpu),
        CtrlId::SwapEnabled => i32::from(cfg.swap_fx.enabled),
        CtrlId::SwapAffectWindows => i32::from(cfg.swap_fx.affect_windows),
        CtrlId::SwapOpacity => cfg.swap_fx.opacity as i32,
        CtrlId::SwapDuration => cfg.swap_fx.duration_ms as i32,
        CtrlId::SwapScale => cfg.swap_fx.scale as i32,
        CtrlId::SwapStrength => cfg.swap_fx.disp_strength as i32,
        CtrlId::SwapEdgeBias => cfg.swap_fx.edge_bias as i32,
        CtrlId::SwapTrails => cfg.swap_fx.trails as i32,
        CtrlId::SwapStyle => cfg.swap_fx.style as i32,
        CtrlId::SwapColor => cfg.swap_fx.color_mode as i32,
        CtrlId::SwapThickness => cfg.swap_fx.thickness as i32,
        CtrlId::SwapAnimKind => cfg.swap_fx.anim_kind as i32,
        _ => 0,
    }
}

fn set_val(cfg: &mut Config, id: CtrlId, v: i32) {
    match id {
        CtrlId::FrameLayout => cfg.frame_layout = v.clamp(0, 8) as u32,
        CtrlId::FrameScale => cfg.frame_scale = v.clamp(25, 100) as u32,
        CtrlId::FrameThick => cfg.frame_thick = v.clamp(0, 100) as u32,
        CtrlId::FrameChamfer => cfg.frame_chamfer = v.clamp(0, 100) as u32,
        CtrlId::FrameOffX => cfg.frame_offset_x = v.clamp(-40, 40),
        CtrlId::FrameOffY => cfg.frame_offset_y = v.clamp(-40, 40),
        CtrlId::FrameErosion => cfg.frame_erosion = v.clamp(0, 100) as u32,
        CtrlId::ChunkSize => cfg.chunk_size = v.clamp(8, 120) as u32,
        CtrlId::GridDensity => cfg.grid_density = v.clamp(0, 100) as u32,
        CtrlId::TicksAmount => cfg.ticks_amount = v.clamp(0, 100) as u32,
        CtrlId::ClipMode => cfg.clip_mode = v.clamp(0, 4) as u32,
        CtrlId::Seed => cfg.seed = v.clamp(1, 999) as u32,
        CtrlId::EdgeSoftness => cfg.edge_softness = v.clamp(0, 100) as u32,
        CtrlId::CornerStyle => cfg.corner_style = v.clamp(0, 5) as u32,
        CtrlId::ShowTicks => cfg.show_ticks = v != 0,
        CtrlId::ShowBorder => cfg.show_border = v != 0,
        CtrlId::ShowFrameFill => cfg.show_frame_fill = v != 0,
        CtrlId::FrameFillAlpha => cfg.frame_fill_alpha = v.clamp(0, 100) as u32,
        CtrlId::ShowAccentMark => cfg.show_accent_mark = v != 0,
        CtrlId::DynType => cfg.dyn_shape_type = v.clamp(0, 5) as u32,
        CtrlId::DynCount => cfg.dyn_shape_count = v.clamp(1, 10) as u32,
        CtrlId::DynSize => cfg.dyn_shape_size = v.clamp(20, 200) as u32,
        CtrlId::DynSpeed => cfg.dyn_shape_speed = v.clamp(0, 200) as u32,
        CtrlId::DynMode => cfg.dyn_shape_mode = v.clamp(0, 3) as u32,
        CtrlId::DynRot => cfg.dyn_shape_rot = v.clamp(0, 200) as u32,
        CtrlId::DynThick => cfg.dyn_shape_thick = v.clamp(10, 100) as u32,
        CtrlId::DynOpacity => cfg.dyn_shape_opacity = v.clamp(0, 100) as u32,
        CtrlId::SimMode => cfg.sim_mode = v.clamp(0, 7) as u32,
        CtrlId::SimSubsteps => cfg.sim_substeps = v.clamp(1, 12) as u32,
        CtrlId::GsFeed => cfg.gs_feed = v.clamp(14, 70) as u32,
        CtrlId::GsKill => cfg.gs_kill = v.clamp(45, 70) as u32,
        CtrlId::WaveDamp => cfg.wave_damp = v.clamp(900, 998) as u32,
        CtrlId::WaveDrop => cfg.wave_drop = v.clamp(0, 100) as u32,
        CtrlId::WaveRefract => cfg.wave_refract = v.clamp(0, 200) as u32,
        CtrlId::CaStates => cfg.ca_states = v.clamp(4, 16) as u32,
        CtrlId::CaThresh => cfg.ca_thresh = v.clamp(1, 4) as u32,
        CtrlId::CaCadence => cfg.ca_cadence = v.clamp(1, 12) as u32,
        CtrlId::BlobScale => cfg.blob_scale = v.clamp(15, 200) as u32,
        CtrlId::BlobThresh => cfg.blob_threshold = v.clamp(10, 90) as u32,
        CtrlId::BlobSoft => cfg.blob_softness = v.clamp(0, 100) as u32,
        CtrlId::BlobWarp => cfg.blob_warp = v.clamp(0, 200) as u32,
        CtrlId::BlobOct => cfg.blob_octaves = v.clamp(1, 5) as u32,
        CtrlId::SimSpeed => cfg.sim_speed = v.clamp(0, 200) as u32,
        CtrlId::BreathAmp => cfg.breath_amp = v.clamp(0, 100) as u32,
        CtrlId::ContourDens => cfg.contour_density = v.clamp(0, 100) as u32,
        CtrlId::SortBleed => cfg.sort_bleed = v.clamp(0, 100) as u32,
        CtrlId::ToneStyle => cfg.tone_style = v.clamp(0, 4) as u32,
        CtrlId::ToneScale => cfg.tone_scale = v.clamp(20, 200) as u32,
        CtrlId::ToneStrength => cfg.tone_strength = v.clamp(0, 100) as u32,
        CtrlId::InkEdge => cfg.ink_edge = v.clamp(0, 100) as u32,
        CtrlId::AsciiMode => cfg.ascii_mode = v.clamp(0, 4) as u32,
        CtrlId::AsciiCell => cfg.ascii_cell = v.clamp(8, 40) as u32,
        CtrlId::AsciiOpacity => cfg.ascii_opacity = v.clamp(0, 100) as u32,
        CtrlId::GlyphSet => cfg.glyph_set = v.clamp(0, 3) as u32,
        CtrlId::GrungeAmt => cfg.grunge_amount = v.clamp(0, 100) as u32,
        CtrlId::GrungeScale => cfg.grunge_scale = v.clamp(25, 200) as u32,
        CtrlId::MediaSlot => cfg.media_slot = v.clamp(0, 2) as u32,
        CtrlId::MediaBlend => cfg.media_blend = v.clamp(0, 3) as u32,
        CtrlId::MediaOpacity => cfg.media_opacity = v.clamp(0, 100) as u32,
        CtrlId::MediaParallax => cfg.media_parallax = v.clamp(0, 200) as u32,
        CtrlId::ColorPalette => apply_quick_palette(cfg, v),
        CtrlId::HueShift => cfg.hue_shift = v.clamp(-180, 180),
        CtrlId::Saturation => cfg.saturation = v.clamp(0, 200) as u32,
        CtrlId::Contrast => cfg.contrast = v.clamp(50, 180) as u32,
        CtrlId::Exposure => cfg.exposure = v.clamp(50, 160) as u32,
        CtrlId::Invert => cfg.invert = v != 0,
        CtrlId::BarrelDistort => cfg.barrel_distort = v.clamp(-50, 50),
        CtrlId::ChromaAb => cfg.chroma_ab = v.clamp(0, 200) as u32,
        CtrlId::Vignette => cfg.vignette = v.clamp(0, 200) as u32,
        CtrlId::Scanlines => cfg.scanlines = v.clamp(0, 100) as u32,
        CtrlId::Grain => cfg.grain = v.clamp(0, 100) as u32,
        CtrlId::GlitchFreq => cfg.glitch_freq = v.clamp(0, 100) as u32,
        CtrlId::GlitchAmt => cfg.glitch_amount = v.clamp(0, 100) as u32,
        CtrlId::GlitchBlock => cfg.glitch_block = v.clamp(8, 96) as u32,
        CtrlId::Bloom => cfg.bloom = v.clamp(0, 150) as u32,
        CtrlId::Parallax => cfg.parallax = v.clamp(0, 200) as u32,
        CtrlId::CursorForce => cfg.cursor_force = v.clamp(-100, 100),
        CtrlId::IdleDrift => cfg.idle_drift = v.clamp(0, 100) as u32,
        CtrlId::WorldCoupling => cfg.world_coupling = v.clamp(0, 100) as u32,
        CtrlId::CpuBind => cfg.cpu_bind = v != 0,
        CtrlId::RamBind => cfg.ram_bind = v != 0,
        CtrlId::SolarBind => cfg.solar_bind = v != 0,
        CtrlId::BatteryBind => cfg.battery_bind = v != 0,
        CtrlId::ShowHud => cfg.show_hud = v != 0,
        CtrlId::TargetFps => cfg.target_fps = v.clamp(30, 144) as u32,
        CtrlId::PauseCovered => cfg.pause_covered = v != 0,
        CtrlId::PreferIgpu => cfg.prefer_igpu = v != 0,
        CtrlId::SwapEnabled => cfg.swap_fx.enabled = v != 0,
        CtrlId::SwapAffectWindows => cfg.swap_fx.affect_windows = v != 0,
        CtrlId::SwapOpacity => cfg.swap_fx.opacity = v.clamp(0, 100) as u32,
        CtrlId::SwapDuration => cfg.swap_fx.duration_ms = v.clamp(250, 1500) as u32,
        CtrlId::SwapScale => cfg.swap_fx.scale = v.clamp(30, 140) as u32,
        CtrlId::SwapStrength => cfg.swap_fx.disp_strength = v.clamp(10, 200) as u32,
        CtrlId::SwapEdgeBias => cfg.swap_fx.edge_bias = v.clamp(0, 100) as u32,
        CtrlId::SwapTrails => cfg.swap_fx.trails = v.clamp(0, 4) as u32,
        CtrlId::SwapStyle => cfg.swap_fx.style = v.clamp(0, 3) as u32,
        CtrlId::SwapColor => cfg.swap_fx.color_mode = v.clamp(0, 3) as u32,
        CtrlId::SwapThickness => cfg.swap_fx.thickness = v.clamp(20, 120) as u32,
        CtrlId::SwapAnimKind => {
            cfg.swap_fx.anim_kind = v.clamp(0, 4) as u32;
            config::sync_swap_anim_to_island(cfg.swap_fx.anim_kind);
        }
        _ => {}
    }
}

struct UiState {
    cfg: Config,
    opened: Config,
    tab: usize,
    active_slot: usize, // user-owned slot 0..9 backed by presets/slot_N.txt
    factory_idx: u32,   // cycles explicit Factory load without disguising user slots
    color_slot: usize,  // 0..6
    drag_rgb: Option<usize>, // 0=R, 1=G, 2=B
    dpi: u32,
    drag: Option<CtrlId>,
    hover_btn: Option<CtrlId>,
    status: String,
    sampler: telemetry::Sampler,
    swap_preview: Option<(std::time::Instant, f32)>,
}

thread_local! {
    static UI: RefCell<Option<UiState>> = const { RefCell::new(None) };
}

fn sc(v: i32, dpi: u32) -> i32 {
    (v as f32 * dpi.max(96) as f32 / 96.0).round() as i32
}
fn rc(l: i32, t: i32, r: i32, b: i32) -> RECT {
    RECT { left: l, top: t, right: r, bottom: b }
}
fn inside(r: RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn preset_card_rect(i: usize, dpi: u32) -> RECT {
    let col = (i % 5) as i32;
    let row = (i / 5) as i32;
    let gap = 8;
    let total = W_LOG - 40;
    let cw = (total - gap * 4) / 5;
    let x0 = 20 + col * (cw + gap);
    let y0 = 64 + row * 66;
    rc(sc(x0, dpi), sc(y0, dpi), sc(x0 + cw, dpi), sc(y0 + 58, dpi))
}

fn tab_rect(i: usize, dpi: u32) -> RECT {
    let gap = 5;
    let total = W_LOG - 40;
    let tw = (total - gap * (TABS.len() as i32 - 1)) / TABS.len() as i32;
    let x0 = 20 + i as i32 * (tw + gap);
    rc(sc(x0, dpi), sc(202, dpi), sc(x0 + tw, dpi), sc(234, dpi))
}

fn swap_preview_btn(right: bool, dpi: u32) -> RECT {
    let y = 258 + 6 * 44;
    if right {
        rc(sc(200, dpi), sc(y, dpi), sc(358, dpi), sc(y + 34, dpi))
    } else {
        rc(sc(32, dpi), sc(y, dpi), sc(190, dpi), sc(y + 34, dpi))
    }
}

fn swap_mirror_btn(dpi: u32) -> RECT {
    let y = 258 + 6 * 44;
    rc(sc(368, dpi), sc(y, dpi), sc(494, dpi), sc(y + 34, dpi))
}

fn swap_preview_canvas(dpi: u32) -> RECT {
    let y0 = 258 + 7 * 44 + 8;
    rc(sc(32, dpi), sc(y0, dpi), sc(W_LOG - 32, dpi), sc(H_LOG - 78, dpi))
}

fn reseed_sim_btn(dpi: u32) -> RECT {
    let y = 258 + 5 * 44;
    rc(sc(32, dpi), sc(y, dpi), sc(196, dpi), sc(y + 34, dpi))
}

fn row_rect(col: usize, row: usize, dpi: u32) -> RECT {
    let x0 = if col == 0 { 32 } else { 511 };
    let y = 258 + row as i32 * 44;
    rc(sc(x0, dpi), sc(y, dpi), sc(x0 + 447, dpi), sc(y + 36, dpi))
}

fn mask_load_btn(dpi: u32) -> RECT {
    let y = 258 + 9 * 44;
    rc(sc(32, dpi), sc(y + 1, dpi), sc(146, dpi), sc(y + 33, dpi))
}
fn mask_clear_btn(dpi: u32) -> RECT {
    let y = 258 + 9 * 44;
    rc(sc(152, dpi), sc(y + 1, dpi), sc(212, dpi), sc(y + 33, dpi))
}
fn mask_on_btn(dpi: u32) -> RECT {
    let y = 258 + 9 * 44;
    rc(sc(218, dpi), sc(y + 1, dpi), sc(274, dpi), sc(y + 33, dpi))
}
fn mask_inv_btn(dpi: u32) -> RECT {
    let y = 258 + 9 * 44;
    rc(sc(280, dpi), sc(y + 1, dpi), sc(328, dpi), sc(y + 33, dpi))
}
fn mask_mode_btn(idx: usize, dpi: u32) -> RECT {
    let y = 258 + 9 * 44;
    let x0 = 336 + idx as i32 * 48;
    rc(sc(x0, dpi), sc(y + 1, dpi), sc(x0 + 44, dpi), sc(y + 33, dpi))
}

fn color_swatch_rect(i: usize, dpi: u32) -> RECT {
    if i < 4 {
        let gap = 8;
        let cw = (926 - gap * 3) / 4;
        let x0 = 32 + i as i32 * (cw + gap);
        let y = 572;
        rc(sc(x0, dpi), sc(y, dpi), sc(x0 + cw, dpi), sc(y + 38, dpi))
    } else {
        let j = i - 4;
        let gap = 8;
        let cw = (696 - gap * 2) / 3;
        let x0 = 32 + j as i32 * (cw + gap);
        let y = 618;
        rc(sc(x0, dpi), sc(y, dpi), sc(x0 + cw, dpi), sc(y + 38, dpi))
    }
}

fn color_badge_rect(dpi: u32) -> RECT {
    rc(sc(736, dpi), sc(618, dpi), sc(958, dpi), sc(656, dpi))
}

fn rgb_slider_rect(ch: usize, dpi: u32) -> RECT {
    let x0 = 32 + ch as i32 * 218;
    let y = 668;
    rc(sc(x0 + 20, dpi), sc(y + 15, dpi), sc(x0 + 180, dpi), sc(y + 19, dpi))
}

fn color_pick_btn(dpi: u32) -> RECT {
    let y = 668 + 2;
    rc(sc(696, dpi), sc(y, dpi), sc(776, dpi), sc(y + 30, dpi))
}

fn color_swap_btn(dpi: u32) -> RECT {
    let y = 668 + 2;
    rc(sc(784, dpi), sc(y, dpi), sc(860, dpi), sc(y + 30, dpi))
}

fn color_sync_btn(dpi: u32) -> RECT {
    let y = 668 + 2;
    rc(sc(868, dpi), sc(y, dpi), sc(958, dpi), sc(y + 30, dpi))
}

fn slider_track(col: usize, row: usize, dpi: u32) -> RECT {
    let r = row_rect(col, row, dpi);
    rc(r.left + sc(152, dpi), (r.top + r.bottom) / 2 - sc(2, dpi), r.right - sc(50, dpi), (r.top + r.bottom) / 2 + sc(2, dpi))
}

fn chip_rects(col: usize, row: usize, n: usize, dpi: u32) -> Vec<RECT> {
    let r = row_rect(col, row, dpi);
    let x0 = r.left + sc(152, dpi);
    let total_w = r.right - x0;
    let gap = sc(4, dpi);
    let cw = (total_w - gap * (n as i32 - 1).max(0)) / n.max(1) as i32;
    (0..n).map(|i| { let l = x0 + i as i32 * (cw + gap); rc(l, r.top + sc(4, dpi), l + cw, r.bottom - sc(4, dpi)) }).collect()
}

fn footer_btn(id: CtrlId, dpi: u32) -> RECT {
    match id {
        CtrlId::BtnClose => rc(sc(W_LOG - 44, dpi), sc(14, dpi), sc(W_LOG - 16, dpi), sc(42, dpi)),
        CtrlId::BtnBake => rc(sc(326, dpi), sc(H_LOG - 52, dpi), sc(402, dpi), sc(H_LOG - 18, dpi)),
        CtrlId::BtnToggleRun => rc(sc(410, dpi), sc(H_LOG - 52, dpi), sc(478, dpi), sc(H_LOG - 18, dpi)),
        CtrlId::BtnRandSeed => rc(sc(486, dpi), sc(H_LOG - 52, dpi), sc(576, dpi), sc(H_LOG - 18, dpi)),
        CtrlId::BtnReset => rc(sc(584, dpi), sc(H_LOG - 52, dpi), sc(660, dpi), sc(H_LOG - 18, dpi)),
        CtrlId::BtnClearSlot => rc(sc(668, dpi), sc(H_LOG - 52, dpi), sc(754, dpi), sc(H_LOG - 18, dpi)),
        CtrlId::BtnRevert => rc(sc(762, dpi), sc(H_LOG - 52, dpi), sc(836, dpi), sc(H_LOG - 18, dpi)),
        CtrlId::BtnSaveSlot => rc(sc(844, dpi), sc(H_LOG - 52, dpi), sc(W_LOG - 20, dpi), sc(H_LOG - 18, dpi)),
        _ => rc(0, 0, 0, 0),
    }
}

unsafe fn round_path(x: f32, y: f32, w: f32, h: f32, d: f32) -> *mut GpPath {
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    let d = d.min(w).min(h);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    path
}

unsafe fn fill_a(dc: HDC, r: RECT, color: u32, alpha: f32, rad: i32) {
    let rad = if corner_pref() == 1 || style::style().square() { 0 } else { rad };
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    if w <= 0.0 || h <= 0.0 || a == 0 { return; }
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() { return; }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let argb = (a << 24) | ((color & 255) << 16) | (color & 0xFF00) | ((color >> 16) & 255);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb, &mut br);
    if rad <= 0 {
        GdipFillRectangle(g, br as *mut GpBrush, r.left as f32, r.top as f32, w, h);
    } else {
        let p = round_path(r.left as f32, r.top as f32, w, h, rad as f32);
        GdipFillPath(g, br as *mut GpBrush, p);
        GdipDeletePath(p);
    }
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeleteGraphics(g);
}

unsafe fn stroke_a(dc: HDC, r: RECT, color: u32, alpha: f32, rad: i32, width: f32) {
    let rad = if corner_pref() == 1 || style::style().square() { 0 } else { rad };
    let (w, h) = ((r.right - r.left) as f32 - width, (r.bottom - r.top) as f32 - width);
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    if w <= 0.0 || h <= 0.0 || a == 0 { return; }
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() { return; }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let argb = (a << 24) | ((color & 255) << 16) | (color & 0xFF00) | ((color >> 16) & 255);
    let mut pen: *mut GpPen = null_mut();
    GdipCreatePen1(argb, width, UnitPixel, &mut pen);
    let (x, y) = (r.left as f32 + width * 0.5, r.top as f32 + width * 0.5);
    if rad <= 0 {
        GdipDrawRectangle(g, pen, x, y, w, h);
    } else {
        let p = round_path(x, y, w, h, rad as f32);
        GdipDrawPath(g, pen, p);
        GdipDeletePath(p);
    }
    GdipDeletePen(pen);
    GdipDeleteGraphics(g);
}

unsafe fn draw_txt(dc: HDC, s: &str, r: RECT, c: u32, flags: u32) {
    dwrite::draw_text(dc, s, r, c, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
}

unsafe fn apply_frame(hwnd: HWND) {
    let p = style::pal();
    let dark: i32 = (!style::style().light()) as i32;
    DwmSetWindowAttribute(hwnd, 20, &dark as *const _ as _, 4);
    let cp = corner_pref();
    DwmSetWindowAttribute(hwnd, 33, &cp as *const _ as _, 4);
    let border: u32 = p.line;
    DwmSetWindowAttribute(hwnd, 34, &border as *const _ as _, 4);
    let ac = acrylic_on();
    let bd: i32 = if ac { 3 } else { 0 };
    DwmSetWindowAttribute(hwnd, 38, &bd as *const _ as _, 4);
    let m = if ac { -1 } else { 0 };
    DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: m, cxRightWidth: m, cyTopHeight: m, cyBottomHeight: m });
}

fn ensure_daemon_running() {
    if !render::is_running() {
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe).spawn();
        }
    }
}

unsafe fn schedule_save(hwnd: HWND) {
    SetTimer(hwnd, TIMER_SAVE, 65, None);
}

fn save_live() {
    UI.with_borrow(|slot| {
        if let Some(s) = slot.as_ref() {
            let _ = config::save(&s.cfg);
            config::sync_swap_anim_to_island(s.cfg.swap_fx.anim_kind);
            ensure_daemon_running();
        }
    });
}

fn drag_slider(x: i32, tab: usize, id: CtrlId, dpi: u32, cfg: &mut Config) -> bool {
    for c in active_controls(tab, cfg.swap_fx.anim_kind) {
        if let Control::Slider { tab: ct, id: cid, min, max, col, row, .. } = *c {
            if ct == tab && cid == id {
                let tr = slider_track(col, row, dpi);
                let frac = ((x - tr.left) as f32 / (tr.right - tr.left).max(1) as f32).clamp(0.0, 1.0);
                let v = (min as f32 + frac * (max - min) as f32).round() as i32;
                set_val(cfg, id, v);
                return true;
            }
        }
    }
    false
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let wdc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut cr);

    let (cfg, tab, active_slot, dpi, hover_btn, status_txt, world) = UI.with_borrow(|slot| {
        let s = slot.as_ref().unwrap();
        (s.cfg.clone(), s.tab, s.active_slot, s.dpi, s.hover_btn, s.status.clone(), s.sampler.state)
    });
    let ac = acrylic_on();
    let p = style::pal();
    let wash_c = if style::style().light() { 0x0000_0000 } else { 0x00FF_FFFF };
    let rad = |v: i32| if corner_pref() == 1 || style::style().square() { 0 } else { sc(v, dpi) };

    let (dc, bmp, bits) = if ac {
        let dc = CreateCompatibleDC(wdc);
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = cr.right.max(1);
        bmi.bmiHeader.biHeight = -cr.bottom.max(1);
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        let mut bits: *mut std::ffi::c_void = null_mut();
        let bmp = CreateDIBSection(wdc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        (dc, bmp, bits as *mut u32)
    } else {
        (CreateCompatibleDC(wdc), CreateCompatibleBitmap(wdc, cr.right, cr.bottom), null_mut())
    };
    let old = SelectObject(dc, bmp);
    let br = CreateSolidBrush(p.bg);
    FillRect(dc, &cr, br);
    DeleteObject(br);
    let bg_ref = if !bits.is_null() {
        GdiFlush();
        let px = std::slice::from_raw_parts_mut(bits, (cr.right.max(1) * cr.bottom.max(1)) as usize);
        px.iter_mut().for_each(|v| *v &= 0x00FF_FFFF);
        px.to_vec()
    } else {
        Vec::new()
    };

    let _pm = dwrite::premultiplied_scope(ac);
    SetBkMode(dc, TRANSPARENT as i32);

    let mf = |px: i32, wt: i32, face: &str| CreateFontW(-sc(px, dpi), 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, 5, 0, wide(face).as_ptr());
    let f_title = mf(20, 600, style::ui_face());
    let f_preset = mf(12, 600, style::ui_face());
    let f_sub = mf(11, 400, style::ui_face());
    let f_lbl = mf(12, 400, style::ui_face());
    let f_chip = mf(11, 500, style::ui_face());
    let f_icon = mf(12, 400, style::icon_face());
    let of = SelectObject(dc, f_title);

    // Header + Live Real-World Telemetry Strip
    draw_txt(dc, "Cyber Background Lab", rc(sc(22, dpi), sc(14, dpi), sc(360, dpi), sc(42, dpi)), p.text, DT_LEFT);
    SelectObject(dc, f_sub);
    draw_txt(dc, "Procedural primitives · Screentones · ASCII · Live optics", rc(sc(22, dpi), sc(38, dpi), sc(440, dpi), sc(56, dpi)), p.dim, DT_LEFT);

    let tele_r = rc(sc(518, dpi), sc(18, dpi), sc(W_LOG - 56, dpi), sc(46, dpi));
    fill_a(dc, tele_r, wash_c, 0.055, rad(14));
    stroke_a(dc, tele_r, wash_c, 0.10, rad(14), 1.0);
    let bat_ch = if world.on_ac { "AC" } else { "BAT" };
    let tele_txt = format!(
        "CPU {:>2}%   RAM {:>2}%   {} {:>3}%   {:02}:{:02}",
        (world.cpu * 100.0).round() as u32,
        (world.ram * 100.0).round() as u32,
        bat_ch,
        (world.battery * 100.0).round() as u32,
        world.hour,
        world.minute
    );
    draw_txt(dc, &tele_txt, tele_r, p.dim, DT_CENTER);

    let cl = footer_btn(CtrlId::BtnClose, dpi);
    if hover_btn == Some(CtrlId::BtnClose) {
        fill_a(dc, cl, wash_c, 0.14, rad(12));
    }
    SelectObject(dc, f_icon);
    draw_txt(dc, "\u{E711}", cl, if hover_btn == Some(CtrlId::BtnClose) { p.text } else { p.dim }, DT_CENTER);

    // 10 User Preset Slots (2x5 grid — never disguised with factory presets!)
    for i in 0..10usize {
        let cr_p = preset_card_rect(i, dpi);
        let active = active_slot == i;
        let saved = config::peek_slot_summary(i as u32);
        fill_a(
            dc,
            cr_p,
            if active { p.accent } else { wash_c },
            if active { 0.16 } else if saved.is_some() { 0.055 } else { 0.025 },
            rad(12),
        );
        stroke_a(
            dc,
            cr_p,
            if active { p.accent } else { wash_c },
            if active { 0.72 } else if saved.is_some() { 0.14 } else { 0.07 },
            rad(12),
            1.0,
        );
        if let Some((sws, desc)) = saved {
            for (k, &col_rgb) in sws.iter().enumerate() {
                let sx = cr_p.right - sc(10 + (3 - k as i32) * 12, dpi);
                let sr = rc(sx - sc(9, dpi), cr_p.top + sc(11, dpi), sx, cr_p.top + sc(20, dpi));
                fill_a(dc, sr, rgb_to_bgr(col_rgb), 1.0, rad(3));
                stroke_a(dc, sr, wash_c, 0.22, rad(3), 1.0);
            }
            SelectObject(dc, f_preset);
            draw_txt(dc, &format!("Slot {}", i + 1), rc(cr_p.left + sc(10, dpi), cr_p.top + sc(5, dpi), cr_p.right - sc(58, dpi), cr_p.top + sc(27, dpi)), if active { p.text } else { p.dim }, DT_LEFT);
            SelectObject(dc, f_sub);
            draw_txt(dc, &desc, rc(cr_p.left + sc(10, dpi), cr_p.top + sc(29, dpi), cr_p.right - sc(10, dpi), cr_p.bottom - sc(6, dpi)), p.dim, DT_LEFT);
        } else {
            SelectObject(dc, f_preset);
            draw_txt(dc, &format!("Slot {}", i + 1), rc(cr_p.left + sc(10, dpi), cr_p.top + sc(5, dpi), cr_p.right - sc(10, dpi), cr_p.top + sc(27, dpi)), if active { p.text } else { p.dim }, DT_LEFT);
            SelectObject(dc, f_sub);
            draw_txt(dc, "Empty · save here", rc(cr_p.left + sc(10, dpi), cr_p.top + sc(29, dpi), cr_p.right - sc(10, dpi), cr_p.bottom - sc(6, dpi)), p.dim, DT_LEFT);
        }
    }

    // 8 Navigation Tabs
    SelectObject(dc, f_lbl);
    for (i, name) in TABS.iter().enumerate() {
        let tr = tab_rect(i, dpi);
        let on = i == tab;
        fill_a(dc, tr, if on { p.accent } else { wash_c }, if on { 0.20 } else { 0.04 }, rad(12));
        stroke_a(dc, tr, if on { p.accent } else { wash_c }, if on { 0.60 } else { 0.09 }, rad(12), 1.0);
        draw_txt(dc, name, tr, if on { p.text } else { p.dim }, DT_CENTER);
    }

    // Content Card
    let panel = rc(sc(18, dpi), sc(244, dpi), sc(W_LOG - 18, dpi), sc(H_LOG - 62, dpi));
    fill_a(dc, panel, wash_c, 0.045, rad(18));
    stroke_a(dc, panel, wash_c, 0.09, rad(18), 1.0);

    // Controls for active tab (Tab 8 swaps dynamically per selected FX type!)
    for ctrl in active_controls(tab, cfg.swap_fx.anim_kind) {
        match *ctrl {
            Control::Slider { tab: t, id, label, min, max, suffix, col, row } if t == tab => {
                let r = row_rect(col, row, dpi);
                let val = get_val(&cfg, id);
                SelectObject(dc, f_lbl);
                draw_txt(dc, label, rc(r.left + sc(2, dpi), r.top, r.left + sc(146, dpi), r.bottom), p.text, DT_LEFT);
                let tr = slider_track(col, row, dpi);
                let frac = ((val - min) as f32 / (max - min).max(1) as f32).clamp(0.0, 1.0);
                fill_a(dc, tr, wash_c, 0.14, rad(4));
                let knob_x = tr.left + ((tr.right - tr.left) as f32 * frac).round() as i32;
                let anchor_x = if min < 0 {
                    tr.left + ((tr.right - tr.left) as f32 * (-min as f32 / (max - min) as f32)).round() as i32
                } else {
                    tr.left
                };
                let (fl, fr) = (anchor_x.min(knob_x), anchor_x.max(knob_x));
                fill_a(dc, rc(fl, tr.top, fr, tr.bottom), p.accent, 0.92, rad(4));
                let kd = sc(6, dpi);
                fill_a(dc, rc(knob_x - kd, (tr.top + tr.bottom) / 2 - kd, knob_x + kd, (tr.top + tr.bottom) / 2 + kd), p.text, 0.96, kd * 2);
                SelectObject(dc, f_chip);
                draw_txt(dc, &format!("{val}{suffix}"), rc(tr.right + sc(6, dpi), r.top, r.right, r.bottom), p.dim, DT_RIGHT);
            }
            Control::Chips { tab: t, id, label, items, col, row } if t == tab => {
                let r = row_rect(col, row, dpi);
                let val = get_val(&cfg, id);
                SelectObject(dc, f_lbl);
                draw_txt(dc, label, rc(r.left + sc(2, dpi), r.top, r.left + sc(146, dpi), r.bottom), p.text, DT_LEFT);
                let boxes = chip_rects(col, row, items.len(), dpi);
                SelectObject(dc, f_chip);
                for (&(iv, txt), br_r) in items.iter().zip(boxes) {
                    let on = iv == val;
                    fill_a(dc, br_r, if on { p.accent } else { wash_c }, if on { 0.28 } else { 0.06 }, rad(10));
                    stroke_a(dc, br_r, if on { p.accent } else { wash_c }, if on { 0.65 } else { 0.10 }, rad(10), 1.0);
                    draw_txt(dc, txt, br_r, if on { p.text } else { p.dim }, DT_CENTER);
                }
            }
            Control::Toggle { tab: t, id, label, col, row } if t == tab => {
                let r = row_rect(col, row, dpi);
                let on = get_val(&cfg, id) != 0;
                SelectObject(dc, f_lbl);
                draw_txt(dc, label, rc(r.left + sc(2, dpi), r.top, r.right - sc(58, dpi), r.bottom), p.text, DT_LEFT);
                let pill = rc(r.right - sc(46, dpi), (r.top + r.bottom) / 2 - sc(10, dpi), r.right - sc(4, dpi), (r.top + r.bottom) / 2 + sc(10, dpi));
                fill_a(dc, pill, if on { p.accent } else { wash_c }, if on { 0.85 } else { 0.14 }, sc(20, dpi));
                let kx = if on { pill.right - sc(10, dpi) } else { pill.left + sc(10, dpi) };
                let kr = sc(7, dpi);
                fill_a(dc, rc(kx - kr, (pill.top + pill.bottom) / 2 - kr, kx + kr, (pill.top + pill.bottom) / 2 + kr), if on { p.bg } else { p.text }, 0.96, kr * 2);
            }
            _ => {}
        }
    }

    // Custom Image Mask Controls on Tab 0 (Frame, col 0 row 9)
    if tab == 0 {
        let has_mask = config::mask_path().is_file();
        let lb = mask_load_btn(dpi);
        fill_a(dc, lb, p.accent, 0.22, rad(8));
        stroke_a(dc, lb, p.accent, 0.65, rad(8), 1.0);
        SelectObject(dc, f_chip);
        draw_txt(dc, if has_mask { "Replace Mask..." } else { "Load Mask..." }, lb, p.text, DT_CENTER);

        let cb = mask_clear_btn(dpi);
        fill_a(dc, cb, wash_c, if has_mask { 0.08 } else { 0.03 }, rad(8));
        stroke_a(dc, cb, wash_c, if has_mask { 0.16 } else { 0.08 }, rad(8), 1.0);
        draw_txt(dc, "Clear", cb, if has_mask { p.text } else { p.dim }, DT_CENTER);

        let ob = mask_on_btn(dpi);
        fill_a(dc, ob, if cfg.mask_enabled { p.accent } else { wash_c }, if cfg.mask_enabled { 0.28 } else { 0.06 }, rad(8));
        stroke_a(dc, ob, if cfg.mask_enabled { p.accent } else { wash_c }, if cfg.mask_enabled { 0.7 } else { 0.12 }, rad(8), 1.0);
        draw_txt(dc, if cfg.mask_enabled { "On" } else { "Off" }, ob, if cfg.mask_enabled { p.text } else { p.dim }, DT_CENTER);

        let ib = mask_inv_btn(dpi);
        fill_a(dc, ib, if cfg.mask_invert { p.accent } else { wash_c }, if cfg.mask_invert { 0.28 } else { 0.06 }, rad(8));
        stroke_a(dc, ib, if cfg.mask_invert { p.accent } else { wash_c }, if cfg.mask_invert { 0.7 } else { 0.12 }, rad(8), 1.0);
        draw_txt(dc, "Inv", ib, if cfg.mask_invert { p.text } else { p.dim }, DT_CENTER);

        for (mi, ml) in ["Mul", "Rpl", "Cut"].iter().enumerate() {
            let mb = mask_mode_btn(mi, dpi);
            let on = cfg.mask_mode as usize == mi;
            fill_a(dc, mb, if on { p.accent } else { wash_c }, if on { 0.28 } else { 0.06 }, rad(8));
            stroke_a(dc, mb, if on { p.accent } else { wash_c }, if on { 0.7 } else { 0.12 }, rad(8), 1.0);
            draw_txt(dc, ml, mb, if on { p.text } else { p.dim }, DT_CENTER);
        }
    }

    // Reseed button + short explanation on Tab 3 (Sim Lab)
    if tab == 3 {
        let rb = reseed_sim_btn(dpi);
        fill_a(dc, rb, p.accent, 0.24, rad(10));
        stroke_a(dc, rb, p.accent, 0.65, rad(10), 1.0);
        SelectObject(dc, f_lbl);
        draw_txt(dc, "Reseed GPU Sim", rb, p.text, DT_CENTER);
        SelectObject(dc, f_sub);
        draw_txt(
            dc,
            "Applies to Gray-Scott (GS), Wave PDE (Wv) & Cyclic CA (CA) presets",
            rc(sc(210, dpi), rb.top, sc(900, dpi), rb.bottom),
            p.dim,
            DT_LEFT,
        );
    }

    // Live Preview buttons + Mirror pill + animated inline canvas on Tab 8 (Swap FX)
    if tab == 8 {
        let bl = swap_preview_btn(false, dpi);
        let br_btn = swap_preview_btn(true, dpi);
        let mb = swap_mirror_btn(dpi);
        for (r_b, lbl) in [(bl, "◀ Preview Left"), (br_btn, "▶ Preview Right")] {
            fill_a(dc, r_b, p.accent, 0.24, rad(10));
            stroke_a(dc, r_b, p.accent, 0.65, rad(10), 1.0);
            SelectObject(dc, f_lbl);
            draw_txt(dc, lbl, r_b, p.text, DT_CENTER);
        }
        let mir = cfg.swap_fx.invert_dir;
        fill_a(dc, mb, if mir { p.accent } else { wash_c }, if mir { 0.26 } else { 0.06 }, rad(10));
        stroke_a(dc, mb, if mir { p.accent } else { wash_c }, if mir { 0.72 } else { 0.14 }, rad(10), 1.0);
        SelectObject(dc, f_chip);
        draw_txt(dc, if mir { "⇄ Mirror: On" } else { "⇄ Mirror: Off" }, mb, if mir { p.text } else { p.dim }, DT_CENTER);
        SelectObject(dc, f_sub);
        draw_txt(
            dc,
            swap_fx_hint(&cfg),
            rc(sc(508, dpi), bl.top, sc(W_LOG - 34, dpi), bl.bottom),
            p.dim,
            DT_LEFT,
        );

        let cv = swap_preview_canvas(dpi);
        let bg_cr = rgb_to_bgr(cfg.bg_rgb);
        fill_a(dc, cv, bg_cr, 0.96, rad(14));
        stroke_a(dc, cv, wash_c, 0.16, rad(14), 1.0);

        let prev_state = UI.with_borrow(|slot| {
            let (st, dir) = slot.as_ref()?.swap_preview?;
            let dur = cfg.swap_fx.duration_ms.max(250) as f32 / 1000.0;
            let p_anim = st.elapsed().as_secs_f32() / dur;
            (p_anim < 1.0).then_some((p_anim, dir))
        });
        if let Some((cp, raw_dir)) = prev_state {
            let saved = SaveDC(dc);
            let crgn = CreateRoundRectRgn(cv.left + 1, cv.top + 1, cv.right, cv.bottom, rad(14), rad(14));
            if !crgn.is_null() {
                SelectClipRgn(dc, crgn);
            }
            let d = if cfg.swap_fx.invert_dir { -raw_dir } else { raw_dir };
            let ch_h = (cv.bottom - cv.top) as f32;
            let ch_w = (cv.right - cv.left) as f32;
            let hh = ch_h * 0.5 * (cfg.swap_fx.scale as f32 / 100.0);
            let tip = hh * 0.82;
            let thick_k = cfg.swap_fx.thickness as f32 / 100.0;
            let head_w = hh * 0.72 * thick_k;
            let tail_w = hh * 0.28 * thick_k;
            let gap = hh * 0.22;
            let step_c = tail_w + gap;
            let trails = cfg.swap_fx.trails as usize;
            let slide = cp * (1.22 - 0.22 * cp);
            let span = ch_w + head_w + tip + step_c * trails as f32 + hh * 0.55;
            let x0 = if d > 0.0 {
                cv.left as f32 - head_w - tip * 0.4
            } else {
                cv.right as f32 + head_w + tip * 0.4
            };
            let head_back = x0 + d * (slide * span);
            let cy = (cv.top + cv.bottom) as f32 * 0.5;
            let fade_out = if cp > 0.78 { ((1.0 - cp) / 0.22).clamp(0.0, 1.0) } else { 1.0 };
            let col_hex = match cfg.swap_fx.color_mode {
                1 => cfg.fg_rgb,
                2 => cfg.secondary_rgb,
                3 => mix(cfg.accent_rgb, cfg.fg_rgb, 0.45),
                _ => cfg.accent_rgb,
            };
            let base_cr = rgb_to_bgr(col_hex);
            let op_master = cfg.swap_fx.opacity as f32 / 100.0;

            let mut g: *mut GpGraphics = null_mut();
            if GdipCreateFromHDC(dc, &mut g) == 0 && !g.is_null() {
                GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
                GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
                let draw_c = |xb: f32, thk: f32, alpha: f32| {
                    let aa = (alpha * op_master).clamp(0.0, 1.0);
                    let a_u = (aa * 255.0).round() as u32;
                    if a_u == 0 { return; }
                    let argb = (a_u << 24) | ((base_cr & 255) << 16) | (base_cr & 0xFF00) | ((base_cr >> 16) & 255);
                    let mut path: *mut GpPath = null_mut();
                    GdipCreatePath(FillModeAlternate, &mut path);
                    GdipAddPathLine(path, xb, cy - hh, xb + d * thk, cy - hh);
                    GdipAddPathLine(path, xb + d * thk, cy - hh, xb + d * (thk + tip), cy);
                    GdipAddPathLine(path, xb + d * (thk + tip), cy, xb + d * thk, cy + hh);
                    GdipAddPathLine(path, xb + d * thk, cy + hh, xb, cy + hh);
                    GdipAddPathLine(path, xb, cy + hh, xb + d * tip, cy);
                    GdipClosePathFigure(path);
                    if cfg.swap_fx.style == 2 {
                        let mut pen: *mut GpPen = null_mut();
                        GdipCreatePen1(argb, 2.5, 2, &mut pen);
                        GdipDrawPath(g, pen, path);
                        GdipDeletePen(pen);
                    } else {
                        let mut br_g: *mut GpSolidFill = null_mut();
                        GdipCreateSolidFill(argb, &mut br_g);
                        GdipFillPath(g, br_g as *mut GpBrush, path);
                        GdipDeleteBrush(br_g as *mut GpBrush);
                    }
                    GdipDeletePath(path);
                };
                match cfg.swap_fx.anim_kind {
                    1 => {
                        // Organic Liquid Wave preview
                        let sx = cv.left as f32 + (cv.right - cv.left) as f32 * if d > 0.0 { cp } else { 1.0 - cp };
                        let bw = ch_w * (0.12 + 0.16 * thick_k);
                        let mut path: *mut GpPath = null_mut();
                        GdipCreatePath(FillModeAlternate, &mut path);
                        let steps: usize = 12;
                        for s in 0..=steps {
                            let u = s as f32 / steps as f32;
                            let y = cv.top as f32 + u * ch_h;
                            let wv = (u * 5.6 + cp * 6.5 * d).sin() * ch_h * 0.10;
                            let xl = sx + wv - bw * 0.5;
                            let yn = cv.top as f32 + ((s + 1).min(steps) as f32 / steps as f32) * ch_h;
                            let wn = (((s + 1).min(steps) as f32 / steps as f32) * 5.6 + cp * 6.5 * d).sin() * ch_h * 0.10;
                            GdipAddPathLine(path, xl, y, sx + wn - bw * 0.5, yn);
                        }
                        for s in (0..=steps).rev() {
                            let u = s as f32 / steps as f32;
                            let y = cv.top as f32 + u * ch_h;
                            let wv = (u * 5.6 + cp * 6.5 * d).sin() * ch_h * 0.10;
                            let xr = sx + wv + bw * 0.5;
                            let yn = cv.top as f32 + (s.saturating_sub(1) as f32 / steps as f32) * ch_h;
                            let wn = ((s.saturating_sub(1) as f32 / steps as f32) * 5.6 + cp * 6.5 * d).sin() * ch_h * 0.10;
                            GdipAddPathLine(path, xr, y, sx + wn + bw * 0.5, yn);
                        }
                        GdipClosePathFigure(path);
                        let a_u = ((fade_out * op_master).clamp(0.0, 1.0) * 255.0).round() as u32;
                        let argb = (a_u << 24) | ((base_cr & 255) << 16) | (base_cr & 0xFF00) | ((base_cr >> 16) & 255);
                        let mut br_g: *mut GpSolidFill = null_mut();
                        GdipCreateSolidFill(argb, &mut br_g);
                        GdipFillPath(g, br_g as *mut GpBrush, path);
                        GdipDeleteBrush(br_g as *mut GpBrush);
                        GdipDeletePath(path);
                    }
                    2 => {
                        // Dense Screentone Wave preview
                        let cx_w = cv.left as f32 + (cv.right - cv.left) as f32 * if d > 0.0 { cp } else { 1.0 - cp };
                        let bw = ch_w * (0.20 + 0.24 * thick_k);
                        let cell = sc(10, dpi).max(6) as f32;
                        let env_io = (cp / 0.16).clamp(0.0, 1.0) * ((1.0 - cp) / 0.24).clamp(0.0, 1.0);
                        let mut py = cv.top as f32;
                        let mut row_i = 0usize;
                        while py < cv.bottom as f32 {
                            let shift = if row_i % 2 == 1 { cell * 0.5 } else { 0.0 };
                            let mut px_d = (cx_w - bw).max(cv.left as f32) + shift;
                            let px_end = (cx_w + bw).min(cv.right as f32);
                            while px_d < px_end {
                                let fall = (1.0 - (px_d - cx_w).abs() / bw.max(1.0)).clamp(0.0, 1.0) * env_io;
                                let dr = cell * 0.56 * fall.sqrt();
                                if dr > 0.8 {
                                    let a_u = ((fall * op_master).clamp(0.0, 1.0) * 255.0).round() as u32;
                                    let argb = (a_u << 24) | ((base_cr & 255) << 16) | (base_cr & 0xFF00) | ((base_cr >> 16) & 255);
                                    let mut br_g: *mut GpSolidFill = null_mut();
                                    GdipCreateSolidFill(argb, &mut br_g);
                                    GdipFillEllipse(g, br_g as *mut GpBrush, px_d - dr, py - dr, dr * 2.0, dr * 2.0);
                                    GdipDeleteBrush(br_g as *mut GpBrush);
                                }
                                px_d += cell;
                            }
                            py += cell * 0.86;
                            row_i += 1;
                        }
                    }
                    4 => {
                        // Displacement Wave preview: calm in center (H & V), strong near edges; 0% opacity hides crest!
                        let front_x = cv.left as f32 + ch_w * if d > 0.0 { cp } else { 1.0 - cp };
                        let bw = ch_w * (0.06 + 0.08 * thick_k);
                        let env_io = (cp / 0.14).clamp(0.0, 1.0) * ((1.0 - cp) / 0.24).clamp(0.0, 1.0);
                        let amp = ch_w * 0.056 * (cfg.swap_fx.disp_strength as f32 / 100.0) * env_io;
                        let fg_cr = rgb_to_bgr(cfg.fg_rgb);
                        let grid_argb = (110u32 << 24) | ((fg_cr & 255) << 16) | (fg_cr & 0xFF00) | ((fg_cr >> 16) & 255);
                        let mut gpen: *mut GpPen = null_mut();
                        GdipCreatePen1(grid_argb, 1.2, 2, &mut gpen);
                        let cols = 14usize;
                        let rows = 8usize;
                        let eb = cfg.swap_fx.edge_bias as f32 / 100.0;
                        let edge_w_fn = |ux: f32, uy: f32| -> f32 {
                            let dx = (ux - 0.5).abs() * 2.0;
                            let dy = (uy - 0.5).abs() * 2.0;
                            let (ex, ey) = (dx * dx, dy * dy);
                            let ew_raw = 1.12 * ex.max(ey) + 0.42 * ex * ey;
                            1.0 * (1.0 - eb) + ew_raw * eb
                        };
                        for ci in 1..cols {
                            let ux = ci as f32 / cols as f32;
                            let bx = cv.left as f32 + ch_w * ux;
                            for ri in 0..rows {
                                let u0 = ri as f32 / rows as f32;
                                let u1 = (ri + 1) as f32 / rows as f32;
                                let y0 = cv.top as f32 + ch_h * u0;
                                let y1 = cv.top as f32 + ch_h * u1;
                                let b0 = (u0 * std::f32::consts::PI).sin() * ch_w * 0.05 * d;
                                let b1 = (u1 * std::f32::consts::PI).sin() * ch_w * 0.05 * d;
                                let nd0 = (bx - (front_x + b0)) / bw.max(1.0);
                                let nd1 = (bx - (front_x + b1)) / bw.max(1.0);
                                let dx0 = (nd0 * 2.8).sin() * (-nd0 * nd0 * 0.5).exp() * amp * edge_w_fn(ux, u0) * d;
                                let dx1 = (nd1 * 2.8).sin() * (-nd1 * nd1 * 0.5).exp() * amp * edge_w_fn(ux, u1) * d;
                                GdipDrawLine(g, gpen, bx + dx0, y0, bx + dx1, y1);
                            }
                        }
                        GdipDeletePen(gpen);
                        let c_a = ((env_io * op_master).clamp(0.0, 1.0) * 255.0).round() as u32;
                        if c_a > 0 {
                            let c_argb = (c_a << 24) | ((base_cr & 255) << 16) | (base_cr & 0xFF00) | ((base_cr >> 16) & 255);
                            let mut cpen: *mut GpPen = null_mut();
                            GdipCreatePen1(c_argb, 3.0 + thick_k * 2.5, 2, &mut cpen);
                            for ri in 0..rows {
                                let u0 = ri as f32 / rows as f32;
                                let u1 = (ri + 1) as f32 / rows as f32;
                                let b0 = (u0 * std::f32::consts::PI).sin() * ch_w * 0.05 * d;
                                let b1 = (u1 * std::f32::consts::PI).sin() * ch_w * 0.05 * d;
                                GdipDrawLine(g, cpen, front_x + b0, cv.top as f32 + ch_h * u0, front_x + b1, cv.top as f32 + ch_h * u1);
                            }
                            GdipDeletePen(cpen);
                        }
                    }
                    3 => {
                        // Glitch Scan / Slice Wipe preview
                        let sx = cv.left as f32 + ch_w * if d > 0.0 { cp } else { 1.0 - cp };
                        let strips = 10;
                        let sh = ch_h / strips as f32;
                        for k in 0..strips {
                            let h = (((k as f32 + 1.0) * 17.3 + (cp * 6.0).floor() * 5.7).sin() * 43758.5).fract().abs();
                            if h < 0.25 { continue; }
                            let sw = ch_w * (0.04 + 0.16 * h * thick_k);
                            let ox = (h - 0.5) * ch_w * 0.18;
                            let a_u = ((fade_out * op_master * (0.5 + 0.5 * h)).clamp(0.0, 1.0) * 255.0).round() as u32;
                            let argb = (a_u << 24) | ((base_cr & 255) << 16) | (base_cr & 0xFF00) | ((base_cr >> 16) & 255);
                            let mut br_g: *mut GpSolidFill = null_mut();
                            GdipCreateSolidFill(argb, &mut br_g);
                            GdipFillRectangle(g, br_g as *mut GpBrush, sx + ox - sw * 0.5, cv.top as f32 + k as f32 * sh, sw, sh * 0.88);
                            GdipDeleteBrush(br_g as *mut GpBrush);
                        }
                    }
                    _ => {
                        for i in (0..trails).rev() {
                            let rev = 0.08 + i as f32 * 0.11;
                            let ta = ((cp - rev) / 0.11).clamp(0.0, 1.0) * (0.86 - i as f32 * 0.18) * fade_out;
                            draw_c(head_back - d * (step_c * (i as f32 + 1.0)), tail_w, ta);
                        }
                        let head_a = if cp < 0.08 { (cp / 0.08).clamp(0.2, 1.0) } else if cp > 0.86 { ((1.0 - cp) / 0.14).clamp(0.0, 1.0) } else { 1.0 };
                        draw_c(head_back, head_w, head_a);
                    }
                }
                GdipDeleteGraphics(g);
            }
            RestoreDC(dc, saved);
            if !crgn.is_null() {
                DeleteObject(crgn);
            }
        } else {
            SelectObject(dc, f_sub);
            let mode_s = if cfg.swap_fx.affect_windows { "wallpaper + open windows" } else { "wallpaper only" };
            draw_txt(dc, &format!("Click  ◀ Preview Left  or  ▶ Preview Right  to test {} ({mode_s})", swap_fx_name(cfg.swap_fx.anim_kind)), cv, p.dim, DT_CENTER);
        }
    }

    // Media layer help banner on Tab 5 (Image Media)
    if tab == 5 {
        SelectObject(dc, f_sub);
        let mdir = config::media_dir();
        let line1 = format!("Custom PNGs: {}", mdir.display());
        let line2 = "Replace shrine.png or signal.png with any artwork (16:9 recommended). Off = 0 MB extra VRAM.";
        let r1 = rc(sc(34, dpi), sc(258 + 3 * 44, dpi), sc(W_LOG - 34, dpi), sc(258 + 3 * 44 + 24, dpi));
        let r2 = rc(sc(34, dpi), sc(258 + 3 * 44 + 22, dpi), sc(W_LOG - 34, dpi), sc(258 + 3 * 44 + 46, dpi));
        draw_txt(dc, &line1, r1, p.text, DT_LEFT);
        draw_txt(dc, line2, r2, p.dim, DT_LEFT);
    }

    // Spacious Manual Color Editor on Tab 6 (2 clean rows with full labels + active hex badge + R/G/B + actions!)
    if tab == 6 {
        let sel_slot = UI.with_borrow(|s| s.as_ref().map_or(0, |x| x.color_slot));
        for (i, name) in COLOR_SLOT_NAMES.iter().enumerate() {
            let sr = color_swatch_rect(i, dpi);
            let on = i == sel_slot;
            let col_rgb = slot_rgb(&cfg, i);
            fill_a(dc, sr, if on { p.accent } else { wash_c }, if on { 0.22 } else { 0.055 }, rad(10));
            stroke_a(dc, sr, if on { p.accent } else { wash_c }, if on { 0.88 } else { 0.14 }, rad(10), if on { 1.5 } else { 1.0 });
            let box_r = rc(sr.left + sc(8, dpi), sr.top + sc(7, dpi), sr.left + sc(34, dpi), sr.bottom - sc(7, dpi));
            fill_a(dc, box_r, rgb_to_bgr(col_rgb), 1.0, rad(6));
            stroke_a(dc, box_r, wash_c, 0.32, rad(6), 1.0);
            SelectObject(dc, f_lbl);
            draw_txt(dc, name, rc(box_r.right + sc(8, dpi), sr.top + sc(1, dpi), sr.right - sc(6, dpi), sr.top + sc(21, dpi)), if on { p.text } else { p.dim }, DT_LEFT);
            SelectObject(dc, f_sub);
            draw_txt(dc, &format!("#{col_rgb:06X}"), rc(box_r.right + sc(8, dpi), sr.top + sc(19, dpi), sr.right - sc(6, dpi), sr.bottom - sc(2, dpi)), p.dim, DT_LEFT);
        }
        // Prominent active color preview badge
        let cur_rgb = slot_rgb(&cfg, sel_slot);
        let badge = color_badge_rect(dpi);
        fill_a(dc, badge, wash_c, 0.07, rad(10));
        stroke_a(dc, badge, wash_c, 0.18, rad(10), 1.0);
        let big_sw = rc(badge.left + sc(8, dpi), badge.top + sc(6, dpi), badge.left + sc(56, dpi), badge.bottom - sc(6, dpi));
        fill_a(dc, big_sw, rgb_to_bgr(cur_rgb), 1.0, rad(6));
        stroke_a(dc, big_sw, wash_c, 0.35, rad(6), 1.0);
        SelectObject(dc, f_preset);
        draw_txt(dc, &format!("#{cur_rgb:06X}"), rc(big_sw.right + sc(10, dpi), badge.top + sc(2, dpi), badge.right - sc(8, dpi), badge.top + sc(22, dpi)), p.text, DT_LEFT);
        SelectObject(dc, f_sub);
        draw_txt(dc, COLOR_SLOT_NAMES[sel_slot], rc(big_sw.right + sc(10, dpi), badge.top + sc(20, dpi), badge.right - sc(8, dpi), badge.bottom - sc(3, dpi)), p.dim, DT_LEFT);

        // Live R, G, B sliders for the selected color slot
        let ch_cols = [0x003B_3BFFu32, 0x003B_E060u32, 0x00FF_7B3Bu32]; // BGR tint for R/G/B bars
        let ch_lbl = ["R", "G", "B"];
        for ch in 0..3usize {
            let shift = (2 - ch) * 8;
            let val = ((cur_rgb >> shift) & 0xFF) as i32;
            let tr = rgb_slider_rect(ch, dpi);
            SelectObject(dc, f_lbl);
            draw_txt(dc, ch_lbl[ch], rc(tr.left - sc(16, dpi), tr.top - sc(12, dpi), tr.left - sc(3, dpi), tr.bottom + sc(12, dpi)), p.text, DT_LEFT);
            fill_a(dc, tr, wash_c, 0.14, rad(4));
            let kx = tr.left + ((tr.right - tr.left) as f32 * (val as f32 / 255.0)).round() as i32;
            fill_a(dc, rc(tr.left, tr.top, kx, tr.bottom), ch_cols[ch], 0.90, rad(4));
            let kd = sc(6, dpi);
            fill_a(dc, rc(kx - kd, (tr.top + tr.bottom) / 2 - kd, kx + kd, (tr.top + tr.bottom) / 2 + kd), p.text, 0.96, kd * 2);
            SelectObject(dc, f_chip);
            draw_txt(dc, &format!("{val}"), rc(tr.right + sc(5, dpi), tr.top - sc(12, dpi), tr.right + sc(32, dpi), tr.bottom + sc(12, dpi)), p.dim, DT_LEFT);
        }
        let pb = color_pick_btn(dpi);
        fill_a(dc, pb, p.accent, 0.24, rad(8));
        stroke_a(dc, pb, p.accent, 0.68, rad(8), 1.0);
        SelectObject(dc, f_chip);
        draw_txt(dc, "Pick...", pb, p.text, DT_CENTER);
        let sb = color_swap_btn(dpi);
        fill_a(dc, sb, wash_c, 0.08, rad(8));
        stroke_a(dc, sb, wash_c, 0.18, rad(8), 1.0);
        draw_txt(dc, "BG↔Ink", sb, p.dim, DT_CENTER);
        let syb = color_sync_btn(dpi);
        fill_a(dc, syb, wash_c, 0.08, rad(8));
        stroke_a(dc, syb, wash_c, 0.18, rad(8), 1.0);
        draw_txt(dc, "Sync Frame", syb, p.dim, DT_CENTER);
    }

    // Footer status + action buttons
    SelectObject(dc, f_sub);
    let running = render::is_running();
    let dot_col = if running { p.accent } else { p.dim };
    fill_a(dc, rc(sc(22, dpi), sc(H_LOG - 39, dpi), sc(30, dpi), sc(H_LOG - 31, dpi)), dot_col, 1.0, sc(8, dpi));
    let st_msg = if !status_txt.is_empty() {
        status_txt
    } else if running && cfg.is_fully_static() {
        format!("Baked static · Slot {} · 0% idle", active_slot + 1)
    } else if running {
        format!("Live · Slot {} · WorkerW (iGPU)", active_slot + 1)
    } else {
        "Live renderer stopped — click Start".into()
    };
    draw_txt(dc, &st_msg, rc(sc(38, dpi), sc(H_LOG - 52, dpi), sc(318, dpi), sc(H_LOG - 18, dpi)), p.dim, DT_LEFT);

    let save_lbl = format!("Save S{}", active_slot + 1);
    let btns = [
        (CtrlId::BtnBake, "Bake PNG", false),
        (CtrlId::BtnToggleRun, if running { "Stop" } else { "Start" }, false),
        (CtrlId::BtnRandSeed, "Randomize", false),
        (CtrlId::BtnReset, "Factory", false),
        (CtrlId::BtnClearSlot, "Clear Slot", false),
        (CtrlId::BtnRevert, "Revert", false),
        (CtrlId::BtnSaveSlot, save_lbl.as_str(), true),
    ];
    SelectObject(dc, f_lbl);
    for (id, txt, primary) in btns {
        let br_r = footer_btn(id, dpi);
        let hot = hover_btn == Some(id);
        if primary {
            fill_a(dc, br_r, p.accent, if hot { 0.96 } else { 0.80 }, rad(12));
            draw_txt(dc, txt, br_r, mix(p.bg, 0, 0.2), DT_CENTER);
        } else {
            fill_a(dc, br_r, wash_c, if hot { 0.14 } else { 0.07 }, rad(12));
            stroke_a(dc, br_r, wash_c, if hot { 0.22 } else { 0.12 }, rad(12), 1.0);
            draw_txt(dc, txt, br_r, p.text, DT_CENTER);
        }
    }

    if !ac {
        stroke_a(dc, cr, p.line, 1.0, 0, 1.0);
    }

    if !bits.is_null() && !bg_ref.is_empty() {
        GdiFlush();
        let ta = tint_alpha();
        let px = std::slice::from_raw_parts_mut(bits, bg_ref.len());
        for (pv, &b) in px.iter_mut().zip(&bg_ref) {
            let (rgb, fa) = (*pv & 0x00FF_FFFF, *pv >> 24);
            if fa == 0 {
                if rgb != b {
                    *pv = 0xFF00_0000 | rgb;
                } else {
                    let ch = |s: u32| (((b >> s) & 255) * ta / 255) << s;
                    *pv = (ta << 24) | ch(16) | ch(8) | ch(0);
                }
            } else {
                let out = fa + ta * (255 - fa) / 255;
                let ch = |s: u32| {
                    let less = ((b >> s) & 255) * (255 - fa) * (255 - ta) / (255 * 255);
                    ((rgb >> s) & 255).saturating_sub(less).min(out) << s
                };
                *pv = (out << 24) | ch(16) | ch(8) | ch(0);
            }
        }
    }
    BitBlt(wdc, 0, 0, cr.right, cr.bottom, dc, 0, 0, SRCCOPY);
    SelectObject(dc, of);
    for f in [f_title, f_preset, f_sub, f_lbl, f_chip, f_icon] { DeleteObject(f as _); }
    SelectObject(dc, old);
    DeleteObject(bmp as _);
    DeleteDC(dc);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            let dpi = GetDpiForWindow(hwnd).max(96);
            let cfg = config::load();
            let init_slot = (cfg.preset as usize).min(9);
            UI.set(Some(UiState {
                opened: cfg.clone(),
                factory_idx: cfg.preset,
                cfg,
                tab: 0,
                active_slot: init_slot,
                color_slot: 2, // default to Accent so RGB feels instantly rewarding!
                drag_rgb: None,
                dpi,
                drag: None,
                hover_btn: None,
                status: String::new(),
                sampler: telemetry::Sampler::new(),
                swap_preview: None,
            }));
            apply_frame(hwnd);
            let mut pt: POINT = std::mem::zeroed();
            GetCursorPos(&mut pt);
            let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(mon, &mut mi);
            let (ww, wh) = (sc(W_LOG, dpi), sc(H_LOG, dpi));
            let x = (mi.rcWork.left + mi.rcWork.right - ww) / 2;
            let y = (mi.rcWork.top + mi.rcWork.bottom - wh) / 2;
            SetWindowPos(hwnd, null_mut(), x, y, ww, wh, SWP_SHOWWINDOW);
            SetTimer(hwnd, TIMER_TICK, 1000, None);
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => { paint(hwnd); 0 }
        WM_NCHITTEST => {
            let def = DefWindowProcW(hwnd, msg, wp, lp);
            let mut pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: (lp >> 16) as i16 as i32 };
            ScreenToClient(hwnd, &mut pt);
            let dpi = UI.with_borrow(|s| s.as_ref().map_or(96, |x| x.dpi));
            if pt.y >= 0 && pt.y < sc(58, dpi) && !inside(footer_btn(CtrlId::BtnClose, dpi), pt.x, pt.y) {
                return HTCAPTION as LRESULT;
            }
            def
        }
        WM_TIMER => {
            if wp == TIMER_SAVE {
                KillTimer(hwnd, TIMER_SAVE);
                save_live();
            } else if wp == TIMER_TICK {
                UI.with_borrow_mut(|slot| {
                    if let Some(s) = slot.as_mut() {
                        s.sampler.poll();
                    }
                });
                InvalidateRect(hwnd, null(), 0);
            } else if wp == TIMER_PREVIEW {
                let mut stop = false;
                UI.with_borrow_mut(|slot| {
                    if let Some(s) = slot.as_mut() {
                        let done = s.swap_preview.is_none_or(|(st, _)| {
                            st.elapsed().as_secs_f32() * 1000.0 >= s.cfg.swap_fx.duration_ms.max(250) as f32
                        });
                        if done {
                            s.swap_preview = None;
                            stop = true;
                        }
                    } else {
                        stop = true;
                    }
                });
                if stop {
                    KillTimer(hwnd, TIMER_PREVIEW);
                }
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
            let mut dragged = false;
            let changed = UI.with_borrow_mut(|slot| {
                let Some(s) = slot.as_mut() else { return false };
                if let Some(ch) = s.drag_rgb {
                    let tr = rgb_slider_rect(ch, s.dpi);
                    let frac = ((x - tr.left) as f32 / (tr.right - tr.left).max(1) as f32).clamp(0.0, 1.0);
                    let nv = (frac * 255.0).round() as u32;
                    let shift = (2 - ch) * 8;
                    let cur = slot_rgb(&s.cfg, s.color_slot);
                    let updated = (cur & !(0xFF << shift)) | (nv << shift);
                    set_slot_rgb(&mut s.cfg, s.color_slot, updated);
                    s.status = format!("Color #{updated:06X}");
                    dragged = true;
                    return true;
                }
                if let Some(id) = s.drag {
                    let ok = drag_slider(x, s.tab, id, s.dpi, &mut s.cfg);
                    if ok {
                        s.status.clear();
                        dragged = true;
                    }
                    return ok;
                }
                let mut hb = None;
                for bid in [CtrlId::BtnClose, CtrlId::BtnBake, CtrlId::BtnToggleRun, CtrlId::BtnRandSeed, CtrlId::BtnReset, CtrlId::BtnClearSlot, CtrlId::BtnRevert, CtrlId::BtnSaveSlot] {
                    if inside(footer_btn(bid, s.dpi), x, y) {
                        hb = Some(bid);
                        break;
                    }
                }
                let c = s.hover_btn != hb;
                s.hover_btn = hb;
                c
            });
            if dragged {
                schedule_save(hwnd);
            }
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
            let mut action = None;
            let mut capture = false;
            let mut dirty = false;
            let mut save_now = false;
            UI.with_borrow_mut(|slot| {
                let Some(s) = slot.as_mut() else { return };
                // Footer buttons
                for bid in [CtrlId::BtnClose, CtrlId::BtnBake, CtrlId::BtnToggleRun, CtrlId::BtnRandSeed, CtrlId::BtnReset, CtrlId::BtnClearSlot, CtrlId::BtnRevert, CtrlId::BtnSaveSlot] {
                    if inside(footer_btn(bid, s.dpi), x, y) {
                        action = Some(bid);
                        return;
                    }
                }
                // 10 User Preset Slots (empty slots select as save target instead of loading factory presets!)
                // Preserve global `swap_fx` across slot loads so changing wallpaper looks never resets swap FX.
                for i in 0..10usize {
                    if inside(preset_card_rect(i, s.dpi), x, y) {
                        s.active_slot = i;
                        if config::slot_exists(i as u32) {
                            let mut next = config::load_slot(i as u32);
                            next.swap_fx = s.cfg.swap_fx.clone();
                            s.cfg = next;
                            s.status = format!("Loaded Slot {}", i + 1);
                            dirty = true;
                        } else {
                            s.status = format!("Selected empty Slot {} — click Save S{} to store", i + 1, i + 1);
                        }
                        return;
                    }
                }
                // Tabs (all 9!)
                for i in 0..TABS.len() {
                    if inside(tab_rect(i, s.dpi), x, y) {
                        s.tab = i;
                        return;
                    }
                }
                // Custom Mask buttons on Tab 0 (Frame)
                if s.tab == 0 {
                    if inside(mask_clear_btn(s.dpi), x, y) {
                        let _ = std::fs::remove_file(config::mask_path());
                        s.cfg.mask_enabled = false;
                        s.cfg.mask_nonce = s.cfg.mask_nonce.wrapping_add(1);
                        s.status = "Cleared custom mask".into();
                        dirty = true;
                        return;
                    }
                    if inside(mask_on_btn(s.dpi), x, y) {
                        s.cfg.mask_enabled = !s.cfg.mask_enabled;
                        s.status = if s.cfg.mask_enabled { "Custom mask enabled" } else { "Custom mask disabled" }.into();
                        dirty = true;
                        return;
                    }
                    if inside(mask_inv_btn(s.dpi), x, y) {
                        s.cfg.mask_invert = !s.cfg.mask_invert;
                        s.status = if s.cfg.mask_invert { "Mask inverted" } else { "Mask normal" }.into();
                        dirty = true;
                        return;
                    }
                    for mi in 0..3usize {
                        if inside(mask_mode_btn(mi, s.dpi), x, y) {
                            s.cfg.mask_mode = mi as u32;
                            s.status = match mi {
                                1 => "Mask mode: Replace Frame",
                                2 => "Mask mode: Cutout",
                                _ => "Mask mode: Multiply with Frame",
                            }.into();
                            dirty = true;
                            return;
                        }
                    }
                }
                // Live Preview & Mirror buttons on Tab 8 (Swap FX)
                if s.tab == 8 {
                    if inside(swap_mirror_btn(s.dpi), x, y) {
                        s.cfg.swap_fx.invert_dir = !s.cfg.swap_fx.invert_dir;
                        s.status = if s.cfg.swap_fx.invert_dir { "Mirror direction: On" } else { "Mirror direction: Off" }.into();
                        dirty = true;
                        save_now = true;
                        return;
                    }
                    let hit_l = inside(swap_preview_btn(false, s.dpi), x, y);
                    let hit_r = inside(swap_preview_btn(true, s.dpi), x, y);
                    if hit_l || hit_r {
                        let right = hit_r;
                        s.swap_preview = Some((std::time::Instant::now(), if right { 1.0 } else { -1.0 }));
                        s.status = if right { "Previewing swap FX → right" } else { "Previewing swap FX ← left" }.into();
                        render::trigger_swap_preview(right);
                        unsafe { SetTimer(hwnd, TIMER_PREVIEW, 16, None) };
                        return;
                    }
                }
                // Reseed Sim button on Tab 3 (Sim Lab)
                if s.tab == 3 && inside(reseed_sim_btn(s.dpi), x, y) {
                    s.cfg.sim_reset_nonce = s.cfg.sim_reset_nonce.wrapping_add(1);
                    s.status = "GPU simulation reseeded".into();
                    dirty = true;
                    return;
                }
                // Manual Color Editor hits on Tab 6 (all 7 swatches!)
                if s.tab == 6 {
                    for i in 0..7usize {
                        if inside(color_swatch_rect(i, s.dpi), x, y) {
                            s.color_slot = i;
                            s.status = format!("Editing {} #{:06X}", COLOR_SLOT_NAMES[i], slot_rgb(&s.cfg, i));
                            return;
                        }
                    }
                    for ch in 0..3usize {
                        let tr = rgb_slider_rect(ch, s.dpi);
                        let hit = rc(tr.left - sc(6, s.dpi), tr.top - sc(12, s.dpi), tr.right + sc(6, s.dpi), tr.bottom + sc(12, s.dpi));
                        if inside(hit, x, y) {
                            s.drag_rgb = Some(ch);
                            let frac = ((x - tr.left) as f32 / (tr.right - tr.left).max(1) as f32).clamp(0.0, 1.0);
                            let nv = (frac * 255.0).round() as u32;
                            let shift = (2 - ch) * 8;
                            let cur = slot_rgb(&s.cfg, s.color_slot);
                            let updated = (cur & !(0xFF << shift)) | (nv << shift);
                            set_slot_rgb(&mut s.cfg, s.color_slot, updated);
                            s.status = format!("{} #{updated:06X}", COLOR_SLOT_NAMES[s.color_slot]);
                            capture = true;
                            dirty = true;
                            return;
                        }
                    }
                    if inside(color_swap_btn(s.dpi), x, y) {
                        std::mem::swap(&mut s.cfg.bg_rgb, &mut s.cfg.fg_rgb);
                        s.status = "Swapped BG ↔ INK".into();
                        dirty = true;
                        return;
                    }
                    if inside(color_sync_btn(s.dpi), x, y) {
                        sync_frame_colors(&mut s.cfg);
                        s.status = "Synced FRM / FIL / MRK to palette".into();
                        dirty = true;
                        return;
                    }
                }
                // Active tab controls
                for ctrl in active_controls(s.tab, s.cfg.swap_fx.anim_kind) {
                    match *ctrl {
                        Control::Slider { tab, id, col, row, .. } if tab == s.tab => {
                            let tr = slider_track(col, row, s.dpi);
                            let hit = rc(tr.left - sc(8, s.dpi), tr.top - sc(12, s.dpi), tr.right + sc(8, s.dpi), tr.bottom + sc(12, s.dpi));
                            if inside(hit, x, y) {
                                s.drag = Some(id);
                                drag_slider(x, s.tab, id, s.dpi, &mut s.cfg);
                                s.status.clear();
                                capture = true;
                                dirty = true;
                                return;
                            }
                        }
                        Control::Chips { tab, id, items, col, row, .. } if tab == s.tab => {
                            let boxes = chip_rects(col, row, items.len(), s.dpi);
                            for (&(iv, _), br_r) in items.iter().zip(boxes) {
                                if inside(br_r, x, y) {
                                    set_val(&mut s.cfg, id, iv);
                                    s.status.clear();
                                    dirty = true;
                                    save_now = true;
                                    return;
                                }
                            }
                        }
                        Control::Toggle { tab, id, col, row, .. } if tab == s.tab => {
                            if inside(row_rect(col, row, s.dpi), x, y) {
                                let cur = get_val(&s.cfg, id);
                                set_val(&mut s.cfg, id, i32::from(cur == 0));
                                s.status.clear();
                                dirty = true;
                                save_now = true;
                                return;
                            }
                        }
                        _ => {}
                    }
                }
            });
            if capture {
                SetCapture(hwnd);
            }
            // Native Windows GetOpenFileNameW dialog for Tab 0 "Load Mask..." button
            let load_mask_now = UI.with_borrow(|slot| {
                let s = slot.as_ref()?;
                (s.tab == 0 && inside(mask_load_btn(s.dpi), x, y)).then_some(())
            });
            if load_mask_now.is_some() {
                if let Some(src) = open_image_dialog(hwnd) {
                    match crate::img::load_rgba(&src).and_then(|im| crate::img::save_png(&config::mask_path(), &im)) {
                        Ok(()) => {
                            UI.with_borrow_mut(|slot| {
                                if let Some(s) = slot.as_mut() {
                                    s.cfg.mask_enabled = true;
                                    s.cfg.mask_nonce = s.cfg.mask_nonce.wrapping_add(1);
                                    s.status = format!("Loaded mask: {}", src.file_name().and_then(|n| n.to_str()).unwrap_or("mask.png"));
                                }
                            });
                            dirty = true;
                        }
                        Err(e) => {
                            UI.with_borrow_mut(|slot| {
                                if let Some(s) = slot.as_mut() {
                                    s.status = format!("Mask error: {e}");
                                }
                            });
                        }
                    }
                }
            }
            // Native Windows ChooseColorW dialog for Tab 6 "Pick..." button (run outside RefCell borrow!)
            let pick_now = UI.with_borrow(|slot| {
                let s = slot.as_ref()?;
                if s.tab == 6 && inside(color_pick_btn(s.dpi), x, y) {
                    Some((s.color_slot, slot_rgb(&s.cfg, s.color_slot)))
                } else {
                    None
                }
            });
            if let Some((cslot, cur_rgb)) = pick_now {
                if let Some(new_rgb) = open_color_dialog(hwnd, cur_rgb) {
                    UI.with_borrow_mut(|slot| {
                        if let Some(s) = slot.as_mut() {
                            set_slot_rgb(&mut s.cfg, cslot, new_rgb);
                            s.status = format!("{} → #{new_rgb:06X}", COLOR_SLOT_NAMES[cslot]);
                        }
                    });
                    dirty = true;
                }
            }
            if save_now {
                KillTimer(hwnd, TIMER_SAVE);
                save_live();
            } else if dirty {
                schedule_save(hwnd);
            }
            match action {
                Some(CtrlId::BtnClose) => { DestroyWindow(hwnd); }
                Some(CtrlId::BtnBake) => {
                    save_live();
                    if let Ok(exe) = std::env::current_exe() {
                        let _ = std::process::Command::new(exe).arg("--bake").spawn();
                    }
                    UI.with_borrow_mut(|slot| {
                        if let Some(s) = slot.as_mut() {
                            s.status = format!("Baking → {}", config::baked_png_path().display());
                        }
                    });
                }
                Some(CtrlId::BtnToggleRun) => {
                    if render::is_running() { render::send_stop(); } else { ensure_daemon_running(); }
                    SetTimer(hwnd, TIMER_TICK, 250, None);
                }
                Some(CtrlId::BtnRandSeed) => {
                    UI.with_borrow_mut(|slot| {
                        if let Some(s) = slot.as_mut() {
                            let ns = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map_or(0xCAFE_BABE_1234_5678, |d| d.as_nanos() as u64);
                            randomize_all(&mut s.cfg, ns);
                            s.status = format!("Randomized {} (all tabs · seed {})", Config::preset_name(s.cfg.preset), s.cfg.seed);
                        }
                    });
                    schedule_save(hwnd);
                }
                Some(CtrlId::BtnReset) => {
                    UI.with_borrow_mut(|slot| {
                        if let Some(s) = slot.as_mut() {
                            let idx = s.factory_idx % 10;
                            let mut base = Config::from_preset(idx);
                            base.swap_fx = s.cfg.swap_fx.clone();
                            s.factory_idx = (idx + 1) % 10;
                            s.cfg = base;
                            s.status = format!("Loaded base: {} (click Save S{} to store)", Config::preset_name(idx), s.active_slot + 1);
                        }
                    });
                    schedule_save(hwnd);
                }
                Some(CtrlId::BtnClearSlot) => {
                    UI.with_borrow_mut(|slot| {
                        if let Some(s) = slot.as_mut() {
                            let idx = s.active_slot;
                            let _ = config::clear_slot(idx as u32);
                            s.status = format!("Cleared Slot {}", idx + 1);
                        }
                    });
                }
                Some(CtrlId::BtnRevert) => {
                    UI.with_borrow_mut(|slot| {
                        if let Some(s) = slot.as_mut() {
                            s.cfg = s.opened.clone();
                            s.status = "Reverted to startup settings".into();
                        }
                    });
                    schedule_save(hwnd);
                }
                Some(CtrlId::BtnSaveSlot) => {
                    UI.with_borrow_mut(|slot| {
                        if let Some(s) = slot.as_mut() {
                            let idx = s.active_slot;
                            if config::save_slot(idx as u32, &s.cfg).is_ok() && config::save(&s.cfg).is_ok() {
                                s.opened = s.cfg.clone();
                                s.status = format!("Saved current look to Slot {}", idx + 1);
                            }
                        }
                    });
                }
                _ => {}
            }
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_LBUTTONUP => {
            let was = UI.with_borrow_mut(|slot| {
                let s = slot.as_mut()?;
                let a = s.drag.take().is_some();
                let b = s.drag_rgb.take().is_some();
                (a || b).then_some(())
            });
            if was.is_some() {
                ReleaseCapture();
                save_live();
            }
            0
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => { DestroyWindow(hwnd); 0 }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_SAVE);
            save_live();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn open() {
    unsafe {
        let existing = FindWindowW(wide("WinRustCyberBgSettings").as_ptr(), null());
        if !existing.is_null() {
            SetForegroundWindow(existing);
            return;
        }
        let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
        inp.GdiplusVersion = 1;
        GdiplusStartup(&mut tok, &inp, null_mut());
        let inst = GetModuleHandleW(null());
        let cls = wide("WinRustCyberBgSettings");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: inst,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: cls.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0, cls.as_ptr(), wide("Cyber Background Lab").as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN, 0, 0, W_LOG, H_LOG,
            null_mut(), null_mut(), inst, null(),
        );
        if hwnd.is_null() {
            return;
        }
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn randomize_all_shuffles_all_tabs_and_preserves_engine_flags() {
        let orig = Config::sumi();
        let mut a = orig.clone();
        randomize_all(&mut a, 12345);
        assert_eq!(a.preset, orig.preset);
        assert_eq!(a.target_fps, orig.target_fps);
        assert_eq!(a.pause_covered, orig.pause_covered);
        assert_eq!(a.prefer_igpu, orig.prefer_igpu);
        assert_ne!(a.seed, orig.seed);
        assert_ne!(a.bg_rgb, orig.bg_rgb);
        assert_ne!(a.blob_scale, orig.blob_scale);
        assert_ne!(a.tone_scale, orig.tone_scale);
        assert_ne!(a.world_coupling, orig.world_coupling);
        // Round-trips cleanly within every clamp bound
        assert_eq!(Config::parse(&a.to_text()), a);
    }

    #[test]
    fn swap_fx_dynamic_layouts_have_no_overlapping_cells_and_include_core_controls() {
        for kind in 0u32..=4 {
            let ctrls = swap_fx_controls(kind);
            let mut seen = std::collections::HashSet::new();
            let mut has_enable = false;
            let mut has_windows = false;
            let mut has_kind = false;
            let mut has_dur = false;
            for c in ctrls {
                let (col, row, id) = match *c {
                    Control::Slider { col, row, id, .. }
                    | Control::Chips { col, row, id, .. }
                    | Control::Toggle { col, row, id, .. } => (col, row, id),
                };
                assert!(seen.insert((col, row)), "duplicate cell ({col},{row}) in swap_fx kind={kind}");
                assert!(row <= 5, "row {row} overflows preview buttons in swap_fx kind={kind}");
                has_enable |= id == CtrlId::SwapEnabled;
                has_windows |= id == CtrlId::SwapAffectWindows;
                has_kind |= id == CtrlId::SwapAnimKind;
                has_dur |= id == CtrlId::SwapDuration;
            }
            assert!(has_enable && has_windows && has_kind && has_dur, "missing shared header controls for kind={kind}");
        }
        // Screentone Wave hides irrelevant trails/style; Displacement Wave exposes bend strength & edge bias.
        assert!(!swap_fx_controls(2).iter().any(|c| matches!(c, Control::Chips { id: CtrlId::SwapTrails | CtrlId::SwapStyle, .. })));
        assert!(swap_fx_controls(4).iter().any(|c| matches!(c, Control::Slider { id: CtrlId::SwapStrength, .. })));
        assert!(swap_fx_controls(4).iter().any(|c| matches!(c, Control::Slider { id: CtrlId::SwapEdgeBias, .. })));
    }
}
