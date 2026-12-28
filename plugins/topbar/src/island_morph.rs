//! Organic metaball detach animation: stretches the Dynamic Island off the top screen edge
//! with gooey smooth-min (`smin`) rounded corners, pinches off the bezel neck, and seamlessly
//! morphs into WinRust's Quick Settings panel (`fly::Kind::Quick`).

use std::cell::RefCell;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC,
    ReleaseDC, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_TOPMOST, KillTimer,
    MA_NOACTIVATE, PostMessageW, RegisterClassW, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetTimer,
    SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow, WM_CHAR, WM_KEYDOWN,
    WM_MOUSEACTIVATE, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use super::{fly, opt, sc, wide, Opt};

const CLASS: &str = "topbar_island_morph";
const TIMER_ID: usize = 1;
const FRAME_MS: u32 = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum MorphTarget {
    Quick,
    Start,
}

struct Morph {
    hwnd: HWND,
    target: MorphTarget,
    handoff_u: f32,
    t0: u64,
    dur_ms: f32,
    wx: i32,
    wy: i32,
    ww: i32,
    wh: i32,
    // Start rect (island) in window-local coordinates
    start_cx: f32,
    start_w: f32,
    start_top: f32,
    start_bot: f32,
    start_r: f32,
    // End rect (Quick Settings) in screen & window-local coordinates
    qx: i32,
    qy: i32,
    end_cx: f32,
    end_w: f32,
    end_top: f32,
    end_bot: f32,
    end_r: f32,
    bg_rgb: u32,
    border_rgb: u32,
    border_px: f32,
    k_base: f32,
    k_peak: f32,
    retract_px: f32,
    handed_off: bool,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct MorphParams {
    pub cap_hw: f32,
    pub cap_top: f32,
    pub cap_bot: f32,
    pub cap_r: f32,
    pub body_cx: f32,
    pub body_hw: f32,
    pub body_cy: f32,
    pub body_hh: f32,
    pub body_r: f32,
    pub k: f32,
    pub start_cx: f32,
}

struct MorphSurf {
    dc: windows_sys::Win32::Graphics::Gdi::HDC,
    bmp: windows_sys::Win32::Graphics::Gdi::HBITMAP,
    old: *mut std::ffi::c_void,
    bits: *mut u32,
    w: i32,
    h: i32,
    prev_box: Option<(usize, usize, usize, usize)>,
}

thread_local! {
    static MORPH: RefCell<Option<Morph>> = const { RefCell::new(None) };
    static MORPH_SURF: RefCell<Option<MorphSurf>> = const { RefCell::new(None) };
    static PENDING_KEYS: RefCell<Vec<(u32, WPARAM, LPARAM)>> = const { RefCell::new(Vec::new()) };
    static REGISTERED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

unsafe fn flush_pending_keys() {
    let hw = fly::start_hwnd();
    if hw.is_null() {
        return;
    }
    let keys: Vec<(u32, WPARAM, LPARAM)> = PENDING_KEYS.with_borrow_mut(std::mem::take);
    for (msg, wp, lp) in keys {
        PostMessageW(hw, msg, wp, lp);
    }
}

pub(crate) fn is_running() -> bool {
    MORPH.with_borrow(|m| m.is_some())
}

/// Cancels any active detach animation immediately.
pub(crate) unsafe fn cancel() {
    PENDING_KEYS.with_borrow_mut(Vec::clear);
    if let Some(sf) = MORPH_SURF.take() {
        if !sf.dc.is_null() {
            SelectObject(sf.dc, sf.old);
            DeleteDC(sf.dc);
        }
        if !sf.bmp.is_null() {
            DeleteObject(sf.bmp);
        }
    }
    if let Some(m) = MORPH.take() {
        if !m.hwnd.is_null() {
            KillTimer(m.hwnd, TIMER_ID);
            ShowWindow(m.hwnd, SW_HIDE);
            DestroyWindow(m.hwnd);
        }
    }
}

#[inline]
fn colorref_to_rgb(c: u32) -> u32 {
    ((c & 0xFF) << 16) | (c & 0xFF00) | ((c >> 16) & 0xFF)
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn remap(a: f32, b: f32, x: f32) -> f32 {
    ((x - a) / (b - a).max(0.001)).clamp(0.0, 1.0)
}

#[inline]
fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = remap(a, b, x);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

#[inline]
fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

#[inline]
fn ease_out_back(t: f32, overshoot: f32) -> f32 {
    let x = t.clamp(0.0, 1.0) - 1.0;
    let c3 = overshoot + 1.0;
    1.0 + c3 * x * x * x + overshoot * x * x
}

/// Signed distance to a rounded rectangle centered at `(cx, cy)` with half-extents `(hw, hh)`.
#[inline]
pub(crate) fn sd_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let r = r.clamp(0.0, hw.min(hh).max(0.0));
    let qx = (px - cx).abs() - (hw - r).max(0.0);
    let qy = (py - cy).abs() - (hh - r).max(0.0);
    let out = (qx.max(0.0) * qx.max(0.0) + qy.max(0.0) * qy.max(0.0)).sqrt();
    out + qx.max(qy).min(0.0) - r
}

/// Polynomial smooth-min union creating viscous gooey fillets between two SDF shapes.
#[inline]
pub(crate) fn smin(a: f32, b: f32, k: f32) -> f32 {
    if k <= 0.001 {
        return a.min(b);
    }
    let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
    b + (a - b) * h - k * h * (1.0 - h)
}

#[inline]
pub(crate) fn eval_blob_sdf(px: f32, py: f32, p: &MorphParams) -> f32 {
    let d_body = sd_rounded_box(px, py, p.body_cx, p.body_cy, p.body_hw, p.body_hh, p.body_r);
    if p.cap_bot <= -2.0 || p.cap_hw <= 1.0 {
        return d_body;
    }
    let cap_cy = 0.5 * (p.cap_top + p.cap_bot);
    let cap_hh = (0.5 * (p.cap_bot - p.cap_top)).max(0.5);
    let d_cap = sd_rounded_box(px, py, p.start_cx, cap_cy, p.cap_hw, cap_hh, p.cap_r);
    smin(d_cap, d_body, p.k)
}

fn params_at(m: &Morph, u: f32) -> MorphParams {
    // 1. Viscous cap clinging to the screen bezel: narrows and pulls back into top edge
    let cap_fade = smoothstep(0.05, 0.50, u);
    let cap_hw = (m.start_w * 0.5) * (1.0 - cap_fade * 0.96);
    let cap_top = -m.retract_px;
    let start_h = (m.start_bot - m.start_top).max(4.0);
    let cap_bot = (start_h * 0.48) * (1.0 - cap_fade * 1.45);
    let cap_r = cap_hw.min(((cap_bot - cap_top) * 0.5).max(0.5)) * 0.85;

    // 2. Detached body: bottom drops first (elastic stretch), top follows (pinches neck), lands with subtle pop
    let grow_w = ease_out_back(remap(0.05, 0.88, u), 0.72);
    let drop_bot = ease_out_back(remap(0.0, 0.78, u), 0.85);
    let drop_top = ease_in_out_cubic(remap(0.08, 0.66, u));
    let slide_x = ease_out_cubic(remap(0.0, 0.72, u));

    let body_cx = lerp(m.start_cx, m.end_cx, slide_x);
    let body_w = lerp(m.start_w, m.end_w, grow_w).max(8.0);
    let body_top = lerp(m.start_top, m.end_top, drop_top);
    let body_bot = lerp(m.start_bot, m.end_bot, drop_bot).max(body_top + 8.0);
    let body_hw = body_w * 0.5;
    let body_hh = (body_bot - body_top) * 0.5;
    let body_cy = 0.5 * (body_top + body_bot);
    let body_r = lerp(m.start_r, m.end_r, smoothstep(0.12, 0.85, u))
        .min(body_hw)
        .min(body_hh)
        .max(0.5);

    // 3. Smooth-union radius: swells as neck pulls away, snaps cleanly to 0 as droplet detaches
    let k = if u < 0.25 {
        lerp(m.k_base, m.k_peak, smoothstep(0.0, 0.25, u))
    } else {
        m.k_peak * (1.0 - smoothstep(0.25, 0.54, u))
    };

    MorphParams {
        cap_hw,
        cap_top,
        cap_bot,
        cap_r,
        body_cx,
        body_hw,
        body_cy,
        body_hh,
        body_r,
        k,
        start_cx: m.start_cx,
    }
}

/// Launches the organic blob-detach animation from top-center into Start/Search.
pub(crate) unsafe fn start_search() {
    let (ml, mt, mr, mb) = (
        crate::barmon::left(),
        crate::barmon::top(),
        crate::barmon::left() + crate::barmon::width(),
        crate::barmon::top() + crate::barmon::height(),
    );
    let iw = sc(168);
    let ih = sc(24);
    let ix = ml + (mr - ml - iw) / 2;
    let iy = mt;
    let p = crate::pal();
    let (border_c, border_px) = match opt(Opt::PanelBorder) {
        1 => (p.bg, 0.0),
        2 => (p.accent, sc(1).max(1) as f32),
        3 => (p.line, sc(1).max(1) as f32),
        _ => (crate::mix(p.bg, p.text, 0.12), sc(1).max(1) as f32),
    };
    let (sw, sh) = fly::start_target_size_px();
    let full_h = fly::start_full_size_px().1;
    let qx = ml + (mr - ml - sw) / 2;
    let qy = (mt + sc(34)).min(mb - sh - sc(8)).max(mt + sc(8));
    start_inner(
        MorphTarget::Start,
        ix, iy, iw, ih,
        ih as f32,
        p.bg, border_c, border_px,
        1.25,
        qx, qy, sw, sh, full_h,
    );
}

/// Launches the organic blob-detach animation from the island rect `(ix, iy, iw, ih)` to Quick Settings.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn start(
    ix: i32,
    iy: i32,
    iw: i32,
    ih: i32,
    island_radius_d: f32,
    bg_colorref: u32,
    border_colorref: u32,
    border_px: f32,
    speed: f32,
) {
    let (qw, qh) = fly::quick_size_px();
    let (ml, mt, mr, mb) = (
        crate::barmon::left(),
        crate::barmon::top(),
        crate::barmon::left() + crate::barmon::width(),
        crate::barmon::top() + crate::barmon::height(),
    );
    let anchor_cx = ix + iw / 2;
    let qx = (anchor_cx - qw / 2).min(mr - qw - sc(8)).max(ml + sc(8));
    // Leave clean visible air between the top screen edge and the detached Quick Settings card.
    let qy = (mt + sc(28)).min(mb - qh - sc(8)).max(mt + sc(8));
    start_inner(
        MorphTarget::Quick,
        ix, iy, iw, ih,
        island_radius_d,
        bg_colorref, border_colorref, border_px,
        speed,
        qx, qy, qw, qh, qh,
    );
}

#[allow(clippy::too_many_arguments)]
unsafe fn start_inner(
    target: MorphTarget,
    ix: i32,
    iy: i32,
    iw: i32,
    ih: i32,
    island_radius_d: f32,
    bg_colorref: u32,
    border_colorref: u32,
    border_px: f32,
    speed: f32,
    qx: i32,
    qy: i32,
    qw: i32,
    qh: i32,
    cap_h: i32,
) {
    cancel();
    if !REGISTERED.replace(true) {
        let cls = wide(CLASS);
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(morph_proc),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: cls.as_ptr(),
            ..zeroed()
        });
    }
    let (ml, mt, mr, mb) = (
        crate::barmon::left(),
        crate::barmon::top(),
        crate::barmon::left() + crate::barmon::width(),
        crate::barmon::top() + crate::barmon::height(),
    );
    let anchor_cx = ix + iw / 2;

    let pad_x = sc(28);
    let pad_b = sc(24);
    let wx = ix.min(qx).saturating_sub(pad_x).max(ml);
    let wr = (ix + iw).max(qx + qw).saturating_add(pad_x).min(mr);
    let wy = mt;
    let wb = (iy + ih).max(qy + qh).saturating_add(pad_b).min(mb);
    let ww = (wr - wx).max(2);
    let wh = (wb - wy).max(2);

    let p_mode = opt(Opt::PanelAcrylic);
    if matches!(p_mode, 1 | 2) {
        let ta = crate::acrylic::bar_tint_alpha(p_mode, 0);
        let snap = crate::acrylic::snapshot_rect(qx, qy, qw, cap_h.max(qh), p_mode, bg_colorref, ta);
        fly::seed_panel_bg(qw, cap_h.max(qh), snap);
    }

    let hi = GetModuleHandleW(null());
    let cls = wide(CLASS);
    let ex_style = WS_EX_LAYERED
        | WS_EX_TOOLWINDOW
        | WS_EX_TOPMOST
        | WS_EX_TRANSPARENT
        | if target == MorphTarget::Start { 0 } else { WS_EX_NOACTIVATE };
    let hwnd = CreateWindowExW(
        ex_style,
        cls.as_ptr(),
        null(),
        WS_POPUP,
        wx,
        wy,
        ww,
        wh,
        null_mut(),
        null_mut(),
        hi,
        null(),
    );
    if hwnd.is_null() {
        match target {
            MorphTarget::Quick => fly::open_quick_from_island(qx, qy),
            MorphTarget::Start => fly::open_start_from_top(qx, qy),
        }
        return;
    }

    let (base_dur, handoff_u) = match target {
        MorphTarget::Quick => (520.0, 0.62),
        MorphTarget::Start => (340.0, 0.42),
    };
    let dur_ms = (base_dur / speed.clamp(0.55, 1.55)).clamp(290.0, 850.0);
    let end_r = match opt(Opt::PanelRadius) {
        1 => 0.5,
        2 => sc(4) as f32,
        _ => sc(8) as f32,
    };
    let morph = Morph {
        hwnd,
        target,
        handoff_u,
        t0: GetTickCount64(),
        dur_ms,
        wx,
        wy,
        ww,
        wh,
        start_cx: (anchor_cx - wx) as f32,
        start_w: iw.max(24) as f32,
        start_top: (iy - wy) as f32,
        start_bot: (iy + ih - wy) as f32,
        start_r: (island_radius_d * 0.5).max(2.0),
        qx,
        qy,
        end_cx: (qx + qw / 2 - wx) as f32,
        end_w: qw as f32,
        end_top: (qy - wy) as f32,
        end_bot: (qy + qh - wy) as f32,
        end_r,
        bg_rgb: colorref_to_rgb(bg_colorref),
        border_rgb: colorref_to_rgb(border_colorref),
        border_px: border_px.max(0.0),
        k_base: sc(18) as f32,
        k_peak: sc(30) as f32,
        retract_px: sc(14) as f32,
        handed_off: false,
    };
    render_frame(&morph, 0.0);
    let show_flags = if target == MorphTarget::Start { SWP_SHOWWINDOW } else { SWP_NOACTIVATE | SWP_SHOWWINDOW };
    SetWindowPos(hwnd, HWND_TOPMOST, wx, wy, ww, wh, show_flags);
    if target == MorphTarget::Start {
        crate::force_fg(hwnd);
    }
    SetTimer(hwnd, TIMER_ID, FRAME_MS, None);
    MORPH.set(Some(morph));
}

