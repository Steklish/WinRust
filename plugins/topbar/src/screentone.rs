//! Rotated 45° Ben-Day manga screentone halftone effect for the taskbar, app tabs & Dynamic Island.
//!
//! Supports two visual families:
//! - Surface overlays (`Dots`, `Contour`, `Gradient`): anti-aliased 45° Ben-Day dot matrices
//!   blended onto the cached DIB background *under* icons/text.
//! - True outward alpha dissolve (`Dissolve`): adds a spacious dissolve apron *outside* the solid
//!   element bounds so clocks, icons, and buttons stay 100% crisp and unclipped while the outer
//!   halo evaporates smoothly into shrinking 45° Ben-Day halftone dots down to full transparency.

use crate::{Opt, opt};
use std::{
    cell::RefCell,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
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
        CreateWindowExW, DefWindowProcW, HWND_TOPMOST, IsWindowVisible,
        RegisterClassW, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
        SWP_SHOWWINDOW, SetWindowPos, ULW_ALPHA, UpdateLayeredWindow, WNDCLASSW,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
        WS_POPUP,
    },
};

const COS45: f32 = 0.707_106_77;

#[inline]
pub(crate) fn is_dissolve() -> bool {
    opt(Opt::ScreentoneMode) == 4
}

#[inline]
pub(crate) fn active_for_bar() -> bool {
    opt(Opt::ScreentoneMode) != 0 && opt(Opt::ScreentoneTarget) != 2
}

#[inline]
pub(crate) fn active_for_island() -> bool {
    opt(Opt::ScreentoneMode) != 0 && opt(Opt::ScreentoneTarget) != 1
}

#[inline]
pub(crate) fn dissolve_active_for_bar() -> bool {
    is_dissolve() && opt(Opt::ScreentoneTarget) != 2
}

#[inline]
pub(crate) fn dissolve_active_for_island() -> bool {
    is_dissolve() && opt(Opt::ScreentoneTarget) != 1
}

/// Logical dot grid spacing in pixels (scaled by DPI externally).
pub(crate) fn cell_px_logical(scale_opt: u32) -> f32 {
    match scale_opt {
        1 => 5.0,  // Fine
        2 => 7.0,  // Medium
        3 => 10.0, // Coarse
        4 => 13.0, // Bold
        _ => 6.0,  // Auto
    }
}

/// Effective overlay opacity (`0.0..=1.0`) for surface overlay modes `1..=3`.
pub(crate) fn opacity(op_opt: u32) -> f32 {
    match op_opt {
        1 => 0.16,
        2 => 0.28,
        3 => 0.44,
        4 => 0.62,
        5 => 0.80,
        _ => 0.34,
    }
}

/// Outward dissolve halo size in logical pixels for `Dissolve` mode (`4`).
pub(crate) fn dissolve_skirt_px(op_opt: u32) -> i32 {
    match op_opt {
        1 => 18, // Tight halo
        2 => 26, // Subtle halo
        3 => 36, // Medium halo (spacious & crisp!)
        4 => 46, // Deep halo
        5 => 58, // Dramatic halo
        _ => 32, // Auto
    }
}

