//! Unified centered organic Graph-style blob overlays for:
//! - Calendar + Big Clock (`Opt::GraphCal` / `Opt::CalClockOnly`)
//! - Projection menu (`Win+P`, `Opt::GraphMenus`)
//! - Audio Output selector (`fly::output_menu`, `Opt::GraphMenus`)
//! - Power / Shutdown / Reboot menu (`power::restart_menu`, `Opt::GraphMenus`)
//! - Run dialog (`Win+R`, `Opt::GraphMenus`)
//! - Clipboard history (`Win+V`, `Opt::GraphMenus`)
//! - Notification toasts (`Opt::GraphNotif`)
//!
//! Uses the exact matte dark ink core, tight accent inner rim, smooth dual-sine metaball warp,
//! and outward dissolving 45° Ben-Day halftone dots from `graph_search` / `graph_quick`.

use super::*;
use crate::graph_search::{
    COS45, Canvas, anim_speed, blend_over_px, blob_colors, blob_opacity, color_rgb,
    draw_circle_ring, draw_text_alpha, keep_above_screenfx, screentone_params, smoothstep_f,
    warp_amp,
};
use std::time::Instant;

const CLASS_MENU: &str = "topbar_graph_menu";
const CLASS_NOTIF: &str = "topbar_graph_notif";
const TIMER_MENU: usize = 93;
const TIMER_NOTIF: usize = 94;
const FRAME_MS: u32 = 33;
const INTRO_FRAME_MS: u32 = 16;
const INTRO_SECS: f32 = 0.28;
const FOCUS_GRACE_MS: u128 = 200;
const NOTIF_HOLD_MS: u64 = 5200;

#[derive(Clone, Debug)]
struct MenuItem {
    glyph: &'static str,
    title: String,
    sub: String,
    active: bool,
    tag: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Cal,
    Projection,
    Audio,
    Power,
    Run,
    Clipboard,
}

struct MenuState {
    hwnd: HWND,
    mode: Mode,
    title: String,
    items: Vec<MenuItem>,
    audio_ids: Vec<String>,
    run_text: String,
    cal_y: i32,
    cal_m: i32,
    sel_day: (i32, i32, i32),
    hover: Option<usize>,
    target_hwnd: HWND, // remembered foreground window for Win+V paste
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    dpr: f32,
    open_at: Instant,
    intro_done: bool,
    closing: bool,
    canvas: Option<Canvas>,
    scratch: Option<Canvas>,
    fonts: Option<MenuFonts>,
    // Precomputed clickable rects in window client coords
    hit_rects: Vec<(RECT, usize)>,
}

struct NotifState {
    hwnd: HWND,
    app: String,
    body: String,
    open_at: Instant,
    until_ms: u64,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    dpr: f32,
    canvas: Option<Canvas>,
    scratch: Option<Canvas>,
    fonts: Option<MenuFonts>,
}

struct MenuFonts {
    key: u64,
    clock: HFONT,
    title: HFONT,
    item: HFONT,
    small: HFONT,
    glyph: HFONT,
}

impl MenuFonts {
    unsafe fn drop_res(&mut self) {
        for f in [self.clock, self.title, self.item, self.small, self.glyph] {
            if !f.is_null() {
                DeleteObject(f);
            }
        }
    }
}

thread_local! {
    static MENU: RefCell<Option<MenuState>> = const { RefCell::new(None) };
    static NOTIF: RefCell<Option<NotifState>> = const { RefCell::new(None) };
    static REG_MENU: Cell<bool> = const { Cell::new(false) };
    static REG_NOTIF: Cell<bool> = const { Cell::new(false) };
}

unsafe fn ensure_fonts(slot: &mut Option<MenuFonts>, dpr: f32) {
    let uf = ui_face();
    let key = crate::paint::key_of(((dpr * 100.0).round() as i32, uf));
    if slot.as_ref().is_some_and(|f| f.key == key) {
        return;
    }
    if let Some(mut old) = slot.take() {
        old.drop_res();
    }
    let fw_u = wide(uf);
    let fw_g = wide("Segoe Fluent Icons");
    let mk = |h: f32, wt: i32, face: &[u16]| {
        CreateFontW(-(h * dpr).round().max(9.0) as i32, 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, 4, 0, face.as_ptr())
    };
    *slot = Some(MenuFonts {
        key,
        clock: mk(44.0, 700, &fw_u),
        title: mk(16.0, 600, &fw_u),
        item: mk(13.5, 600, &fw_u),
        small: mk(11.5, 500, &fw_u),
        glyph: mk(17.0, 400, &fw_g),
    });
}

unsafe fn ensure_canvas_pair(canvas: &mut Option<Canvas>, scratch: &mut Option<Canvas>, w: i32, h: i32, dpr: f32) -> bool {
    if canvas.as_ref().is_none_or(|c| c.w != w || c.h != h) {
        if let Some(mut old) = canvas.take() {
            old.drop_res();
        }
        *canvas = Canvas::new(w, h);
    }
    let sw = w.max(320).min(640);
    let sh = (80.0 * dpr).ceil() as i32;
    if scratch.as_ref().is_none_or(|c| c.w != sw || c.h != sh) {
        if let Some(mut old) = scratch.take() {
            old.drop_res();
        }
        *scratch = Canvas::new(sw, sh);
    }
    canvas.is_some() && scratch.is_some()
}

#[inline]
fn sd_round_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, rad: f32) -> f32 {
    let r = rad.min(hx).min(hy).max(0.5);
    let qx = (px - cx).abs() - (hx - r).max(0.0);
    let qy = (py - cy).abs() - (hy - r).max(0.0);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

#[inline]
fn ease_out_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    let c1 = 1.35;
    let c3 = c1 + 1.0;
    1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
}

