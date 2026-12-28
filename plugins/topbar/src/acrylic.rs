//! Flicker-free frosted Acrylic & Blur backdrop engine for the taskbar and Dynamic Island.
//!
//! Replaces `SetWindowCompositionAttribute(ACCENT_ENABLE_ACRYLICBLURBEHIND)` (which Windows DWM
//! can drop during virtual-desktop or screen switches, leaving a transparent bar) and avoids
//! `SetWindowRgn` clipping on layered windows (which breaks the Dynamic Island's anti-aliased
//! rounded corners and concave organic notch ears).
//!
//! Instead, this module captures the screen behind the window (with `WDA_EXCLUDEFROMCAPTURE`
//! briefly enabled so screenshots/screen-sharing still see the window and the physical display
//! never blinks), downscales it, runs a fast 3-pass separable box blur (Gaussian approximation),
//! upsamples bilinearly, applies subtle vibrancy/saturation, tinting, and frosted Acrylic grain,
//! and caches the result so 60 fps animations and hover fades never stall or drop frames.

use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC, SRCCOPY, SelectObject,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowRect, IsWindowVisible, SetWindowDisplayAffinity,
};

const WDA_NONE: u32 = 0;
const WDA_EXCLUDEFROMCAPTURE: u32 = 0x11;

/// Minimum time between background captures for the same taskbar desktop (ms).
const BAR_TTL_MS: u64 = 1200;
/// Wait after any virtual-desktop or foreground change before calling `WDA_EXCLUDEFROMCAPTURE` + `DwmFlush`.
/// Avoids mid-transition DWM swapchain rebuilds that cause visible taskbar blinking.
const SETTLE_MS: u64 = 450;
/// Island cache lifetime while idle or animating (ms).
const ISLAND_TTL_MS: u64 = 350;
const ISLAND_ANIM_TTL_MS: u64 = 900;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Look {
    mode: u32,
    tint_rgb: u32,
    tint_a: u8,
}

struct Entry {
    left: i32,
    top: i32,
    w: i32,
    h: i32,
    look: Look,
    taken_ms: u64,
    fg: isize,
    /// Processed opaque pixels in DIB order (`0xFFRRGGBB`), length = `(w * h) as usize`.
    px: Vec<u32>,
}

struct BarTrack {
    last_desk: Vec<u8>,
    desk_changed_ms: u64,
    last_fg: isize,
    fg_changed_ms: u64,
    last_shown_desk: Vec<u8>,
}

thread_local! {
    static CACHE: RefCell<HashMap<isize, Entry>> = RefCell::new(HashMap::new());
    static BAR_DESKS: RefCell<HashMap<(isize, Vec<u8>), Entry>> = RefCell::new(HashMap::new());
    static BAR_TRACK: RefCell<HashMap<isize, BarTrack>> = RefCell::new(HashMap::new());
}

unsafe fn current_desk_id() -> Vec<u8> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RegGetValueW};
    let root = super::wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops");
    let name = super::wide("CurrentVirtualDesktop");
    let mut buf = [0u8; 32];
    let mut len = buf.len() as u32;
    let rc = RegGetValueW(
        HKEY_CURRENT_USER,
        root.as_ptr(),
        name.as_ptr(),
        RRF_RT_REG_BINARY,
        null_mut(),
        buf.as_mut_ptr().cast(),
        &mut len,
    );
    if rc == 0 && len == 16 {
        buf[..16].to_vec()
    } else {
        Vec::new()
    }
}

/// Pure helper: true when enough time has elapsed after desktop/foreground transitions to safely capture.
pub(crate) fn settled_since(now: u64, desk_changed_ms: u64, fg_changed_ms: u64) -> bool {
    now.saturating_sub(desk_changed_ms) >= SETTLE_MS && now.saturating_sub(fg_changed_ms) >= SETTLE_MS
}

/// Converts a `COLORREF` (`0x00BBGGRR`) to DIB pixel RGB (`0x00RRGGBB`).
#[inline]
pub(crate) fn colorref_to_rgb(c: u32) -> u32 {
    ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
}

/// Resolves the taskbar Acrylic tint alpha (`0..=255`) from `BarAcrylic` and `BarAcrylicTint`.
pub(crate) fn bar_tint_alpha(mode: u32, opt_pct: u32) -> u8 {
    let pct = match opt_pct {
        1..=100 => opt_pct,
        _ if mode == 2 => 35,
        _ => 58,
    };
    (255 * pct / 100) as u8
}

