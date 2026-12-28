//! Shared global-synced 45° Ben-Day manga screentone engine for every WinRust window, panel, and tab.
//!
//! Reads the single source of truth `%APPDATA%\topbar-screentone{,-scale,-opacity,-tint}.txt`
//! (cached for 1 s; call [`invalidate`] after writing settings so changes apply on the next frame).
//!
//! Provides both:
//! - [`apply_dib`]: in-place 32-bit top-down DIB (`0xXXRRGGBB`) halftone pass (zero extra copies).
//! - [`paint_dc_raw`]: raw-handle (`*mut c_void`) GDI overlay helper usable by both `windows-sys`
//!   and `winapi 0.3` crates (such as `rtaskmgr-win32`).
//! - [`paint_dc_fade_mask`]: fast band-scoped helper for wide windows/headers so center text stays
//!   100% crisp and untouched while paint latency stays negligible.
#![allow(unsafe_op_in_unsafe_fn)]

use std::{
    ffi::c_void,
    mem::{size_of, zeroed},
    path::PathBuf,
    ptr::null_mut,
    sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed},
};
use windows_sys::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS,
    DeleteDC, DeleteObject, GdiFlush, HDC, SRCCOPY, SelectObject,
};

const COS45: f32 = 0.707_106_77;

/// Spatial falloff shape matched to the UI surface being accented.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// Exact full-surface algorithm used by the taskbar & Dynamic Island (`Dots`, `Contour`,
    /// `Gradient`, or a soft edge-dissolving ramp in `Dissolve` mode). Best for big plates/windows.
    Surface,
    /// Ambient fade from left/right edges (stronger near top corners), leaving center text clean.
    /// Ideal for narrow headers, sidebars, and context menus.
    Edges,
    /// Smooth dissolve sweeping in from the right edge (leaves left-aligned titles untouched).
    /// Ideal for active tabs, selected rows, selected nav items, and active cards.
    RightFade,
    /// Subtle fade anchored to the outer bottom/side corners.
    /// Ideal for footers, status strips, and card/emoji grids.
    Corners,
    /// Tight border-band dot-shrinking fade around all four edges.
    Rim,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Config {
    /// `1` = Dots, `2` = Contour, `3` = Gradient, `4` = Dissolve.
    pub mode: u32,
    /// Logical dot cell spacing in pixels (multiply by DPI scale).
    pub cell_px: f32,
    /// Base subtle overlay opacity (`0.0..=1.0`).
    pub alpha: f32,
    /// `0` = theme ink, `1` = accent, `2` = dual rim (ink + accent).
    pub tint: u32,
}

static AT: AtomicU64 = AtomicU64::new(0);
static MODE: AtomicU32 = AtomicU32::new(0);
static SCALE: AtomicU32 = AtomicU32::new(0);
static OPACITY: AtomicU32 = AtomicU32::new(0);
static TINT: AtomicU32 = AtomicU32::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn appdata_file(name: &str) -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(name))
}

fn read_u32(name: &str, default: u32) -> u32 {
    appdata_file(name)
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| s.trim_start_matches('\u{feff}').trim().parse().ok())
        .unwrap_or(default)
}

/// Drops the 1 s settings cache so the very next paint reads fresh `%APPDATA%\topbar-screentone*.txt`.
pub fn invalidate() {
    AT.store(0, Relaxed);
}

/// Returns the active global screentone configuration, or `None` when disabled (`mode == 0`).
pub fn config() -> Option<Config> {
    let t = now_ms();
    let last = AT.load(Relaxed);
    if last == 0 || t.saturating_sub(last) > 1000 {
        MODE.store(read_u32("topbar-screentone.txt", 0), Relaxed);
        SCALE.store(read_u32("topbar-screentone-scale.txt", 0), Relaxed);
        OPACITY.store(read_u32("topbar-screentone-opacity.txt", 0), Relaxed);
        TINT.store(read_u32("topbar-screentone-tint.txt", 0), Relaxed);
        AT.store(t.max(1), Relaxed);
    }
    let mode = MODE.load(Relaxed);
    if mode == 0 {
        return None;
    }
    Some(config_from_opts(
        mode,
        SCALE.load(Relaxed),
        OPACITY.load(Relaxed),
        TINT.load(Relaxed),
    ))
}