#[inline]
fn colorref_to_rgb_f32(c: u32) -> (f32, f32, f32) {
    ((c & 255) as f32, ((c >> 8) & 255) as f32, ((c >> 16) & 255) as f32)
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Rotated 45° Ben-Day dot distance from nearest dot center (`0.0` at center, `~0.707` at cell corner).
#[inline]
fn halftone_dist(fx: f32, fy: f32, cell: f32) -> f32 {
    let rx = (fx * COS45 - fy * COS45) / cell;
    let ry = (fx * COS45 + fy * COS45) / cell;
    let cx = rx.rem_euclid(1.0) - 0.5;
    let cy = ry.rem_euclid(1.0) - 0.5;
    (cx * cx + cy * cy).sqrt()
}

/// Maps normalized solidity `t ∈ [0.0..=1.0]` (0 = transparent outer edge, 1 = solid core)
/// to an anti-aliased halftone coverage `[0.0..=1.0]`. Dots shrink smoothly down to zero!
#[inline]
fn dissolve_dot_cov(t: f32, dist: f32, cell: f32) -> f32 {
    if t >= 0.995 {
        return 1.0;
    }
    if t <= 0.005 {
        return 0.0;
    }
    let r_dot = 0.78 * t.powf(0.74);
    let edge = (0.72 / cell).clamp(0.045, 0.14);
    smoothstep(r_dot + edge, r_dot - edge, dist)
}

/// Evaluates the modulation field `[0.0..=1.0]` and optional contour-ring rim highlight `[0.0..=1.0]`.
#[inline]
fn eval_field(mode: u32, x: f32, y: f32, w: f32, h: f32) -> (f32, f32) {
    let u = (x + 0.5) / w.max(1.0);
    let v = (y + 0.5) / h.max(1.0);
    let aspect = w / h.max(1.0);

    match mode {
        1 => {
            let wave = 0.5 + 0.5 * ((u * std::f32::consts::TAU * 1.4).sin() * 0.55 + (v * std::f32::consts::PI).cos() * 0.45);
            let edge = ((u - 0.5).abs() * 2.0).powf(1.35);
            let f = (0.18 + 0.50 * wave + 0.28 * edge).clamp(0.0, 1.0);
            let rim = 1.0 - smoothstep(0.0, 0.09, (f - 0.58).abs());
            (f, rim)
        }
        2 => {
            let centers: &[(f32, f32, f32)] = if aspect > 9.0 {
                &[(0.12, 0.68, 0.92), (0.48, 0.34, 1.08), (0.86, 0.62, 0.96)]
            } else {
                &[(0.22, 0.70, 0.85), (0.78, 0.30, 0.95)]
            };
            let mut d_min = 10.0_f32;
            for &(cx, cy, rad_k) in centers {
                let dx = (u - cx) * aspect;
                let dy = v - cy;
                let d = (dx * dx + dy * dy).sqrt() / rad_k;
                if d < d_min {
                    d_min = d;
                }
            }
            let ring_freq = if aspect > 9.0 { 2.3 } else { 2.8 };
            let rings = 0.5 + 0.5 * (d_min * std::f32::consts::TAU * ring_freq).cos();
            let core_bias = (1.0 - (d_min * 0.42).clamp(0.0, 1.0)) * 0.38;
            let f = (rings * 0.72 + core_bias).clamp(0.0, 1.0);
            let rim_band = (d_min * ring_freq).fract();
            let rim = 1.0 - smoothstep(0.0, 0.11, (rim_band - 0.42).abs());
            (f, rim)
        }
        _ => {
            let side = ((u - 0.5).abs() * 2.0).clamp(0.0, 1.0);
            let vert = (1.0 - v).clamp(0.0, 1.0);
            let f = (0.06 + 0.76 * (side * 0.68 + vert * 0.32)).clamp(0.0, 1.0);
            let rim = 1.0 - smoothstep(0.0, 0.08, (f - 0.52).abs());
            (f, rim)
        }
    }
}

/// Applies the 45° Ben-Day screentone surface overlay in-place onto a 32-bit DIB pixel buffer
/// (`0xXXRRGGBB`, top-down). Preserves the upper byte (`0x00` or `0xFF`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_dib(
    px: &mut [u32],
    w: usize,
    h: usize,
    mode: u32,
    cell_px: f32,
    alpha: f32,
    tint_mode: u32,
    dot_colorref: u32,
    accent_colorref: u32,
    keep_mask: Option<&[u8]>,
) {
    if !matches!(mode, 1..=3) || w == 0 || h == 0 || px.len() < w * h || alpha <= 0.004 {
        return;
    }
    let cell = cell_px.clamp(3.0, 28.0);
    let edge = (0.78 / cell).clamp(0.045, 0.16);
    let (dr, dg, db) = colorref_to_rgb_f32(dot_colorref);
    let (ar, ag, ab) = colorref_to_rgb_f32(accent_colorref);
    let wf = w as f32;
    let hf = h as f32;

    for y in 0..h {
        let fy = y as f32;
        let row = y * w;
        for x in 0..w {
            let idx = row + x;
            let mask_k = match keep_mask {
                Some(m) if idx < m.len() => m[idx] as f32 / 255.0,
                _ => 1.0,
            };
            if mask_k <= 0.004 {
                continue;
            }
            let fx = x as f32;
            let dist = halftone_dist(fx, fy, cell);
            let (field, rim) = eval_field(mode, fx, fy, wf, hf);
            let r_dot = 0.04 + 0.50 * field;
            let dot_cov = smoothstep(r_dot + edge, r_dot - edge, dist);

            let (tr, tg, tb, cov) = match tint_mode {
                1 => (ar, ag, ab, dot_cov * alpha * mask_k),
                2 => {
                    let rim_k = rim * 0.72;
                    if rim_k > dot_cov * 0.85 && rim > 0.35 {
                        (ar, ag, ab, rim_k * alpha * 1.15 * mask_k)
                    } else {
                        (dr, dg, db, dot_cov * alpha * mask_k)
                    }
                }
                _ => (dr, dg, db, dot_cov * alpha * mask_k),
            };

            let c = cov.clamp(0.0, 0.92);
            if c <= 0.004 {
                continue;
            }
            let ic = 1.0 - c;
            let p = px[idx];
            let hi = p & 0xFF00_0000;
            let pr = ((p >> 16) & 255) as f32;
            let pg = ((p >> 8) & 255) as f32;
            let pb = (p & 255) as f32;
            let rr = (pr * ic + tr * c).round().clamp(0.0, 255.0) as u32;
            let gg = (pg * ic + tg * c).round().clamp(0.0, 255.0) as u32;
            let bb = (pb * ic + tb * c).round().clamp(0.0, 255.0) as u32;
            px[idx] = hi | (rr << 16) | (gg << 8) | bb;
        }
    }
}

