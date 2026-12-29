//! Organic node-graph Search overlay (`Opt::GraphSearch != 0`).
//!
//! Pressing `Win` opens a full-monitor layered overlay with a breathing central seed blob
//! featuring a crisp procedural magnifying lens (or pulse rings / reticle / cursor).
//! Typing the first letter pops it into an organic multitasking-style metaball node at center;
//! each following letter branches in its own direction (deterministic per-letter or random
//! screen-fitting) linked by glowing edges and optional viscous metaball bridges.
//! Matching apps (from Start's index, including Steam games, wrong-layout & typo suggestions)
//! appear in a framed suggestion card beside the active tip node.
#![allow(unsafe_op_in_unsafe_fn)]

use super::*;
use std::time::Instant;
use windows_sys::Win32::{
    Graphics::Gdi::{
        BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, CreateCompatibleDC, CreateDIBSection,
        CreateFontW, DIB_RGB_COLORS, DT_CALCRECT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
        DT_RIGHT, DT_SINGLELINE, DT_VCENTER, DeleteDC, DeleteObject, DrawTextW, GdiFlush, HBITMAP,
        HDC, HFONT, HGDIOBJ, MONITOR_DEFAULTTONEAREST, MONITORINFO, GetMonitorInfoW,
        MonitorFromPoint, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
    },
    System::Threading::{AttachThreadInput, GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, GetKeyState, SetFocus, VK_CONTROL, VK_DELETE, VK_DOWN, VK_ESCAPE,
            VK_RETURN, VK_TAB, VK_UP,
        },
        WindowsAndMessaging::{
            BringWindowToTop, CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow,
            GWL_USERDATA, GetCursorPos, GetWindowThreadProcessId, HWND_TOPMOST, IDC_ARROW, IsWindow,
            KillTimer, LoadCursorW, RegisterClassW, SWP_SHOWWINDOW, SetForegroundWindow, SetTimer,
            SetWindowLongPtrW, SetWindowPos, ULW_ALPHA, UpdateLayeredWindow, WM_ACTIVATE, WM_CHAR,
            WM_DESTROY, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_RBUTTONDOWN,
            WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        },
    },
};

const CLASS: &str = "topbar_graph_search";
const TIMER_ID: usize = 1;
const FRAME_MS: u32 = 16;
const MAX_NODES: usize = 24;
pub(crate) const COS45: f32 = 0.707_106_77;
/// Ignore transient activation/focus bounces right after opening (Win-key release / foreground handoff).
const FOCUS_GRACE_MS: u128 = 350;
/// Ignore accidental Win-key toggle bounce immediately after opening.
const TOGGLE_DEBOUNCE_MS: u128 = 180;

#[derive(Clone, Debug)]
struct GraphNode {
    ch: char,
    x: f32,
    y: f32,
    angle: f32,
    radius_mul: f32,
    scale: f32,
    scale_vel: f32,
    edge_p: f32,
    leaving: bool,
}

pub(crate) struct Canvas {
    pub(crate) dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    pub(crate) bits: *mut u32,
    pub(crate) w: i32,
    pub(crate) h: i32,
}

impl Canvas {
    pub(crate) unsafe fn new(w: i32, h: i32) -> Option<Self> {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return None;
        }
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: 0, // BI_RGB
            ..zeroed()
        };
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if bmp.is_null() || bits.is_null() {
            DeleteDC(dc);
            return None;
        }
        let old = SelectObject(dc, bmp);
        Some(Self { dc, bmp, old, bits: bits as *mut u32, w, h })
    }

    pub(crate) unsafe fn drop_res(&mut self) {
        if !self.dc.is_null() {
            if !self.old.is_null() {
                SelectObject(self.dc, self.old);
            }
            if !self.bmp.is_null() {
                DeleteObject(self.bmp);
            }
            DeleteDC(self.dc);
            self.dc = null_mut();
            self.bmp = null_mut();
            self.old = null_mut();
            self.bits = null_mut();
        }
    }
}

struct FontCache {
    key: u64,
    letter: HFONT,
    item: HFONT,
    small: HFONT,
    hint: HFONT,
}

impl FontCache {
    pub(crate) unsafe fn drop_res(&mut self) {
        for f in [self.letter, self.item, self.small, self.hint] {
            if !f.is_null() {
                DeleteObject(f);
            }
        }
        self.letter = null_mut();
        self.item = null_mut();
        self.small = null_mut();
        self.hint = null_mut();
    }
}

struct State {
    hwnd: HWND,
    mon_rect: RECT,
    dpr: f32,
    canvas: Option<Canvas>,
    scratch: Option<Canvas>,
    fonts: Option<FontCache>,
    nodes: Vec<GraphNode>,
    hits: Vec<fly::GraphHit>,
    suggestion: Option<(String, String)>,
    sel: usize,
    hover: Option<usize>,
    last_mouse: Option<(i32, i32)>,
    card_pos: Option<(f32, f32)>,
    card_rect: Option<RECT>,
    prev_dirty: Option<RECT>,
    last_dim_key: u32,
    seed: u64,
    open_at: Instant,
    last_tick: Instant,
    icon_tick: u32,
    fg_retries: u8,
    seed_pulse: f32,
    pulse_excluded: bool,
    closing: bool,
}

const PULSE_MS: u32 = 660;
const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;

/// UIPI-safe Z-order guard: when `cyber-bg` falls back to `HWND_TOPMOST` (because UIPI blocks
/// inserting directly beneath an elevated `topbar` HWND), keep `hw` strictly above the visible
/// `WinRustCyberBgScreenFx` overlay so blobs/text/island stay crisp on top of the refraction wave.
pub(crate) unsafe fn keep_above_screenfx(hw: HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GW_HWNDPREV, GetWindow, IsWindowVisible, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    };
    if hw.is_null() {
        return;
    }
    let ov = FindWindowW(wide("WinRustCyberBgScreenFx").as_ptr(), null());
    if ov.is_null() || IsWindowVisible(ov) == 0 {
        return;
    }
    let mut cur = GetWindow(hw, GW_HWNDPREV);
    for _ in 0..16 {
        if cur.is_null() {
            return;
        }
        if cur == ov {
            SetWindowPos(hw, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            return;
        }
        cur = GetWindow(cur, GW_HWNDPREV);
    }
}

/// Signals `cyber-bg`'s DXGI overlay to emit a single radial pulse wave from underneath the seed blob.
unsafe fn trigger_entry_pulse(cx: i32, cy: i32, start_r: u32) {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
        System::{
            Memory::{CreateFileMappingW, FILE_MAP_WRITE, MapViewOfFile, PAGE_READWRITE},
            SystemInformation::GetTickCount,
            Threading::{OpenEventW, SetEvent},
        },
    };
    const PULSE_MAP: &str = "Local\\winrust-graph-pulse";
    const WAKE_EV: &str = "Local\\winrust-island-lens-ev";

    struct PulseIpc {
        _map: windows_sys::Win32::Foundation::HANDLE,
        ptr: *mut u32,
        seq: u32,
    }
    thread_local! {
        static PULSE_IPC: RefCell<Option<PulseIpc>> = const { RefCell::new(None) };
    }
    PULSE_IPC.with_borrow_mut(|slot| {
        if slot.is_none() {
            let h = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                null(),
                PAGE_READWRITE,
                0,
                6 * std::mem::size_of::<u32>() as u32,
                wide(PULSE_MAP).as_ptr(),
            );
            if h.is_null() {
                return;
            }
            let view = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, 6 * std::mem::size_of::<u32>());
            if view.Value.is_null() {
                CloseHandle(h);
                return;
            }
            *slot = Some(PulseIpc { _map: h, ptr: view.Value as *mut u32, seq: 0 });
        }
        let Some(ipc) = slot.as_mut() else { return };
        ipc.seq = ipc.seq.wrapping_add(1).max(1);
        let dst = std::slice::from_raw_parts_mut(ipc.ptr, 6);
        dst[1] = cx as u32;
        dst[2] = cy as u32;
        dst[3] = start_r;
        dst[4] = GetTickCount();
        dst[5] = PULSE_MS;
        std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
        dst[0] = ipc.seq;
    });
    let ev = OpenEventW(0x0002 /* EVENT_MODIFY_STATE */, 0, wide(WAKE_EV).as_ptr());
    if !ev.is_null() {
        SetEvent(ev);
        CloseHandle(ev);
    }
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    static REG_ONCE: Cell<bool> = const { Cell::new(false) };
}

#[inline]
pub(crate) fn smoothstep_f(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

#[inline]
fn next_rand01(seed: &mut u64) -> f32 {
    *seed = splitmix64(*seed);
    ((*seed >> 40) as f32) * (1.0 / ((1u32 << 24) as f32))
}

#[inline]
fn angle_diff(a: f32, b: f32) -> f32 {
    let mut d = (a - b) % std::f32::consts::TAU;
    if d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    } else if d < -std::f32::consts::PI {
        d += std::f32::consts::TAU;
    }
    d.abs()
}

/// Deterministic base direction for a character so fixed-direction mode keeps consistent silhouettes.
pub(crate) fn base_angle_for_char(ch: char) -> f32 {
    let c = ch.to_lowercase().next().unwrap_or(ch);
    let u = c as u32;
    let slot_f = if (b'a' as u32..=b'z' as u32).contains(&u) {
        let i = u - b'a' as u32;
        ((i * 11 + 3) % 26) as f32 / 26.0
    } else if (0x0430..=0x044F).contains(&u) {
        let i = u - 0x0430;
        ((i * 13 + 7) % 32) as f32 / 32.0
    } else if (b'0' as u32..=b'9' as u32).contains(&u) {
        let i = u - b'0' as u32;
        ((i * 3 + 1) % 10) as f32 / 10.0
    } else {
        ((splitmix64(u as u64) >> 40) as f32) / ((1u32 << 24) as f32)
    };
    slot_f * std::f32::consts::TAU
}

fn char_radius_mul(ch: char) -> f32 {
    let h = splitmix64(ch.to_lowercase().next().unwrap_or(ch) as u64);
    let r = (h & 0xFF) as f32 / 255.0;
    match crate::opt(Opt::GraphNodeSpread) {
        1 => 1.0,
        2 => 0.80 + r * 0.42,
        _ => 0.93 + r * 0.16,
    }
}

fn node_radius_px(dpr: f32) -> f32 {
    let base = match crate::opt(Opt::GraphNodeSize) {
        1 => 26.0,
        2 => 42.0,
        3 => 52.0,
        _ => 34.0,
    };
    base * dpr
}

fn seed_radius_mul() -> f32 {
    match crate::opt(Opt::GraphSeedSize) {
        1 => 1.15,
        2 => 1.90,
        3 => 2.30,
        _ => 1.55,
    }
}

fn seed_icon_scale() -> f32 {
    match crate::opt(Opt::GraphSeedIconSize) {
        1 => 0.34,
        2 => 0.56,
        3 => 0.68,
        _ => 0.46,
    }
}

fn edge_step_px(dpr: f32) -> f32 {
    let base = match crate::opt(Opt::GraphEdgeLen) {
        1 => 72.0,
        2 => 126.0,
        3 => 162.0,
        _ => 98.0,
    };
    base * dpr
}

fn edge_core_px(dpr: f32) -> f32 {
    let base = match crate::opt(Opt::GraphEdgeWidth) {
        1 => 1.1,
        2 => 3.2,
        3 => 5.0,
        _ => 2.0,
    };
    base * dpr
}

fn edge_glow_px(dpr: f32) -> f32 {
    let base = match crate::opt(Opt::GraphEdgeGlowSize) {
        1 => 8.0,
        2 => 22.0,
        3 => 32.0,
        _ => 14.0,
    };
    base * dpr
}

pub(crate) fn warp_amp() -> f32 {
    match crate::opt(Opt::GraphWarp) {
        1 => 0.0,
        2 => 0.45,
        3 => 1.75,
        _ => 1.0,
    }
}

pub(crate) fn blob_opacity() -> f32 {
    match crate::opt(Opt::GraphOpacity) {
        1 => 0.65,
        2 => 0.80,
        3 => 1.00,
        _ => 0.92,
    }
}

pub(crate) fn anim_speed() -> f32 {
    match crate::opt(Opt::GraphSpeed) {
        1 => 1.65,
        2 => 0.62,
        _ => 1.0,
    }
}