unsafe fn render_frame(m: &Morph, u: f32) {
    let p = params_at(m, u);
    let sdc = GetDC(null_mut());
    if sdc.is_null() {
        return;
    }
    let ready = MORPH_SURF.with_borrow_mut(|slot| {
        let need_new = slot.as_ref().is_none_or(|sf| sf.w != m.ww || sf.h != m.wh || sf.dc.is_null() || sf.bmp.is_null());
        if need_new {
            if let Some(old_sf) = slot.take() {
                if !old_sf.dc.is_null() {
                    SelectObject(old_sf.dc, old_sf.old);
                    DeleteDC(old_sf.dc);
                }
                if !old_sf.bmp.is_null() {
                    DeleteObject(old_sf.bmp);
                }
            }
            let dc = CreateCompatibleDC(sdc);
            let mut bi: BITMAPINFO = zeroed();
            bi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: m.ww,
                biHeight: -m.wh,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..zeroed()
            };
            let mut bits = null_mut();
            let bmp = CreateDIBSection(sdc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if dc.is_null() || bmp.is_null() || bits.is_null() {
                if !bmp.is_null() { DeleteObject(bmp); }
                if !dc.is_null() { DeleteDC(dc); }
                return false;
            }
            let old = SelectObject(dc, bmp);
            let px = std::slice::from_raw_parts_mut(bits as *mut u32, (m.ww * m.wh) as usize);
            px.fill(0);
            *slot = Some(MorphSurf { dc, bmp, old, bits: bits as *mut u32, w: m.ww, h: m.wh, prev_box: None });
        }
        true
    });
    if !ready {
        ReleaseDC(null_mut(), sdc);
        return;
    }

    MORPH_SURF.with_borrow_mut(|slot| {
        let sf = slot.as_mut().unwrap();
        let w_u = m.ww as usize;
        let px = std::slice::from_raw_parts_mut(sf.bits, (m.ww * m.wh) as usize);
        // Zero only the previous dirty bbox instead of clearing all ~220k pixels every 8 ms frame!
        if let Some((x0, y0, x1, y1)) = sf.prev_box.take() {
            for y in y0..=y1 {
                let row = y * w_u;
                px[row + x0..=row + x1].fill(0);
            }
        }

        let pad = p.k + 2.0;
        let min_x = (p.body_cx - p.body_hw - pad)
            .min(if p.cap_bot > -2.0 { p.start_cx - p.cap_hw - pad } else { m.ww as f32 })
            .floor()
            .clamp(0.0, (m.ww - 1) as f32) as usize;
        let max_x = (p.body_cx + p.body_hw + pad)
            .max(if p.cap_bot > -2.0 { p.start_cx + p.cap_hw + pad } else { 0.0 })
            .ceil()
            .clamp(0.0, (m.ww - 1) as f32) as usize;
        let min_y = (p.body_cy - p.body_hh - pad)
            .min(if p.cap_bot > -2.0 { 0.0 } else { m.wh as f32 })
            .floor()
            .clamp(0.0, (m.wh - 1) as f32) as usize;
        let max_y = (p.body_cy + p.body_hh + pad)
            .max(if p.cap_bot > -2.0 { p.cap_bot + pad } else { 0.0 })
            .ceil()
            .clamp(0.0, (m.wh - 1) as f32) as usize;
        sf.prev_box = Some((min_x, min_y, max_x, max_y));

        let (br, bg, bb) = (
            ((m.bg_rgb >> 16) & 255) as f32,
            ((m.bg_rgb >> 8) & 255) as f32,
            (m.bg_rgb & 255) as f32,
        );
        let (rr, rg, rb) = (
            ((m.border_rgb >> 16) & 255) as f32,
            ((m.border_rgb >> 8) & 255) as f32,
            (m.border_rgb & 255) as f32,
        );
        let rim = m.border_px;
        let bg_opaque = 0xFF00_0000 | m.bg_rgb;

        for y in min_y..=max_y {
            let py = y as f32 + 0.5;
            let row = y * w_u;
            for x in min_x..=max_x {
                let d = eval_blob_sdf(x as f32 + 0.5, py, &p);
                if d >= 0.5 {
                    continue;
                }
                if rim <= 0.0 && d <= -0.5 {
                    px[row + x] = bg_opaque;
                    continue;
                }
                let a = (0.5 - d).clamp(0.0, 1.0);
                let (cr, cg, cb) = if rim > 0.0 && d > -(rim + 0.5) {
                    let rt = smoothstep(-(rim + 0.5), -(rim - 0.5), d);
                    (lerp(br, rr, rt), lerp(bg, rg, rt), lerp(bb, rb, rt))
                } else {
                    (br, bg, bb)
                };
                let au = (a * 255.0).round() as u32;
                let ru = (cr * a).round().clamp(0.0, 255.0) as u32;
                let gu = (cg * a).round().clamp(0.0, 255.0) as u32;
                let bu = (cb * a).round().clamp(0.0, 255.0) as u32;
                px[row + x] = (au << 24) | (ru << 16) | (gu << 8) | bu;
            }
        }

        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let dst = POINT { x: m.wx, y: m.wy };
        let size = SIZE { cx: m.ww, cy: m.wh };
        let src = POINT { x: 0, y: 0 };
        UpdateLayeredWindow(m.hwnd, sdc, &dst, &size, sf.dc, &src, 0, &blend, ULW_ALPHA);
    });
    ReleaseDC(null_mut(), sdc);
}