/// Fast 2-pass Chamfer 3-4 distance transform returning outward distance (in px) from `mask > 127`.
/// Hugs rounded corners and concave organic notch ears accurately!
fn outward_distance(mask: &[u8], w: usize, h: usize, max_d: f32) -> Vec<f32> {
    let inf = max_d + 16.0;
    let mut dist = vec![inf; w * h];
    for (d, &m) in dist.iter_mut().zip(mask.iter()) {
        if m > 127 {
            *d = 0.0;
        }
    }
    let ortho = 1.0_f32;
    let diag = 1.414_213_5_f32;
    // Forward pass
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let i = row + x;
            let mut best = dist[i];
            if best == 0.0 {
                continue;
            }
            if x > 0 {
                best = best.min(dist[i - 1] + ortho);
            }
            if y > 0 {
                let pr = (y - 1) * w;
                best = best.min(dist[pr + x] + ortho);
                if x > 0 {
                    best = best.min(dist[pr + x - 1] + diag);
                }
                if x + 1 < w {
                    best = best.min(dist[pr + x + 1] + diag);
                }
            }
            dist[i] = best;
        }
    }
    // Backward pass
    for y in (0..h).rev() {
        let row = y * w;
        for x in (0..w).rev() {
            let i = row + x;
            let mut best = dist[i];
            if best == 0.0 {
                continue;
            }
            if x + 1 < w {
                best = best.min(dist[i + 1] + ortho);
            }
            if y + 1 < h {
                let nr = (y + 1) * w;
                best = best.min(dist[nr + x] + ortho);
                if x + 1 < w {
                    best = best.min(dist[nr + x + 1] + diag);
                }
                if x > 0 {
                    best = best.min(dist[nr + x - 1] + diag);
                }
            }
            dist[i] = best;
        }
    }
    dist
}