/// Resolves the Dynamic Island tint alpha (`0..=255`) from `IslandAcrylic` and `IslandOpacity`.
/// Values `0` or `96..=100` fall back to a translucent preset so enabling Acrylic always shows blur.
pub(crate) fn island_tint_alpha(mode: u32, custom_op: u32) -> u8 {
    let pct = match custom_op {
        1..=95 => custom_op,
        _ if mode == 2 => 35,
        _ => 58,
    };
    (255 * pct / 100) as u8
}

/// Drops cached backdrop state for a closed window.
#[allow(dead_code)]
pub(crate) fn forget(hwnd: HWND) {
    let k = hwnd as isize;
    CACHE.with_borrow_mut(|c| c.remove(&k));
    BAR_DESKS.with_borrow_mut(|c| c.retain(|(h, _), _| *h != k));
    BAR_TRACK.with_borrow_mut(|c| c.remove(&k));
}

/// Captures `(left, top, w, h)` directly from the screen (caller ensures overlays are hidden)
/// and returns opaque frosted `0xFFRRGGBB` pixels for snapshots (Multitasking View / flyout panels).
pub(crate) unsafe fn snapshot_rect(
    left: i32,
    top: i32,
    w: i32,
    h: i32,
    mode: u32,
    tint_colorref: u32,
    tint_a: u8,
) -> Vec<u32> {
    let tint_rgb = colorref_to_rgb(tint_colorref);
    if w <= 0 || h <= 0 || !matches!(mode, 1 | 2) {
        return vec![0xFF00_0000 | tint_rgb; (w.max(0) * h.max(0)) as usize];
    }
    match capture_behind(null_mut(), false, left, top, w, h) {
        Some(raw) => stylize_backdrop(&raw, w as usize, h as usize, mode, tint_rgb, tint_a),
        None => vec![0xFF00_0000 | tint_rgb; (w * h) as usize],
    }
}

/// True when the bar's cached backdrop should be repainted on the periodic timer.
/// Never triggers mid-transition captures during virtual-desktop slides.
pub(crate) unsafe fn bar_needs_refresh(hwnd: HWND, mode: u32, tint_colorref: u32, tint_a: u8) -> bool {
    if !matches!(mode, 1 | 2) || IsWindowVisible(hwnd) == 0 {
        return false;
    }
    let mut r = zeroed();
    if GetWindowRect(hwnd, &mut r) == 0 {
        return false;
    }
    let now = GetTickCount64();
    let fg = GetForegroundWindow() as isize;
    let desk = current_desk_id();
    let look = Look { mode, tint_rgb: colorref_to_rgb(tint_colorref), tint_a };
    let key = hwnd as isize;
    let (settled, desk_changed) = BAR_TRACK.with_borrow_mut(|t| {
        let tr = t.entry(key).or_insert_with(|| BarTrack {
            last_desk: desk.clone(),
            desk_changed_ms: now.saturating_sub(SETTLE_MS),
            last_fg: fg,
            fg_changed_ms: now.saturating_sub(SETTLE_MS),
            last_shown_desk: Vec::new(),
        });
        if tr.last_desk != desk {
            tr.last_desk = desk.clone();
            tr.desk_changed_ms = now;
        }
        if tr.last_fg != fg {
            tr.last_fg = fg;
            tr.fg_changed_ms = now;
        }
        (settled_since(now, tr.desk_changed_ms, tr.fg_changed_ms), tr.last_shown_desk != desk)
    });
    let (w, h) = ((r.right - r.left).max(1), (r.bottom - r.top).max(1));
    BAR_DESKS.with_borrow(|c| {
        let Some(e) = c.get(&(key, desk)) else {
            // New desktop: wait until transition settles before capturing (avoid flicker).
            return settled;
        };
        if e.left != r.left || e.top != r.top || e.w != w || e.h != h || e.look != look {
            return true;
        }
        // Returning to a previously visited desktop swaps its cached strip instantly with zero WDA/DwmFlush!
        if desk_changed {
            return true;
        }
        settled && now.saturating_sub(e.taken_ms) >= BAR_TTL_MS
    })
}