fn max_results() -> usize {
    match crate::opt(Opt::GraphMaxResults) {
        1 => 4,
        2 => 8,
        3 => 12,
        _ => 6,
    }
}

fn backdrop_dim_alpha() -> u8 {
    match crate::opt(Opt::GraphDim) {
        1 => 1,   // visually clear, still captures click-outside cleanly
        2 => 108, // ~42%
        3 => 154, // ~60%
        4 => 199, // ~78%
        _ => 64,  // ~25%
    }
}

fn card_width_px(dpr: f32) -> f32 {
    let base = match crate::opt(Opt::GraphCardWidth) {
        1 => 220.0,
        2 => 330.0,
        3 => 400.0,
        _ => 268.0,
    };
    base * dpr
}

fn card_opacity() -> f32 {
    match crate::opt(Opt::GraphCardOpacity) {
        1 => 0.72,
        2 => 0.85,
        3 => 1.00,
        _ => 0.94,
    }
}

fn node_font_face() -> &'static str {
    match crate::opt(Opt::GraphFontIdx) {
        1 => "Segoe UI Variable Display",
        2 => "Bahnschrift",
        3 => "Cascadia Code",
        4 => "Consolas",
        5 => "Georgia",
        6 => "Trebuchet MS",
        7 => "Calibri",
        _ => ui_face(),
    }
}

fn letter_size_mul() -> f32 {
    match crate::opt(Opt::GraphLetterSize) {
        1 => 0.74,
        2 => 1.15,
        3 => 1.32,
        _ => 0.94,
    }
}

fn format_node_char(ch: char) -> String {
    match crate::opt(Opt::GraphUppercase) {
        1 => ch.to_uppercase().collect(),
        2 => ch.to_lowercase().collect(),
        _ => ch.to_string(),
    }
}