/// Expands the Dynamic Island's solid core `mask` outward into a spacious 45° Ben-Day halftone
/// dissolve apron. Everything inside the original core (`mask > 0`) stays 100% solid and crisp,
/// so clocks, stats, and buttons are NEVER clipped by a single dot!
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_island_skirt_dissolve(
    mask: &mut [u8],
    px: &mut [u32],
    w: usize,
    h: usize,
    pad_px: f32,
    cell_px: f32,
    tint_mode: u32,
    accent_colorref: u32,
    notch_top: bool,
) {
    if w == 0 || h == 0 || mask.len() < w * h || px.len() < w * h || pad_px <= 1.0 {
        return;
    }
    let cell = cell_px.clamp(3.0, 28.0);
    let pad = pad_px.max(cell * 1.5);
    let dist_out = outward_distance(mask, w, h, pad);
    let (ar, ag, ab) = colorref_to_rgb_f32(accent_colorref);

    for y in 0..h {
        let row = y * w;
        let fy = y as f32;
        for x in 0..w {
            let idx = row + x;
            let base_m = mask[idx];
            // Core interior stays 100% untouched (zero dots over clock/buttons!)
            if base_m == 255 {
                continue;
            }
            let d = dist_out[idx];
            if d >= pad {
                continue;
            }
            // Keep top flush row clean for notch anchoring
            let t_raw = (1.0 - d / pad).clamp(0.0, 1.0);
            let t = if notch_top && y == 0 { t_raw.max(0.996) } else { t_raw };
            let hd = halftone_dist(x as f32, fy, cell);
            let cov = dissolve_dot_cov(t, hd, cell);
            let halo_m = (cov * 255.0).round().clamp(0.0, 255.0) as u8;
            let new_m = base_m.max(halo_m);
            mask[idx] = new_m;

            // Optional crisp accent dot tint fading smoothly across the outward dissolve halo
            if tint_mode != 0 && new_m > base_m {
                let ak = if tint_mode == 1 {
                    0.50 * (0.35 + 0.65 * t_raw)
                } else {
                    let band = 1.0 - ((t_raw - 0.52).abs() / 0.42).clamp(0.0, 1.0);
                    0.58 * band
                };
                if ak > 0.01 {
                    let p = px[idx];
                    let hi = p & 0xFF00_0000;
                    let pr = ((p >> 16) & 255) as f32;
                    let pg = ((p >> 8) & 255) as f32;
                    let pb = (p & 255) as f32;
                    let rr = (pr * (1.0 - ak) + ar * ak).round().clamp(0.0, 255.0) as u32;
                    let gg = (pg * (1.0 - ak) + ag * ak).round().clamp(0.0, 255.0) as u32;
                    let bb = (pb * (1.0 - ak) + ab * ak).round().clamp(0.0, 255.0) as u32;
                    px[idx] = hi | (rr << 16) | (gg << 8) | bb;
                }
            }
        }
    }
}

/// Paints a taskbar app tab pill (active / hover / attention) that fades outward from a solid
/// anchor into thinning 45° Ben-Day halftone dots directly inside `bits`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_tab_dissolve(
    px: &mut [u32],
    buf_w: usize,
    buf_h: usize,
    r: RECT,
    colorref: u32,
    strength: f32,
    cell_px: f32,
) {
    let x0 = r.left.max(0) as usize;
    let y0 = r.top.max(0) as usize;
    let x1 = (r.right.max(0) as usize).min(buf_w);
    let y1 = (r.bottom.max(0) as usize).min(buf_h);
    if x1 <= x0 || y1 <= y0 || px.len() < buf_w * buf_h || strength <= 0.01 {
        return;
    }
    let cell = cell_px.clamp(3.0, 20.0);
    let (cr, cg, cb) = colorref_to_rgb_f32(colorref);
    let rw = (x1 - x0) as f32;
    let rh = (y1 - y0) as f32;
    let st = strength.clamp(0.0, 1.0);

    for y in y0..y1 {
        let ly = (y - y0) as f32;
        let vy = (ly / rh.max(1.0)).clamp(0.0, 1.0);
        let tv = smoothstep(0.0, 0.85, vy * 0.88 + 0.12);
        let row = y * buf_w;
        for x in x0..x1 {
            let lx = (x - x0) as f32;
            let dx = lx.min(rw - 1.0 - lx);
            let th = (dx / (rw * 0.28).max(cell)).clamp(0.0, 1.0);
            let t = (tv * (0.35 + 0.65 * th)).clamp(0.0, 1.0);
            let dist = halftone_dist(x as f32, y as f32, cell);
            let cov = dissolve_dot_cov(t, dist, cell) * st;
            if cov <= 0.008 {
                continue;
            }
            let ic = 1.0 - cov;
            let idx = row + x;
            let p = px[idx];
            let hi = p & 0xFF00_0000;
            let pr = ((p >> 16) & 255) as f32;
            let pg = ((p >> 8) & 255) as f32;
            let pb = (p & 255) as f32;
            let rr = (pr * ic + cr * cov).round().clamp(0.0, 255.0) as u32;
            let gg = (pg * ic + cg * cov).round().clamp(0.0, 255.0) as u32;
            let bb = (pb * ic + cb * cov).round().clamp(0.0, 255.0) as u32;
            px[idx] = hi | (rr << 16) | (gg << 8) | bb;
        }
    }
}

