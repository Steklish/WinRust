//! Shared organic smooth-metaball liquid-ink & 45° Ben-Day halftone silhouette renderer
//! for the Taskbar (`Opt::GraphBar`) and Dynamic Island (`Opt::GraphIsland`).
//!
//! Uses the exact silky low-frequency dual-sine metaball potential field of `graph_search`
//! and `graph_quick` — deep matte dark ink core, crisp tight warm-accent inner rim, and wide
//! outward dissolving 45° Ben-Day halftone dots evaporating cleanly to zero on EVERY edge.
//! All buttons, icons, clocks, and labels inside stay 100% crisp, clickable, and stationary.

use crate::graph_search::{
    COS45, anim_speed, blob_colors, color_rgb, screentone_params, smoothstep_f, warp_amp,
};
use crate::{Opt, opt};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::Gdi::{
        AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
        CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
        ReleaseDC, SelectObject,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, GetWindowRect, IsWindowVisible, KillTimer,
        RegisterClassW, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SWP_SHOWWINDOW, SetTimer, SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow,
        WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT, WS_POPUP,
    },
};

const SWP_HIDEWINDOW_FLAG: u32 = 0x0080;
const BAR_HALO_TIMER: usize = 77;
const BAR_HALO_FRAME_MS: u32 = 33; // ~30 fps gentle organic breathing

#[inline]
pub(crate) fn bar_active() -> bool {
    opt(Opt::GraphBar) != 0 && !crate::style().glass() && !crate::vert()
}

#[inline]
pub(crate) fn island_active() -> bool {
    opt(Opt::GraphIsland) != 0
}

/// Returns the solid matte ink `COLORREF` (`0x00BBGGRR`) matching the metaball core.
pub(crate) fn bar_core_colorref() -> u32 {
    let p = crate::pal();
    let ((fr, fg, fb), _) = blob_colors(p.bg, p.text, p.accent);
    let r = fr.round().clamp(0.0, 255.0) as u32;
    let g = fg.round().clamp(0.0, 255.0) as u32;
    let b = fb.round().clamp(0.0, 255.0) as u32;
    r | (g << 8) | (b << 16)
}

/// Spacious transparent dissolve apron `(pad_x, pad_top, pad_bot)` around the taskbar pill
/// so the 45° halftone dots evaporate completely to 0 alpha with zero flat edge clipping.
pub(crate) fn bar_pad_logical(at_top: bool, is_floating: bool) -> (i32, i32, i32) {
    let band = match opt(Opt::GraphStBand) {
        1 => 36,
        2 => 62,
        3 => 76,
        _ => 50,
    };
    let outer_face = if is_floating { (band * 55 / 100).max(20) } else { 0 };
    if at_top {
        (band + 8, outer_face, band)
    } else {
        (band + 8, band, outer_face)
    }
}

/// Spacious transparent dissolve apron `(pad_x, pad_top, pad_bot)` around the Dynamic Island.
pub(crate) fn island_pad_logical(is_notch: bool) -> (i32, i32, i32) {
    let band = match opt(Opt::GraphStBand) {
        1 => 38,
        2 => 64,
        3 => 78,
        _ => 52,
    };
    (band + 4, if is_notch { 0 } else { band - 4 }, band)
}