pub(crate) fn screentone_params(dpr: f32, bg_col: u32, text_col: u32, accent_col: u32, light: bool) -> (f32, u32, f32, f32) {
    let st_cfg = winrust_common::screentone::config();
    let cell_base = match crate::opt(Opt::GraphStScale) {
        1 => 4.5,
        2 => 6.5,
        3 => 9.5,
        4 => 13.0,
        _ => st_cfg.map_or(6.0, |c| c.cell_px),
    };
    let cell = (cell_base * dpr).clamp(3.0, 26.0);
    let dot_col_theme = winrust_common::screentone::theme_dot_color(bg_col, text_col, light);
    let dot_col = match crate::opt(Opt::GraphStTint) {
        1 => accent_col,
        2 => dot_col_theme,
        3 => {
            let (r, g, b) = mix_rgb(accent_col, 0x00FF_FFFF, 0.45);
            (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
        }
        _ => {
            let st_tint = st_cfg.map_or(1, |c| c.tint);
            if st_tint == 0 { dot_col_theme } else { accent_col }
        }
    };
    // Controls outer-threshold & core-threshold spread (dissolve band width).
    let (thresh_outer, thresh_core) = match crate::opt(Opt::GraphStBand) {
        1 => (0.40, 0.56), // tight
        2 => (0.20, 0.62), // wide
        3 => (0.12, 0.68), // dramatic manga halftone halo
        _ => (0.30, 0.62), // normal
    };
    (cell, dot_col, thresh_outer, thresh_core)
}

pub(crate) fn blob_colors(bg_col: u32, text_col: u32, accent_col: u32) -> ((f32, f32, f32), (f32, f32, f32)) {
    match crate::opt(Opt::GraphBlobColor) {
        1 => (mix_rgb(0x0010_0E0E, accent_col, 0.10), color_rgb(text_col)), // deep dark core
        2 => (mix_rgb(bg_col, accent_col, 0.68), (255.0, 255.0, 255.0)), // vivid accent
        3 => (mix_rgb(bg_col, text_col, 0.14), color_rgb(text_col)), // muted soft
        4 => (mix_rgb(bg_col, text_col, 0.85), color_rgb(bg_col)), // light/high contrast ink
        _ => (mix_rgb(bg_col, accent_col, 0.30), color_rgb(text_col)), // theme blend
    }
}

#[inline]
fn active_nodes_count(nodes: &[GraphNode]) -> usize {
    nodes.iter().filter(|n| !n.leaving).count()
}

fn active_query(nodes: &[GraphNode]) -> String {
    nodes.iter().filter(|n| !n.leaving).map(|n| n.ch).collect()
}

/// Computes `(x, y, angle)` for a newly typed letter chained from `prev_pts.last()`.
///
/// - `mode == 0`: fixed direction per letter, gently deflected only when needed to stay inside
///   `bounds` or avoid colliding with an earlier node.
/// - `mode == 1`: random candidate angles scored to fit inside `bounds` and spread cleanly.
pub(crate) fn place_next_node(
    ch: char,
    mode: u32,
    prev_pts: &[(f32, f32)],
    prev_angle: Option<f32>,
    bounds: (f32, f32, f32, f32),
    step: f32,
    seed: &mut u64,
) -> (f32, f32, f32) {
    let (min_x, min_y, max_x, max_y) = bounds;
    let cx = (min_x + max_x) * 0.5;
    let cy = (min_y + max_y) * 0.5;
    let Some(&(px, py)) = prev_pts.last() else {
        return (cx, cy, base_angle_for_char(ch));
    };

    let min_clear = step * 0.72;
    let fit_score = |ang: f32| -> (bool, f32, f32, f32) {
        let nx = px + ang.cos() * step;
        let ny = py + ang.sin() * step;
        let in_b = nx >= min_x && nx <= max_x && ny >= min_y && ny <= max_y;
        let mut min_d = f32::MAX;
        for &(ox, oy) in &prev_pts[..prev_pts.len().saturating_sub(1)] {
            let dx = nx - ox;
            let dy = ny - oy;
            min_d = min_d.min((dx * dx + dy * dy).sqrt());
        }
        let clear = min_d >= min_clear;
        let margin = (nx - min_x).min(max_x - nx).min(ny - min_y).min(max_y - ny);
        let turn_bonus = prev_angle.map_or(0.0, |pa| {
            let back = angle_diff(ang, pa + std::f32::consts::PI);
            if back < 0.75 { -step * 0.9 } else { back.min(1.6) * step * 0.14 }
        });
        let score = (if in_b { 2000.0 } else { -2000.0 })
            + (if clear { 400.0 } else { 0.0 })
            + min_d.min(step * 2.5) * 1.2
            + margin.clamp(-200.0, 260.0) * 0.45
            + turn_bonus;
        (in_b && clear, score, nx, ny)
    };

    if mode == 0 {
        let base = base_angle_for_char(ch);
        for k in 0..=12 {
            let delta = (k as f32) * (std::f32::consts::PI / 12.0);
            let tries = if k == 0 { [base, base] } else { [base + delta, base - delta] };
            let n = if k == 0 { 1 } else { 2 };
            for &ang in &tries[..n] {
                let (ok, _, nx, ny) = fit_score(ang);
                if ok {
                    return (nx, ny, ang);
                }
            }
        }
        let mut best = (f32::NEG_INFINITY, px, py, base);
        for k in 0..24 {
            let ang = base + k as f32 * (std::f32::consts::TAU / 24.0);
            let (_, sc, nx, ny) = fit_score(ang);
            if sc > best.0 {
                best = (sc, nx.clamp(min_x, max_x), ny.clamp(min_y, max_y), ang);
            }
        }
        (best.1, best.2, best.3)
    } else {
        let mut best = (f32::NEG_INFINITY, px, py, 0.0);
        for _ in 0..28 {
            let ang = next_rand01(seed) * std::f32::consts::TAU;
            let (_, sc, nx, ny) = fit_score(ang);
            if sc > best.0 {
                best = (sc, nx.clamp(min_x, max_x), ny.clamp(min_y, max_y), ang);
            }
        }
        (best.1, best.2, best.3)
    }
}

/// Computes the top-left corner `(x, y)` for the suggestion card next to `tip`,
/// honoring `pref_idx` (`0` right, `1` left, `2` below, `3` above) while staying inside `bounds`.
pub(crate) fn place_list_card(
    tip: (f32, f32),
    node_r: f32,
    card_w: f32,
    card_h: f32,
    bounds: (f32, f32, f32, f32),
    nodes: &[(f32, f32)],
    pref_idx: usize,
) -> (f32, f32) {
    let (min_x, min_y, max_x, max_y) = bounds;
    let gap = node_r * 0.72 + 16.0;
    let candidates = [
        (tip.0 + node_r + gap, tip.1 - card_h * 0.5),
        (tip.0 - node_r - gap - card_w, tip.1 - card_h * 0.5),
        (tip.0 - card_w * 0.5, tip.1 + node_r + gap),
        (tip.0 - card_w * 0.5, tip.1 - node_r - gap - card_h),
    ];
    let mut best = (f32::NEG_INFINITY, min_x, min_y);
    for (idx, (cx, cy)) in candidates.into_iter().enumerate() {
        let x = cx.clamp(min_x, (max_x - card_w).max(min_x));
        let y = cy.clamp(min_y, (max_y - card_h).max(min_y));
        let drift = (x - cx).abs() + (y - cy).abs();
        let mut overlap = 0.0_f32;
        for &(nx, ny) in nodes {
            let clx = nx.clamp(x, x + card_w);
            let cly = ny.clamp(y, y + card_h);
            let d = ((nx - clx) * (nx - clx) + (ny - cly) * (ny - cly)).sqrt();
            if d < node_r * 1.15 {
                overlap += (node_r * 1.15 - d) * 3.0;
            }
        }
        let pref = if idx == pref_idx { 80.0 } else { 0.0 };
        let score = pref - overlap - drift * 0.8;
        if score > best.0 {
            best = (score, x, y);
        }
    }
    (best.1, best.2)
}

#[inline]
fn premul_pixel(r: f32, g: f32, b: f32, a: f32) -> u32 {
    let aa = a.clamp(0.0, 1.0);
    let ai = (aa * 255.0 + 0.5) as u32;
    let ri = (r.clamp(0.0, 255.0) * aa + 0.5) as u32;
    let gi = (g.clamp(0.0, 255.0) * aa + 0.5) as u32;
    let bi = (b.clamp(0.0, 255.0) * aa + 0.5) as u32;
    (ai << 24) | (ri << 16) | (gi << 8) | bi
}

#[inline]
pub(crate) fn blend_over_px(dst: u32, sr: f32, sg: f32, sb: f32, sa: f32) -> u32 {
    let a = sa.clamp(0.0, 1.0);
    if a <= 0.002 {
        return dst;
    }
    let da = ((dst >> 24) & 255) as f32 * (1.0 / 255.0);
    let dr = ((dst >> 16) & 255) as f32;
    let dg = ((dst >> 8) & 255) as f32;
    let db = (dst & 255) as f32;
    let inv = 1.0 - a;
    let out_a = a + da * inv;
    let out_r = sr * a + dr * inv;
    let out_g = sg * a + dg * inv;
    let out_b = sb * a + db * inv;
    let ai = (out_a.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
    let ri = out_r.clamp(0.0, 255.0).round() as u32;
    let gi = out_g.clamp(0.0, 255.0).round() as u32;
    let bi = out_b.clamp(0.0, 255.0).round() as u32;
    (ai << 24) | (ri.min(ai) << 16) | (gi.min(ai) << 8) | bi.min(ai)
}

#[inline]
pub(crate) fn color_rgb(c: u32) -> (f32, f32, f32) {
    ((c & 255) as f32, ((c >> 8) & 255) as f32, ((c >> 16) & 255) as f32)
}

#[inline]
fn mix_rgb(a: u32, b: u32, t: f32) -> (f32, f32, f32) {
    let (ar, ag, ab) = color_rgb(a);
    let (br, bg, bb) = color_rgb(b);
    let k = t.clamp(0.0, 1.0);
    (ar + (br - ar) * k, ag + (bg - ag) * k, ab + (bb - ab) * k)
}

unsafe fn ensure_fonts(st: &mut State) {
    let uf = ui_face();
    let nf = node_font_face();
    let nr = node_radius_px(st.dpr);
    let lmul = (letter_size_mul() * 100.0).round() as i32;
    let key = crate::paint::key_of(((st.dpr * 100.0).round() as i32, nr.round() as i32, lmul, nf, uf));
    if st.fonts.as_ref().is_some_and(|f| f.key == key) {
        return;
    }
    if let Some(mut old) = st.fonts.take() {
        old.drop_res();
    }
    let letter_h = -(nr * letter_size_mul()).round().max(16.0) as i32;
    let item_h = -(14.0 * st.dpr).round().max(12.0) as i32;
    let small_h = -(11.0 * st.dpr).round().max(10.0) as i32;
    let hint_h = -(13.5 * st.dpr).round().max(12.0) as i32;
    let fw_u = wide(uf);
    let fw_n = wide(nf);
    st.fonts = Some(FontCache {
        key,
        letter: CreateFontW(letter_h, 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 4, 0, fw_n.as_ptr()),
        item: CreateFontW(item_h, 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 4, 0, fw_u.as_ptr()),
        small: CreateFontW(small_h, 0, 0, 0, 500, 0, 0, 0, 1, 0, 0, 4, 0, fw_u.as_ptr()),
        hint: CreateFontW(hint_h, 0, 0, 0, 500, 0, 0, 0, 1, 0, 0, 4, 0, fw_u.as_ptr()),
    });
}

pub(crate) unsafe fn draw_text_alpha(
    canvas: &mut Canvas,
    scratch: &mut Canvas,
    font: HFONT,
    s: &str,
    dst_rect: RECT,
    col_rgb: (f32, f32, f32),
    alpha: f32,
    flags: u32,
) {
    if s.is_empty() || alpha <= 0.01 {
        return;
    }
    let rw = (dst_rect.right - dst_rect.left).clamp(0, scratch.w);
    let rh = (dst_rect.bottom - dst_rect.top).clamp(0, scratch.h);
    if rw <= 1 || rh <= 1 {
        return;
    }
    let sw = scratch.w as usize;
    let sptr = scratch.bits;
    for y in 0..rh as usize {
        std::ptr::write_bytes(sptr.add(y * sw), 0, rw as usize);
    }
    SelectObject(scratch.dc, font);
    SetBkMode(scratch.dc, TRANSPARENT as i32);
    SetTextColor(scratch.dc, 0x00FF_FFFF);
    let mut tr = RECT { left: 0, top: 0, right: rw, bottom: rh };
    let ws = wide(s);
    DrawTextW(scratch.dc, ws.as_ptr(), -1, &mut tr, flags | DT_NOPREFIX);
    GdiFlush();

    let (cr, cg, cb) = col_rgb;
    let cw = canvas.w as usize;
    let ch = canvas.h as usize;
    let cptr = canvas.bits;
    for y in 0..rh {
        let dy = dst_rect.top + y;
        if dy < 0 || dy as usize >= ch {
            continue;
        }
        let srow = (y as usize) * sw;
        let drow = (dy as usize) * cw;
        for x in 0..rw {
            let dx = dst_rect.left + x;
            if dx < 0 || dx as usize >= cw {
                continue;
            }
            let px = *sptr.add(srow + x as usize);
            let lum = ((px >> 16) & 255).max((px >> 8) & 255).max(px & 255);
            if lum == 0 {
                continue;
            }
            let cov = (lum as f32 * (1.0 / 255.0)) * alpha;
            let dst = cptr.add(drow + dx as usize);
            *dst = blend_over_px(*dst, cr, cg, cb, cov);
        }
    }
}

/// Draws a crisp anti-aliased SDF magnifying glass, pulse rings, reticle, or cursor bar inside the start blob.
unsafe fn draw_seed_visual(
    canvas: &mut Canvas,
    cx: f32,
    cy: f32,
    seed_r: f32,
    dpr: f32,
    time_s: f32,
    pulse: f32,
    ink_rgb: (f32, f32, f32),
    accent_col: u32,
) {
    let icon_mode = crate::opt(Opt::GraphSeedIcon);
    let show_rings = crate::opt(Opt::GraphSeedNoRings) == 0;
    let icon_s = seed_r * seed_icon_scale();
    let (ar, ag, ab) = color_rgb(accent_col);
    let (ir, ig, ib) = ink_rgb;
    let (hr, hg, hb) = mix_rgb(accent_col, 0x00FF_FFFF, 0.45);
    let cw = canvas.w as usize;
    let ch = canvas.h as usize;
    let cptr = canvas.bits;

    let pad = (seed_r * 1.15).ceil() as i32;
    let left = (cx as i32 - pad).max(0);
    let top = (cy as i32 - pad).max(0);
    let right = (cx as i32 + pad).min(canvas.w);
    let bottom = (cy as i32 + pad).min(canvas.h);

    // Precompute two gentle expanding ripple rings + 2 subtle orbiting satellite dots.
    let ph1 = (time_s * 0.55).fract();
    let ph2 = (time_s * 0.55 + 0.5).fract();
    let r_ring1 = seed_r * (0.38 + ph1 * 0.62);
    let a_ring1 = (1.0 - ph1) * 0.34;
    let r_ring2 = seed_r * (0.38 + ph2 * 0.62);
    let a_ring2 = (1.0 - ph2) * 0.28;
    let orb1_a = time_s * 0.95;
    let orb2_a = -time_s * 0.68 + 2.4;
    let orb1 = (cx + orb1_a.cos() * seed_r * 0.78, cy + orb1_a.sin() * seed_r * 0.78);
    let orb2 = (cx + orb2_a.cos() * seed_r * 0.66, cy + orb2_a.sin() * seed_r * 0.66);

    // Magnifying lens geometry (shifted slightly up-left so overall silhouette feels visually centered!).
    let lr = icon_s * 0.54;
    let lcx = cx - icon_s * 0.16;
    let lcy = cy - icon_s * 0.16;
    let ring_w = (3.4 * dpr).max(2.6).min(lr * 0.36);
    let h_dir = std::f32::consts::FRAC_1_SQRT_2;
    let hsx = lcx + h_dir * (lr + ring_w * 0.35);
    let hsy = lcy + h_dir * (lr + ring_w * 0.35);
    let hex = lcx + h_dir * (lr + icon_s * 0.72);
    let hey = lcy + h_dir * (lr + icon_s * 0.72);
    let hdx = hex - hsx;
    let hdy = hey - hsy;
    let h_inv_l2 = 1.0 / (hdx * hdx + hdy * hdy).max(1e-4);
    let handle_r = ring_w * 0.62;
    let glow_r = ring_w * 3.2;

    for y in top..bottom {
        if y < 0 || y as usize >= ch {
            continue;
        }
        let fy = y as f32 + 0.5;
        let dy_c = fy - cy;
        let row = (y as usize) * cw;
        for x in left..right {
            if x < 0 || x as usize >= cw {
                continue;
            }
            let fx = x as f32 + 0.5;
            let dx_c = fx - cx;
            let d_c = (dx_c * dx_c + dy_c * dy_c).sqrt();
            let dst = cptr.add(row + x as usize);
            let mut out = *dst;

            if show_rings {
                // Soft concentric pulse ripples inside the seed blob.
                let w_r = 1.5 * dpr;
                let dr1 = (d_c - r_ring1).abs();
                if dr1 < w_r + 1.0 {
                    let c1 = smoothstep_f(w_r + 0.8, 0.0, dr1) * a_ring1;
                    out = blend_over_px(out, ar, ag, ab, c1);
                }
                let dr2 = (d_c - r_ring2).abs();
                if dr2 < w_r + 1.0 {
                    let c2 = smoothstep_f(w_r + 0.8, 0.0, dr2) * a_ring2;
                    out = blend_over_px(out, hr, hg, hb, c2);
                }
                // Two tiny orbiting accent satellites echoing graph nodes!
                let d1 = (fx - orb1.0).hypot(fy - orb1.1);
                let or1 = 3.2 * dpr;
                if d1 < or1 * 2.5 {
                    let g = (1.0 - d1 / (or1 * 2.5)).max(0.0);
                    out = blend_over_px(out, ar, ag, ab, g * g * 0.45);
                    let c = smoothstep_f(or1 + 0.7, or1 - 0.7, d1);
                    if c > 0.01 {
                        out = blend_over_px(out, hr, hg, hb, c * 0.90);
                    }
                }
                let d2 = (fx - orb2.0).hypot(fy - orb2.1);
                let or2 = 2.3 * dpr;
                if d2 < or2 * 2.4 {
                    let g = (1.0 - d2 / (or2 * 2.4)).max(0.0);
                    out = blend_over_px(out, ar, ag, ab, g * g * 0.35);
                    let c = smoothstep_f(or2 + 0.7, or2 - 0.7, d2);
                    if c > 0.01 {
                        out = blend_over_px(out, ir, ig, ib, c * 0.65);
                    }
                }
            }

            match icon_mode {
                0 => {
                    // Crisp large SDF magnifying glass + tinted glass fill + specular glint arc!
                    let dl = (fx - lcx).hypot(fy - lcy);
                    let d_ring = (dl - lr).abs() - ring_w * 0.5;
                    let u = (((fx - hsx) * hdx + (fy - hsy) * hdy) * h_inv_l2).clamp(0.0, 1.0);
                    let d_hdl = (fx - (hsx + hdx * u)).hypot(fy - (hsy + hdy * u)) - handle_r;
                    let d_ico = d_ring.min(d_hdl);

                    if dl < lr - ring_w * 0.25 {
                        // Delicate translucent glass lens tint + subtle inner reflection arc.
                        let glass_a = 0.14 + 0.06 * (1.0 - dl / lr);
                        out = blend_over_px(out, hr, hg, hb, glass_a);
                        let glint_r = lr * 0.62;
                        let gdx = fx - lcx;
                        let gdy = fy - lcy;
                        if gdx < -0.1 && gdy < -0.1 && (dl - glint_r).abs() < ring_w * 0.45 {
                            let ga = smoothstep_f(ring_w * 0.45, 0.0, (dl - glint_r).abs()) * 0.46;
                            out = blend_over_px(out, 255.0, 255.0, 255.0, ga);
                        }
                    }
                    if d_ico < glow_r && d_ico > 0.0 {
                        let g = 1.0 - (d_ico / glow_r);
                        out = blend_over_px(out, ar, ag, ab, g * g * (0.28 + pulse * 0.14));
                    }
                    if d_ico < 1.0 {
                        let cov = smoothstep_f(0.85, -0.85, d_ico);
                        out = blend_over_px(out, ir, ig, ib, cov * 0.96);
                    }
                }
                1 => {
                    // Pulse core icon: luminous center dot + crisp accent ring.
                    let cr = icon_s * (0.18 + 0.06 * pulse);
                    if d_c < cr * 2.8 {
                        let g = 1.0 - (d_c / (cr * 2.8));
                        out = blend_over_px(out, ar, ag, ab, g * g * 0.62);
                    }
                    let dc = smoothstep_f(cr + 0.8, cr - 0.8, d_c);
                    if dc > 0.01 {
                        out = blend_over_px(out, ir, ig, ib, dc * 0.96);
                    }
                    let rr = (d_c - icon_s * 0.56).abs() - 1.2 * dpr;
                    if rr < 1.0 {
                        let rc = smoothstep_f(0.8, -0.8, rr);
                        out = blend_over_px(out, hr, hg, hb, rc * 0.72);
                    }
                }
                2 => {
                    // Minimalist crosshair reticle.
                    let tick_in = icon_s * 0.24;
                    let tick_out = icon_s * 0.66;
                    let th = 1.6 * dpr;
                    let horiz = dy_c.abs() < th + 0.8 && dx_c.abs() >= tick_in && dx_c.abs() <= tick_out;
                    let vert = dx_c.abs() < th + 0.8 && dy_c.abs() >= tick_in && dy_c.abs() <= tick_out;
                    if horiz || vert {
                        let d_edge = if horiz { dy_c.abs() - th * 0.5 } else { dx_c.abs() - th * 0.5 };
                        let cov = smoothstep_f(0.8, -0.8, d_edge);
                        out = blend_over_px(out, ir, ig, ib, cov * 0.90);
                    }
                    let dot = 2.6 * dpr;
                    if d_c < dot + 1.0 {
                        out = blend_over_px(out, hr, hg, hb, smoothstep_f(dot + 0.7, dot - 0.7, d_c) * 0.95);
                    }
                }
                3 => {
                    // Sleek breathing vertical typing cursor bar.
                    let bh = icon_s * 0.68;
                    let bw = (2.8 * dpr).max(2.0);
                    let blink = 0.35 + 0.65 * ((time_s * 3.1).sin() * 0.5 + 0.5);
                    if dx_c.abs() < bw + 6.0 * dpr && dy_c.abs() < bh + 6.0 * dpr {
                        let d_bar = (dx_c.abs() - bw * 0.5).max(dy_c.abs() - bh);
                        if d_bar > 0.0 && d_bar < 6.0 * dpr {
                            let g = 1.0 - d_bar / (6.0 * dpr);
                            out = blend_over_px(out, ar, ag, ab, g * g * 0.42 * blink);
                        }
                        if d_bar < 1.0 {
                            let cov = smoothstep_f(0.8, -0.8, d_bar);
                            out = blend_over_px(out, ir, ig, ib, cov * blink);
                        }
                    }
                }
                _ => {} // minimal pure organic blob
            }
            *dst = out;
        }
    }
}

/// Fills a rounded rectangle into premultiplied BGRA with optional soft border stroke and halftone rim.
unsafe fn draw_round_card(
    canvas: &mut Canvas,
    rect: RECT,
    rad: f32,
    fill_col: u32,
    fill_alpha: f32,
    border_col: u32,
    border_alpha: f32,
    border_w: f32,
    screentone: bool,
    dpr: f32,
    bg_col: u32,
    text_col: u32,
    accent: u32,
    light: bool,
) {
    let left = rect.left.max(0);
    let top = rect.top.max(0);
    let right = rect.right.min(canvas.w);
    let bottom = rect.bottom.min(canvas.h);
    if right <= left || bottom <= top {
        return;
    }
    let cx = (rect.left + rect.right) as f32 * 0.5;
    let cy = (rect.top + rect.bottom) as f32 * 0.5;
    let hx = (rect.right - rect.left) as f32 * 0.5;
    let hy = (rect.bottom - rect.top) as f32 * 0.5;
    let rr = rad.min(hx).min(hy).max(0.0);
    let (fr, fg, fb) = color_rgb(fill_col);
    let (br, bg, bb) = color_rgb(border_col);

    let (cell, dot_col, _, _) = screentone_params(dpr, bg_col, text_col, accent, light);
    let inv_cell = 1.0 / cell;
    let dc = COS45 * inv_cell;
    let (dr, dg, db) = color_rgb(dot_col);
    let dot_edge = (0.78 * inv_cell).clamp(0.045, 0.16);
    let rim_band = (28.0 * dpr).max(16.0);

    let cw = canvas.w as usize;
    let cptr = canvas.bits;
    for y in top..bottom {
        let fy = y as f32 + 0.5;
        let py = (fy - cy).abs() - hy + rr;
        let row = (y as usize) * cw;
        let mut rx = (left as f32 * COS45 - fy * COS45) * inv_cell;
        let mut ry = (left as f32 * COS45 + fy * COS45) * inv_cell;
        for x in left..right {
            let fx = x as f32 + 0.5;
            let px = (fx - cx).abs() - hx + rr;
            let ex = px.max(0.0);
            let ey = py.max(0.0);
            let d = (ex * ex + ey * ey).sqrt() + px.max(py).min(0.0) - rr;
            let cur_rx = rx;
            let cur_ry = ry;
            rx += dc;
            ry += dc;
            if d > 1.2 {
                continue;
            }
            let cov = smoothstep_f(0.85, -0.85, d);
            let dst = cptr.add(row + x as usize);
            let mut out = blend_over_px(*dst, fr, fg, fb, cov * fill_alpha);

            if screentone && d < -border_w && d > -rim_band {
                let t = (1.0 - ((-d - border_w) / rim_band)).clamp(0.0, 1.0);
                let r_dot = 0.44 * t.sqrt();
                let ux = cur_rx - cur_rx.floor() - 0.5;
                let uy = cur_ry - cur_ry.floor() - 0.5;
                let dd = (ux * ux + uy * uy).sqrt();
                let dcov = smoothstep_f(r_dot + dot_edge, r_dot - dot_edge, dd);
                if dcov > 0.01 {
                    out = blend_over_px(out, dr, dg, db, dcov * 0.25 * cov);
                }
            }

            if border_alpha > 0.01 && border_w > 0.1 {
                let bd = (d + border_w * 0.5).abs() - border_w * 0.5;
                let bcov = smoothstep_f(0.8, -0.8, bd);
                if bcov > 0.01 {
                    out = blend_over_px(out, br, bg, bb, bcov * border_alpha);
                }
            }
            *dst = out;
        }
    }
}

pub(crate) unsafe fn draw_circle_ring(
    canvas: &mut Canvas,
    cx: f32,
    cy: f32,
    r: f32,
    stroke_w: f32,
    col: u32,
    alpha: f32,
) {
    let pad = (r + stroke_w + 2.0).ceil() as i32;
    let left = (cx as i32 - pad).max(0);
    let top = (cy as i32 - pad).max(0);
    let right = (cx as i32 + pad).min(canvas.w);
    let bottom = (cy as i32 + pad).min(canvas.h);
    let (cr, cg, cb) = color_rgb(col);
    let cw = canvas.w as usize;
    let cptr = canvas.bits;
    for y in top..bottom {
        let dy = y as f32 + 0.5 - cy;
        let row = (y as usize) * cw;
        for x in left..right {
            let dx = x as f32 + 0.5 - cx;
            let d = (dx * dx + dy * dy).sqrt();
            let rd = (d - r).abs() - stroke_w * 0.5;
            if rd < 1.1 {
                let cov = smoothstep_f(0.85, -0.85, rd);
                let dst = cptr.add(row + x as usize);
                *dst = blend_over_px(*dst, cr, cg, cb, cov * alpha);
            }
        }
    }
}

fn line_opacity() -> f32 {
    match crate::opt(Opt::GraphLineOpacity) {
        1 => 0.35,
        2 => 0.60,
        3 => 1.00,
        _ => 0.90,
    }
}

fn line_dash_period(dpr: f32) -> f32 {
    let base = match crate::opt(Opt::GraphLineDashLen) {
        1 => 10.0,
        2 => 26.0,
        _ => 17.0,
    };
    base * dpr
}

fn hsv_to_rgb(h_deg: f32, s: f32, v: f32) -> (f32, f32, f32) {
    let h = h_deg.rem_euclid(360.0) / 60.0;
    let c = v * s;
    let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = match h as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    (((r + m) * 255.0).clamp(0.0, 255.0), ((g + m) * 255.0).clamp(0.0, 255.0), ((b + m) * 255.0).clamp(0.0, 255.0))
}

fn resolve_line_color(edge_idx: usize, p_accent: u32, p_text: u32, p_dim: u32) -> (f32, f32, f32) {
    match crate::opt(Opt::GraphLineColor) {
        1 => color_rgb(p_text),
        2 => (248.0, 248.0, 252.0),
        3 => color_rgb(p_dim),
        5 => hsv_to_rgb((edge_idx as f32 * 53.0 + 18.0) % 360.0, 0.68, 0.96),
        6 => {
            let raw = crate::opt(Opt::GraphLineCustomCol);
            if raw != 0 {
                color_rgb(raw & 0x00FF_FFFF)
            } else {
                color_rgb(p_accent)
            }
        }
        _ => color_rgb(p_accent),
    }
}

unsafe fn draw_glow_edge(
    canvas: &mut Canvas,
    a: (f32, f32),
    b: (f32, f32),
    dpr: f32,
    edge_idx: usize,
    p_accent: u32,
    p_text: u32,
    p_dim: u32,
    with_glow: bool,
    spark: f32,
    time_s: f32,
    is_card_link: bool,
) {
    let pattern = if is_card_link { 0 } else { crate::opt(Opt::GraphLinePattern) };
    let color_mode = crate::opt(Opt::GraphLineColor);
    let core_mode = crate::opt(Opt::GraphLineCoreMode);
    let eff_alpha = line_opacity();
    let core_r = edge_core_px(dpr);
    let glow_r = if with_glow { edge_glow_px(dpr) } else { core_r + 1.5 };
    let dash_p = line_dash_period(dpr);
    let extra_pad = match pattern {
        3 => core_r * 2.4 + 4.0 * dpr,
        4 => core_r * 2.2 + 5.0 * dpr,
        6 => 8.0 * dpr + core_r * 2.0,
        _ => 0.0,
    };
    let pad = (glow_r + extra_pad + 4.0).ceil() as i32;
    let left = (a.0.min(b.0) as i32 - pad).max(0);
    let top = (a.1.min(b.1) as i32 - pad).max(0);
    let right = (a.0.max(b.0) as i32 + pad).min(canvas.w);
    let bottom = (a.1.max(b.1) as i32 + pad).min(canvas.h);
    if right <= left || bottom <= top {
        return;
    }
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let l2 = dx * dx + dy * dy;
    if l2 <= 1e-3 {
        return;
    }
    let seg_len = l2.sqrt();
    let inv_len = 1.0 / seg_len;
    let ux = dx * inv_len;
    let uy = dy * inv_len;
    let nx = -uy;
    let ny = ux;

    let base_rgb = resolve_line_color(edge_idx, p_accent, p_text, p_dim);
    let grad_end_rgb = color_rgb(p_text);
    let glow_boost = if crate::opt(Opt::GraphEdgeGlowSize) == 3 { 0.72 } else { 0.48 };
    let sep = core_r * 1.65 + 2.6 * dpr;
    let wave_amp = core_r * 1.45 + 3.6 * dpr;
    let wave_freq = std::f32::consts::TAU / (dash_p * 1.8).max(16.0);
    let arrow_s = seg_len * 0.56;
    let arrow_len = (9.5 * dpr + core_r * 1.8).min(seg_len * 0.36);

    let cw = canvas.w as usize;
    let cptr = canvas.bits;
    for y in top..bottom {
        let fy = y as f32 + 0.5;
        let row = (y as usize) * cw;
        for x in left..right {
            let fx = x as f32 + 0.5;
            let rel_x = fx - a.0;
            let rel_y = fy - a.1;
            let s_raw = rel_x * ux + rel_y * uy;
            let s = s_raw.clamp(0.0, seg_len);
            let u = s * inv_len;
            let d_perp = rel_x * nx + rel_y * ny;
            let d_end = (s_raw - s).abs();

            let (d, local_core) = match pattern {
                1 => {
                    // Rounded dashes.
                    let local_s = s.rem_euclid(dash_p);
                    let dash_w = dash_p * 0.54;
                    let d_along = if local_s <= dash_w {
                        0.0
                    } else {
                        (local_s - dash_w).min(dash_p - local_s)
                    };
                    (d_perp.abs().hypot(d_along).hypot(d_end), core_r)
                }
                7 => {
                    // Animated flowing dashes marching prev -> next.
                    let local_s = (s - time_s * 54.0 * dpr).rem_euclid(dash_p);
                    let dash_w = dash_p * 0.52;
                    let d_along = if local_s <= dash_w {
                        0.0
                    } else {
                        (local_s - dash_w).min(dash_p - local_s)
                    };
                    (d_perp.abs().hypot(d_along).hypot(d_end), core_r)
                }
                2 => {
                    // Dotted glowing beads along the edge.
                    let local_s = s.rem_euclid(dash_p) - dash_p * 0.5;
                    (d_perp.hypot(local_s).hypot(d_end), core_r * 1.35)
                }
                3 => {
                    // Double parallel rails.
                    let d_rail = (d_perp.abs() - sep).abs();
                    (d_rail.hypot(d_end), (core_r * 0.72).max(1.0))
                }
                4 => {
                    // Gentle living sine-wave filament (tapers cleanly to 0 at endpoints).
                    let env = (u * std::f32::consts::PI).sin().clamp(0.0, 1.0);
                    let off = (s * wave_freq - time_s * 3.8).sin() * wave_amp * env;
                    ((d_perp - off).abs().hypot(d_end), core_r)
                }
                5 => {
                    // Tapered manga brush ink line: slender waist, thicker ends.
                    let flare = (2.0 * (u - 0.5)).abs().powf(1.4);
                    let lc = core_r * (0.28 + 1.18 * flare);
                    (d_perp.abs().hypot(d_end), lc)
                }
                6 => {
                    // Solid line + directional chevron arrow pointing prev -> next.
                    let d_line = d_perp.abs().hypot(d_end);
                    let back = arrow_s - s_raw;
                    let d_arrow = if back >= -1.0 && back <= arrow_len {
                        let target_y = back.max(0.0) * 0.62;
                        (d_perp.abs() - target_y).abs()
                    } else {
                        f32::MAX
                    };
                    (d_line.min(d_arrow), core_r)
                }
                _ => (d_perp.abs().hypot(d_end), core_r),
            };

            if d > glow_r {
                continue;
            }
            let (ar, ag, ab) = if color_mode == 4 {
                (
                    base_rgb.0 + (grad_end_rgb.0 - base_rgb.0) * u,
                    base_rgb.1 + (grad_end_rgb.1 - base_rgb.1) * u,
                    base_rgb.2 + (grad_end_rgb.2 - base_rgb.2) * u,
                )
            } else {
                base_rgb
            };
            let (cr, cg, cb) = match core_mode {
                1 => (ar, ag, ab), // pure color
                _ => (ar + (255.0 - ar) * 0.48, ag + (255.0 - ag) * 0.48, ab + (255.0 - ab) * 0.48),
            };

            let dst = cptr.add(row + x as usize);
            let mut out = *dst;
            if with_glow || core_mode == 2 {
                let g = 1.0 - (d / glow_r);
                let boost = if core_mode == 2 { glow_boost * 1.45 } else { glow_boost };
                out = blend_over_px(out, ar, ag, ab, g * g * boost * eff_alpha);
            }
            if core_mode != 2 {
                let core = smoothstep_f(local_core + 1.0, local_core - 0.8, d);
                if core > 0.01 {
                    out = blend_over_px(out, cr, cg, cb, core * eff_alpha);
                }
            }
            *dst = out;
        }
    }

    if spark > 0.02 && with_glow && crate::opt(Opt::GraphNoSpark) == 0 {
        let (cr, cg, cb) = match core_mode {
            1 => base_rgb,
            _ => (base_rgb.0 + (255.0 - base_rgb.0) * 0.52, base_rgb.1 + (255.0 - base_rgb.1) * 0.52, base_rgb.2 + (255.0 - base_rgb.2) * 0.52),
        };
        let sr = (12.0 * dpr + core_r) * spark;
        let sl = (b.0 as i32 - sr.ceil() as i32).max(0);
        let st = (b.1 as i32 - sr.ceil() as i32).max(0);
        let sri = (b.0 as i32 + sr.ceil() as i32).min(canvas.w);
        let sb = (b.1 as i32 + sr.ceil() as i32).min(canvas.h);
        for y in st..sb {
            let dy = y as f32 + 0.5 - b.1;
            let row = (y as usize) * cw;
            for x in sl..sri {
                let dx = x as f32 + 0.5 - b.0;
                let d = (dx * dx + dy * dy).sqrt();
                if d < sr {
                    let k = 1.0 - d / sr;
                    let dst = cptr.add(row + x as usize);
                    *dst = blend_over_px(*dst, cr, cg, cb, k * k * 0.85 * spark * eff_alpha);
                }
            }
        }
    }
}

unsafe fn draw_graph_field(
    canvas: &mut Canvas,
    nodes: &[GraphNode],
    node_r: f32,
    dpr: f32,
    time_s: f32,
    seed_pulse: f32,
    bounds: RECT,
) {
    let p = pal();
    let light = style().light();
    let bg_col = p.bg;
    let text_col = p.text;
    let accent_col = p.accent;
    let use_st = crate::opt(Opt::GraphNoScreentone) == 0;
    let edge_style = crate::opt(Opt::GraphEdgeStyle);
    let draw_bridges = edge_style == 0 || edge_style == 1;
    let w_amp = warp_amp();
    let opacity = blob_opacity();

    let (cell, dot_col, thresh_outer, thresh_core) = screentone_params(dpr, bg_col, text_col, accent_col, light);
    let inv_cell = 1.0 / cell;
    let dc = COS45 * inv_cell;
    let dot_edge = (0.78 * inv_cell).clamp(0.045, 0.16);
    let ((fr, fg, fb), _) = blob_colors(bg_col, text_col, accent_col);
    let (dot_r, dot_g, dot_b) = color_rgb(dot_col);
    let (ar, ag, ab) = color_rgb(accent_col);

    let seed_r = node_r * seed_radius_mul();
    let active_r = if nodes.is_empty() { seed_r } else { node_r };
    let falloff = active_r * if use_st { 1.24 } else { 1.08 };
    let inv_falloff = 1.0 / falloff.max(4.0);
    let bridge_r = node_r * 0.62;
    let inv_bridge_r = 1.0 / bridge_r.max(4.0);

    let mut blobs: Vec<(f32, f32, f32)> = Vec::with_capacity(nodes.len().max(1));
    let mut segs: Vec<(f32, f32, f32, f32, f32)> = Vec::with_capacity(nodes.len());
    if nodes.is_empty() {
        let cx = canvas.w as f32 * 0.5;
        let cy = canvas.h as f32 * 0.5;
        let r = seed_r * (0.98 + seed_pulse * 0.06);
        blobs.push((cx, cy, r));
    } else {
        for (i, n) in nodes.iter().enumerate() {
            let r = node_r * n.radius_mul * n.scale.max(0.0);
            if r > 1.5 {
                blobs.push((n.x, n.y, r));
            }
            if draw_bridges && i > 0 && n.edge_p > 0.02 && !n.leaving && !nodes[i - 1].leaving {
                let prev = &nodes[i - 1];
                let ex = prev.x + (n.x - prev.x) * n.edge_p;
                let ey = prev.y + (n.y - prev.y) * n.edge_p;
                let dx = ex - prev.x;
                let dy = ey - prev.y;
                let l2 = dx * dx + dy * dy;
                if l2 > 1e-2 {
                    segs.push((prev.x, prev.y, dx, dy, 1.0 / l2));
                }
            }
        }
    }
    if blobs.is_empty() {
        return;
    }

    let left = bounds.left.max(0);
    let top = bounds.top.max(0);
    let right = bounds.right.min(canvas.w);
    let bottom = bounds.bottom.min(canvas.h);
    let (bw, bh) = (right - left, bottom - top);
    if bw <= 2 || bh <= 2 {
        return;
    }

    const STEP: usize = 4;
    let gw = (bw as usize + STEP - 1) / STEP + 1;
    let gh = (bh as usize + STEP - 1) / STEP + 1;
    let mut grid = vec![0.0_f32; gw * gh];
    let warp_a = 8.2 * dpr * w_amp;
    let warp_b = 3.2 * dpr * w_amp;

    for gy in 0..gh {
        let fy = (top + (gy * STEP) as i32) as f32;
        let row = gy * gw;
        for gx in 0..gw {
            let fx = (left + (gx * STEP) as i32) as f32;
            let (wx, wy) = if warp_a > 0.01 {
                (
                    fx + (fy * 0.036 + fx * 0.011 + time_s * 1.65).sin() * warp_a
                        + (fy * 0.019 - time_s * 1.10).cos() * warp_b,
                    fy + (fx * 0.032 - fy * 0.013 - time_s * 1.35).cos() * warp_a
                        + (fx * 0.017 + time_s * 0.95).sin() * warp_b,
                )
            } else {
                (fx, fy)
            };
            let mut phi = 0.0_f32;
            for &(bx, by, br) in &blobs {
                let dx = wx - bx;
                let dy = wy - by;
                let d = (dx * dx + dy * dy).sqrt() - br;
                let t = (1.0 - (d * inv_falloff).max(0.0)).clamp(0.0, 1.0);
                phi += t * t;
            }
            if draw_bridges {
                for &(sx, sy, sdx, sdy, inv_l2) in &segs {
                    let u = (((wx - sx) * sdx + (wy - sy) * sdy) * inv_l2).clamp(0.0, 1.0);
                    let px = sx + sdx * u - wx;
                    let py = sy + sdy * u - wy;
                    let d = (px * px + py * py).sqrt();
                    let tb = (1.0 - d * inv_bridge_r).clamp(0.0, 1.0);
                    phi += tb * tb * 0.62;
                }
            }
            grid[row + gx] = phi;
        }
    }

    let eff_outer = if use_st { thresh_outer } else { 0.468 };
    let inv_band = 1.0 / (thresh_core - eff_outer).max(0.04);
    let aa = 0.032_f32;
    let inv_step = 1.0 / STEP as f32;
    let cw = canvas.w as usize;
    let cptr = canvas.bits;

    for ly in 0..bh as usize {
        let gy = ly / STEP;
        let ty = (ly - gy * STEP) as f32 * inv_step;
        let grow0 = gy * gw;
        let grow1 = grow0 + gw;
        let fy = (top + ly as i32) as f32;
        let mut rx = (left as f32 * COS45 - fy * COS45) * inv_cell;
        let mut ry = (left as f32 * COS45 + fy * COS45) * inv_cell;
        let prow = (top + ly as i32) as usize * cw + left as usize;
        for lx in 0..bw as usize {
            let gx = lx / STEP;
            let tx = (lx - gx * STEP) as f32 * inv_step;
            let v00 = grid[grow0 + gx];
            let v10 = grid[grow0 + gx + 1];
            let v01 = grid[grow1 + gx];
            let v11 = grid[grow1 + gx + 1];
            let v0 = v00 + (v10 - v00) * tx;
            let v1 = v01 + (v11 - v01) * tx;
            let phi = v0 + (v1 - v0) * ty;

            let cur_rx = rx;
            let cur_ry = ry;
            rx += dc;
            ry += dc;
            if phi <= eff_outer {
                continue;
            }
            let dst = cptr.add(prow + lx);
            if use_st {
                if phi >= thresh_core {
                    // Tight crisp accent rim inside core boundary (no muddy wide halo).
                    let edge_k = ((phi - thresh_core) * 8.5).clamp(0.0, 1.0);
                    let rr = ar + (fr - ar) * edge_k;
                    let rg = ag + (fg - ag) * edge_k;
                    let rb = ab + (fb - ab) * edge_k;
                    *dst = blend_over_px(*dst, rr, rg, rb, opacity);
                } else {
                    let t = ((phi - eff_outer) * inv_band).clamp(0.0, 1.0);
                    let r_dot = 0.72 * t.sqrt();
                    let max_d = r_dot + dot_edge;
                    let cx = cur_rx - cur_rx.floor() - 0.5;
                    let cy = cur_ry - cur_ry.floor() - 0.5;
                    let d2 = cx * cx + cy * cy;
                    if d2 >= max_d * max_d {
                        continue;
                    }
                    let dist = d2.sqrt();
                    let cov = smoothstep_f(max_d, r_dot - dot_edge, dist);
                    if cov > 0.008 {
                        *dst = blend_over_px(*dst, dot_r, dot_g, dot_b, cov * opacity * 0.96);
                    }
                }
            } else {
                let cov = smoothstep_f(0.50 - aa, 0.50 + aa, phi);
                if cov > 0.008 {
                    *dst = blend_over_px(*dst, fr, fg, fb, cov * opacity);
                }
            }
        }
    }
}

fn graph_bounds_rect(nodes: &[GraphNode], mon_w: i32, mon_h: i32, node_r: f32) -> RECT {
    let base_r = if nodes.is_empty() { node_r * seed_radius_mul() } else { node_r };
    let extra = if crate::opt(Opt::GraphStBand) == 3 { 2.9 } else { 2.45 };
    let pad = (base_r * extra).ceil() as i32;
    if nodes.is_empty() {
        let cx = mon_w / 2;
        let cy = mon_h / 2;
        return RECT {
            left: (cx - pad).max(0),
            top: (cy - pad).max(0),
            right: (cx + pad).min(mon_w),
            bottom: (cy + pad).min(mon_h),
        };
    }
    let mut l = mon_w;
    let mut t = mon_h;
    let mut r = 0;
    let mut b = 0;
    for n in nodes {
        l = l.min(n.x.floor() as i32 - pad);
        t = t.min(n.y.floor() as i32 - pad);
        r = r.max(n.x.ceil() as i32 + pad);
        b = b.max(n.y.ceil() as i32 + pad);
    }
    RECT {
        left: l.max(0),
        top: t.max(0),
        right: r.min(mon_w),
        bottom: b.min(mon_h),
    }
}

fn union_rect(a: Option<RECT>, b: RECT) -> RECT {
    match a {
        Some(a) => RECT {
            left: a.left.min(b.left),
            top: a.top.min(b.top),
            right: a.right.max(b.right),
            bottom: a.bottom.max(b.bottom),
        },
        None => b,
    }
}

unsafe fn render(st: &mut State) {
    let (mon_w, mon_h) = (st.mon_rect.right - st.mon_rect.left, st.mon_rect.bottom - st.mon_rect.top);
    if st.canvas.is_none() {
        st.canvas = Canvas::new(mon_w, mon_h);
    }
    if st.scratch.is_none() {
        st.scratch = Canvas::new((480.0 * st.dpr).round() as i32, (160.0 * st.dpr).round() as i32);
    }
    ensure_fonts(st);
    let (Some(canvas), Some(scratch)) = (st.canvas.as_mut(), st.scratch.as_mut()) else { return };
    let dim_a = backdrop_dim_alpha();
    let dim_px = premul_pixel(0.0, 0.0, 0.0, dim_a as f32 / 255.0);
    let dim_key = (dim_a as u32) | ((mon_w as u32) << 8) | ((mon_h as u32) << 20);
    if st.last_dim_key != dim_key {
        let total = (mon_w as usize) * (mon_h as usize);
        let slice = std::slice::from_raw_parts_mut(canvas.bits, total);
        slice.fill(dim_px);
        st.prev_dirty = None;
        st.last_dim_key = dim_key;
    } else if let Some(pd) = st.prev_dirty {
        let l = pd.left.max(0) as usize;
        let t = pd.top.max(0) as usize;
        let r = pd.right.min(mon_w) as usize;
        let b = pd.bottom.min(mon_h) as usize;
        if r > l && b > t {
            let cw = mon_w as usize;
            for y in t..b {
                let row = std::slice::from_raw_parts_mut(canvas.bits.add(y * cw + l), r - l);
                row.fill(dim_px);
            }
        }
    }

    let dpr = st.dpr;
    let node_r = node_radius_px(dpr);
    let time_s = st.open_at.elapsed().as_secs_f32() * anim_speed();
    let p = pal();
    let light = style().light();
    let (_, ink_rgb) = blob_colors(p.bg, p.text, p.accent);
    let use_st = crate::opt(Opt::GraphNoScreentone) == 0;
    let card_st = use_st && crate::opt(Opt::GraphCardNoScreentone) == 0;
    let card_rings = crate::opt(Opt::GraphCardNoRings) == 0;
    let edge_style = crate::opt(Opt::GraphEdgeStyle);
    let with_glow = crate::opt(Opt::GraphNoGlow) == 0;

    let g_bounds = graph_bounds_rect(&st.nodes, mon_w, mon_h, node_r);
    let mut cur_dirty = g_bounds;

    // 1. Organic metaball blob field (+ optional dissolving 45° Ben-Day screentone).
    draw_graph_field(canvas, &st.nodes, node_r, dpr, time_s, st.seed_pulse, g_bounds);

    // 2. Glowing connector edges between consecutive letter nodes.
    if edge_style == 0 || edge_style == 2 {
        for i in 1..st.nodes.len() {
            let a = &st.nodes[i - 1];
            let b = &st.nodes[i];
            if a.leaving || b.leaving || b.edge_p <= 0.01 {
                continue;
            }
            let ex = a.x + (b.x - a.x) * b.edge_p;
            let ey = a.y + (b.y - a.y) * b.edge_p;
            let spark = if b.edge_p < 0.99 { 1.0 - b.edge_p * 0.3 } else { 0.0 };
            draw_glow_edge(canvas, (a.x, a.y), (ex, ey), dpr, i - 1, p.accent, p.text, p.dim, with_glow, spark, time_s, false);
        }
    }

    // 3. Draw suggestion list card next to the active tip node, OR draw rich Start blob visual!
    let active_idx = st.nodes.iter().rposition(|n| !n.leaving);
    let has_query = active_idx.is_some();
    let card_rows = st.hits.len().max(usize::from(st.suggestion.is_some()));
    st.card_rect = None;
    let mut icon_draws: Vec<(HICON, f32, f32, f32)> = Vec::new();
    let Some(fonts) = st.fonts.as_ref() else { return };

    if has_query {
        let tip = active_idx.map(|i| (st.nodes[i].x, st.nodes[i].y)).unwrap();
        let row_h = (44.0 * dpr).round();
        let pad_y = (10.0 * dpr).round();
        let card_w = card_width_px(dpr).round();
        let card_h = if card_rows > 0 {
            card_rows as f32 * row_h + pad_y * 2.0
        } else {
            row_h + pad_y * 2.0
        };
        let pts: Vec<(f32, f32)> = st.nodes.iter().filter(|n| !n.leaving).map(|n| (n.x, n.y)).collect();
        let m_pad = 18.0 * dpr;
        let pref_idx = crate::opt(Opt::GraphCardPos).min(3) as usize;
        let (tx, ty) = place_list_card(
            tip,
            node_r,
            card_w,
            card_h,
            (m_pad, m_pad, mon_w as f32 - m_pad, mon_h as f32 - m_pad),
            &pts,
            pref_idx,
        );
        let (cx, cy) = match st.card_pos {
            Some((ox, oy)) => {
                let k = (0.28 * anim_speed()).clamp(0.14, 0.55);
                (ox + (tx - ox) * k, oy + (ty - oy) * k)
            }
            None => (tx, ty),
        };
        st.card_pos = Some((cx, cy));
        let cr = RECT {
            left: cx.round() as i32,
            top: cy.round() as i32,
            right: (cx + card_w).round() as i32,
            bottom: (cy + card_h).round() as i32,
        };
        st.card_rect = Some(cr);
        let c_pad = (24.0 * dpr).ceil() as i32;
        let cr_dirty = RECT {
            left: (cr.left - c_pad).max(0),
            top: (cr.top - c_pad).max(0),
            right: (cr.right + c_pad).min(mon_w),
            bottom: (cr.bottom + c_pad).min(mon_h),
        };
        cur_dirty = union_rect(Some(cur_dirty), cr_dirty);

        let card_ax = tip.0.clamp(cr.left as f32, cr.right as f32);
        let card_ay = tip.1.clamp(cr.top as f32, cr.bottom as f32);
        if crate::opt(Opt::GraphNoCardLine) == 0 && (with_glow || edge_style != 1) {
            let dx = card_ax - tip.0;
            let dy = card_ay - tip.1;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist > node_r + 2.0 {
                let sx = tip.0 + dx / dist * (node_r * 0.92);
                let sy = tip.1 + dy / dist * (node_r * 0.92);
                draw_glow_edge(canvas, (sx, sy), (card_ax, card_ay), dpr, st.nodes.len(), p.accent, p.text, p.dim, with_glow, 0.0, time_s, true);
            }
        }

        let card_rad = (crate::fly::panel_radius_px() as f32).clamp(6.0, 22.0 * dpr);
        let (border_col, border_alpha, border_w) = match crate::opt(Opt::GraphCardBorder) {
            1 => (p.dim, 0.45, (1.1 * dpr).max(1.0)),
            2 => (p.accent, 0.0, 0.0),
            _ => (p.accent, 0.72, (1.6 * dpr).max(1.0)),
        };
        draw_round_card(
            canvas,
            cr,
            card_rad,
            p.bg,
            card_opacity(),
            border_col,
            border_alpha,
            border_w,
            card_st,
            dpr,
            p.bg,
            p.text,
            p.accent,
            light,
        );

        let icon_s = (26.0 * dpr).round();
        let ring_r = icon_s * 0.62;
        if !st.hits.is_empty() {
            for (i, hit) in st.hits.iter().enumerate() {
                let top_y = cr.top as f32 + pad_y + i as f32 * row_h;
                let row_rc = RECT {
                    left: cr.left + (8.0 * dpr).round() as i32,
                    top: top_y.round() as i32,
                    right: cr.right - (8.0 * dpr).round() as i32,
                    bottom: (top_y + row_h).round() as i32,
                };
                let selected = i == st.sel;
                let hovered = st.hover == Some(i);
                if selected || hovered {
                    draw_round_card(
                        canvas,
                        row_rc,
                        (card_rad * 0.6).max(6.0),
                        p.accent,
                        if selected { 0.24 } else { 0.11 },
                        p.accent,
                        if selected { 0.55 } else { 0.0 },
                        (1.0 * dpr).max(1.0),
                        false,
                        dpr,
                        p.bg,
                        p.text,
                        p.accent,
                        light,
                    );
                }
                let ic_cx = row_rc.left as f32 + 22.0 * dpr;
                let ic_cy = (row_rc.top + row_rc.bottom) as f32 * 0.5;
                if card_rings {
                    draw_circle_ring(
                        canvas,
                        ic_cx,
                        ic_cy,
                        ring_r,
                        if selected { (1.8 * dpr).max(1.2) } else { (1.2 * dpr).max(1.0) },
                        if selected { p.accent } else { p.dim },
                        if selected { 0.92 } else { 0.45 },
                    );
                }
                if !hit.icon.is_null() {
                    icon_draws.push((hit.icon, ic_cx - icon_s * 0.5, ic_cy - icon_s * 0.5, icon_s));
                }
                let txt_rc = RECT {
                    left: (ic_cx + ring_r + 10.0 * dpr).round() as i32,
                    top: row_rc.top,
                    right: row_rc.right - (if selected { 28.0 } else { 10.0 } * dpr).round() as i32,
                    bottom: row_rc.bottom,
                };
                draw_text_alpha(
                    canvas,
                    scratch,
                    fonts.item,
                    &hit.name,
                    txt_rc,
                    color_rgb(p.text),
                    if selected { 1.0 } else { 0.86 },
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
                );
                if selected {
                    let ret_rc = RECT {
                        left: row_rc.right - (28.0 * dpr).round() as i32,
                        top: row_rc.top,
                        right: row_rc.right - (8.0 * dpr).round() as i32,
                        bottom: row_rc.bottom,
                    };
                    draw_text_alpha(
                        canvas,
                        scratch,
                        fonts.small,
                        "↵",
                        ret_rc,
                        color_rgb(p.accent),
                        0.95,
                        DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
                    );
                }
            }
        } else if let Some((word, app_name)) = st.suggestion.clone() {
            let row_rc = RECT {
                left: cr.left + (8.0 * dpr).round() as i32,
                top: (cr.top as f32 + pad_y).round() as i32,
                right: cr.right - (8.0 * dpr).round() as i32,
                bottom: (cr.top as f32 + pad_y + row_h).round() as i32,
            };
            draw_round_card(
                canvas,
                row_rc,
                (card_rad * 0.6).max(6.0),
                p.accent,
                0.20,
                p.accent,
                0.55,
                (1.0 * dpr).max(1.0),
                false,
                dpr,
                p.bg,
                p.text,
                p.accent,
                light,
            );
            let label = format!("{} → {}", word, app_name);
            draw_text_alpha(
                canvas,
                scratch,
                fonts.item,
                &label,
                RECT { left: row_rc.left + (12.0 * dpr) as i32, right: row_rc.right - (36.0 * dpr) as i32, ..row_rc },
                color_rgb(p.text),
                0.96,
                DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS,
            );
            draw_text_alpha(
                canvas,
                scratch,
                fonts.small,
                "Tab",
                RECT { left: row_rc.right - (36.0 * dpr) as i32, right: row_rc.right - (8.0 * dpr) as i32, ..row_rc },
                color_rgb(p.accent),
                0.9,
                DT_RIGHT | DT_VCENTER | DT_SINGLELINE,
            );
        } else {
            let msg = t!("Ничего не найдено", "No matches");
            let rc = RECT {
                left: cr.left + (14.0 * dpr) as i32,
                top: cr.top,
                right: cr.right - (14.0 * dpr) as i32,
                bottom: cr.bottom,
            };
            draw_text_alpha(canvas, scratch, fonts.hint, msg, rc, color_rgb(p.dim), 0.85, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }
    } else {
        st.card_pos = None;
        let cx = mon_w as f32 * 0.5;
        let cy = mon_h as f32 * 0.5;
        let seed_r = node_r * seed_radius_mul() * (0.98 + st.seed_pulse * 0.06);
        draw_seed_visual(canvas, cx, cy, seed_r, dpr, time_s, st.seed_pulse, ink_rgb, p.accent);
        if crate::opt(Opt::GraphSeedNoHint) == 0 {
            let hw = (140.0 * dpr).round() as i32;
            let hint_y = (cy + seed_r + (if use_st { 34.0 } else { 22.0 }) * dpr).round() as i32;
            let hint_rc = RECT { left: cx.round() as i32 - hw, top: hint_y, right: cx.round() as i32 + hw, bottom: hint_y + (28.0 * dpr).round() as i32 };
            cur_dirty = union_rect(Some(cur_dirty), hint_rc);
            draw_text_alpha(
                canvas,
                scratch,
                fonts.hint,
                t!("Начните вводить…", "Type to search…"),
                hint_rc,
                color_rgb(p.text),
                0.80 + st.seed_pulse * 0.12,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
    }

    // 4. Optional active-tip ring & letter glyphs centered inside each node blob.
    let tip_hl = crate::opt(Opt::GraphTipHighlight);
    for (i, n) in st.nodes.iter().enumerate() {
        if n.scale <= 0.18 {
            continue;
        }
        let is_tip = Some(i) == active_idx;
        if is_tip && tip_hl == 0 {
            let rr = node_r * n.radius_mul * n.scale * 0.90;
            draw_circle_ring(canvas, n.x, n.y, rr, (1.8 * dpr).max(1.2), p.accent, 0.72 * n.scale.clamp(0.0, 1.0));
        }
        let s = format_node_char(n.ch);
        let half = (node_r * n.radius_mul * n.scale * 1.15).round() as i32;
        let tr = RECT {
            left: n.x.round() as i32 - half,
            top: n.y.round() as i32 - half,
            right: n.x.round() as i32 + half,
            bottom: n.y.round() as i32 + half,
        };
        let glyph_col = if is_tip && tip_hl == 1 {
            mix_rgb(p.text, 0x00FF_FFFF, 0.35)
        } else {
            ink_rgb
        };
        draw_text_alpha(
            canvas,
            scratch,
            fonts.letter,
            &s,
            tr,
            glyph_col,
            (if is_tip { 1.0 } else { 0.88 }) * n.scale.clamp(0.0, 1.0),
            DT_CENTER | DT_VCENTER | DT_SINGLELINE,
        );
    }

    // 5. Real app icons via GDI+ (preserves premultiplied alpha natively!).
    if !icon_draws.is_empty() {
        for (ic, x, y, s) in icon_draws {
            crate::mac::draw_icon(canvas.dc, ic, x, y, s, 0.0);
        }
    }

    st.prev_dirty = Some(cur_dirty);
    let _ = DT_CALCRECT;

    let dst = POINT { x: st.mon_rect.left, y: st.mon_rect.top };
    let size = SIZE { cx: mon_w, cy: mon_h };
    let src = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
    UpdateLayeredWindow(st.hwnd, null_mut(), &dst, &size, canvas.dc, &src, 0, &blend, ULW_ALPHA);
}

unsafe fn refresh_results(st: &mut State) {
    let q = active_query(&st.nodes);
    if q.is_empty() {
        st.hits.clear();
        st.suggestion = None;
        st.sel = 0;
        st.hover = None;
        return;
    }
    let (hits, suggestion) = fly::graph_query(&q, max_results());
    st.hits = hits;
    st.suggestion = suggestion;
    if st.hits.is_empty() || st.sel >= st.hits.len() {
        st.sel = 0;
    }
    st.hover = None;
    st.last_mouse = None;
}

unsafe fn push_char(st: &mut State, ch: char) {
    if active_nodes_count(&st.nodes) >= MAX_NODES {
        return;
    }
    let mode = crate::opt(Opt::GraphDirMode);
    let step = edge_step_px(st.dpr);
    let node_r = node_radius_px(st.dpr);
    let mon_w = (st.mon_rect.right - st.mon_rect.left) as f32;
    let mon_h = (st.mon_rect.bottom - st.mon_rect.top) as f32;
    let pad = node_r * 1.8 + 20.0 * st.dpr;
    let prev_pts: Vec<(f32, f32)> = st.nodes.iter().filter(|n| !n.leaving).map(|n| (n.x, n.y)).collect();
    let prev_angle = st.nodes.iter().rev().find(|n| !n.leaving).map(|n| n.angle);
    let (x, y, angle) = place_next_node(
        ch,
        mode,
        &prev_pts,
        prev_angle,
        (pad, pad, (mon_w - pad).max(pad), (mon_h - pad).max(pad)),
        step,
        &mut st.seed,
    );
    let no_bounce = crate::opt(Opt::GraphNoBounce) != 0;
    st.nodes.push(GraphNode {
        ch,
        x,
        y,
        angle,
        radius_mul: char_radius_mul(ch),
        scale: if no_bounce { 1.0 } else { 0.12 },
        scale_vel: if no_bounce { 0.0 } else { 5.5 },
        edge_p: if prev_pts.is_empty() || no_bounce { 1.0 } else { 0.0 },
        leaving: false,
    });
    st.sel = 0;
    refresh_results(st);
}

unsafe fn pop_char(st: &mut State) {
    if let Some(n) = st.nodes.iter_mut().rev().find(|n| !n.leaving) {
        n.leaving = true;
        refresh_results(st);
    }
}

unsafe fn clear_chars(st: &mut State) {
    for n in &mut st.nodes {
        n.leaving = true;
    }
    refresh_results(st);
}

unsafe fn rebuild_query(st: &mut State, q: &str) {
    st.nodes.clear();
    for ch in q.chars().take(MAX_NODES) {
        push_char(st, ch);
    }
}

unsafe fn tick(st: &mut State) {
    let now = Instant::now();
    let dt = (now - st.last_tick).as_secs_f32().clamp(0.004, 0.05) * anim_speed();
    st.last_tick = now;
    st.seed_pulse = (st.open_at.elapsed().as_secs_f32() * 2.2).sin() * 0.5 + 0.5;
    if st.pulse_excluded {
        unsafe { keep_above_screenfx(st.hwnd) };
        if st.open_at.elapsed().as_millis() >= PULSE_MS as u128 + 80 {
            unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::SetWindowDisplayAffinity(st.hwnd, 0);
            }
            st.pulse_excluded = false;
        }
    }
    let no_bounce = crate::opt(Opt::GraphNoBounce) != 0;

    for n in &mut st.nodes {
        if n.leaving {
            n.scale = (n.scale - dt * 7.0).max(0.0);
            n.edge_p = (n.edge_p - dt * 6.5).max(0.0);
        } else if no_bounce {
            n.scale = 1.0;
            n.scale_vel = 0.0;
            n.edge_p = 1.0;
        } else {
            let force = (1.0 - n.scale) * 185.0 - n.scale_vel * 16.5;
            n.scale_vel += force * dt;
            n.scale = (n.scale + n.scale_vel * dt).clamp(0.0, 1.35);
            if (n.scale - 1.0).abs() < 0.004 && n.scale_vel.abs() < 0.02 {
                n.scale = 1.0;
                n.scale_vel = 0.0;
            }
            if n.edge_p < 1.0 {
                n.edge_p = (n.edge_p + dt * 6.0).min(1.0);
            }
        }
    }
    st.nodes.retain(|n| !(n.leaving && n.scale <= 0.02));

    st.icon_tick = st.icon_tick.wrapping_add(1);
    if st.fg_retries > 0 && st.icon_tick <= 6 {
        if GetForegroundWindow() != st.hwnd {
            force_foreground(st.hwnd);
        }
        st.fg_retries = st.fg_retries.saturating_sub(1);
    }
    if st.icon_tick % 4 == 0 && !st.hits.is_empty() && fly::graph_poll_icons() {
        refresh_results(st);
    }

    render(st);
}

unsafe fn force_foreground(hw: HWND) {
    let _ = AllowSetForegroundWindow(windows_sys::Win32::System::Threading::GetCurrentProcessId());
    let fg = GetForegroundWindow();
    let my_tid = GetCurrentThreadId();
    let fg_tid = if !fg.is_null() { GetWindowThreadProcessId(fg, null_mut()) } else { 0 };
    if fg_tid != 0 && fg_tid != my_tid {
        AttachThreadInput(fg_tid, my_tid, 1);
        BringWindowToTop(hw);
        SetForegroundWindow(hw);
        SetFocus(hw);
        AttachThreadInput(fg_tid, my_tid, 0);
    } else {
        BringWindowToTop(hw);
        SetForegroundWindow(hw);
        SetFocus(hw);
    }
}

unsafe fn hit_row_at(st: &State, x: i32, y: i32) -> Option<usize> {
    let cr = st.card_rect?;
    if x < cr.left || x >= cr.right || y < cr.top || y >= cr.bottom {
        return None;
    }
    let dpr = st.dpr;
    let pad_y = (10.0 * dpr).round();
    let row_h = (44.0 * dpr).round();
    let idx = ((y as f32 - cr.top as f32 - pad_y) / row_h).floor() as isize;
    if idx >= 0 && (idx as usize) < st.hits.len() {
        Some(idx as usize)
    } else {
        None
    }
}

unsafe fn point_inside_ui(st: &State, x: i32, y: i32) -> bool {
    if let Some(cr) = st.card_rect {
        if x >= cr.left && x < cr.right && y >= cr.top && y < cr.bottom {
            return true;
        }
    }
    let r = node_radius_px(st.dpr) * 1.15;
    if st.nodes.is_empty() {
        let cx = (st.mon_rect.right - st.mon_rect.left) as f32 * 0.5;
        let cy = (st.mon_rect.bottom - st.mon_rect.top) as f32 * 0.5;
        return (x as f32 - cx).hypot(y as f32 - cy) <= r * seed_radius_mul() * 1.25;
    }
    st.nodes.iter().any(|n| (x as f32 - n.x).hypot(y as f32 - n.y) <= r * n.radius_mul)
}

enum PendingLaunch {
    Hit(fly::GraphHit),
    Suggested(String),
}

/// Extracts the currently selected app/suggestion without holding `STATE` across window teardown or process launch.
fn take_launch_action(st: &mut State) -> Option<PendingLaunch> {
    if let Some(hit) = st.hits.get(st.sel).cloned() {
        st.closing = true;
        return Some(PendingLaunch::Hit(hit));
    }
    if let Some((_, app_name)) = st.suggestion.clone() {
        st.closing = true;
        return Some(PendingLaunch::Suggested(app_name));
    }
    None
}

unsafe fn execute_launch(action: PendingLaunch) {
    close();
    match action {
        PendingLaunch::Hit(hit) => {
            fly::graph_launch(&hit);
        }
        PendingLaunch::Suggested(app_name) => {
            let _ = fly::graph_launch_by_name(&app_name);
        }
    }
}

unsafe extern "system" fn wnd_proc(hw: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_TIMER if wp == TIMER_ID => {
            let _ = STATE.try_with(|cell| {
                if let Ok(mut slot) = cell.try_borrow_mut() {
                    if let Some(st) = slot.as_mut() {
                        if !st.closing {
                            tick(st);
                        }
                    }
                }
            });
            0
        }
        WM_CHAR => {
            let code = wp as u32;
            match code {
                0x1B => {
                    close();
                }
                0x08 => {
                    let ctrl = GetAsyncKeyState(VK_CONTROL as i32) < 0 || GetKeyState(VK_CONTROL as i32) < 0;
                    let _ = STATE.try_with(|cell| {
                        if let Ok(mut slot) = cell.try_borrow_mut() {
                            if let Some(st) = slot.as_mut() {
                                if ctrl {
                                    clear_chars(st);
                                } else {
                                    pop_char(st);
                                }
                                render(st);
                            }
                        }
                    });
                }
                0x0D => {
                    // Extract launch target and release `STATE` BEFORE calling DestroyWindow or launching the app!
                    // Previously DestroyWindow fired WM_DESTROY synchronously while `STATE` was mutably borrowed,
                    // causing a RefCell BorrowMutError panic that crashed topbar and took down the desktop.
                    let action = STATE
                        .try_with(|cell| cell.try_borrow_mut().ok().and_then(|mut s| s.as_mut().and_then(take_launch_action)))
                        .ok()
                        .flatten();
                    if let Some(act) = action {
                        execute_launch(act);
                    }
                }
                0x09 => {
                    let _ = STATE.try_with(|cell| {
                        if let Ok(mut slot) = cell.try_borrow_mut() {
                            if let Some(st) = slot.as_mut() {
                                if st.hits.is_empty() {
                                    if let Some((word, _)) = st.suggestion.clone() {
                                        rebuild_query(st, &word);
                                        render(st);
                                    }
                                } else {
                                    st.sel = (st.sel + 1) % st.hits.len();
                                    render(st);
                                }
                            }
                        }
                    });
                }
                _ => {
                    if let Some(ch) = char::from_u32(code) {
                        if !ch.is_control() {
                            let _ = STATE.try_with(|cell| {
                                if let Ok(mut slot) = cell.try_borrow_mut() {
                                    if let Some(st) = slot.as_mut() {
                                        push_char(st, ch);
                                        render(st);
                                    }
                                }
                            });
                        }
                    }
                }
            }
            0
        }
        WM_KEYDOWN => {
            match wp as u16 {
                VK_ESCAPE => close(),
                VK_UP => {
                    let _ = STATE.try_with(|cell| {
                        if let Ok(mut slot) = cell.try_borrow_mut() {
                            if let Some(st) = slot.as_mut() {
                                if !st.hits.is_empty() {
                                    st.sel = st.sel.saturating_sub(1);
                                    render(st);
                                }
                            }
                        }
                    });
                }
                VK_DOWN => {
                    let _ = STATE.try_with(|cell| {
                        if let Ok(mut slot) = cell.try_borrow_mut() {
                            if let Some(st) = slot.as_mut() {
                                if !st.hits.is_empty() {
                                    st.sel = (st.sel + 1).min(st.hits.len() - 1);
                                    render(st);
                                }
                            }
                        }
                    });
                }
                VK_DELETE => {
                    let _ = STATE.try_with(|cell| {
                        if let Ok(mut slot) = cell.try_borrow_mut() {
                            if let Some(st) = slot.as_mut() {
                                clear_chars(st);
                                render(st);
                            }
                        }
                    });
                }
                VK_RETURN | VK_TAB => {}
                _ => {}
            }
            0
        }
        WM_MOUSEMOVE => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            let _ = STATE.try_with(|cell| {
                if let Ok(mut slot) = cell.try_borrow_mut() {
                    if let Some(st) = slot.as_mut() {
                        // Do not auto-focus/hover the row sitting under a static cursor when the list appears;
                        // wait until the user actually moves the pointer.
                        let Some((lx, ly)) = st.last_mouse else {
                            st.last_mouse = Some((x, y));
                            return;
                        };
                        if (x - lx).abs() + (y - ly).abs() < 2 {
                            return;
                        }
                        st.last_mouse = Some((x, y));
                        let h = hit_row_at(st, x, y);
                        if h != st.hover {
                            st.hover = h;
                            if let Some(idx) = h {
                                st.sel = idx;
                            }
                            render(st);
                        }
                    }
                }
            });
            0
        }
        WM_LBUTTONDOWN => {
            let x = (lp & 0xFFFF) as i16 as i32;
            let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
            let mut action: Option<PendingLaunch> = None;
            let mut do_close = false;
            let _ = STATE.try_with(|cell| {
                if let Ok(mut slot) = cell.try_borrow_mut() {
                    if let Some(st) = slot.as_mut() {
                        if let Some(idx) = hit_row_at(st, x, y) {
                            st.sel = idx;
                            action = take_launch_action(st);
                        } else if st.hits.is_empty() && st.suggestion.is_some() {
                            if let Some(cr) = st.card_rect {
                                if x >= cr.left && x < cr.right && y >= cr.top && y < cr.bottom {
                                    action = take_launch_action(st);
                                    return;
                                }
                            }
                            if !point_inside_ui(st, x, y) {
                                do_close = true;
                            }
                        } else if !point_inside_ui(st, x, y) {
                            do_close = true;
                        }
                    }
                }
            });
            if let Some(act) = action {
                execute_launch(act);
            } else if do_close {
                close();
            }
            0
        }
        WM_RBUTTONDOWN => {
            close();
            0
        }
        WM_ACTIVATE if (wp & 0xFFFF) == 0 => {
            let should_close = STATE
                .try_with(|cell| {
                    cell.try_borrow().ok().is_some_and(|s| {
                        s.as_ref().is_some_and(|st| {
                            !st.closing && st.open_at.elapsed().as_millis() >= FOCUS_GRACE_MS
                        })
                    })
                })
                .unwrap_or(false);
            if should_close {
                close();
            }
            0
        }
        WM_KILLFOCUS => {
            let should_close = STATE
                .try_with(|cell| {
                    cell.try_borrow().ok().is_some_and(|s| {
                        s.as_ref().is_some_and(|st| {
                            !st.closing && st.open_at.elapsed().as_millis() >= FOCUS_GRACE_MS
                        })
                    })
                })
                .unwrap_or(false);
            if should_close {
                close();
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hw, TIMER_ID);
            windows_sys::Win32::UI::WindowsAndMessaging::SetWindowDisplayAffinity(hw, 0);
            SetWindowLongPtrW(hw, GWL_USERDATA, 0);
            let _ = STATE.try_with(|cell| {
                if let Ok(mut slot) = cell.try_borrow_mut() {
                    if let Some(mut st) = slot.take() {
                        if let Some(mut c) = st.canvas.take() {
                            c.drop_res();
                        }
                        if let Some(mut s) = st.scratch.take() {
                            s.drop_res();
                        }
                        if let Some(mut f) = st.fonts.take() {
                            f.drop_res();
                        }
                    }
                }
            });
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

fn ensure_class() {
    if REG_ONCE.replace(true) {
        return;
    }
    unsafe {
        let cname = wide(CLASS);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: GetModuleHandleW(null()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: cname.as_ptr(),
            ..zeroed()
        };
        RegisterClassW(&wc);
    }
}

pub(crate) fn is_open() -> bool {
    STATE
        .try_with(|cell| {
            cell.try_borrow()
                .ok()
                .is_some_and(|slot| slot.as_ref().is_some_and(|s| !s.closing && unsafe { IsWindow(s.hwnd) } != 0))
        })
        .unwrap_or(false)
}

pub(crate) unsafe fn close() {
    let hw = STATE
        .try_with(|cell| {
            if let Ok(mut slot) = cell.try_borrow_mut() {
                if let Some(st) = slot.as_mut() {
                    st.closing = true;
                    return st.hwnd;
                }
            }
            null_mut()
        })
        .unwrap_or(null_mut());
    if !hw.is_null() && IsWindow(hw) != 0 {
        DestroyWindow(hw);
    }
}

pub(crate) unsafe fn toggle() {
    let open_age_ms = STATE
        .try_with(|cell| {
            cell.try_borrow().ok().and_then(|slot| {
                slot.as_ref()
                    .filter(|s| !s.closing && IsWindow(s.hwnd) != 0)
                    .map(|s| s.open_at.elapsed().as_millis())
            })
        })
        .ok()
        .flatten();
    if let Some(age) = open_age_ms {
        // Ignore switch bounce / double-post right after opening so Win key doesn't flash and close immediately.
        if age >= TOGGLE_DEBOUNCE_MS {
            close();
        }
        return;
    }
    open();
}

pub(crate) unsafe fn open() {
    if is_open() {
        close();
    }
    ensure_class();
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon, &mut mi) == 0 {
        return;
    }
    let mr = mi.rcMonitor;
    let (mw, mh) = (mr.right - mr.left, mr.bottom - mr.top);
    let cname = wide(CLASS);
    let hw = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
        cname.as_ptr(),
        wide("Graph Search").as_ptr(),
        WS_POPUP,
        mr.left,
        mr.top,
        mw,
        mh,
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if hw.is_null() {
        return;
    }
    let dpr = (sc(100) as f32 / 100.0).max(1.0);
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0xA5A5_1234_u64, |d| d.as_nanos() as u64);
    let now = Instant::now();
    let st = State {
        hwnd: hw,
        mon_rect: mr,
        dpr,
        canvas: None,
        scratch: None,
        fonts: None,
        nodes: Vec::new(),
        hits: Vec::new(),
        suggestion: None,
        sel: 0,
        hover: None,
        last_mouse: None,
        card_pos: None,
        card_rect: None,
        prev_dirty: None,
        last_dim_key: u32::MAX,
        seed: splitmix64(seed),
        open_at: now,
        last_tick: now,
        icon_tick: 0,
        fg_retries: 3,
        seed_pulse: 0.5,
        pulse_excluded: true,
        closing: false,
    };
    // Exclude overlay from DXGI capture during the brief entry pulse so zero blob/dim halo smears outward.
    windows_sys::Win32::UI::WindowsAndMessaging::SetWindowDisplayAffinity(hw, WDA_EXCLUDEFROMCAPTURE);
    STATE.set(Some(st));
    let _ = fly::graph_poll_icons();
    STATE.with_borrow_mut(|slot| {
        if let Some(st) = slot.as_mut() {
            render(st);
        }
    });
    let start_r = (node_radius_px(dpr) * seed_radius_mul()).round().max(24.0) as u32;
    // Show `hw` as topmost FIRST (it already has WDA_EXCLUDEFROMCAPTURE set above) so `cyber-bg`
    // can immediately place the DXGI pulse overlay directly below the visible Graph Search window.
    SetWindowPos(hw, HWND_TOPMOST, mr.left, mr.top, mw, mh, SWP_SHOWWINDOW);
    trigger_entry_pulse(mr.left + mw / 2, mr.top + mh / 2, start_r);
    force_foreground(hw);
    SetTimer(hw, TIMER_ID, FRAME_MS, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_letter_direction_is_deterministic_and_varied() {
        let a1 = base_angle_for_char('t');
        let a2 = base_angle_for_char('T');
        assert!((a1 - a2).abs() < 1e-6, "case should share direction");
        assert!((base_angle_for_char('t') - base_angle_for_char('e')).abs() > 0.2);
        assert!((base_angle_for_char('e') - base_angle_for_char('r')).abs() > 0.2);
        let bounds = (80.0, 80.0, 1840.0, 1000.0);
        let mut s1 = 1u64;
        let mut s2 = 99999u64;
        let p0 = [(960.0, 540.0)];
        let r1 = place_next_node('e', 0, &p0, Some(a1), bounds, 96.0, &mut s1);
        let r2 = place_next_node('e', 0, &p0, Some(a1), bounds, 96.0, &mut s2);
        assert!((r1.0 - r2.0).abs() < 1e-4 && (r1.1 - r2.1).abs() < 1e-4);
    }

    #[test]
    fn random_direction_stays_in_bounds_and_avoids_overlap() {
        let bounds = (100.0, 100.0, 500.0, 400.0);
        let mut seed = 42u64;
        let mut pts = vec![(300.0, 250.0)];
        let mut prev_a = None;
        for ch in "terminal".chars() {
            let (nx, ny, ang) = place_next_node(ch, 1, &pts, prev_a, bounds, 90.0, &mut seed);
            assert!(nx >= bounds.0 && nx <= bounds.2, "x out of bounds: {nx}");
            assert!(ny >= bounds.1 && ny <= bounds.3, "y out of bounds: {ny}");
            pts.push((nx, ny));
            prev_a = Some(ang);
        }
        assert_eq!(pts.len(), 9);
    }

    #[test]
    fn suggestion_list_clamps_inside_monitor_and_flips_when_near_right_edge() {
        let bounds = (20.0, 20.0, 1000.0, 700.0);
        let (rx, ry) = place_list_card((500.0, 350.0), 34.0, 260.0, 200.0, bounds, &[(500.0, 350.0)], 0);
        assert!(rx > 534.0, "prefers right side when space allows");
        assert!(ry >= bounds.1 && ry + 200.0 <= bounds.3);

        let (lx, ly) = place_list_card((940.0, 350.0), 34.0, 260.0, 200.0, bounds, &[(940.0, 350.0)], 0);
        assert!(lx + 260.0 <= 940.0, "flips left near right edge");
        assert!(lx >= bounds.0 && ly >= bounds.1 && ly + 200.0 <= bounds.3);

        let (bx, by) = place_list_card((500.0, 350.0), 34.0, 260.0, 180.0, bounds, &[(500.0, 350.0)], 2);
        assert!(by > 384.0 && bx >= bounds.0 && bx + 260.0 <= bounds.2, "honors below preference");
    }

    #[test]
    fn fixed_mode_deflects_cleanly_at_screen_corner() {
        let bounds = (80.0, 80.0, 500.0, 400.0);
        let mut seed = 7u64;
        let pts = [(82.0, 82.0)];
        let (nx, ny, _) = place_next_node('a', 0, &pts, None, bounds, 96.0, &mut seed);
        assert!(nx >= bounds.0 && nx <= bounds.2 && ny >= bounds.1 && ny <= bounds.3);
    }
}