/// Renders the standalone outward halftone dissolve skirt bitmap for the taskbar edge.
/// For `at_top == false` (bottom taskbar): solid bottom seam dissolves smoothly upward to alpha=0.
/// For `at_top == true` (top taskbar): solid top seam dissolves smoothly downward to alpha=0.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render_bar_skirt_pixels(
    w: usize,
    h: usize,
    bg_colorref: u32,
    accent_colorref: u32,
    cell_px: f32,
    tint_mode: u32,
    at_top: bool,
    bar_alpha_u8: u8,
) -> Vec<u32> {
    if w == 0 || h == 0 {
        return Vec::new();
    }
    let cell = cell_px.clamp(3.0, 28.0);
    let wf = w as f32;
    let hf = h as f32;
    let (br, bg, bb) = colorref_to_rgb_f32(bg_colorref);
    let (ar, ag, ab) = colorref_to_rgb_f32(accent_colorref);
    let h_band = (hf * 1.4).min(wf * 0.16).max(cell * 2.0);
    let mut out = vec![0u32; w * h];

    for y in 0..h {
        let fy = y as f32;
        // t = 1 right where skirt touches the taskbar seam, fading cleanly to 0 at far outer edge
        let tv = if at_top {
            (1.0 - fy / hf).clamp(0.0, 1.0)
        } else {
            ((fy + 1.0) / hf).clamp(0.0, 1.0)
        };
        let row = y * w;
        for x in 0..w {
            let fx = x as f32;
            let dh = fx.min(wf - 1.0 - fx);
            let th = (dh / h_band).clamp(0.0, 1.0);
            let t = (tv * (0.25 + 0.75 * th)).clamp(0.0, 1.0);
            let dist = halftone_dist(fx, fy, cell);
            let cov = dissolve_dot_cov(t, dist, cell);
            let a = (cov * bar_alpha_u8 as f32).round().clamp(0.0, 255.0) as u32;
            if a == 0 {
                continue;
            }
            let ak = match tint_mode {
                1 => 0.48 * (0.3 + 0.7 * tv),
                2 => {
                    let band = 1.0 - ((tv - 0.48).abs() / 0.40).clamp(0.0, 1.0);
                    0.56 * band
                }
                _ => 0.0,
            };
            let rr = (br * (1.0 - ak) + ar * ak) * (a as f32 / 255.0);
            let gg = (bg * (1.0 - ak) + ag * ak) * (a as f32 / 255.0);
            let bl = (bb * (1.0 - ak) + ab * ak) * (a as f32 / 255.0);
            out[row + x] = (a << 24)
                | ((rr.round().clamp(0.0, 255.0) as u32) << 16)
                | ((gg.round().clamp(0.0, 255.0) as u32) << 8)
                | (bl.round().clamp(0.0, 255.0) as u32);
        }
    }
    out
}

/// Manages a lightweight click-through (`WS_EX_TRANSPARENT`) layered overlay strip flush against
/// the taskbar's desktop-facing edge so the taskbar gets a huge, spacious outward halftone dissolve
/// without eating a single pixel of icons/clock, shifting workarea, or stealing app clicks!
struct SkirtState {
    hwnd: HWND,
    paint_key: u64,
    pos: (i32, i32, i32, i32),
    shown: bool,
}

thread_local! {
    static BAR_SKIRT: RefCell<SkirtState> = const {
        RefCell::new(SkirtState { hwnd: null_mut(), paint_key: 0, pos: (0, 0, 0, 0), shown: false })
    };
}

unsafe extern "system" fn skirt_proc(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    DefWindowProcW(hwnd, msg, wp, lp)
}

unsafe fn ensure_skirt_hwnd() -> HWND {
    let cur = BAR_SKIRT.with_borrow(|s| s.hwnd);
    if !cur.is_null() {
        return cur;
    }
    let hi = GetModuleHandleW(null());
    let cls = crate::wide("topbar_st_skirt");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(skirt_proc),
        hInstance: hi,
        lpszClassName: cls.as_ptr(),
        ..zeroed()
    };
    RegisterClassW(&wc);
    let hwnd = CreateWindowExW(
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
    BAR_SKIRT.with_borrow_mut(|s| s.hwnd = hwnd);
    hwnd
}