/// Signed distance to a rounded box centered at `(cx, cy)` with half-extents `(hx, hy)` and radius `rad`.
#[inline]
fn sd_round_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, rad: f32) -> f32 {
    let r = rad.min(hx).min(hy).max(0.5);
    let qx = (px - cx).abs() - (hx - r).max(0.0);
    let qy = (py - cy).abs() - (hy - r).max(0.0);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// Evaluates the smooth low-frequency liquid-ink metaball warp matching `graph_search.rs`
/// and `graph_quick.rs` (zero sawtooth zig-zags!).
#[inline]
fn fluid_warp(fx: f32, fy: f32, time_s: f32, dpr: f32, w_amp: f32) -> (f32, f32) {
    let eff_amp = if w_amp <= 0.01 { 0.45 } else { w_amp };
    let t = if w_amp <= 0.01 { 0.0 } else { time_s };
    let wa = 7.2 * dpr * eff_amp;
    let wb = 2.8 * dpr * eff_amp;
    let wx = fx
        + (fy * 0.022 + fx * 0.008 + t * 1.15).sin() * wa
        + (fy * 0.013 - t * 0.85).cos() * wb;
    let wy = fy
        + (fx * 0.019 - fy * 0.009 - t * 1.05).cos() * wa
        + (fx * 0.011 + t * 0.75).sin() * wb;
    (wx, wy)
}

/// Evaluates a smooth organic metaball field around a rounded-capsule core `(cx, cy, hx, hy, rad)`.
/// Optional `flat_top` anchors the silhouette cleanly to the top screen edge (notch island);
/// optional `flat_bot` anchors the silhouette cleanly to the bottom screen edge (docked taskbar).
#[inline]
fn eval_capsule_field(
    fx: f32,
    fy: f32,
    cx: f32,
    cy: f32,
    hx: f32,
    hy: f32,
    rad: f32,
    falloff: f32,
    flat_top: bool,
    flat_bot: bool,
    time_s: f32,
    dpr: f32,
    w_amp: f32,
    thresh_core: f32,
) -> (f32, f32) {
    let (mut wx, mut wy) = fluid_warp(fx, fy, time_s, dpr, w_amp);

    // Gently keep screen-anchored edges flush so the ink hugs the bezel naturally.
    if flat_top && fy < cy {
        let pin = ((fy - (cy - hy)) / hy.max(1.0)).clamp(0.0, 1.0);
        wx = fx + (wx - fx) * pin;
        wy = fy + (wy - fy) * pin;
    } else if flat_bot && fy > cy {
        let pin = (((cy + hy) - fy) / hy.max(1.0)).clamp(0.0, 1.0);
        wx = fx + (wx - fx) * pin;
        wy = fy + (wy - fy) * pin;
    }

    let qy = if flat_top && wy < cy {
        -hy + 1.0
    } else if flat_bot && wy > cy {
        hy - 1.0
    } else {
        wy - cy
    };
    let d_core = sd_round_box(wx, cy + qy, cx, cy, hx, hy, rad);

    // Add gentle broad rolling metaball swells along the span so wide bars/islands feel
    // sculptural and alive like Graph Quick Settings (never rigid straight tubes!).
    let swell_amp = 4.6 * dpr * if w_amp <= 0.01 { 0.55 } else { w_amp.clamp(0.4, 1.35) };
    let t = if w_amp <= 0.01 { 0.0 } else { time_s };
    let swell = ((fx / dpr.max(1.0)) * 0.014 + t * 0.65).sin() * swell_amp
        + ((fx / dpr.max(1.0)) * 0.026 - t * 0.48).cos() * (swell_amp * 0.45);
    let end_fade = (1.0 - ((wx - cx).abs() / hx.max(1.0)).powf(2.0)).clamp(0.0, 1.0);
    let d = d_core - swell * end_fade;

    let inv_f = 1.0 / falloff.max(8.0);
    let u = (1.0 - (d * inv_f).max(0.0)).clamp(0.0, 1.0);
    // Smooth quadratic potential matching `graph_search.rs` so dots taper organically all the way to 0!
    let phi = if d <= 0.0 {
        thresh_core + (-d * inv_f).clamp(0.0, 1.0) * 0.55
    } else {
        thresh_core * (u * u)
    };
    (phi, d)
}

/// Renders the taskbar's FULL surrounding organic liquid-ink metaball envelope + dissolving
/// 45° Ben-Day halftone cloud into premultiplied ARGB (`0xAARRGGBB`).
/// Placed directly *behind* `bar_hwnd` so the taskbar pill merges 100% seamlessly with zero seam!
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_bar_halo_pixels(
    win_w: usize,
    win_h: usize,
    pad_x: f32,
    pad_top: f32,
    core_w: f32,
    core_h: f32,
    at_top: bool,
    is_floating: bool,
    dpr: f32,
    time_s: f32,
    bg_col: u32,
    text_col: u32,
    accent_col: u32,
    light: bool,
) -> Vec<u32> {
    if win_w == 0 || win_h == 0 {
        return Vec::new();
    }
    let use_st = opt(Opt::GraphNoScreentone) == 0;
    let w_amp = warp_amp();
    let (cell, dot_col, thresh_outer, thresh_core) = screentone_params(dpr, bg_col, text_col, accent_col, light);
    let inv_cell = 1.0 / cell;
    let dc = COS45 * inv_cell;
    let dot_edge = (0.78 * inv_cell).clamp(0.045, 0.16);
    let ((fr, fg, fb), _) = blob_colors(bg_col, text_col, accent_col);
    let (dot_r, dot_g, dot_b) = color_rgb(dot_col);
    let (ar, ag, ab) = color_rgb(accent_col);

    // Core capsule matches `bar_hwnd` pill snugly, with a subtle +4px ink cushion around the edge
    // so there is never a gap at the rounded pill corners.
    let cx = pad_x + core_w * 0.5;
    let cy = pad_top + core_h * 0.5;
    let hx = (core_w * 0.5 + 3.0 * dpr).max(4.0);
    let hy = (core_h * 0.5 + 2.0 * dpr).max(4.0);
    let rad = (core_h * 0.5).min(hx).min(24.0 * dpr).max(4.0);
    let pad_main = if at_top {
        (win_h as f32 - pad_top - core_h).max(16.0)
    } else {
        pad_top.max(16.0)
    };
    let falloff = (pad_x.min(pad_main) * (if use_st { 0.88 } else { 0.52 })).max(14.0);
    let eff_outer = if use_st { thresh_outer * 0.72 } else { 0.48 };
    let inv_band = 1.0 / (thresh_core - eff_outer).max(0.05);
    let flat_top = at_top && !is_floating;
    let flat_bot = !at_top && !is_floating;

    let mut out = vec![0u32; win_w * win_h];
    // Evaluate potential field on a 4x4 grid + bilinear interpolation (fast & buttery smooth!).
    const STEP: usize = 4;
    let gw = (win_w + STEP - 1) / STEP + 1;
    let gh = (win_h + STEP - 1) / STEP + 1;
    let mut grid = vec![0.0_f32; gw * gh];
    for gy in 0..gh {
        let fy = (gy * STEP) as f32;
        let row = gy * gw;
        for gx in 0..gw {
            let fx = (gx * STEP) as f32;
            let (phi, _) = eval_capsule_field(
                fx, fy, cx, cy, hx, hy, rad, falloff, flat_top, flat_bot, time_s, dpr, w_amp, thresh_core,
            );
            grid[row + gx] = phi;
        }
    }

    let inv_step = 1.0 / STEP as f32;
    for ly in 0..win_h {
        let gy = ly / STEP;
        let ty = (ly - gy * STEP) as f32 * inv_step;
        let grow0 = gy * gw;
        let grow1 = grow0 + gw;
        let fy = ly as f32;
        let mut rx = (-fy * COS45) * inv_cell;
        let mut ry = (fy * COS45) * inv_cell;
        let row = ly * win_w;
        for lx in 0..win_w {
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
            if use_st {
                if phi >= thresh_core {
                    let edge_k = ((phi - thresh_core) * 8.0).clamp(0.0, 1.0);
                    let rr = (ar + (fr - ar) * edge_k).round().clamp(0.0, 255.0) as u32;
                    let rg = (ag + (fg - ag) * edge_k).round().clamp(0.0, 255.0) as u32;
                    let rb = (ab + (fb - ab) * edge_k).round().clamp(0.0, 255.0) as u32;
                    out[row + lx] = (255u32 << 24) | (rr << 16) | (rg << 8) | rb;
                } else {
                    let t = ((phi - eff_outer) * inv_band).clamp(0.0, 1.0);
                    let r_dot = 0.72 * t.sqrt();
                    let max_d = r_dot + dot_edge;
                    let cx_d = cur_rx - cur_rx.floor() - 0.5;
                    let cy_d = cur_ry - cur_ry.floor() - 0.5;
                    let d2 = cx_d * cx_d + cy_d * cy_d;
                    if d2 >= max_d * max_d {
                        continue;
                    }
                    let dist = d2.sqrt();
                    let cov = smoothstep_f(max_d, r_dot - dot_edge, dist);
                    let a = (cov * 245.0).round().clamp(0.0, 255.0) as u32;
                    if a == 0 {
                        continue;
                    }
                    let af = a as f32 / 255.0;
                    let rr = (dot_r * af).round().clamp(0.0, 255.0) as u32;
                    let rg = (dot_g * af).round().clamp(0.0, 255.0) as u32;
                    let rb = (dot_b * af).round().clamp(0.0, 255.0) as u32;
                    out[row + lx] = (a << 24) | (rr << 16) | (rg << 8) | rb;
                }
            } else {
                let cov = smoothstep_f(0.48, 0.54, phi);
                let a = (cov * 255.0).round().clamp(0.0, 255.0) as u32;
                if a == 0 {
                    continue;
                }
                let af = a as f32 / 255.0;
                let rr = (fr * af).round().clamp(0.0, 255.0) as u32;
                let rg = (fg * af).round().clamp(0.0, 255.0) as u32;
                let rb = (fb * af).round().clamp(0.0, 255.0) as u32;
                out[row + lx] = (a << 24) | (rr << 16) | (rg << 8) | rb;
            }
        }
    }
    out
}

/// Paints the Dynamic Island's smooth organic liquid-ink metaball silhouette + wide dissolving
/// 45° Ben-Day halftone dot cloud into `px` (non-premultiplied `0x00RRGGBB`) and `mask` (`0..=255`).
/// Call BEFORE GDI draws text/icons/buttons so all content stays razor-sharp and stationary!
#[allow(clippy::too_many_arguments)]
pub(crate) fn paint_island_graph_bg(
    px: &mut [u32],
    mask: &mut [u8],
    win_w: usize,
    win_h: usize,
    pad_x: f32,
    pad_top: f32,
    pad_bot: f32,
    core_w: f32,
    core_h: f32,
    is_notch: bool,
    time_s: f32,
    dpr: f32,
    bg_col: u32,
    text_col: u32,
    accent_col: u32,
    light: bool,
) {
    if win_w == 0 || win_h == 0 || px.len() < win_w * win_h || mask.len() < win_w * win_h {
        return;
    }
    let use_st = opt(Opt::GraphNoScreentone) == 0;
    let w_amp = warp_amp();
    let (cell, dot_col, thresh_outer, thresh_core) = screentone_params(dpr, bg_col, text_col, accent_col, light);
    let inv_cell = 1.0 / cell;
    let dc = COS45 * inv_cell;
    let dot_edge = (0.78 * inv_cell).clamp(0.045, 0.16);
    let ((fr, fg, fb), _) = blob_colors(bg_col, text_col, accent_col);
    let (dot_r, dot_g, dot_b) = color_rgb(dot_col);
    let (ar, ag, ab) = color_rgb(accent_col);

    let cx = pad_x + core_w * 0.5;
    let cy = pad_top + core_h * 0.5;
    let hx = (core_w * 0.5 + 6.0 * dpr).max(6.0);
    let hy = (core_h * 0.5 + (if is_notch { 0.0 } else { 4.0 * dpr })).max(6.0);
    let rad = (core_h * 0.5).min(hx).min(28.0 * dpr).max(6.0);
    let falloff = (pad_x.min(pad_bot) * (if use_st { 0.86 } else { 0.52 })).max(14.0);
    let eff_outer = if use_st { thresh_outer * 0.72 } else { 0.48 };
    let inv_band = 1.0 / (thresh_core - eff_outer).max(0.05);

    const STEP: usize = 4;
    let gw = (win_w + STEP - 1) / STEP + 1;
    let gh = (win_h + STEP - 1) / STEP + 1;
    let mut grid = vec![0.0_f32; gw * gh];
    for gy in 0..gh {
        let fy = (gy * STEP) as f32;
        let row = gy * gw;
        for gx in 0..gw {
            let fx = (gx * STEP) as f32;
            let (phi, _) = eval_capsule_field(
                fx, fy, cx, cy, hx, hy, rad, falloff, is_notch, false, time_s, dpr, w_amp, thresh_core,
            );
            grid[row + gx] = phi;
        }
    }

    px.fill(0);
    mask.fill(0);
    let inv_step = 1.0 / STEP as f32;
    for ly in 0..win_h {
        let gy = ly / STEP;
        let ty = (ly - gy * STEP) as f32 * inv_step;
        let grow0 = gy * gw;
        let grow1 = grow0 + gw;
        let fy = ly as f32;
        let mut rx = (-fy * COS45) * inv_cell;
        let mut ry = (fy * COS45) * inv_cell;
        let row = ly * win_w;
        for lx in 0..win_w {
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
            if use_st {
                if phi >= thresh_core {
                    let edge_k = ((phi - thresh_core) * 8.0).clamp(0.0, 1.0);
                    let rr = (ar + (fr - ar) * edge_k).round().clamp(0.0, 255.0) as u32;
                    let rg = (ag + (fg - ag) * edge_k).round().clamp(0.0, 255.0) as u32;
                    let rb = (ab + (fb - ab) * edge_k).round().clamp(0.0, 255.0) as u32;
                    px[row + lx] = (rr << 16) | (rg << 8) | rb;
                    mask[row + lx] = 255;
                } else {
                    let t = ((phi - eff_outer) * inv_band).clamp(0.0, 1.0);
                    let r_dot = 0.72 * t.sqrt();
                    let max_d = r_dot + dot_edge;
                    let cx_d = cur_rx - cur_rx.floor() - 0.5;
                    let cy_d = cur_ry - cur_ry.floor() - 0.5;
                    let d2 = cx_d * cx_d + cy_d * cy_d;
                    if d2 >= max_d * max_d {
                        continue;
                    }
                    let dist = d2.sqrt();
                    let cov = smoothstep_f(max_d, r_dot - dot_edge, dist);
                    let a = (cov * 245.0).round().clamp(0.0, 255.0) as u8;
                    if a > 0 {
                        let rr = dot_r.round().clamp(0.0, 255.0) as u32;
                        let rg = dot_g.round().clamp(0.0, 255.0) as u32;
                        let rb = dot_b.round().clamp(0.0, 255.0) as u32;
                        px[row + lx] = (rr << 16) | (rg << 8) | rb;
                        mask[row + lx] = a;
                    }
                }
            } else {
                let cov = smoothstep_f(0.48, 0.54, phi);
                let a = (cov * 255.0).round().clamp(0.0, 255.0) as u8;
                if a > 0 {
                    let rr = fr.round().clamp(0.0, 255.0) as u32;
                    let rg = fg.round().clamp(0.0, 255.0) as u32;
                    let rb = fb.round().clamp(0.0, 255.0) as u32;
                    px[row + lx] = (rr << 16) | (rg << 8) | rb;
                    mask[row + lx] = a;
                }
            }
        }
    }
}

// ---------- Seamless Full-Envelope Taskbar Halo Window (directly behind `bar_hwnd`) ----------

struct HaloState {
    hwnd: HWND,
    bar_hwnd: HWND,
    pos: (i32, i32, i32, i32),
    shown: bool,
    timer_on: bool,
    static_key: u64,
    start: Instant,
}

thread_local! {
    static BAR_HALO: RefCell<Option<HaloState>> = const { RefCell::new(None) };
    static REG_ONCE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

unsafe extern "system" fn halo_proc(hw: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == windows_sys::Win32::UI::WindowsAndMessaging::WM_TIMER && wp == BAR_HALO_TIMER {
        let bar_hw = BAR_HALO.with_borrow(|slot| slot.as_ref().map_or(null_mut(), |s| s.bar_hwnd));
        if !bar_hw.is_null() {
            sync_bar_crest(bar_hw);
        }
        return 0;
    }
    DefWindowProcW(hw, msg, wp, lp)
}

unsafe fn ensure_halo_hwnd() -> HWND {
    if let Some(hw) = BAR_HALO.with_borrow(|s| s.as_ref().map(|c| c.hwnd)) && !hw.is_null() {
        return hw;
    }
    let hi = GetModuleHandleW(null());
    let cls = crate::wide("topbar_graph_bar_halo");
    if !REG_ONCE.replace(true) {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(halo_proc),
            hInstance: hi,
            lpszClassName: cls.as_ptr(),
            ..zeroed()
        };
        RegisterClassW(&wc);
    }
    let hw = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        cls.as_ptr(),
        null(),
        WS_POPUP,
        0,
        0,
        1,
        1,
        null_mut(),
        null_mut(),
        hi,
        null(),
    );
    if !hw.is_null() {
        BAR_HALO.set(Some(HaloState {
            hwnd: hw,
            bar_hwnd: null_mut(),
            pos: (0, 0, 0, 0),
            shown: false,
            timer_on: false,
            static_key: 0,
            start: Instant::now(),
        }));
    }
    hw
}