/// Converts raw option integers (`0..=4` / `0..=5`) into a normalized [`Config`],
/// matching the taskbar & Dynamic Island scale and opacity tables exactly.
pub fn config_from_opts(mode: u32, scale_opt: u32, opacity_opt: u32, tint: u32) -> Config {
    let cell_px = match scale_opt {
        1 => 5.0,
        2 => 7.0,
        3 => 10.0,
        4 => 13.0,
        _ => 6.0,
    };
    let alpha = match opacity_opt {
        1 => 0.16,
        2 => 0.28,
        3 => 0.44,
        4 => 0.62,
        5 => 0.80,
        _ => 0.34,
    };
    Config { mode, cell_px, alpha, tint }
}

/// Picks the same high-contrast neutral ink dot COLORREF used by the taskbar & Dynamic Island.
#[inline]
pub fn theme_dot_color(bg: u32, text: u32, light: bool) -> u32 {
    let ch = |a: u32, b: u32, t: f32| {
        ((a as f32) * (1.0 - t) + (b as f32) * t).round().clamp(0.0, 255.0) as u32
    };
    let mix = |a: u32, b: u32, t: f32| {
        ch(a & 255, b & 255, t)
            | (ch((a >> 8) & 255, (b >> 8) & 255, t) << 8)
            | (ch((a >> 16) & 255, (b >> 16) & 255, t) << 16)
    };
    if light {
        mix(bg, text, 0.42)
    } else {
        mix(bg, text, 0.65)
    }
}