unsafe fn draw_blob_panel(canvas: &mut Canvas, pad: f32, dpr: f32, time_s: f32, open_a: f32, scale: f32) {
    let p = pal();
    let light = style().light();
    let use_st = opt(Opt::GraphNoScreentone) == 0;
    let w_amp = warp_amp();
    let opacity = blob_opacity() * open_a;
    let (cell, dot_col, thresh_outer, thresh_core) = screentone_params(dpr, p.bg, p.text, p.accent, light);
    let inv_cell = 1.0 / cell;
    let dc = COS45 * inv_cell;
    let dot_edge = (0.78 * inv_cell).clamp(0.045, 0.16);
    let ((fr, fg, fb), _) = blob_colors(p.bg, p.text, p.accent);
    let (dot_r, dot_g, dot_b) = color_rgb(dot_col);
    let (ar, ag, ab) = color_rgb(p.accent);

    let wf = canvas.w as f32;
    let hf = canvas.h as f32;
    let cx = wf * 0.5;
    let cy = hf * 0.5;
    let hx = ((wf * 0.5 - pad) * scale).max(16.0);
    let hy = ((hf * 0.5 - pad) * scale).max(16.0);
    let rad = (34.0 * dpr * scale).min(hx).min(hy).max(8.0);
    let falloff = (pad * (if use_st { 0.86 } else { 0.50 })).max(14.0);
    let inv_f = 1.0 / falloff;
    let wa = 6.8 * dpr * w_amp;
    let wb = 2.6 * dpr * w_amp;

    const STEP: usize = 4;
    let w = canvas.w as usize;
    let h = canvas.h as usize;
    let gw = (w + STEP - 1) / STEP + 1;
    let gh = (h + STEP - 1) / STEP + 1;
    let mut grid = vec![0.0_f32; gw * gh];
    for gy in 0..gh {
        let fy = (gy * STEP) as f32;
        let row = gy * gw;
        for gx in 0..gw {
            let fx = (gx * STEP) as f32;
            let (wx, wy) = if wa > 0.01 {
                (
                    fx + (fy * 0.024 + fx * 0.009 + time_s * 1.25).sin() * wa
                        + (fy * 0.014 - time_s * 0.90).cos() * wb,
                    fy + (fx * 0.021 - fy * 0.010 - time_s * 1.12).cos() * wa
                        + (fx * 0.012 + time_s * 0.80).sin() * wb,
                )
            } else {
                (fx, fy)
            };
            let d = sd_round_box(wx, wy, cx, cy, hx, hy, rad);
            let u = (1.0 - (d * inv_f).max(0.0)).clamp(0.0, 1.0);
            grid[row + gx] = if d <= 0.0 {
                thresh_core + (-d * inv_f).clamp(0.0, 1.0) * 0.52
            } else {
                thresh_core * (u * u)
            };
        }
    }

    let eff_outer = if use_st { thresh_outer * 0.74 } else { 0.48 };
    let inv_band = 1.0 / (thresh_core - eff_outer).max(0.05);
    let inv_step = 1.0 / STEP as f32;
    let ptr = canvas.bits;
    for ly in 0..h {
        let gy = ly / STEP;
        let ty = (ly - gy * STEP) as f32 * inv_step;
        let r0 = gy * gw;
        let r1 = r0 + gw;
        let fy = ly as f32;
        let mut rx = (-fy * COS45) * inv_cell;
        let mut ry = (fy * COS45) * inv_cell;
        let prow = ly * w;
        for lx in 0..w {
            let gx = lx / STEP;
            let tx = (lx - gx * STEP) as f32 * inv_step;
            let v0 = grid[r0 + gx] + (grid[r0 + gx + 1] - grid[r0 + gx]) * tx;
            let v1 = grid[r1 + gx] + (grid[r1 + gx + 1] - grid[r1 + gx]) * tx;
            let phi = v0 + (v1 - v0) * ty;
            let crx = rx;
            let cry = ry;
            rx += dc;
            ry += dc;
            if phi <= eff_outer {
                continue;
            }
            let dst = ptr.add(prow + lx);
            if use_st {
                if phi >= thresh_core {
                    let ek = ((phi - thresh_core) * 8.0).clamp(0.0, 1.0);
                    *dst = blend_over_px(*dst, ar + (fr - ar) * ek, ag + (fg - ag) * ek, ab + (fb - ab) * ek, opacity);
                } else {
                    let t = ((phi - eff_outer) * inv_band).clamp(0.0, 1.0);
                    let rd = 0.72 * t.sqrt();
                    let md = rd + dot_edge;
                    let cx_d = crx - crx.floor() - 0.5;
                    let cy_d = cry - cry.floor() - 0.5;
                    let d2 = cx_d * cx_d + cy_d * cy_d;
                    if d2 >= md * md {
                        continue;
                    }
                    let cov = smoothstep_f(md, rd - dot_edge, d2.sqrt());
                    if cov > 0.008 {
                        *dst = blend_over_px(*dst, dot_r, dot_g, dot_b, cov * opacity * 0.95);
                    }
                }
            } else {
                let cov = smoothstep_f(0.48, 0.54, phi);
                if cov > 0.008 {
                    *dst = blend_over_px(*dst, fr, fg, fb, cov * opacity);
                }
            }
        }
    }
}

unsafe fn draw_pill(canvas: &mut Canvas, rc: RECT, rad: f32, col_rgb: (f32, f32, f32), alpha: f32, border_rgb: (f32, f32, f32), border_a: f32) {
    let cw = canvas.w;
    let ch = canvas.h;
    let l = rc.left.max(0);
    let t = rc.top.max(0);
    let ri = rc.right.min(cw);
    let bo = rc.bottom.min(ch);
    let cx = (rc.left + rc.right) as f32 * 0.5;
    let cy = (rc.top + rc.bottom) as f32 * 0.5;
    let hx = (rc.right - rc.left) as f32 * 0.5;
    let hy = (rc.bottom - rc.top) as f32 * 0.5;
    let r = rad.min(hx).min(hy).max(0.5);
    let ptr = canvas.bits;
    for y in t..bo {
        let py = y as f32 + 0.5;
        let row = (y as usize) * (cw as usize);
        for x in l..ri {
            let px = x as f32 + 0.5;
            let d = sd_round_box(px, py, cx, cy, hx, hy, r);
            if d > 1.2 {
                continue;
            }
            let dst = ptr.add(row + x as usize);
            let mut out = *dst;
            if alpha > 0.005 {
                let c = smoothstep_f(0.85, -0.85, d) * alpha;
                if c > 0.005 {
                    out = blend_over_px(out, col_rgb.0, col_rgb.1, col_rgb.2, c);
                }
            }
            if border_a > 0.005 {
                let bd = (d + 0.5).abs() - 0.5;
                if bd < 1.0 {
                    let bc = smoothstep_f(0.8, -0.8, bd) * border_a;
                    if bc > 0.005 {
                        out = blend_over_px(out, border_rgb.0, border_rgb.1, border_rgb.2, bc);
                    }
                }
            }
            *dst = out;
        }
    }
}