pub(crate) unsafe fn sync_bar_crest(bar_hwnd: HWND) {
    if bar_hwnd.is_null() {
        return;
    }
    let active = bar_active() && IsWindowVisible(bar_hwnd) != 0;
    if !active {
        BAR_HALO.with_borrow_mut(|slot| {
            if let Some(s) = slot.as_mut() {
                if s.timer_on {
                    KillTimer(s.hwnd, BAR_HALO_TIMER);
                    s.timer_on = false;
                }
                if s.shown {
                    SetWindowPos(
                        s.hwnd,
                        null_mut(),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_HIDEWINDOW_FLAG,
                    );
                    ShowWindow(s.hwnd, SW_HIDE);
                    s.shown = false;
                }
            }
        });
        return;
    }

    let mut br: RECT = zeroed();
    if GetWindowRect(bar_hwnd, &mut br) == 0 {
        return;
    }
    let bw = (br.right - br.left).max(0);
    let bh = (br.bottom - br.top).max(0);
    if bw <= 4 || bh <= 4 {
        return;
    }
    let dpr = crate::SCALE.get().max(1.0);
    let at_top = crate::at_top();
    let is_floating = crate::barmon::width() - bw > crate::sc(8)
        || (if at_top { br.top - crate::barmon::top() } else { crate::barmon::top() + crate::barmon::height() - br.bottom }) > 2;
    let (plx, plt, plb) = bar_pad_logical(at_top, is_floating);
    let (pad_x, pad_top, pad_bot) = (crate::sc(plx), crate::sc(plt), crate::sc(plb));
    let win_w = bw + 2 * pad_x;
    let win_h = bh + pad_top + pad_bot;
    let sx = br.left - pad_x;
    let sy = br.top - pad_top;

    let hw = ensure_halo_hwnd();
    if hw.is_null() {
        return;
    }

    let animating = warp_amp() > 0.01;
    let p = crate::pal();
    let light = crate::style().light();
    let skey = crate::key_of((
        win_w,
        win_h,
        at_top,
        is_floating,
        light,
        dpr.to_bits(),
        [p.bg, p.text, p.accent],
        [
            opt(Opt::GraphNoScreentone),
            opt(Opt::GraphStBand),
            opt(Opt::GraphStScale),
            opt(Opt::GraphStTint),
            opt(Opt::GraphBlobColor),
            opt(Opt::GraphWarp),
        ],
    ));

    let (need_paint, need_pos, time_s, need_timer_start, need_timer_stop) = BAR_HALO.with_borrow_mut(|slot| {
        let s = slot.as_mut().unwrap();
        s.bar_hwnd = bar_hwnd;
        let t = if animating { s.start.elapsed().as_secs_f32() * anim_speed() } else { 0.0 };
        let np = animating || s.static_key != skey || !s.shown;
        let npos = s.pos != (sx, sy, win_w, win_h) || !s.shown;
        let start_t = animating && !s.timer_on;
        let stop_t = !animating && s.timer_on;
        if start_t {
            s.timer_on = true;
        }
        if stop_t {
            s.timer_on = false;
        }
        (np, npos, t, start_t, stop_t)
    });

    if need_timer_start {
        SetTimer(hw, BAR_HALO_TIMER, BAR_HALO_FRAME_MS, None);
    } else if need_timer_stop {
        KillTimer(hw, BAR_HALO_TIMER);
    }

    if need_paint {
        let pixels = render_bar_halo_pixels(
            win_w as usize,
            win_h as usize,
            pad_x as f32,
            pad_top as f32,
            bw as f32,
            bh as f32,
            at_top,
            is_floating,
            dpr,
            time_s,
            p.bg,
            p.text,
            p.accent,
            light,
        );
        let screen = GetDC(null_mut());
        let dc = CreateCompatibleDC(screen);
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: win_w,
            biHeight: -win_h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..zeroed()
        };
        let mut bits = null_mut();
        let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        if !bmp.is_null() && !bits.is_null() {
            let old = SelectObject(dc, bmp);
            std::ptr::copy_nonoverlapping(pixels.as_ptr(), bits as *mut u32, pixels.len());
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let (dst, sz, src) = (POINT { x: sx, y: sy }, SIZE { cx: win_w, cy: win_h }, POINT { x: 0, y: 0 });
            UpdateLayeredWindow(hw, screen, &dst, &sz, dc, &src, 0, &blend, ULW_ALPHA);
            SelectObject(dc, old);
            DeleteObject(bmp);
        }
        DeleteDC(dc);
        ReleaseDC(null_mut(), screen);
        BAR_HALO.with_borrow_mut(|slot| {
            if let Some(s) = slot.as_mut() {
                s.static_key = skey;
                s.pos = (sx, sy, win_w, win_h);
            }
        });
    }

    // Place the organic ink envelope STRICTLY directly BEHIND `bar_hwnd` (same elevated process!)
    // so all taskbar buttons/icons/clock sit cleanly ON TOP with zero seam or click blocking.
    if need_pos || need_paint {
        let mut flags = SWP_NOACTIVATE;
        if !BAR_HALO.with_borrow(|slot| slot.as_ref().is_some_and(|s| s.shown)) {
            flags |= SWP_SHOWWINDOW;
        }
        SetWindowPos(hw, bar_hwnd, sx, sy, win_w, win_h, flags);
        BAR_HALO.with_borrow_mut(|slot| {
            if let Some(s) = slot.as_mut() {
                s.pos = (sx, sy, win_w, win_h);
                s.shown = true;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_halo_encloses_core_solidly_and_dissolves_to_zero_on_all_floating_edges() {
        let (px_pad, pt, pb, cw, ch) = (64usize, 56usize, 32usize, 320usize, 48usize);
        let (w, h) = (cw + 2 * px_pad, ch + pt + pb);
        let px = render_bar_halo_pixels(
            w, h, px_pad as f32, pt as f32, cw as f32, ch as f32,
            false, true, 1.0, 0.4, 0x0018_1616, 0x00EE_EEEE, 0x007A_8EB8, false,
        );
        // Center of taskbar pill is solid matte ink.
        assert_eq!(px[(pt + ch / 2) * w + w / 2] >> 24, 255);
        // All four outer corners of the floating envelope are 100% transparent (no clipped dots!).
        for idx in [0, w - 1, (h - 1) * w, w * h - 1] {
            assert_eq!(px[idx] >> 24, 0, "corner {idx} must be transparent");
        }
        // Extreme left/right midpoints must also be fully evaporated to zero alpha.
        assert_eq!(px[(pt + ch / 2) * w] >> 24, 0);
        assert_eq!(px[(pt + ch / 2) * w + (w - 1)] >> 24, 0);
    }

    #[test]
    fn island_graph_bg_keeps_core_solid_and_all_outer_edges_unclipped() {
        let (pad_x, pad_t, pad_b, cw, ch) = (60usize, 0usize, 58usize, 260usize, 88usize);
        let (w, h) = (cw + 2 * pad_x, ch + pad_t + pad_b);
        let mut px = vec![0u32; w * h];
        let mut mask = vec![0u8; w * h];
        paint_island_graph_bg(
            &mut px, &mut mask, w, h, pad_x as f32, pad_t as f32, pad_b as f32, cw as f32, ch as f32,
            true, 0.5, 1.0, 0x0018_1616, 0x00EE_EEEE, 0x007A_8EB8, false,
        );
        assert_eq!(mask[(pad_t + ch / 2) * w + w / 2], 255);
        // Bottom row and outer left/right flanks must evaporate completely to 0!
        let bot_sum: u32 = (0..w).map(|x| mask[(h - 1) * w + x] as u32).sum();
        assert_eq!(bot_sum, 0, "bottom edge must stay transparent");
        assert_eq!(mask[(pad_t + ch / 2) * w], 0, "left flank must stay transparent");
        assert_eq!(mask[(pad_t + ch / 2) * w + (w - 1)], 0, "right flank must stay transparent");
    }

    #[test]
    fn fluid_warp_is_smooth_and_varies_across_space() {
        let (x0, y0) = fluid_warp(100.0, 40.0, 0.5, 1.0, 1.0);
        let (x1, y1) = fluid_warp(104.0, 40.0, 0.5, 1.0, 1.0);
        // Adjacent 4px samples should move smoothly with no jagged jumps.
        assert!((x1 - x0 - 4.0).abs() < 1.5);
        assert!((y1 - y0).abs() < 1.5);
    }
}