/// Picks a legible neutral ink dot COLORREF against `bg` and `text`.
#[inline]
pub fn dot_ink(bg: u32, text: u32) -> u32 {
    let lum = |c: u32| ((c & 255) * 299 + ((c >> 8) & 255) * 587 + ((c >> 16) & 255) * 114) / 1000;
    if lum(bg) > 128 { text } else { text }
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn halftone_dist(fx: f32, fy: f32, cell: f32) -> f32 {
    let rx = (fx * COS45 - fy * COS45) / cell;
    let ry = (fx * COS45 + fy * COS45) / cell;
    let cx = rx.rem_euclid(1.0) - 0.5;
    let cy = ry.rem_euclid(1.0) - 0.5;
    (cx * cx + cy * cy).sqrt()
}

/// Exact taskbar / Dynamic Island full-surface modulation field `[0.0..=1.0]` + contour rim highlight.
#[inline]
pub fn eval_surface_field(mode: u32, x: f32, y: f32, w: f32, h: f32) -> (f32, f32) {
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
        4 => {
            // In-surface counterpart to Dissolve mode: dots shrink smoothly inward from the outer edges.
            let band = (w.min(h) * 0.34).clamp(24.0, 96.0);
            let d = x.min(w - 1.0 - x).min(y.min(h - 1.0 - y)).max(0.0);
            let f = (1.0 - smoothstep(0.0, band, d)).clamp(0.0, 1.0);
            let rim = 1.0 - smoothstep(0.0, 0.10, (f - 0.55).abs());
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

/// Evaluates the normalized dot-strength field `[0.0..=1.0]` at `(u, v)` in `[0..1]^2`
/// for the given `shape` and global `mode`.
#[inline]
fn eval_shape_field(mode: u32, shape: Shape, u: f32, v: f32, x_px: f32, y_px: f32, w: f32, h: f32) -> (f32, f32) {
    if shape == Shape::Surface {
        return eval_surface_field(mode, x_px, y_px, w, h);
    }
    let base = match shape {
        Shape::Surface => unreachable!(),
        Shape::RightFade => smoothstep(0.42, 1.0, u),
        Shape::Edges => {
            let side = smoothstep(0.50, 1.0, (u - 0.5).abs() * 2.0);
            side * (0.55 + 0.45 * (1.0 - v))
        }
        Shape::Corners => {
            let sx = smoothstep(0.44, 1.0, (u - 0.5).abs() * 2.0);
            let sy = smoothstep(0.32, 1.0, (v - 0.45).abs() * 2.0);
            sx * (0.35 + 0.65 * sy)
        }
        Shape::Rim => {
            let band = (w.min(h) * 0.22).clamp(18.0, 64.0);
            let d = x_px.min(w - 1.0 - x_px).min(y_px.min(h - 1.0 - y_px)).max(0.0);
            1.0 - smoothstep(0.0, band, d)
        }
    };
    if base <= 0.015 {
        return (0.0, 0.0);
    }
    let f = match mode {
        1 => {
            let wave = 0.65 + 0.35 * ((u * std::f32::consts::TAU * 1.4).sin() * 0.55 + (v * std::f32::consts::PI).cos() * 0.45);
            (base * wave).clamp(0.0, 1.0)
        }
        2 => {
            let d = ((u - 0.88).powi(2) * 3.2 + (v - 0.5).powi(2)).sqrt();
            let rings = 0.5 + 0.5 * (d * std::f32::consts::TAU * 2.2).cos();
            (base * rings).clamp(0.0, 1.0)
        }
        4 => base.powf(0.82).clamp(0.0, 1.0),
        _ => base.clamp(0.0, 1.0),
    };
    (f, 0.0)
}

/// Applies the 45° Ben-Day screentone accent in-place onto a 32-bit top-down DIB (`0xXXRRGGBB`),
/// preserving the upper byte (`0x00` or `0xFF`).
#[allow(clippy::too_many_arguments)]
pub fn apply_dib(
    px: &mut [u32],
    w: usize,
    h: usize,
    cfg: Config,
    dpr: f32,
    dot_colorref: u32,
    accent_colorref: u32,
    shape: Shape,
    strength: f32,
) {
    apply_dib_offset(px, w, h, 0, 0, w, h, cfg, dpr, dot_colorref, accent_colorref, shape, strength);
}

/// Like [`apply_dib`], but operates on a sub-rectangle `(ox, oy)` of a larger logical surface
/// `(total_w, total_h)` so wide windows can touch only their edge bands with identical dot phase.
#[allow(clippy::too_many_arguments)]
pub fn apply_dib_offset(
    px: &mut [u32],
    buf_w: usize,
    buf_h: usize,
    ox: usize,
    oy: usize,
    total_w: usize,
    total_h: usize,
    cfg: Config,
    dpr: f32,
    dot_colorref: u32,
    accent_colorref: u32,
    shape: Shape,
    strength: f32,
) {
    let eff_alpha = (cfg.alpha * strength).clamp(0.0, 0.72);
    if cfg.mode == 0 || buf_w == 0 || buf_h == 0 || px.len() < buf_w * buf_h || eff_alpha <= 0.005 {
        return;
    }
    let cell = (cfg.cell_px * dpr.max(1.0)).clamp(3.0, 28.0);
    let edge = (0.78 / cell).clamp(0.045, 0.16);
    let (dr, dg, db) = (
        (dot_colorref & 255) as f32,
        ((dot_colorref >> 8) & 255) as f32,
        ((dot_colorref >> 16) & 255) as f32,
    );
    let (ar, ag, ab) = (
        (accent_colorref & 255) as f32,
        ((accent_colorref >> 8) & 255) as f32,
        ((accent_colorref >> 16) & 255) as f32,
    );
    let wf = total_w.max(1) as f32;
    let hf = total_h.max(1) as f32;

    for ly in 0..buf_h {
        let fy = (oy + ly) as f32;
        let v = (fy + 0.5) / hf;
        let row = ly * buf_w;
        for lx in 0..buf_w {
            let fx = (ox + lx) as f32;
            let u = (fx + 0.5) / wf;
            let (field, rim) = eval_shape_field(cfg.mode, shape, u, v, fx, fy, wf, hf);
            if field <= 0.008 && rim <= 0.02 {
                continue;
            }
            let dist = halftone_dist(fx, fy, cell);
            let (r_dot, base_cov_k) = if shape == Shape::Surface && cfg.mode != 4 {
                (0.04 + 0.50 * field, 1.0)
            } else if cfg.mode == 4 {
                (0.76 * field.powf(0.74), 1.0)
            } else {
                (0.05 + 0.52 * field, field)
            };
            let dot_cov = smoothstep(r_dot + edge, r_dot - edge, dist);
            let (tr, tg, tb, cov) = match cfg.tint {
                1 => (ar, ag, ab, dot_cov * eff_alpha * base_cov_k),
                2 if shape == Shape::Surface => {
                    let rim_k = rim * 0.72;
                    if rim_k > dot_cov * 0.85 && rim > 0.35 {
                        (ar, ag, ab, rim_k * eff_alpha * 1.15)
                    } else {
                        (dr, dg, db, dot_cov * eff_alpha * base_cov_k)
                    }
                }
                2 => {
                    if field > 0.58 {
                        (ar, ag, ab, dot_cov * eff_alpha * base_cov_k)
                    } else {
                        (dr, dg, db, dot_cov * eff_alpha * base_cov_k)
                    }
                }
                _ => (dr, dg, db, dot_cov * eff_alpha * base_cov_k),
            };
            let c = cov.clamp(0.0, 0.92);
            if c <= 0.004 {
                continue;
            }
            let idx = row + lx;
            let p = px[idx];
            let hi = p & 0xFF00_0000;
            let pr = ((p >> 16) & 255) as f32;
            let pg = ((p >> 8) & 255) as f32;
            let pb = (p & 255) as f32;
            let ic = 1.0 - c;
            let rr = (pr * ic + tr * c).round().clamp(0.0, 255.0) as u32;
            let gg = (pg * ic + tg * c).round().clamp(0.0, 255.0) as u32;
            let bb = (pb * ic + tb * c).round().clamp(0.0, 255.0) as u32;
            px[idx] = hi | (rr << 16) | (gg << 8) | bb;
        }
    }
}

/// Blits one sub-rectangle `(sx, sy, sw, sh)` of `dc` through a 32-bit DIB with halftone applied.
unsafe fn paint_subrect(
    dc: HDC,
    full_left: i32,
    full_top: i32,
    total_w: usize,
    total_h: usize,
    ox: usize,
    oy: usize,
    sw: usize,
    sh: usize,
    cfg: Config,
    dpr: f32,
    dot_col: u32,
    accent_col: u32,
    shape: Shape,
    strength: f32,
) {
    if sw == 0 || sh == 0 || sw.saturating_mul(sh) > 4096 * 4096 {
        return;
    }
    let mdc = CreateCompatibleDC(dc);
    if mdc.is_null() {
        return;
    }
    let mut bmi: BITMAPINFO = zeroed();
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = sw as i32;
    bmi.bmiHeader.biHeight = -(sh as i32);
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    let mut bits: *mut c_void = null_mut();
    let bmp = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if bmp.is_null() || bits.is_null() {
        DeleteDC(mdc);
        return;
    }
    let old = SelectObject(mdc, bmp);
    let dl = full_left + ox as i32;
    let dt = full_top + oy as i32;
    BitBlt(mdc, 0, 0, sw as i32, sh as i32, dc, dl, dt, SRCCOPY);
    GdiFlush();
    let px = std::slice::from_raw_parts_mut(bits as *mut u32, sw * sh);
    apply_dib_offset(px, sw, sh, ox, oy, total_w, total_h, cfg, dpr, dot_col, accent_col, shape, strength);
    BitBlt(dc, dl, dt, sw as i32, sh as i32, mdc, 0, 0, SRCCOPY);
    SelectObject(mdc, old);
    DeleteObject(bmp);
    DeleteDC(mdc);
}

/// Raw-handle GDI screentone painter usable from both `windows-sys` and `winapi 0.3` crates.
///
/// `rect` is `[left, top, right, bottom]` in device pixels. For wide surfaces, only the active
/// fade bands are copied through a DIB so center text stays untouched and paint time stays low.
#[allow(clippy::too_many_arguments)]
pub unsafe fn paint_dc_raw(
    hdc: *mut c_void,
    rect: [i32; 4],
    dpr: f32,
    dot_col: u32,
    accent_col: u32,
    shape: Shape,
    strength: f32,
) {
    let Some(cfg) = config() else { return };
    paint_dc_with_cfg(hdc, rect, cfg, dpr, dot_col, accent_col, shape, strength);
}

/// Same as [`paint_dc_raw`], using an explicit [`Config`] (for callers with their own cache/toggle).
#[allow(clippy::too_many_arguments)]
pub unsafe fn paint_dc_with_cfg(
    hdc: *mut c_void,
    rect: [i32; 4],
    cfg: Config,
    dpr: f32,
    dot_col: u32,
    accent_col: u32,
    shape: Shape,
    strength: f32,
) {
    if cfg.mode == 0 || hdc.is_null() || strength <= 0.01 {
        return;
    }
    let [left, top, right, bottom] = rect;
    let w = (right - left) as isize;
    let h = (bottom - top) as isize;
    if w <= 2 || h <= 2 {
        return;
    }
    let (tw, th) = (w as usize, h as usize);
    let dc = hdc as HDC;

    match shape {
        Shape::Surface => {
            paint_subrect(dc, left, top, tw, th, 0, 0, tw, th, cfg, dpr, dot_col, accent_col, shape, strength);
        }
        Shape::RightFade if tw > 120 => {
            let ox = (tw * 40) / 100;
            paint_subrect(dc, left, top, tw, th, ox, 0, tw - ox, th, cfg, dpr, dot_col, accent_col, shape, strength);
        }
        Shape::Edges if tw > 220 => {
            let bw = ((tw * 26) / 100).max(48);
            paint_subrect(dc, left, top, tw, th, 0, 0, bw, th, cfg, dpr, dot_col, accent_col, shape, strength);
            let rx = tw.saturating_sub(bw);
            if rx > bw {
                paint_subrect(dc, left, top, tw, th, rx, 0, tw - rx, th, cfg, dpr, dot_col, accent_col, shape, strength);
            } else {
                paint_subrect(dc, left, top, tw, th, bw, 0, tw - bw, th, cfg, dpr, dot_col, accent_col, shape, strength);
            }
        }
        Shape::Corners if tw > 260 => {
            let bw = ((tw * 30) / 100).max(56);
            paint_subrect(dc, left, top, tw, th, 0, 0, bw, th, cfg, dpr, dot_col, accent_col, shape, strength);
            let rx = tw.saturating_sub(bw);
            if rx > bw {
                paint_subrect(dc, left, top, tw, th, rx, 0, tw - rx, th, cfg, dpr, dot_col, accent_col, shape, strength);
            } else {
                paint_subrect(dc, left, top, tw, th, bw, 0, tw - bw, th, cfg, dpr, dot_col, accent_col, shape, strength);
            }
        }
        Shape::Rim if tw > 320 && th > 200 => {
            let band = ((tw.min(th) as f32 * 0.22).clamp(18.0, 64.0).ceil() as usize + 2).min(tw / 2).min(th / 2);
            // Top & bottom full-width strips
            paint_subrect(dc, left, top, tw, th, 0, 0, tw, band, cfg, dpr, dot_col, accent_col, shape, strength);
            paint_subrect(dc, left, top, tw, th, 0, th - band, tw, band, cfg, dpr, dot_col, accent_col, shape, strength);
            // Left & right middle strips (avoiding double-blending corners)
            let mid_h = th.saturating_sub(band * 2);
            if mid_h > 0 {
                paint_subrect(dc, left, top, tw, th, 0, band, band, mid_h, cfg, dpr, dot_col, accent_col, shape, strength);
                paint_subrect(dc, left, top, tw, th, tw - band, band, band, mid_h, cfg, dpr, dot_col, accent_col, shape, strength);
            }
        }
        _ => {
            paint_subrect(dc, left, top, tw, th, 0, 0, tw, th, cfg, dpr, dot_col, accent_col, shape, strength);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_mode_is_strict_noop() {
        let mut px = vec![0xFF15_1515u32; 64 * 24];
        let cfg = Config { mode: 0, cell_px: 6.0, alpha: 0.4, tint: 1 };
        apply_dib(&mut px, 64, 24, cfg, 1.0, 0x00E6_E8E2, 0x0065_7796, Shape::Edges, 1.0);
        assert!(px.iter().all(|&p| p == 0xFF15_1515));
    }

    #[test]
    fn edges_and_right_fade_preserve_text_zone() {
        let (w, h) = (160usize, 40usize);
        let cfg = Config { mode: 3, cell_px: 6.0, alpha: 0.45, tint: 1 };
        let mut edges = vec![0xFF15_1515u32; w * h];
        apply_dib(&mut edges, w, h, cfg, 1.0, 0x00E6_E8E2, 0x0065_7796, Shape::Edges, 1.0);
        let center_touched = (0..h).any(|y| edges[y * w + w / 2] != 0xFF15_1515);
        let side_touched = (0..h).flat_map(|y| (w - 20..w).map(move |x| (x, y))).any(|(x, y)| edges[y * w + x] != 0xFF15_1515);
        assert!(!center_touched, "Edges shape must keep center clear");
        assert!(side_touched, "Edges shape must paint outer dots");

        let mut rf = vec![0xFF15_1515u32; w * h];
        apply_dib(&mut rf, w, h, cfg, 1.0, 0x00E6_E8E2, 0x0065_7796, Shape::RightFade, 1.0);
        let left_touched = (0..h).any(|y| rf[y * w + 4] != 0xFF15_1515);
        let right_touched = (0..h).flat_map(|y| (w - 24..w).map(move |x| (x, y))).any(|(x, y)| rf[y * w + x] != 0xFF15_1515);
        assert!(!left_touched, "RightFade must keep left title clean");
        assert!(right_touched, "RightFade must paint right dots");
    }

    #[test]
    fn rim_and_dissolve_preserve_center_and_tint_accent() {
        let (w, h) = (200usize, 120usize);
        let cfg = Config { mode: 4, cell_px: 6.0, alpha: 0.45, tint: 1 };
        let mut px = vec![0xFF15_1515u32; w * h];
        apply_dib(&mut px, w, h, cfg, 1.0, 0x00E6_E8E2, 0x0065_7796, Shape::Rim, 1.0);
        assert_eq!(px[(h / 2) * w + w / 2], 0xFF15_1515, "Rim must leave center untouched");
        // 0x00657796 COLORREF => R=0x96, G=0x77, B=0x65 (warmer red than blue)
        let px_ref = &px;
        let rim_px = (0..12).flat_map(|y| (0..w).map(move |x| px_ref[y * w + x])).find(|&p| p != 0xFF15_1515).expect("rim dots present");
        let r = (rim_px >> 16) & 255;
        let b = rim_px & 255;
        assert!(r > b, "accent tint should shift pixel warmer toward #967765 (got {rim_px:#x})");
    }

    #[test]
    fn surface_mode_covers_full_plate_matching_taskbar() {
        let (w, h) = (360usize, 80usize);
        let cfg = Config { mode: 3, cell_px: 6.0, alpha: 0.16, tint: 1 };
        let mut px = vec![0xFF15_1515u32; w * h];
        apply_dib(&mut px, w, h, cfg, 1.0, 0x00E6_E8E2, 0x0065_7796, Shape::Surface, 1.0);
        // Full-surface gradient covers outer edge AND interior (just like taskbar & island).
        let center_band = (0..h).flat_map(|y| ((w / 2 - 20)..(w / 2 + 20)).map(move |x| (x, y)));
        let changed = center_band.filter(|&(x, y)| px[y * w + x] != 0xFF15_1515).count();
        assert!(changed > 0, "Shape::Surface must cover interior like taskbar/island");
    }
}