/// Writes an opaque frosted Acrylic / Blur backdrop directly into the taskbar DIB (`bits`).
/// Caches backdrops per virtual desktop and defers `WDA_EXCLUDEFROMCAPTURE` captures until
/// desktop/foreground transitions have settled so the taskbar never blinks mid-switch.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn fill_bar(
    hwnd: HWND,
    bits: *mut u32,
    w: i32,
    h: i32,
    mode: u32,
    tint_colorref: u32,
    tint_a: u8,
    busy: bool,
) -> bool {
    if bits.is_null() || w <= 0 || h <= 0 || !matches!(mode, 1 | 2) {
        return false;
    }
    let mut wr = zeroed();
    if GetWindowRect(hwnd, &mut wr) == 0 {
        return false;
    }
    let (left, top) = (wr.left, wr.top);
    let tint_rgb = colorref_to_rgb(tint_colorref);
    let look = Look { mode, tint_rgb, tint_a };
    let now = GetTickCount64();
    let fg = GetForegroundWindow() as isize;
    let desk = current_desk_id();
    let key = hwnd as isize;

    let settled = BAR_TRACK.with_borrow_mut(|t| {
        let tr = t.entry(key).or_insert_with(|| BarTrack {
            last_desk: desk.clone(),
            desk_changed_ms: now.saturating_sub(SETTLE_MS),
            last_fg: fg,
            fg_changed_ms: now.saturating_sub(SETTLE_MS),
            last_shown_desk: Vec::new(),
        });
        if tr.last_desk != desk {
            tr.last_desk = desk.clone();
            tr.desk_changed_ms = now;
        }
        if tr.last_fg != fg {
            tr.last_fg = fg;
            tr.fg_changed_ms = now;
        }
        settled_since(now, tr.desk_changed_ms, tr.fg_changed_ms)
    });

    let must_capture = BAR_DESKS.with_borrow(|c| match c.get(&(key, desk.clone())) {
        None => {
            // Capture immediately on very first paint (no cached strip at all), otherwise wait for settle.
            let any_same_geom = c.iter().any(|((h_k, _), e)| *h_k == key && e.w == w && e.h == h && e.look == look);
            !any_same_geom || (!busy && settled)
        }
        Some(e) => {
            if e.left != left || e.top != top || e.w != w || e.h != h || e.look != look {
                true
            } else {
                !busy && settled && now.saturating_sub(e.taken_ms) >= BAR_TTL_MS
            }
        }
    });

    if must_capture {
        let shown = IsWindowVisible(hwnd) != 0;
        let captured = capture_behind(hwnd, shown, left, top, w, h);
        let processed = if let Some(raw) = captured {
            stylize_backdrop(&raw, w as usize, h as usize, mode, tint_rgb, tint_a)
        } else {
            let prev = BAR_DESKS.with_borrow(|c| {
                c.get(&(key, desk.clone()))
                    .or_else(|| c.iter().find(|((hk, _), e)| *hk == key && e.w == w && e.h == h).map(|(_, e)| e))
                    .filter(|e| e.w == w && e.h == h)
                    .map(|e| e.px.clone())
            });
            prev.unwrap_or_else(|| vec![0xFF00_0000 | tint_rgb; (w * h) as usize])
        };
        BAR_DESKS.with_borrow_mut(|c| {
            c.insert(
                (key, desk.clone()),
                Entry { left, top, w, h, look, taken_ms: now, fg, px: processed },
            );
        });
    }

    let out = std::slice::from_raw_parts_mut(bits, (w * h) as usize);
    let ok = BAR_DESKS.with_borrow(|c| {
        let entry = c.get(&(key, desk.clone())).or_else(|| {
            c.iter()
                .find(|((hk, _), e)| *hk == key && e.w == w && e.h == h)
                .map(|(_, e)| e)
        });
        if let Some(e) = entry {
            if e.px.len() == out.len() {
                out.copy_from_slice(&e.px);
                return true;
            }
        }
        out.fill(0xFF00_0000 | tint_rgb);
        false
    });
    if ok {
        BAR_TRACK.with_borrow_mut(|t| {
            if let Some(tr) = t.get_mut(&key) {
                if BAR_DESKS.with_borrow(|c| c.contains_key(&(key, desk.clone()))) {
                    tr.last_shown_desk = desk;
                }
            }
        });
    }
    ok
}