#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn sync_bar_skirt(bar_hwnd: HWND) {
    if bar_hwnd.is_null() {
        return;
    }
    let active = !crate::graph_edge::bar_active() && dissolve_active_for_bar() && !crate::style().glass() && !crate::vert();
    if !active && !BAR_SKIRT.with_borrow(|s| s.shown) {
        return;
    }
    let bar_vis = IsWindowVisible(bar_hwnd) != 0;
    if !active || !bar_vis {
        BAR_SKIRT.with_borrow_mut(|s| {
            if !s.hwnd.is_null() && s.shown {
                SetWindowPos(s.hwnd, null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_HIDEWINDOW_FLAG);
                let _ = windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(s.hwnd, SW_HIDE);
                s.shown = false;
            }
        });
        return;
    }

    let mut br: RECT = zeroed();
    if windows_sys::Win32::UI::WindowsAndMessaging::GetWindowRect(bar_hwnd, &mut br) == 0 {
        return;
    }
    let bw = (br.right - br.left).max(0);
    let sh = crate::sc(dissolve_skirt_px(opt(Opt::ScreentoneOpacity))).max(12);
    let at_top = crate::at_top();
    let sy = if at_top { br.bottom } else { br.top - sh };
    let sx = br.left;
    if bw <= 4 {
        return;
    }

    let hwnd = ensure_skirt_hwnd();
    if hwnd.is_null() {
        return;
    }

    let p = crate::pal();
    let alpha = if matches!(opt(Opt::BarAcrylic), 1 | 2) { 235u8 } else { crate::paint::bar_alpha() };
    let pkey = crate::key_of((
        bw,
        sh,
        p.bg,
        p.accent,
        opt(Opt::ScreentoneScale),
        opt(Opt::ScreentoneTint),
        at_top,
        alpha,
        crate::SCALE.get().to_bits(),
    ));

    let (need_paint, need_pos) = BAR_SKIRT.with_borrow(|s| {
        (s.paint_key != pkey || !s.shown, s.pos != (sx, sy, bw, sh) || !s.shown)
    });

    if need_paint {
        let cell = cell_px_logical(opt(Opt::ScreentoneScale)) * crate::SCALE.get();
        let pixels = render_bar_skirt_pixels(
            bw as usize,
            sh as usize,
            p.bg,
            p.accent,
            cell,
            opt(Opt::ScreentoneTint),
            at_top,
            alpha,
        );
        let screen = GetDC(null_mut());
        let dc = CreateCompatibleDC(screen);
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: bw,
            biHeight: -sh,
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
            let (dst, size, src) = (POINT { x: sx, y: sy }, SIZE { cx: bw, cy: sh }, POINT { x: 0, y: 0 });
            UpdateLayeredWindow(hwnd, screen, &dst, &size, dc, &src, 0, &blend, ULW_ALPHA);
            SelectObject(dc, old);
            DeleteObject(bmp);
        }
        DeleteDC(dc);
        ReleaseDC(null_mut(), screen);
        BAR_SKIRT.with_borrow_mut(|s| {
            s.paint_key = pkey;
            s.pos = (sx, sy, bw, sh);
        });
    } else if need_pos {
        SetWindowPos(hwnd, HWND_TOPMOST, sx, sy, bw, sh, SWP_NOACTIVATE | SWP_NOSIZE);
        BAR_SKIRT.with_borrow_mut(|s| s.pos = (sx, sy, bw, sh));
    }

    BAR_SKIRT.with_borrow_mut(|s| {
        if !s.shown {
            SetWindowPos(hwnd, HWND_TOPMOST, sx, sy, bw, sh, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            s.shown = true;
        }
    });
}

const SWP_HIDEWINDOW_FLAG: u32 = 0x0080;