unsafe extern "system" fn morph_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_KEYDOWN | WM_CHAR => {
            // Capture typing immediately during the Start morph animation so the 1st character is never lost.
            let is_start = MORPH.with_borrow(|slot| slot.as_ref().is_some_and(|m| m.target == MorphTarget::Start));
            if !is_start {
                return 0;
            }
            if msg == WM_KEYDOWN && wp == 0x1B {
                cancel(); // Escape cancels opening
                return 0;
            }
            if msg == WM_CHAR || matches!(wp, 0x08 | 0x0D | 0x2E) {
                let mut handoff = None;
                let already = MORPH.with_borrow_mut(|slot| {
                    let Some(m) = slot.as_mut() else { return true };
                    if m.handed_off {
                        true
                    } else {
                        m.handed_off = true;
                        handoff = Some((m.qx, m.qy));
                        false
                    }
                });
                if already {
                    let shw = fly::start_hwnd();
                    if !shw.is_null() {
                        PostMessageW(shw, msg, wp, lp);
                    } else {
                        PENDING_KEYS.with_borrow_mut(|q| q.push((msg, wp, lp)));
                    }
                } else if let Some((qx, qy)) = handoff {
                    PENDING_KEYS.with_borrow_mut(|q| q.push((msg, wp, lp)));
                    fly::open_start_from_top(qx, qy);
                    flush_pending_keys();
                }
            }
            0
        }
        WM_TIMER if wp == TIMER_ID => {
            let mut handoff: Option<(MorphTarget, i32, i32)> = None;
            let mut done = false;
            MORPH.with_borrow_mut(|slot| {
                let Some(m) = slot.as_mut() else {
                    done = true;
                    return;
                };
                let elapsed = GetTickCount64().saturating_sub(m.t0) as f32;
                let u = (elapsed / m.dur_ms).clamp(0.0, 1.0);
                render_frame(m, u);
                if u >= m.handoff_u && !m.handed_off {
                    m.handed_off = true;
                    handoff = Some((m.target, m.qx, m.qy));
                }
                if u >= 1.0 {
                    done = true;
                }
            });
            if let Some((tgt, qx, qy)) = handoff {
                match tgt {
                    MorphTarget::Quick => fly::open_quick_from_island(qx, qy),
                    MorphTarget::Start => {
                        fly::open_start_from_top(qx, qy);
                        flush_pending_keys();
                    }
                }
            }
            if done {
                cancel();
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smin_joins_close_shapes_with_gooey_fillet() {
        assert!((smin(5.0, 5.0, 20.0) - 0.0).abs() < 0.001);
        assert!(smin(10.0, 100.0, 20.0) - 10.0 < 0.001);
        assert_eq!(smin(3.0, 8.0, 0.0), 3.0);
    }

    #[test]
    fn blob_starts_glued_and_detaches_cleanly() {
        let base = Morph {
            hwnd: null_mut(),
            target: MorphTarget::Quick,
            handoff_u: 0.62,
            t0: 0,
            dur_ms: 460.0,
            wx: 0,
            wy: 0,
            ww: 420,
            wh: 600,
            start_cx: 120.0,
            start_w: 180.0,
            start_top: 0.0,
            start_bot: 30.0,
            start_r: 14.0,
            qx: 20,
            qy: 28,
            end_cx: 200.0,
            end_w: 360.0,
            end_top: 28.0,
            end_bot: 528.0,
            end_r: 16.0,
            bg_rgb: 0x11110F,
            border_rgb: 0x222220,
            border_px: 1.0,
            k_base: 18.0,
            k_peak: 30.0,
            retract_px: 14.0,
            handed_off: false,
        };
        let p0 = params_at(&base, 0.0);
        assert!(eval_blob_sdf(120.0, 2.0, &p0) < 0.0); // glued to top edge at t=0
        let p_mid = params_at(&base, 0.25);
        assert!(p_mid.k > 25.0); // strong viscous neck at t=0.25
        let p1 = params_at(&base, 1.0);
        assert!(p1.cap_bot <= -2.0); // edge cap completely retracted at t=1
        assert!(eval_blob_sdf(200.0, 4.0, &p1) > 0.0); // clear gap above detached card
        assert!(eval_blob_sdf(200.0, 250.0, &p1) < 0.0); // inside final Quick Settings card
    }
}