/// Returns a processed opaque DIB slice (`0x00RRGGBB`) behind the Dynamic Island.
///
/// Captures a slightly padded bounding region around the island anchor so 60 fps spring
/// open/close animations simply slice out of the cached buffer without calling `DwmFlush()`
/// on every frame.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn island_backdrop(
    hwnd: HWND,
    sx: i32,
    sy: i32,
    w: i32,
    h: i32,
    mode: u32,
    tint_colorref: u32,
    tint_a: u8,
    animating: bool,
    mon_left: i32,
    mon_right: i32,
) -> Vec<u32> {
    let tint_rgb = colorref_to_rgb(tint_colorref);
    if w <= 0 || h <= 0 || !matches!(mode, 1 | 2) {
        return vec![tint_rgb; (w.max(0) * h.max(0)) as usize];
    }
    let look = Look { mode, tint_rgb, tint_a };
    let now = GetTickCount64();
    let fg = GetForegroundWindow() as isize;
    let key = hwnd as isize;
    let ttl = if animating { ISLAND_ANIM_TTL_MS } else { ISLAND_TTL_MS };

    let covers = CACHE.with_borrow(|c| {
        let Some(e) = c.get(&key) else {
            return false;
        };
        if e.look != look {
            return false;
        }
        let inside = sx >= e.left
            && sy >= e.top
            && sx + w <= e.left + e.w
            && sy + h <= e.top + e.h;
        if !inside {
            return false;
        }
        let age = now.saturating_sub(e.taken_ms);
        age < ttl && (animating || e.fg == fg || age < SETTLE_MS)
    });

    if !covers {
        // Expand capture horizontally and vertically to encompass typical spring expansion.
        let pad_x = 160;
        let pad_h = 120.max(h);
        let cx = sx + w / 2;
        let half_w = (w / 2 + pad_x).min((mon_right - mon_left) / 2).max(w / 2);
        let mut cap_l = (cx - half_w).max(mon_left);
        let mut cap_r = (cx + half_w).min(mon_right);
        if cap_l > sx {
            cap_l = sx;
        }
        if cap_r < sx + w {
            cap_r = sx + w;
        }
        let cap_w = (cap_r - cap_l).max(w);
        let cap_h = pad_h.max(h);
        let shown = IsWindowVisible(hwnd) != 0;
        let captured = capture_behind(hwnd, shown, cap_l, sy, cap_w, cap_h);
        let processed = if let Some(raw) = captured {
            stylize_backdrop(&raw, cap_w as usize, cap_h as usize, mode, tint_rgb, tint_a)
        } else {
            let prev = CACHE.with_borrow(|c| {
                c.get(&key)
                    .filter(|e| e.w == cap_w && e.h == cap_h)
                    .map(|e| e.px.clone())
            });
            prev.unwrap_or_else(|| vec![0xFF00_0000 | tint_rgb; (cap_w * cap_h) as usize])
        };
        CACHE.with_borrow_mut(|c| {
            c.insert(
                key,
                Entry {
                    left: cap_l,
                    top: sy,
                    w: cap_w,
                    h: cap_h,
                    look,
                    taken_ms: now,
                    fg,
                    px: processed,
                },
            );
        });
    }

    let mut out = vec![tint_rgb; (w * h) as usize];
    CACHE.with_borrow(|c| {
        if let Some(e) = c.get(&key) {
            let ox = (sx - e.left).clamp(0, (e.w - w).max(0)) as usize;
            let oy = (sy - e.top).clamp(0, (e.h - h).max(0)) as usize;
            let (ew, w_u, h_u) = (e.w as usize, w as usize, h as usize);
            for y in 0..h_u {
                let src_row = (oy + y) * ew + ox;
                let dst_row = y * w_u;
                if src_row + w_u <= e.px.len() && dst_row + w_u <= out.len() {
                    for x in 0..w_u {
                        out[dst_row + x] = e.px[src_row + x] & 0x00FF_FFFF;
                    }
                }
            }
        }
    });
    out
}