/// Convenience helper: chooses a crisp contrasting dot colour automatically from theme polarity.
#[inline]
pub(crate) fn theme_dot_color(bg_colorref: u32, text_colorref: u32, light: bool) -> u32 {
    let k = if light { 0.34 } else { 0.32 };
    let ch = |s: u32| {
        let a = ((bg_colorref >> s) & 255) as f32;
        let b = ((text_colorref >> s) & 255) as f32;
        (a * (1.0 - k) + b * k).round().clamp(0.0, 255.0) as u32
    };
    ch(0) | (ch(8) << 8) | (ch(16) << 16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screentone_modulates_pixels_and_preserves_alpha() {
        let (w, h) = (96usize, 32usize);
        let mut px = vec![0xFF14_1416u32; w * h];
        apply_dib(&mut px, w, h, 2, 7.0, 0.55, 2, 0x0060_6060, 0x002F_3BD6, None);
        let changed = px.iter().filter(|&&p| p != 0xFF14_1416).count();
        assert!(changed > w * h / 4, "expected halftone pattern coverage, changed={changed}");
        assert!(px.iter().all(|&p| (p >> 24) == 0xFF), "alpha byte must stay preserved");
    }

    #[test]
    fn screentone_respects_keep_mask_and_mode_off() {
        let (w, h) = (32usize, 16usize);
        let orig = vec![0x0020_2020u32; w * h];
        let mut px = orig.clone();
        apply_dib(&mut px, w, h, 0, 7.0, 0.8, 0, 0x00FF_FFFF, 0x00FF_0000, None);
        assert_eq!(px, orig);

        let mut mask = vec![255u8; w * h];
        mask[0] = 0;
        mask[1] = 0;
        apply_dib(&mut px, w, h, 1, 6.0, 0.9, 1, 0x00FF_FFFF, 0x00FF_0000, Some(&mask));
        assert_eq!(px[0], orig[0]);
        assert_eq!(px[1], orig[1]);
    }

    #[test]
    fn island_skirt_keeps_core_solid_and_dissolves_outward_halo() {
        let (w, h) = (180usize, 100usize);
        let mut mask = vec![0u8; w * h];
        for y in 20..60 {
            for x in 40..140 {
                mask[y * w + x] = 255;
            }
        }
        let mut px = vec![0x0014_1416u32; w * h];
        apply_island_skirt_dissolve(&mut mask, &mut px, w, h, 30.0, 6.0, 2, 0x002F_3BD6, true);
        // Core center remains 100% solid & untouched
        assert_eq!(mask[40 * w + 90], 255);
        assert_eq!(px[40 * w + 90], 0x0014_1416);
        // Far outer corner remains completely transparent
        assert_eq!(mask[(h - 1) * w], 0);
        // Outward apron right below core contains crisp mix of opaque halftone dots and transparent gaps
        let halo = &mask[62 * w + 45..78 * w + 135];
        let zeros = halo.iter().filter(|&&a| a < 20).count();
        let solids = halo.iter().filter(|&&a| a > 220).count();
        assert!(zeros > 100 && solids > 100, "expected outward halftone apron, zeros={zeros} solids={solids}");
    }

    #[test]
    fn bar_skirt_dissolves_upward_from_solid_seam_to_zero() {
        let (w, h) = (400usize, 32usize);
        let px = render_bar_skirt_pixels(w, h, 0x0014_1416, 0x002F_3BD6, 6.0, 2, false, 255);
        assert_eq!(px.len(), w * h);
        // Bottom row touching taskbar center is solid
        assert!((px[(h - 1) * w + w / 2] >> 24) > 220);
        // Top row outer corners are completely transparent
        assert_eq!(px[0] >> 24, 0);
        // Middle band contains both opaque halftone dots and transparent gaps
        let mid = &px[10 * w + 100..22 * w + 300];
        let zeros = mid.iter().filter(|&&p| (p >> 24) < 20).count();
        let solids = mid.iter().filter(|&&p| (p >> 24) > 220).count();
        assert!(zeros > 100 && solids > 100, "expected halftone dots in bar skirt, zeros={zeros} solids={solids}");
    }

    #[test]
    fn tab_dissolve_fades_upward_into_halftone_dots() {
        let (w, h) = (80usize, 40usize);
        let mut px = vec![0x0010_1012u32; w * h];
        let r = RECT { left: 10, top: 4, right: 70, bottom: 36 };
        draw_tab_dissolve(&mut px, w, h, r, 0x00A0_D0FF, 0.85, 5.0);
        assert_eq!(px[0], 0x0010_1012);
        assert_ne!(px[33 * w + 40], 0x0010_1012);
    }
}