pub(crate) fn is_open() -> bool {
    MENU.try_with(|c| {
        c.try_borrow()
            .ok()
            .is_some_and(|s| s.as_ref().is_some_and(|m| !m.closing && unsafe { IsWindow(m.hwnd) } != 0))
    })
    .unwrap_or(false)
}

pub(crate) fn is_open_mode(mode: Mode) -> bool {
    MENU.try_with(|c| {
        c.try_borrow()
            .ok()
            .is_some_and(|s| s.as_ref().is_some_and(|m| !m.closing && m.mode == mode && unsafe { IsWindow(m.hwnd) } != 0))
    })
    .unwrap_or(false)
}

pub(crate) unsafe fn close() {
    let hw = MENU
        .try_with(|c| {
            if let Ok(mut s) = c.try_borrow_mut() && let Some(m) = s.as_mut() {
                m.closing = true;
                return m.hwnd;
            }
            null_mut()
        })
        .unwrap_or(null_mut());
    if !hw.is_null() && IsWindow(hw) != 0 {
        DestroyWindow(hw);
    }
}

fn cal_days(y: i32, m: i32) -> (i32, i32) {
    let t = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let yy = if m < 3 { y - 1 } else { y };
    let first = ((yy + yy / 4 - yy / 100 + yy / 400 + t[(m - 1).clamp(0, 11) as usize] + 1) % 7 + 6) % 7;
    let dim = match m {
        2 => if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 { 29 } else { 28 },
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    (first, dim)
}

fn month_label(y: i32, m: i32) -> String {
    let names = [
        t!("Январь", "January"), t!("Февраль", "February"), t!("Март", "March"),
        t!("Апрель", "April"), t!("Май", "May"), t!("Июнь", "June"),
        t!("Июль", "July"), t!("Август", "August"), t!("Сентябрь", "September"),
        t!("Октябрь", "October"), t!("Ноябрь", "November"), t!("Декабрь", "December"),
    ];
    format!("{} {y}", names[(m.clamp(1, 12) - 1) as usize])
}

unsafe fn clock_date_strings() -> (String, String) {
    let mut st: SYSTEMTIME = zeroed();
    GetLocalTime(&mut st);
    let time = format!("{:02}:{:02}:{:02}", st.wHour, st.wMinute, st.wSecond);
    let mut buf = [0u16; 80];
    let n = GetDateFormatW(0x0400, 2, &st, null(), buf.as_mut_ptr(), 80).max(1) as usize - 1;
    let date = String::from_utf16_lossy(&buf[..n]);
    (time, date)
}

unsafe fn render_menu(st: &mut MenuState) {
    ensure_fonts(&mut st.fonts, st.dpr);
    if !ensure_canvas_pair(&mut st.canvas, &mut st.scratch, st.w, st.h, st.dpr) {
        return;
    }
    let dpr = st.dpr;
    let pad = 54.0 * dpr;
    let elapsed = st.open_at.elapsed().as_secs_f32();
    let no_bounce = opt(Opt::GraphNoBounce) != 0;
    let open_t = if no_bounce { 1.0 } else { (elapsed / INTRO_SECS).min(1.0) };
    let body_a = if no_bounce { 1.0 } else { smoothstep_f(0.0, 0.35, open_t) };
    let body_scale = if no_bounce || open_t >= 1.0 { 1.0 } else { 0.62 + 0.38 * ease_out_back(open_t) };
    let content_a = if no_bounce { 1.0 } else { smoothstep_f(0.18, 0.85, open_t) };
    let time_s = elapsed * anim_speed();

    let p = pal();
    let ar = color_rgb(p.accent);
    let tr = color_rgb(p.text);
    let dr = color_rgb(p.dim);
    let on_acc = color_rgb(on_accent());
    let ink_dark = (14.0, 12.0, 14.0);

    let (Some(canvas), Some(scratch), Some(fonts)) =
        (st.canvas.as_mut(), st.scratch.as_mut(), st.fonts.as_ref())
    else {
        return;
    };
    std::ptr::write_bytes(canvas.bits, 0, (canvas.w as usize) * (canvas.h as usize));
    draw_blob_panel(canvas, pad, dpr, time_s, body_a, body_scale);
    st.hit_rects.clear();

    let il = (pad + 20.0 * dpr).round() as i32;
    let ir = (st.w as f32 - pad - 20.0 * dpr).round() as i32;
    let it = (pad + 18.0 * dpr).round() as i32;

    if st.mode == Mode::Cal {
        // Big Clock + Full Date + Month Calendar ONLY (no notifications / reminders / notes!)
        let (big_time, date_str) = clock_date_strings();
        let clk_rc = RECT { left: il, top: it, right: ir, bottom: it + (56.0 * dpr).round() as i32 };
        draw_text_alpha(canvas, scratch, fonts.clock, &big_time, clk_rc, tr, content_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        let dt_rc = RECT { left: il, top: clk_rc.bottom - (4.0 * dpr) as i32, right: ir, bottom: clk_rc.bottom + (22.0 * dpr).round() as i32 };
        draw_text_alpha(canvas, scratch, fonts.small, &date_str, dt_rc, ar, 0.92 * content_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);

        let nav_top = dt_rc.bottom + (14.0 * dpr).round() as i32;
        let nav_h = (30.0 * dpr).round() as i32;
        let prev_rc = RECT { left: il, top: nav_top, right: il + (32.0 * dpr).round() as i32, bottom: nav_top + nav_h };
        let next_rc = RECT { left: ir - (32.0 * dpr).round() as i32, top: nav_top, right: ir, bottom: nav_top + nav_h };
        let m_rc = RECT { left: prev_rc.right, top: nav_top, right: next_rc.left, bottom: nav_top + nav_h };
        st.hit_rects.push((prev_rc, 1001));
        st.hit_rects.push((next_rc, 1002));
        for (rc, tag, g) in [(prev_rc, 1001, "\u{E76B}"), (next_rc, 1002, "\u{E76C}")] {
            if st.hover == Some(tag) {
                draw_pill(canvas, rc, 15.0 * dpr, ar, 0.28 * content_a, ar, 0.55 * content_a);
            }
            draw_text_alpha(canvas, scratch, fonts.small, g, rc, tr, content_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }
        draw_text_alpha(canvas, scratch, fonts.item, &month_label(st.cal_y, st.cal_m), m_rc, tr, content_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);

        let cw = (ir - il) as f32 / 7.0;
        let wd_top = nav_top + nav_h + (8.0 * dpr).round() as i32;
        let wds = [
            t!("Пн", "Mo"), t!("Вт", "Tu"), t!("Ср", "We"), t!("Чт", "Th"),
            t!("Пт", "Fr"), t!("Сб", "Sa"), t!("Вс", "Su"),
        ];
        for (c, wlbl) in wds.iter().enumerate() {
            let wr = RECT {
                left: (il as f32 + c as f32 * cw).round() as i32,
                top: wd_top,
                right: (il as f32 + (c + 1) as f32 * cw).round() as i32,
                bottom: wd_top + (20.0 * dpr).round() as i32,
            };
            draw_text_alpha(canvas, scratch, fonts.small, wlbl, wr, dr, 0.85 * content_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }
        let today = crate::rem::now();
        let (first, dim) = cal_days(st.cal_y, st.cal_m);
        let grid_top = wd_top + (24.0 * dpr).round() as i32;
        let cell_h = (34.0 * dpr).round() as i32;
        for d in 1..=dim {
            let slot = first + d - 1;
            let row = slot / 7;
            let col = slot % 7;
            let cx = il as f32 + (col as f32 + 0.5) * cw;
            let cy = grid_top as f32 + (row as f32 + 0.5) * cell_h as f32;
            let rc = RECT {
                left: (cx - cw * 0.44).round() as i32,
                top: (cy - cell_h as f32 * 0.44).round() as i32,
                right: (cx + cw * 0.44).round() as i32,
                bottom: (cy + cell_h as f32 * 0.44).round() as i32,
            };
            let tag = 2000 + d as usize;
            let is_today = st.cal_y == today.0 && st.cal_m == today.1 && d == today.2;
            let is_sel = st.sel_day == (st.cal_y, st.cal_m, d);
            let is_hov = st.hover == Some(tag);
            st.hit_rects.push((rc, tag));
            if is_today {
                draw_pill(canvas, rc, 14.0 * dpr, ar, 0.94 * content_a, ar, 0.0);
            } else if is_sel || is_hov {
                draw_pill(canvas, rc, 14.0 * dpr, ar, (if is_hov { 0.28 } else { 0.18 }) * content_a, ar, 0.5 * content_a);
            }
            draw_text_alpha(
                canvas,
                scratch,
                fonts.item,
                &d.to_string(),
                rc,
                if is_today { on_acc } else { tr },
                content_a,
                DT_CENTER | DT_VCENTER | DT_SINGLELINE,
            );
        }
    } else if st.mode == Mode::Run {
        let head_rc = RECT { left: il, top: it, right: ir, bottom: it + (28.0 * dpr).round() as i32 };
        draw_text_alpha(canvas, scratch, fonts.title, &st.title, head_rc, tr, content_a, DT_LEFT | DT_VCENTER | DT_SINGLELINE);
        let box_rc = RECT { left: il, top: head_rc.bottom + (14.0 * dpr).round() as i32, right: ir, bottom: head_rc.bottom + (58.0 * dpr).round() as i32 };
        draw_pill(canvas, box_rc, 16.0 * dpr, ink_dark, 0.52 * content_a, ar, 0.65 * content_a);
        let txt_rc = RECT { left: box_rc.left + (14.0 * dpr) as i32, top: box_rc.top, right: box_rc.right - (14.0 * dpr) as i32, bottom: box_rc.bottom };
        let show_txt = if st.run_text.is_empty() {
            t!("Введите команду или путь…", "Type command or path…")
        } else {
            st.run_text.as_str()
        };
        let col = if st.run_text.is_empty() { dr } else { tr };
        draw_text_alpha(canvas, scratch, fonts.item, show_txt, txt_rc, col, content_a, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        let hint_rc = RECT { left: il, top: box_rc.bottom + (10.0 * dpr).round() as i32, right: ir, bottom: box_rc.bottom + (30.0 * dpr).round() as i32 };
        draw_text_alpha(canvas, scratch, fonts.small, t!("Enter — запустить  ·  Esc — закрыть", "Enter to run  ·  Esc to close"), hint_rc, dr, 0.86 * content_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    } else {
        // List-based Graph blob menus: Projection, Audio Output, Power, Clipboard
        let head_rc = RECT { left: il, top: it, right: ir - (if st.mode == Mode::Clipboard { (78.0 * dpr) as i32 } else { 0 }), bottom: it + (30.0 * dpr).round() as i32 };
        draw_text_alpha(canvas, scratch, fonts.title, &st.title, head_rc, tr, content_a, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
        if st.mode == Mode::Clipboard && !st.items.is_empty() {
            let clr_rc = RECT { left: ir - (70.0 * dpr) as i32, top: it + (2.0 * dpr) as i32, right: ir, bottom: it + (28.0 * dpr) as i32 };
            let ch = st.hover == Some(999);
            draw_pill(canvas, clr_rc, 12.0 * dpr, if ch { ar } else { tr }, (if ch { 0.30 } else { 0.10 }) * content_a, ar, if ch { 0.65 } else { 0.0 } * content_a);
            draw_text_alpha(canvas, scratch, fonts.small, t!("Очистить", "Clear"), clr_rc, tr, content_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            st.hit_rects.push((clr_rc, 999));
        }

        let mut y = head_rc.bottom + (10.0 * dpr).round() as i32;
        if st.items.is_empty() {
            let er = RECT { left: il, top: y + (16.0 * dpr) as i32, right: ir, bottom: y + (64.0 * dpr) as i32 };
            draw_text_alpha(canvas, scratch, fonts.small, t!("Пусто", "Empty"), er, dr, 0.85 * content_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        } else {
            let row_h = (48.0 * dpr).round() as i32;
            let gap = (6.0 * dpr).round() as i32;
            for item in &st.items {
                let rc = RECT { left: il, top: y, right: ir, bottom: y + row_h };
                let is_hov = st.hover == Some(item.tag);
                if item.active {
                    draw_pill(canvas, rc, 16.0 * dpr, ar, (if is_hov { 0.36 } else { 0.24 }) * content_a, ar, 0.62 * content_a);
                } else if is_hov {
                    draw_pill(canvas, rc, 16.0 * dpr, tr, 0.12 * content_a, ar, 0.45 * content_a);
                } else {
                    draw_pill(canvas, rc, 16.0 * dpr, ink_dark, 0.28 * content_a, tr, 0.06 * content_a);
                }
                let ico_rc = RECT { left: rc.left + (10.0 * dpr) as i32, top: rc.top, right: rc.left + (44.0 * dpr) as i32, bottom: rc.bottom };
                draw_text_alpha(canvas, scratch, fonts.glyph, item.glyph, ico_rc, if item.active { ar } else { tr }, content_a, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
                let has_sub = !item.sub.is_empty();
                let t_rc = if has_sub {
                    RECT { left: ico_rc.right + (4.0 * dpr) as i32, top: rc.top + (6.0 * dpr) as i32, right: rc.right - (12.0 * dpr) as i32, bottom: rc.top + (26.0 * dpr) as i32 }
                } else {
                    RECT { left: ico_rc.right + (4.0 * dpr) as i32, top: rc.top, right: rc.right - (12.0 * dpr) as i32, bottom: rc.bottom }
                };
                draw_text_alpha(canvas, scratch, fonts.item, &item.title, t_rc, tr, content_a, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                if has_sub {
                    let s_rc = RECT { left: t_rc.left, top: t_rc.bottom - (2.0 * dpr) as i32, right: t_rc.right, bottom: rc.bottom - (4.0 * dpr) as i32 };
                    draw_text_alpha(canvas, scratch, fonts.small, &item.sub, s_rc, if item.active { ar } else { dr }, 0.90 * content_a, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
                }
                if item.active {
                    let dcx = rc.right as f32 - 18.0 * dpr;
                    let dcy = (rc.top + rc.bottom) as f32 * 0.5;
                    draw_circle_ring(canvas, dcx, dcy, 4.5 * dpr, 2.2 * dpr, p.accent, 0.95 * content_a);
                }
                st.hit_rects.push((rc, item.tag));
                y += row_h + gap;
            }
        }
    }

    let sdc = GetDC(null_mut());
    let mut src_pt = POINT { x: 0, y: 0 };
    let mut dst_pt = POINT { x: st.x, y: st.y };
    let mut sz = SIZE { cx: st.w, cy: st.h };
    let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    UpdateLayeredWindow(st.hwnd, sdc, &mut dst_pt, &mut sz, canvas.dc, &mut src_pt, 0, &bf, ULW_ALPHA);
    ReleaseDC(null_mut(), sdc);
}

unsafe fn activate_tag(mode: Mode, tag: usize) {
    match mode {
        Mode::Cal => {
            MENU.with_borrow_mut(|slot| {
                let Some(st) = slot.as_mut() else { return };
                match tag {
                    1001 => {
                        if st.cal_m == 1 { st.cal_m = 12; st.cal_y -= 1; } else { st.cal_m -= 1; }
                    }
                    1002 => {
                        if st.cal_m == 12 { st.cal_m = 1; st.cal_y += 1; } else { st.cal_m += 1; }
                    }
                    d if (2001..=2031).contains(&d) => {
                        st.sel_day = (st.cal_y, st.cal_m, (d - 2000) as i32);
                    }
                    _ => {}
                }
                render_menu(st);
            });
        }
        Mode::Projection => {
            let flag = match tag {
                0 => "/internal",
                1 => "/clone",
                2 => "/extend",
                _ => "/external",
            };
            close();
            let _ = std::process::Command::new("DisplaySwitch.exe").arg(flag).spawn();
        }
        Mode::Audio => {
            let id = MENU.with_borrow(|s| s.as_ref().and_then(|m| m.audio_ids.get(tag).cloned()));
            close();
            if let Some(id) = id {
                let _ = winrust_common::audio::set_default(&id);
            }
        }
        Mode::Power => {
            close();
            match tag {
                0 => { if ask_power(1) { let _ = windows_sys::Win32::System::Power::SetSuspendState(false, false, false); } }
                1 => { if ask_power(4) { let _ = Command::new("shutdown").arg("/h").creation_flags(NO_WINDOW).spawn(); } }
                2 => { if ask_power(2) { let _ = Command::new("shutdown").args(["/r", "/t", "0"]).creation_flags(NO_WINDOW).spawn(); } }
                3 => { if ask_power(3) { let _ = Command::new("shutdown").args(["/s", "/t", "0"]).creation_flags(NO_WINDOW).spawn(); } }
                4 => { if ask_power(2) { let _ = Command::new("shutdown").args(["/r", "/o", "/t", "0"]).creation_flags(NO_WINDOW).spawn(); } }
                5 => { if ask_power(2) { let _ = Command::new("shutdown").args(["/r", "/fw", "/t", "0"]).creation_flags(NO_WINDOW).spawn(); } }
                _ => {}
            }
        }
        Mode::Clipboard => {
            if tag == 999 {
                hist::clear_all();
                toggle_clipboard();
                toggle_clipboard();
            } else {
                let target = MENU.with_borrow(|s| s.as_ref().map_or(null_mut(), |m| m.target_hwnd));
                close();
                hist::paste_from_graph(tag, target);
            }
        }
        Mode::Run => {}
    }
}

unsafe extern "system" fn menu_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp == TIMER_MENU => {
            keep_above_screenfx(hw);
            let mut relax = false;
            MENU.with_borrow_mut(|slot| {
                let Some(st) = slot.as_mut() else { return };
                if st.closing { return; }
                if !st.intro_done && (opt(Opt::GraphNoBounce) != 0 || st.open_at.elapsed().as_secs_f32() >= INTRO_SECS) {
                    st.intro_done = true;
                    relax = true;
                }
                render_menu(st);
            });
            if relax {
                SetTimer(hw, TIMER_MENU, FRAME_MS, None);
            }
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            MENU.with_borrow_mut(|slot| {
                let Some(st) = slot.as_mut() else { return };
                let next = st.hit_rects.iter().find(|(rc, _)| x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom).map(|&(_, t)| t);
                if next != st.hover {
                    st.hover = next;
                    render_menu(st);
                }
            });
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            let hit = MENU.with_borrow(|slot| {
                let st = slot.as_ref()?;
                let tag = st.hit_rects.iter().find(|(rc, _)| x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom).map(|&(_, t)| t);
                let pad = (46.0 * st.dpr) as i32;
                let inside = x >= pad && x < st.w - pad && y >= pad && y < st.h - pad;
                Some((st.mode, tag, inside))
            });
            match hit {
                Some((mode, Some(tag), _)) => activate_tag(mode, tag),
                Some((_, None, false)) => close(),
                _ => {}
            }
            0
        }
        WM_RBUTTONDOWN => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            let clip_pin = MENU.with_borrow(|slot| {
                let st = slot.as_ref()?;
                if st.mode != Mode::Clipboard { return None; }
                let tag = st.hit_rects.iter().find(|(rc, _)| x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom).map(|&(_, t)| t)?;
                (tag < 999).then_some(tag)
            });
            if let Some(idx) = clip_pin {
                hist::pin_from_graph(idx);
                MENU.with_borrow_mut(|slot| {
                    if let Some(st) = slot.as_mut() {
                        st.items = clipboard_items();
                        render_menu(st);
                    }
                });
            } else {
                close();
            }
            0
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => {
            close();
            0
        }
        WM_CHAR => {
            let c = wp as u32;
            let mut exec_run: Option<String> = None;
            MENU.with_borrow_mut(|slot| {
                let Some(st) = slot.as_mut() else { return };
                if st.mode != Mode::Run { return; }
                match c {
                    13 => {
                        let cmd = st.run_text.trim().to_string();
                        if !cmd.is_empty() {
                            exec_run = Some(cmd);
                        }
                    }
                    8 => { st.run_text.pop(); render_menu(st); }
                    _ => if let Some(ch) = char::from_u32(c) && !ch.is_control() && st.run_text.chars().count() < 260 {
                        st.run_text.push(ch);
                        render_menu(st);
                    }
                }
            });
            if let Some(cmd) = exec_run {
                close();
                open(&wide(&cmd));
            }
            0
        }
        WM_ACTIVATE if (wp & 0xFFFF) == 0 => {
            let ok = MENU.try_with(|c| c.try_borrow().ok().is_some_and(|s| s.as_ref().is_some_and(|m| !m.closing && m.open_at.elapsed().as_millis() >= FOCUS_GRACE_MS))).unwrap_or(false);
            if ok { close(); }
            0
        }
        WM_KILLFOCUS => {
            let ok = MENU.try_with(|c| c.try_borrow().ok().is_some_and(|s| s.as_ref().is_some_and(|m| !m.closing && m.open_at.elapsed().as_millis() >= FOCUS_GRACE_MS))).unwrap_or(false);
            if ok { close(); }
            0
        }
        WM_DESTROY => {
            KillTimer(hw, TIMER_MENU);
            let _ = MENU.try_with(|c| {
                if let Ok(mut s) = c.try_borrow_mut() && let Some(mut m) = s.take() {
                    if let Some(mut cv) = m.canvas.take() { cv.drop_res(); }
                    if let Some(mut scv) = m.scratch.take() { scv.drop_res(); }
                    if let Some(mut f) = m.fonts.take() { f.drop_res(); }
                }
            });
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

unsafe fn open_mode(mode: Mode, title: &str, items: Vec<MenuItem>, audio_ids: Vec<String>, core_w_l: f32, core_h_l: f32, target_hwnd: HWND) {
    if is_open_mode(mode) {
        close();
        return;
    }
    close();
    if !REG_MENU.replace(true) {
        let cname = wide(CLASS_MENU);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(menu_proc),
            hInstance: GetModuleHandleW(null()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: cname.as_ptr(),
            ..zeroed()
        };
        RegisterClassW(&wc);
    }
    let dpr = (sc(100) as f32 / 100.0).max(1.0);
    let pad = 54.0 * dpr;
    let w = (core_w_l * dpr + 2.0 * pad).ceil() as i32;
    let h = (core_h_l * dpr + 2.0 * pad).ceil() as i32;
    let mut pt: POINT = zeroed();
    GetCursorPos(&mut pt);
    let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    let (ml, mt, mr, mb) = if GetMonitorInfoW(mon, &mut mi) != 0 {
        (mi.rcMonitor.left, mi.rcMonitor.top, mi.rcMonitor.right, mi.rcMonitor.bottom)
    } else {
        (crate::barmon::left(), crate::barmon::top(), crate::barmon::left() + crate::barmon::width(), crate::barmon::top() + crate::barmon::height())
    };
    let x = ml + ((mr - ml) - w) / 2;
    let y = mt + ((mb - mt) - h) / 2;
    let cname = wide(CLASS_MENU);
    let hw = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
        cname.as_ptr(),
        wide(title).as_ptr(),
        WS_POPUP,
        x, y, w, h,
        null_mut(), null_mut(), GetModuleHandleW(null()), null(),
    );
    if hw.is_null() {
        return;
    }
    let now = crate::rem::now();
    let st = MenuState {
        hwnd: hw,
        mode,
        title: title.to_string(),
        items,
        audio_ids,
        run_text: String::new(),
        cal_y: now.0,
        cal_m: now.1,
        sel_day: (now.0, now.1, now.2),
        hover: None,
        target_hwnd,
        x, y, w, h, dpr,
        open_at: Instant::now(),
        intro_done: opt(Opt::GraphNoBounce) != 0,
        closing: false,
        canvas: None,
        scratch: None,
        fonts: None,
        hit_rects: Vec::new(),
    };
    MENU.set(Some(st));
    MENU.with_borrow_mut(|slot| if let Some(st) = slot.as_mut() { render_menu(st); });
    SetWindowPos(hw, HWND_TOPMOST, x, y, w, h, SWP_SHOWWINDOW);
    SetForegroundWindow(hw);
    SetTimer(hw, TIMER_MENU, if opt(Opt::GraphNoBounce) != 0 { FRAME_MS } else { INTRO_FRAME_MS }, None);
}

pub(crate) unsafe fn toggle_cal() {
    open_mode(Mode::Cal, "Calendar", Vec::new(), Vec::new(), 360.0, 396.0, null_mut());
}

pub(crate) unsafe fn toggle_projection() {
    let items = vec![
        MenuItem { glyph: "\u{E7F4}", title: t!("Только экран ПК", "PC screen only").into(), sub: t!("Основной дисплей", "Primary display only").into(), active: false, tag: 0 },
        MenuItem { glyph: "\u{E7F8}", title: t!("Дублировать", "Duplicate").into(), sub: t!("Одинаковое изображение", "Mirror displays").into(), active: false, tag: 1 },
        MenuItem { glyph: "\u{E7F7}", title: t!("Расширить", "Extend").into(), sub: t!("Общий рабочий стол", "Span across displays").into(), active: false, tag: 2 },
        MenuItem { glyph: "\u{E7F5}", title: t!("Только второй экран", "Second screen only").into(), sub: t!("Внешний дисплей", "External display only").into(), active: false, tag: 3 },
    ];
    open_mode(Mode::Projection, t!("Проецировать", "Project"), items, Vec::new(), 320.0, 290.0, null_mut());
}

pub(crate) unsafe fn open_outputs() {
    let devices = winrust_common::audio::devices(false);
    let mut ids = Vec::with_capacity(devices.len());
    let mut items = Vec::with_capacity(devices.len());
    for (i, d) in devices.into_iter().enumerate() {
        ids.push(d.id);
        items.push(MenuItem {
            glyph: if d.default { "\u{E767}" } else { "\u{E7F5}" },
            title: d.name,
            sub: if d.default { t!("Активно", "Active").into() } else { String::new() },
            active: d.default,
            tag: i,
        });
    }
    let ch = (88.0 + items.len().max(1) as f32 * 54.0).min(460.0);
    open_mode(Mode::Audio, t!("Устройство вывода", "Audio output"), items, ids, 360.0, ch, null_mut());
}

pub(crate) unsafe fn toggle_power() {
    let mut items = vec![
        MenuItem { glyph: "\u{E708}", title: t!("Сон", "Sleep").into(), sub: String::new(), active: false, tag: 0 },
    ];
    if winrust_common::power::can_hibernate() {
        items.push(MenuItem { glyph: "\u{E823}", title: t!("Гибернация", "Hibernate").into(), sub: String::new(), active: false, tag: 1 });
    }
    items.push(MenuItem { glyph: "\u{E777}", title: t!("Перезагрузка", "Restart").into(), sub: String::new(), active: false, tag: 2 });
    items.push(MenuItem { glyph: "\u{E7E8}", title: t!("Выключить", "Shut down").into(), sub: String::new(), active: false, tag: 3 });
    items.push(MenuItem { glyph: "\u{E9CE}", title: t!("Особые варианты загрузки", "Advanced startup").into(), sub: t!("Безопасный режим", "Safe mode & recovery").into(), active: false, tag: 4 });
    items.push(MenuItem { glyph: "\u{E713}", title: t!("Настройки UEFI (BIOS)", "UEFI (BIOS) settings").into(), sub: String::new(), active: false, tag: 5 });
    let ch = 88.0 + items.len() as f32 * 54.0;
    open_mode(Mode::Power, t!("Питание", "Power"), items, Vec::new(), 330.0, ch, null_mut());
}

pub(crate) unsafe fn toggle_run() {
    open_mode(Mode::Run, t!("Выполнить", "Run"), Vec::new(), Vec::new(), 380.0, 152.0, null_mut());
}

fn clipboard_items() -> Vec<MenuItem> {
    hist::snapshot_summary()
        .into_iter()
        .enumerate()
        .take(7)
        .map(|(i, (is_img, label, pinned))| MenuItem {
            glyph: if is_img { "\u{E91B}" } else { "\u{E8C8}" },
            title: label,
            sub: if pinned { t!("Закреплено", "Pinned").into() } else { String::new() },
            active: pinned,
            tag: i,
        })
        .collect()
}

pub(crate) unsafe fn toggle_clipboard() {
    let target = GetForegroundWindow();
    let items = clipboard_items();
    let ch = (90.0 + items.len().max(1) as f32 * 54.0).min(476.0);
    open_mode(Mode::Clipboard, t!("Буфер обмена", "Clipboard"), items, Vec::new(), 364.0, ch, target);
}

// ---------- Graph Screentone Notification Toast ----------

unsafe fn render_notif(st: &mut NotifState) {
    ensure_fonts(&mut st.fonts, st.dpr);
    if !ensure_canvas_pair(&mut st.canvas, &mut st.scratch, st.w, st.h, st.dpr) {
        return;
    }
    let dpr = st.dpr;
    let pad = 42.0 * dpr;
    let elapsed = st.open_at.elapsed().as_secs_f32();
    let open_a = smoothstep_f(0.0, 0.24, elapsed);
    let left_ms = st.until_ms.saturating_sub(now_ms());
    let close_a = if left_ms < 320 { left_ms as f32 / 320.0 } else { 1.0 };
    let a = (open_a * close_a).clamp(0.0, 1.0);
    let time_s = elapsed * anim_speed();
    let p = pal();
    let ar = color_rgb(p.accent);
    let tr = color_rgb(p.text);
    let dr = color_rgb(p.dim);
    let (Some(canvas), Some(scratch), Some(fonts)) = (st.canvas.as_mut(), st.scratch.as_mut(), st.fonts.as_ref()) else { return };
    std::ptr::write_bytes(canvas.bits, 0, (canvas.w as usize) * (canvas.h as usize));
    draw_blob_panel(canvas, pad, dpr, time_s, a, 0.94 + 0.06 * open_a);
    let il = (pad + 18.0 * dpr).round() as i32;
    let ir = (st.w as f32 - pad - 18.0 * dpr).round() as i32;
    let it = (pad + 14.0 * dpr).round() as i32;
    let app_rc = RECT { left: il, top: it, right: ir, bottom: it + (20.0 * dpr).round() as i32 };
    draw_text_alpha(canvas, scratch, fonts.small, &st.app, app_rc, ar, a, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
    let body_rc = RECT { left: il, top: app_rc.bottom + (2.0 * dpr) as i32, right: ir, bottom: (st.h as f32 - pad - 12.0 * dpr).round() as i32 };
    draw_text_alpha(canvas, scratch, fonts.item, &st.body, body_rc, tr, a, DT_LEFT | DT_WORDBREAK | DT_END_ELLIPSIS);
    let _ = dr;
    let sdc = GetDC(null_mut());
    let mut src_pt = POINT { x: 0, y: 0 };
    let mut dst_pt = POINT { x: st.x, y: st.y };
    let mut sz = SIZE { cx: st.w, cy: st.h };
    let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    UpdateLayeredWindow(st.hwnd, sdc, &mut dst_pt, &mut sz, canvas.dc, &mut src_pt, 0, &bf, ULW_ALPHA);
    ReleaseDC(null_mut(), sdc);
}

unsafe extern "system" fn notif_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp == TIMER_NOTIF => {
            let mut done = false;
            NOTIF.with_borrow_mut(|slot| {
                let Some(st) = slot.as_mut() else { return };
                if now_ms() >= st.until_ms {
                    done = true;
                } else {
                    render_notif(st);
                }
            });
            if done {
                DestroyWindow(hw);
            }
            0
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            DestroyWindow(hw);
            0
        }
        WM_DESTROY => {
            KillTimer(hw, TIMER_NOTIF);
            let _ = NOTIF.try_with(|c| {
                if let Ok(mut s) = c.try_borrow_mut() && let Some(mut st) = s.take() {
                    if let Some(mut cv) = st.canvas.take() { cv.drop_res(); }
                    if let Some(mut scv) = st.scratch.take() { scv.drop_res(); }
                    if let Some(mut f) = st.fonts.take() { f.drop_res(); }
                }
            });
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

pub(crate) unsafe fn show_notif(app: &str, body: &str) {
    if app.is_empty() && body.is_empty() {
        return;
    }
    if let Some(old_hw) = NOTIF.with_borrow(|s| s.as_ref().map(|n| n.hwnd)) && !old_hw.is_null() && IsWindow(old_hw) != 0 {
        DestroyWindow(old_hw);
    }
    if !REG_NOTIF.replace(true) {
        let cname = wide(CLASS_NOTIF);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(notif_proc),
            hInstance: GetModuleHandleW(null()),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: cname.as_ptr(),
            ..zeroed()
        };
        RegisterClassW(&wc);
    }
    let dpr = (sc(100) as f32 / 100.0).max(1.0);
    let pad = 42.0 * dpr;
    let w = (300.0 * dpr + 2.0 * pad).ceil() as i32;
    let h = (84.0 * dpr + 2.0 * pad).ceil() as i32;
    let ml = crate::barmon::left();
    let mt = crate::barmon::top();
    let mr = ml + crate::barmon::width();
    let mb = mt + crate::barmon::height();
    let x = mr - w + (pad * 0.55) as i32 - sc(10);
    let y = if crate::at_top() { mt + crate::bar_h() + sc(10) - (pad * 0.5) as i32 } else { mb - crate::bar_h() - h + (pad * 0.55) as i32 - sc(6) };
    let cname = wide(CLASS_NOTIF);
    let hw = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE,
        cname.as_ptr(),
        wide("Notification").as_ptr(),
        WS_POPUP,
        x, y, w, h,
        null_mut(), null_mut(), GetModuleHandleW(null()), null(),
    );
    if hw.is_null() {
        return;
    }
    NOTIF.set(Some(NotifState {
        hwnd: hw,
        app: if app.is_empty() { "WinRust".into() } else { app.into() },
        body: body.into(),
        open_at: Instant::now(),
        until_ms: now_ms() + NOTIF_HOLD_MS,
        x, y, w, h, dpr,
        canvas: None,
        scratch: None,
        fonts: None,
    }));
    NOTIF.with_borrow_mut(|slot| if let Some(st) = slot.as_mut() { render_notif(st); });
    SetWindowPos(hw, HWND_TOPMOST, x, y, w, h, SWP_SHOWWINDOW | SWP_NOACTIVATE);
    SetTimer(hw, TIMER_NOTIF, FRAME_MS, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_grid_computes_correct_days_and_month_labels() {
        let (_, feb_2026) = cal_days(2026, 2);
        let (_, feb_2024) = cal_days(2024, 2);
        let (_, dec_2026) = cal_days(2026, 12);
        assert_eq!(feb_2026, 28);
        assert_eq!(feb_2024, 29);
        assert_eq!(dec_2026, 31);
        assert!(month_label(2026, 12).contains("2026"));
    }

    #[test]
    fn round_box_sdf_is_negative_inside_and_positive_outside() {
        assert!(sd_round_box(100.0, 100.0, 100.0, 100.0, 50.0, 40.0, 12.0) < 0.0);
        assert!(sd_round_box(200.0, 100.0, 100.0, 100.0, 50.0, 40.0, 12.0) > 0.0);
    }
}