/// Copies screen pixels at `(left, top, w, h)` while temporarily excluding `hwnd` from capture.
/// Returns `None` if GDI capture fails so callers can keep the last valid backdrop frame.
unsafe fn capture_behind(hwnd: HWND, shown: bool, left: i32, top: i32, w: i32, h: i32) -> Option<Vec<u32>> {
    if w <= 0 || h <= 0 {
        return None;
    }
    if shown {
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        let _ = DwmFlush();
    }
    let sdc = GetDC(null_mut());
    if sdc.is_null() {
        if shown {
            SetWindowDisplayAffinity(hwnd, WDA_NONE);
        }
        return None;
    }
    let dc = CreateCompatibleDC(sdc);
    let mut bi: BITMAPINFO = zeroed();
    bi.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        biHeight: -h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..zeroed()
    };
    let mut bits = null_mut();
    let bmp = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    let res = if !dc.is_null() && !bmp.is_null() && !bits.is_null() {
        let old = SelectObject(dc, bmp);
        let ok = BitBlt(dc, 0, 0, w, h, sdc, left, top, SRCCOPY) != 0;
        GdiFlush();
        let px = ok.then(|| {
            std::slice::from_raw_parts(bits as *const u32, (w * h) as usize).to_vec()
        });
        SelectObject(dc, old);
        px
    } else {
        None
    };
    if !bmp.is_null() {
        DeleteObject(bmp);
    }
    if !dc.is_null() {
        DeleteDC(dc);
    }
    ReleaseDC(null_mut(), sdc);
    if shown {
        SetWindowDisplayAffinity(hwnd, WDA_NONE);
    }
    res
}

/// Applies downscaling, 3-pass separable box blur, bilinear upsampling, saturation boost,
/// tint blending, and optional Acrylic noise grain. Returns opaque `0xFFRRGGBB` pixels.
pub(crate) fn stylize_backdrop(
    raw: &[u32],
    w: usize,
    h: usize,
    mode: u32,
    tint_rgb: u32,
    tint_a: u8,
) -> Vec<u32> {
    if w == 0 || h == 0 || raw.len() < w * h {
        return vec![0xFF00_0000 | tint_rgb; w * h];
    }
    let (scale, rad_x, rad_y, sat, grain) = if mode == 2 {
        // Clear Blur: lighter downscale, crisper frost, no noise grain
        (2usize, 4usize, 4usize, 1.08f32, false)
    } else {
        // Acrylic: deeper Gaussian-like frost, vibrant saturation, subtle micro-grain
        (4usize, 5usize, 4usize, 1.22f32, true)
    };
    let sw = w.div_ceil(scale).max(1);
    let sh = h.div_ceil(scale).max(1);
    let mut small = downscale_box(raw, w, h, sw, sh, scale);
    let mut scratch = vec![[0f32; 3]; sw * sh];
    for _ in 0..3 {
        box_blur_h(&small, &mut scratch, sw, sh, rad_x);
        box_blur_v(&scratch, &mut small, sw, sh, rad_y);
    }
    let (tr, tg, tb) = (
        ((tint_rgb >> 16) & 255) as f32,
        ((tint_rgb >> 8) & 255) as f32,
        (tint_rgb & 255) as f32,
    );
    let ta = (tint_a as f32) / 255.0;
    let inv_ta = 1.0 - ta;

    let mut out = vec![0u32; w * h];
    for y in 0..h {
        let fy = ((y as f32 + 0.5) / scale as f32 - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let ty = fy - y0 as f32;
        let ity = 1.0 - ty;
        let row_out = y * w;
        let row0 = y0 * sw;
        let row1 = y1 * sw;
        for x in 0..w {
            let fx = ((x as f32 + 0.5) / scale as f32 - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = fx.floor() as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let tx = fx - x0 as f32;
            let itx = 1.0 - tx;

            let p00 = small[row0 + x0];
            let p10 = small[row0 + x1];
            let p01 = small[row1 + x0];
            let p11 = small[row1 + x1];

            let w00 = itx * ity;
            let w10 = tx * ity;
            let w01 = itx * ty;
            let w11 = tx * ty;

            let mut r = p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11;
            let mut g = p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11;
            let mut b = p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11;

            // Acrylic vibrancy (saturation boost around Rec.709 luminance)
            let lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            r = (lum + (r - lum) * sat).clamp(0.0, 255.0);
            g = (lum + (g - lum) * sat).clamp(0.0, 255.0);
            b = (lum + (b - lum) * sat).clamp(0.0, 255.0);

            // Tint blend with theme background colour
            r = r * inv_ta + tr * ta;
            g = g * inv_ta + tg * ta;
            b = b * inv_ta + tb * ta;

            // Subtle deterministic anti-banding noise grain (~±2 LSB)
            if grain {
                let mut hsh = (x as u32).wrapping_mul(374_761_393) ^ (y as u32).wrapping_mul(668_265_263);
                hsh = (hsh ^ (hsh >> 13)).wrapping_mul(1_274_126_177);
                let n = ((hsh >> 24) as i32 % 5 - 2) as f32;
                r += n;
                g += n;
                b += n;
            }

            let ri = r.clamp(0.0, 255.0).round() as u32;
            let gi = g.clamp(0.0, 255.0).round() as u32;
            let bi = b.clamp(0.0, 255.0).round() as u32;
            out[row_out + x] = 0xFF00_0000 | (ri << 16) | (gi << 8) | bi;
        }
    }
    out
}

fn downscale_box(raw: &[u32], w: usize, h: usize, sw: usize, sh: usize, scale: usize) -> Vec<[f32; 3]> {
    let mut out = vec![[0f32; 3]; sw * sh];
    for sy in 0..sh {
        let y0 = sy * scale;
        let y1 = (y0 + scale).min(h);
        for sx in 0..sw {
            let x0 = sx * scale;
            let x1 = (x0 + scale).min(w);
            let mut sum = [0f32; 3];
            let mut cnt = 0f32;
            for y in y0..y1 {
                let row = y * w;
                for x in x0..x1 {
                    let p = raw[row + x];
                    sum[0] += ((p >> 16) & 255) as f32;
                    sum[1] += ((p >> 8) & 255) as f32;
                    sum[2] += (p & 255) as f32;
                    cnt += 1.0;
                }
            }
            if cnt > 0.0 {
                let inv = 1.0 / cnt;
                out[sy * sw + sx] = [sum[0] * inv, sum[1] * inv, sum[2] * inv];
            }
        }
    }
    out
}

/// Horizontal box blur with edge clamping (running sum, O(w*h)).
fn box_blur_h(src: &[[f32; 3]], dst: &mut [[f32; 3]], w: usize, h: usize, rad: usize) {
    if rad == 0 || w <= 1 {
        dst.copy_from_slice(src);
        return;
    }
    let span = (2 * rad + 1) as f32;
    let inv = 1.0 / span;
    let wm1 = w - 1;
    for y in 0..h {
        let row = y * w;
        let mut sr = 0f32;
        let mut sg = 0f32;
        let mut sb = 0f32;
        for k in -(rad as isize)..=(rad as isize) {
            let p = src[row + k.clamp(0, wm1 as isize) as usize];
            sr += p[0];
            sg += p[1];
            sb += p[2];
        }
        for x in 0..w {
            dst[row + x] = [sr * inv, sg * inv, sb * inv];
            let out_x = (x as isize - rad as isize).max(0) as usize;
            let in_x = (x + rad + 1).min(wm1);
            let po = src[row + out_x];
            let pi = src[row + in_x];
            sr += pi[0] - po[0];
            sg += pi[1] - po[1];
            sb += pi[2] - po[2];
        }
    }
}

/// Vertical box blur with edge clamping (running sum, O(w*h)).
fn box_blur_v(src: &[[f32; 3]], dst: &mut [[f32; 3]], w: usize, h: usize, rad: usize) {
    if rad == 0 || h <= 1 {
        dst.copy_from_slice(src);
        return;
    }
    let span = (2 * rad + 1) as f32;
    let inv = 1.0 / span;
    let hm1 = h - 1;
    for x in 0..w {
        let mut sr = 0f32;
        let mut sg = 0f32;
        let mut sb = 0f32;
        for k in -(rad as isize)..=(rad as isize) {
            let p = src[k.clamp(0, hm1 as isize) as usize * w + x];
            sr += p[0];
            sg += p[1];
            sb += p[2];
        }
        for y in 0..h {
            dst[y * w + x] = [sr * inv, sg * inv, sb * inv];
            let out_y = (y as isize - rad as isize).max(0) as usize;
            let in_y = (y + rad + 1).min(hm1);
            let po = src[out_y * w + x];
            let pi = src[in_y * w + x];
            sr += pi[0] - po[0];
            sg += pi[1] - po[1];
            sb += pi[2] - po[2];
        }
    }
}

/// Blends an opaque `0x00RRGGBB` backdrop onto a border colour using an anti-aliased inner mask.
pub(crate) fn blend_with_border(out: &mut [u32], backdrop: &[u32], inner_mask: &[u8], border_dib: u32) {
    let br = ((border_dib >> 16) & 255) as u32;
    let bg = ((border_dib >> 8) & 255) as u32;
    let bb = (border_dib & 255) as u32;
    for ((dst, &back), &m) in out.iter_mut().zip(backdrop.iter()).zip(inner_mask.iter()) {
        if m == 0 {
            *dst = border_dib;
        } else if m == 255 {
            *dst = back;
        } else {
            let a = m as u32;
            let ia = 255 - a;
            let r = (((back >> 16) & 255) * a + br * ia) / 255;
            let g = (((back >> 8) & 255) * a + bg * ia) / 255;
            let b = ((back & 255) * a + bb * ia) / 255;
            *dst = (r << 16) | (g << 8) | b;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stylize_preserves_solid_color_and_stays_opaque() {
        let raw = vec![0x0040_80C0u32; 64 * 32];
        let out = stylize_backdrop(&raw, 64, 32, 2, 0x0011_110F, 0);
        assert_eq!(out.len(), 64 * 32);
        for &p in &out {
            assert_eq!(p >> 24, 0xFF);
            let (r, g, b) = ((p >> 16) & 255, (p >> 8) & 255, p & 255);
            // Slight saturation boost shifts blue up and red down, staying close to source
            assert!((r as i32 - 0x3D).abs() <= 4);
            assert!((g as i32 - 0x80).abs() <= 4);
            assert!((b as i32 - 0xC4).abs() <= 4);
        }
    }

    #[test]
    fn stylize_blurs_hard_edge_and_blends_tint() {
        let (w, h) = (64usize, 32usize);
        let mut raw = vec![0u32; w * h];
        for y in 0..h {
            for x in w / 2..w {
                raw[y * w + x] = 0x00FF_FFFF;
            }
        }
        let blurred = stylize_backdrop(&raw, w, h, 1, 0x0011_110F, 128);
        assert_eq!(blurred[16 * w + 2] >> 24, 0xFF);
        // Right side should be muted by ~50% dark tint, not pure white
        let right_lum = ((blurred[16 * w + w - 2] >> 16) & 255) as i32;
        assert!(right_lum > 110 && right_lum < 155, "right_lum={right_lum}");
        // Middle seam should smoothly transition between left and right
        let mid_lum = ((blurred[16 * w + w / 2] >> 16) & 255) as i32;
        let left_lum = ((blurred[16 * w + 2] >> 16) & 255) as i32;
        assert!(mid_lum > left_lum && mid_lum < right_lum, "left={left_lum} mid={mid_lum} right={right_lum}");
    }

    #[test]
    fn tint_alpha_defaults_ensure_visible_frost() {
        assert_eq!(bar_tint_alpha(1, 0), (255 * 58 / 100) as u8);
        assert_eq!(bar_tint_alpha(2, 0), (255 * 35 / 100) as u8);
        assert_eq!(bar_tint_alpha(1, 20), (255 * 20 / 100) as u8);
        assert_eq!(island_tint_alpha(1, 100), (255 * 58 / 100) as u8);
        assert_eq!(island_tint_alpha(2, 0), (255 * 35 / 100) as u8);
        assert_eq!(island_tint_alpha(1, 45), (255 * 45 / 100) as u8);
    }

    #[test]
    fn settled_since_blocks_captures_during_transitions() {
        assert!(!settled_since(1000, 1000 - (SETTLE_MS - 1), 0));
        assert!(!settled_since(1000, 0, 1000 - (SETTLE_MS - 1)));
        assert!(settled_since(1000, 1000 - SETTLE_MS, 0));
        assert!(settled_since(1000, 1000 - SETTLE_MS, 1000 - SETTLE_MS));
    }

    #[test]
    fn blend_with_border_respects_antialias_mask() {
        let mut out = [0u32; 3];
        let back = [0x00FF_0000, 0x00FF_0000, 0x00FF_0000];
        let mask = [0u8, 128u8, 255u8];
        blend_with_border(&mut out, &back, &mask, 0x0000_00FF);
        assert_eq!(out[0], 0x0000_00FF);
        assert_eq!(out[2], 0x00FF_0000);
        assert_eq!((out[1] >> 16) & 255, 128);
        assert_eq!(out[1] & 255, 127);
    }
}
