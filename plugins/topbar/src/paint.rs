//! topbar: drawing the bar.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

thread_local! {
    // the running-app mark's own colour per app, by exe path (lower case): "path\tRRGGBB" lines
    pub(super) static MARK_COLORS: RefCell<Option<HashMap<String, u32>>> = const { RefCell::new(None) };
    pub(super) static BG: Cell<(HDC, HBITMAP, u64)> = const { Cell::new((null_mut(), null_mut(), 0)) }; // cached background layer and its key
}

/// Fills `r` (right / bottom exclusive) in colour `c`; `rad` > 0 rounds the corners (rad = corner diameter), anti-aliased
/// through GDI+. Plain GDI for square boxes and when GDI+ is not available.
pub(super) unsafe fn fill(dc: HDC, r: RECT, c: u32, rad: i32) {
    let rad = if style().square() { 0 } else { rad };
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    // on a frame of glass: straight into its pixels (`rad` is the corner's diameter)
    if liquid::fill(dc, r.left as f32, r.top as f32, w, h, rad.max(0) as f32 / 2.0, c, 1.0) {
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if rad <= 0 || GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        let b = CreateSolidBrush(c);
        if rad <= 0 {
            FillRect(dc, &r, b);
        } else {
            let (ob, op) = (SelectObject(dc, b), SelectObject(dc, GetStockObject(NULL_PEN)));
            RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, rad, rad);
            SelectObject(dc, ob);
            SelectObject(dc, op);
        }
        DeleteObject(b);
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf); // pixel i spans [i, i+1): straight edges stay crisp
    let (x, y, d) = (r.left as f32, r.top as f32, (rad as f32).min(w).min(h));
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255), &mut br); // COLORREF -> ARGB
    GdipFillPath(g, br as *mut GpBrush, path);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

/// Anti-aliased rounded rectangle blended at opacity `a` (`0.0..=1.0`) over the existing buffer.
pub(super) unsafe fn fill_alpha(dc: HDC, r: RECT, c: u32, a: f32, rad: i32) {
    let rad = if style().square() { 0 } else { rad };
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    let alpha_u8 = (a.clamp(0.0, 1.0) * 255.0).round() as u32;
    if w <= 0.0 || h <= 0.0 || alpha_u8 == 0 {
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let (x, y) = (r.left as f32, r.top as f32);
    let argb = (alpha_u8 << 24) | ((c & 255) << 16) | (c & 0xFF00) | ((c >> 16) & 255);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb, &mut br);
    if rad <= 0 {
        windows_sys::Win32::Graphics::GdiPlus::GdipFillRectangle(g, br as *mut GpBrush, x, y, w, h);
    } else {
        let d = (rad as f32).min(w).min(h);
        let mut path: *mut GpPath = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
        GdipFillPath(g, br as *mut GpBrush, path);
        GdipDeletePath(path);
    }
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeleteGraphics(g);
}

/// Anti-aliased rounded rectangle outline stroked at opacity `a` (`0.0..=1.0`).
pub(super) unsafe fn stroke_alpha(dc: HDC, r: RECT, c: u32, a: f32, rad: i32, width: f32) {
    let rad = if style().square() { 0 } else { rad };
    let (w, h) = ((r.right - r.left) as f32 - width, (r.bottom - r.top) as f32 - width);
    let alpha_u8 = (a.clamp(0.0, 1.0) * 255.0).round() as u32;
    if w <= 0.0 || h <= 0.0 || alpha_u8 == 0 {
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let (x, y) = (r.left as f32 + width * 0.5, r.top as f32 + width * 0.5);
    let argb = (alpha_u8 << 24) | ((c & 255) << 16) | (c & 0xFF00) | ((c >> 16) & 255);
    let mut pen: *mut GpPen = null_mut();
    GdipCreatePen1(argb, width, UnitPixel, &mut pen);
    if rad <= 0 {
        GdipDrawRectangle(g, pen, x, y, w, h);
    } else {
        let d = (rad as f32).min(w).min(h);
        let mut path: *mut GpPath = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
        GdipDrawPath(g, pen, path);
        GdipDeletePath(path);
    }
    GdipDeletePen(pen);
    GdipDeleteGraphics(g);
}

/// Bars lit at time `ms` while charging: 0, 1 … 4, over again.
pub(super) fn charge_bars(ms: u64) -> i32 {
    (ms / CHARGE_STEP_MS % (CHARGE_BARS as u64 + 1)) as i32
}

/// The inside of the battery outlined by `b`: the level; while charging bars that fill up one by one, as on an old Nokia;
/// plugged in but not charging (full, or held by a charge limit), the level with a bolt.
pub(super) static CHARGING: AtomicBool = AtomicBool::new(false); // BatteryFlag 8; plugged in alone is not charging

/// Smooth continuous battery fill; while charging below 100%, draws a silky travelling highlight
/// shimmer wave across the fill bar plus the charging bolt (instead of choppy discrete blocks).
pub(super) unsafe fn battery_level(dc: HDC, b: RECT, pct: i32, ac: bool, col: u32) {
    let (left, top, bottom, w) = (b.left + sc(2), b.top + sc(2), b.bottom - sc(2), b.right - b.left - sc(4));
    let fw = (w * pct.clamp(0, 100) / 100).max(sc(1));
    fill(dc, RECT { left, top, right: left + fw, bottom }, col, sc(2));
    if ac && pct < 100 && CHARGING.load(Relaxed) && fw > sc(2) {
        let phase = ((now_ms() % 1800) as f32) / 1800.0;
        let band_w = (fw as f32 * 0.45).max(sc(3) as f32);
        let cx = left as f32 - band_w * 0.5 + (fw as f32 + band_w) * phase;
        let sl = (cx - band_w * 0.5).round() as i32;
        let sr = (cx + band_w * 0.5).round() as i32;
        let cl = sl.max(left);
        let cr = sr.min(left + fw);
        if cr > cl {
            let glow_k = (std::f32::consts::PI * phase).sin().clamp(0.0, 1.0);
            fill_alpha(dc, RECT { left: cl, top, right: cr, bottom }, pal().text, 0.28 * glow_k, sc(2));
        }
    }
    if ac {
        // Subtle, minimal charging glyph strictly inside the battery outline (no protruding outline).
        let inner = RECT { left: b.left + sc(2), top: b.top + sc(2), right: b.right - sc(2), bottom: b.bottom - sc(2) };
        let fg = if pct >= 55 { pal().bg } else { pal().text };
        bolt(dc, inner, fg, if pct >= 55 { 0.85 } else { 0.78 });
    }
}

/// A subtle anti-aliased charging glyph strictly contained inside `r`, without a harsh black border.
pub(super) unsafe fn bolt(dc: HDC, r: RECT, color: u32, alpha: f32) {
    let h = (r.bottom - r.top) as f32;
    if h < 4.0 {
        return;
    }
    let w = (h * 0.72).max(3.5);
    let cx = (r.left + r.right) as f32 * 0.5;
    let cy = (r.top + r.bottom) as f32 * 0.5;
    let (x0, y0) = (cx - w * 0.5, cy - h * 0.5);
    let pts = [
        (0.58_f32, 0.0_f32),
        (0.08, 0.55),
        (0.46, 0.55),
        (0.36, 1.0),
        (0.92, 0.43),
        (0.54, 0.43),
    ]
    .map(|(px, py)| PointF { X: x0 + w * px, Y: y0 + h * py });
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    let argb = (a << 24) | ((color & 255) << 16) | (color & 0xFF00) | ((color >> 16) & 255);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb, &mut br);
    GdipFillPolygon(g, br as *mut GpBrush, pts.as_ptr(), pts.len() as i32, FillModeAlternate);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeleteGraphics(g);
}

pub(super) unsafe fn text(dc: HDC, s: &str, r: RECT, c: u32, flags: u32) {
    winrust_common::dwrite::draw_text(dc, s, r, c, flags | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS);
}

pub(super) unsafe fn icon_of(h: HWND) -> HICON {
    for which in [1usize, 2] {
        // ICON_BIG, ICON_SMALL2
        let mut r = 0usize;
        SendMessageTimeoutW(h, WM_GETICON, which, 0, SMTO_ABORTIFHUNG, 40, &mut r);
        if r != 0 {
            return r as HICON;
        }
    }
    let c = GetClassLongPtrW(h, GCLP_HICON);
    (if c != 0 { c } else { GetClassLongPtrW(h, GCLP_HICONSM) }) as HICON
}

/// Anchor the attention marker to the icon so it follows hover, press and DPI scaling.
pub(super) unsafe fn task_icon(dc: HDC, icon: HICON, x: i32, y: i32, size: i32, attention: bool, wins: &[HWND]) {
    if size <= 0 {
        return;
    }
    if !icon.is_null() {
        icon_contrast::draw(dc, x, y, icon, size); // faint glyphs get a backing (#533)
    }
    let badge = overlay_for(wins);
    if !badge.is_null() {
        let d = (size * 3 / 5).max(1);
        DrawIconEx(dc, x + size - d, y + size - d, badge, d, d, 0, null_mut(), DI_NORMAL);
    } else if let Some(n) = discord_for(wins) {
        count_badge(dc, x, y, size, &discord::label(n));
    } else if attention && size >= 6 {
        let d = ((size * 2 + 2) / 5).max(5);
        let rim = (d / 8).max(1);
        // Let the dot overlap the corner slightly, within the button's side padding.
        let shift = ((d + 2) / 4).min(sc(3));
        let right = x + size + shift;
        let top = (y - shift).max(0);
        let r = RECT { left: right - d, top, right, bottom: top + d };
        fill(dc, r, pal().bg, d);
        fill(dc, RECT { left: r.left + rim, top: r.top + rim, right: r.right - rim, bottom: r.bottom - rim }, BAD, d - 2 * rim);
    }
}

pub(super) fn mark_colors<T>(f: impl FnOnce(&mut HashMap<String, u32>) -> T) -> T {
    MARK_COLORS.with_borrow_mut(|m| f(m.get_or_insert_with(|| parse_mark_colors(&std::fs::read_to_string(appdata_file("topbar-app-colors.txt")).unwrap_or_default()))))
}

pub(super) fn parse_mark_colors(s: &str) -> HashMap<String, u32> {
    s.lines().filter_map(|l| { let (k, v) = l.split_once('\t')?; Some((k.to_string(), u32::from_str_radix(v.trim(), 16).ok().filter(|&c| c <= 0xFF_FF_FF)?)) }).filter(|(k, _)| !k.is_empty()).collect()
}

pub(super) unsafe fn mark_color(wins: &[HWND]) -> Option<u32> {
    let exe = exe_of(*wins.first()?);
    mark_colors(|m| m.get(&exe).copied())
}

pub(super) fn set_mark_color(exe: &str, c: Option<u32>) {
    mark_colors(|m| {
        match c { Some(c) => _ = m.insert(exe.to_string(), c), None => _ = m.remove(exe) }
        let _ = std::fs::write(appdata_file("topbar-app-colors.txt"), m.iter().map(|(k, v)| format!("{k}\t{v:06X}\n")).collect::<String>());
    });
    unsafe {
        InvalidateRect(BAR.load(Relaxed) as HWND, null(), 0);
        second::invalidate();
    }
}

/// The running-app mark in the chosen style (Settings: Running app mark). `r` is the default pill, `along` the button's
/// length along the bar. Returns false when nothing was drawn or the mark is not the pill (no second pill next to it).
pub(crate) unsafe fn app_mark(dc: HDC, mut r: RECT, along: i32, wins: &[HWND], col: u32, active: bool, vertical: bool) -> bool {
    let style = opt(Opt::IndicatorStyle);
    if style >= 3 || wins.is_empty() {
        return false;
    }
    let col = mark_color(wins).map_or(col, |c| if active { c } else { mix(pal().bg, c, 0.65) });
    if style != 0 {
        let len = if style == 1 { sc(if active { 6 } else { 4 }) } else { along - sc(10) }.max(1);
        if vertical { let m = (r.top + r.bottom) / 2; (r.top, r.bottom) = (m - len / 2, m - len / 2 + len) } else { let m = (r.left + r.right) / 2; (r.left, r.right) = (m - len / 2, m - len / 2 + len) }
    }
    fill(dc, r, col, sc(3));
    style == 0
}

/// A red pill with a number over the icon's top right corner.
pub(super) unsafe fn count_badge(dc: HDC, x: i32, y: i32, size: i32, label: &str) {
    let h = sc(14).max(9);
    let w = (sc(7) * label.len() as i32 + sc(6)).max(h);
    let l = x + size - w / 2 - sc(2);
    let t = (y - h / 3).max(0);
    fill(dc, RECT { left: l - 1, top: t - 1, right: l + w + 1, bottom: t + h + 1 }, pal().bg, h + 2);
    fill(dc, RECT { left: l, top: t, right: l + w, bottom: t + h }, BAD, h);
    let font = CreateFontW(-sc(10).max(7), 0, 0, 0, 700, 0, 0, 0, 1, 0, 0, 5, 0, wide("Segoe UI").as_ptr());
    let prev = SelectObject(dc, font as HGDIOBJ);
    let old = GetTextColor(dc);
    text(dc, label, RECT { left: l, top: t, right: l + w, bottom: t + h }, 0xFF_FF_FF, DT_CENTER);
    SetTextColor(dc, old);
    SelectObject(dc, prev);
    DeleteObject(font as HGDIOBJ);
}

/// The side bar: the same layout as the bottom one, run along the height (top to bottom: gear, search, Start, pins and windows,
/// tray, system, clock), icons only.
pub(super) unsafe fn paint_vert(dc: HDC, cr: RECT, fonts: [HFONT; 4]) {
    let [f_txt, f_small, f_glyph, f_bold] = fonts;
    let l = layout(cr.bottom);
    let fg = GetForegroundWindow();
    let (lft, rgt) = (sc(6), cr.right - sc(6));
    let cx = (lft + rgt) / 2;
    let left = i18n::style::side() == i18n::style::Side::Left;
    let hot = HOT.get();
    let active_bg = mix(pal().active, pal().accent, 0.12);
    let cell = |y: i32, len: i32| RECT { left: lft, top: y, right: rgt, bottom: y + len };

    paint_lead(dc, &l, hot, f_glyph, cell);

    BTNS.with_borrow(|btns| {
        for (i, b) in btns.iter().take(PRIMARY_N.get()).enumerate() {
            let y = l.btn_pos(i as i32);
            let r = cell(y, l.bw);
            let mid = y + l.bw / 2;
            let act = b.wins.contains(&fg);
            let att = !act && FLASH.with_borrow(|f| b.wins.iter().any(|w| f.contains(w))); // flashing: lit until it is activated
            let (th, ta, tp) = (hv(i as i32, hot == i as i32), hv(2000 + i as i32, act), press_t(i as i32));
            if th > 0.01 || ta > 0.01 || tp > 0.0 {
                if matches!(opt(Opt::BarAcrylic), 1 | 2) {
                    let wash_c = if style().light() { rgb(0, 0, 0) } else { rgb(255, 255, 255) };
                    let c = mix(mix(wash_c, pal().accent, 0.18 * ta), pal().accent, 0.55 * tp);
                    fill_alpha(dc, r, c, (th * 0.14 + ta * 0.14 + tp * 0.35).clamp(0.0, 0.85), sc(8));
                } else {
                    fill(dc, r, mix(mix(mix(pal().bg, pal().hover, th), active_bg, ta), pal().accent, 0.5 * tp), sc(8));
                }
            }
            if att {
                fill(dc, r, mix(pal().bg, pal().accent, 0.4), sc(8));
            }
            if i == 0 {
                let t = ((icon_sc(8) as f32) * (1.0 + 0.12 * th) * (1.0 - 0.2 * tp)) as i32;
                let g = sc(1).max(1);
                let tint = [mix(pal().accent, pal().text, 0.35), mix(pal().accent, pal().text, 0.15), mix(pal().accent, pal().text, 0.15), pal().accent];
                for (k, (dx, dy)) in [(-1, -1), (0, -1), (-1, 0), (0, 0)].into_iter().enumerate() {
                    let (px, py) = (cx + if dx < 0 { -t - g } else { g }, mid + if dy < 0 { -t - g } else { g });
                    fill(dc, RECT { left: px, top: py, right: px + t, bottom: py + t }, tint[k], sc(3));
                }
                continue;
            }
            let ic = match b.pin {
                Some(p) => PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| p.icon)),
                None => b.icon,
            };
            let ic = if ic.is_null() { b.wins.first().map_or(ic, |&w| icon_of(w)) } else { ic }; // a pin whose icon failed to load (#91)
            // no pop-in: an icon is always drawn at the size it was loaded at (the 260 ms zoom read as "the icons
            // changed size when the app opened")
            let isz = (icon_px().min(l.bw - sc(6)) as f32 * (1.0 - 0.10 * tp)) as i32;
            task_icon(dc, ic, cx - isz / 2, mid - isz / 2, isz, att, &b.wins);
            if !b.wins.is_empty() {
                // the running-app pill stands on the edge facing the screen's border
                let min = b.wins.iter().all(|&w| IsIconic(w) != 0);
                let pl = sc(6) + (sc(12) as f32 * ta) as i32;
                let col = if act || att { pal().accent } else if min { mix(pal().dim, pal().bg, 0.45) } else { pal().dim };
                let px = if left { sc(1) } else { cr.right - sc(4) };
                app_mark(dc, RECT { left: px, top: mid - pl / 2, right: px + sc(3), bottom: mid + pl / 2 }, l.bw, &b.wins, col, act || att, true);
            }
        }
    });

    if opt(Opt::NoSeparator) == 0 {
        fill(dc, RECT { left: cx - sc(9), top: l.apps.0 - sc(5), right: cx + sc(9), bottom: l.apps.0 - sc(5) + 1 }, pal().line, 0);
    }

    let has_chevron = tray::chevron_shown();
    if has_chevron {
        glow(dc, TAPP, hot == TAPP, cell(l.apps.0, sc(24)), pal().bg, pal().hover, sc(8));
        let turn = ease(hv(TF_KEY, IsWindowVisible(TRAYFLY.get()) != 0));
        chevron(dc, cx, l.apps.0 + sc(12), icon_sc(5), if left { 90.0 } else { 270.0 } + 180.0 * turn, mix(pal().text, pal().accent, turn));
    }
    SelectObject(dc, f_txt);
    let bar = bar_idx();
    TAPPS.with_borrow(|t| {
        for (k, &ix) in bar.iter().enumerate() {
            let (id, ti) = (k + 1, &t[ix]);
            let y = l.apps.0 + tray::tray_slot(k, has_chevron) as i32 * sc(24);
            glow(dc, TAPP + id as i32, hot == TAPP + id as i32, cell(y, sc(24)), pal().bg, pal().hover, sc(8));
            if !ti.icon.is_null() {
                let r = tray::main_icon_bounds(cr, y);
                let size = r.right - r.left;
                icon_contrast::draw(dc, r.left, r.top, ti.icon, size);
            }
        }
    });

    paint_power(dc, &l, hot, f_glyph, cell);
    if lang_slot() > 0 {
        glow(dc, LANG, hot == LANG, cell(l.sys.0, sc(lang_slot())), pal().bg, pal().hover, sc(8));
    }
    let grp = cell(l.sys.0 + sc(lang_slot() + 2), l.sys.1 - l.sys.0 - sc(lang_slot() + 2));
    let (tg, pg) = (hv(SYS_GRP, matches!(hot, WIFI_I | VOL_I | BAT_I) || fly::is_open(fly::Kind::Quick)), press_t(WIFI_I).max(press_t(VOL_I)).max(press_t(BAT_I)));
    if tg > 0.01 || pg > 0.0 {
        if matches!(opt(Opt::BarAcrylic), 1 | 2) {
            let wash_c = if style().light() { rgb(0, 0, 0) } else { rgb(255, 255, 255) };
            let c = mix(wash_c, pal().accent, 0.55 * pg);
            fill_alpha(dc, grp, c, (tg * 0.14 + pg * 0.35).clamp(0.0, 0.85), sc(8));
        } else {
            fill(dc, grp, mix(mix(pal().bg, pal().hover, tg), pal().accent, 0.5 * pg), sc(8));
        }
    }
    SelectObject(dc, f_bold);
    if lang_slot() > 0 {
        paint_language(dc, cell(l.sys.0, sc(lang_slot())), pal().text);
    }
    let y0 = l.sys.0 + sc(lang_slot());
    net_icon(dc, cx, y0 + sc(SYS_WIFI) / 2, icon_sc(17), f_glyph);
    SelectObject(dc, f_glyph);
    let (vol, muted) = VOL.get();
    let vg = if muted || vol == 0 { "\u{E74F}" } else if vol < 34 { "\u{E993}" } else if vol < 67 { "\u{E994}" } else { "\u{E995}" };
    let y1 = y0 + sc(SYS_WIFI);
    text(dc, vg, cell(y1, sc(SYS_VOL)), if muted { mute_icon_color() } else { pal().text }, DT_CENTER);
    let (pct, ac) = BAT.get();
    if pct >= 0 {
        let col = battery_icon_color(pct, ac);
        let (bw, bh) = (icon_sc(SYS_BAT_W), icon_sc(11));
        let (bx, by) = (cx - bw / 2 - sc(1), y1 + sc(SYS_VOL));
        fill(dc, RECT { left: bx, top: by, right: bx + bw, bottom: by + bh }, col, sc(4));
        if !matches!(opt(Opt::BarAcrylic), 1 | 2) {
            fill(dc, RECT { left: bx + sc(1), top: by + sc(1), right: bx + bw - sc(1), bottom: by + bh - sc(1) }, mix(pal().bg, pal().hover, tg), sc(3));
        } else {
            fill_alpha(dc, RECT { left: bx + sc(1), top: by + sc(1), right: bx + bw - sc(1), bottom: by + bh - sc(1) }, pal().bg, 0.65, sc(3));
        }
        battery_level(dc, RECT { left: bx, top: by, right: bx + bw, bottom: by + bh }, pct, ac, col);
        fill(dc, RECT { left: bx + bw + sc(1), top: by + sc(3), right: bx + bw + sc(3), bottom: by + bh - sc(3) }, col, sc(1));
        SelectObject(dc, f_small);
        text(dc, &format!("{pct}%"), cell(y1 + sc(SYS_VOL + SYS_BAT_W + 8), sc(18)), pal().text, DT_CENTER);
    }

    let cb = cell(l.clock.0, l.clock.1 - l.clock.0);
    glow(dc, CLOCK, hot == CLOCK || fly::is_open(fly::Kind::Cal) && !fly::month_only(), cb, pal().bg, pal().hover, sc(8));
    let (tm, dt) = clock_texts();
    let [f_tm, f_dt] = clock_fonts();
    let clk_c = clock_color();
    let dt_c = if opt(Opt::ClockColor) == 1 { mix(pal().dim, pal().accent, 0.45) } else { mix(pal().dim, pal().text, 0.35) };
    let align_f = match opt(Opt::ClockAlign) { 1 => DT_RIGHT, 2 => DT_LEFT, _ => DT_CENTER };
    let pad = sc(clock_pad_px()).min((cb.right - cb.left) / 4);
    let inner = RECT { left: cb.left + pad, right: cb.right - pad, ..cb };
    let gap = match opt(Opt::ClockGap) { 1 => -sc(2), 2 => sc(2), _ => 0 };
    let mid = (cb.top + cb.bottom) / 2;
    if dt.is_empty() {
        SelectObject(dc, f_tm);
        text(dc, &tm, inner, clk_c, align_f);
    } else {
        SelectObject(dc, f_tm);
        text(dc, &tm, RECT { top: cb.top, bottom: mid + sc(1) - gap, ..inner }, clk_c, align_f);
        SelectObject(dc, f_dt);
        text(dc, &dt, RECT { top: mid - sc(1) + gap, bottom: cb.bottom, ..inner }, dt_c, align_f);
    }
}

pub(super) fn key_of(v: impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish() | 1 // never 0, the "empty" key
}

/// Selects `next` into `dc` before deleting the previous cached bitmap; if `next` is null, keeps `old` intact.
unsafe fn replace_dc_bitmap(dc: HDC, old: HBITMAP, next: HBITMAP) -> HBITMAP {
    if next.is_null() {
        return old;
    }
    let prev = SelectObject(dc, next);
    if !old.is_null() && prev == old {
        DeleteObject(old);
    }
    next
}

/// The bar's background for this size, side and style, redrawn only when one of them changes.
pub(super) unsafe fn bg_layer(wdc: HDC, cr: RECT) -> HDC {
    let h = cr.bottom;
    let p = pal();
    let key = key_of((
        cr.right,
        h,
        vert(),
        at_top(),
        i18n::style::side() == i18n::style::Side::Left,
        style().light(),
        format!("{:?}", style()),
        [p.bg, p.text, p.line, p.accent],
        SCALE.get().to_bits(),
        [
            opt(Opt::FlatBg), opt(Opt::NoTopLine), opt(Opt::BarAcrylic), opt(Opt::BarGradPct),
            opt(Opt::NoBackdrop), opt(Opt::MuteColor), opt(Opt::BatteryColor),
            opt(Opt::ScreentoneMode), opt(Opt::ScreentoneTarget), opt(Opt::ScreentoneScale),
            opt(Opt::ScreentoneOpacity), opt(Opt::ScreentoneTint),
            opt(Opt::GraphBar), opt(Opt::GraphBlobColor), opt(Opt::GraphStBand),
        ],
    ));
    let (mut dc, mut bmp, k) = BG.get();
    if k == key && !dc.is_null() {
        return dc;
    }
    if dc.is_null() {
        dc = CreateCompatibleDC(wdc);
    }
    if graph_edge::bar_active() {
        fill(dc, cr, graph_edge::bar_core_colorref(), 0);
        return dc;
    }
    let st_on = screentone::active_for_bar() && !screentone::is_dissolve() && !style().glass() && opt(Opt::BarAcrylic) != 3;
    let (next, bg_bits) = if st_on {
        back_buffer(wdc, cr.right, h, true)
    } else {
        (CreateCompatibleBitmap(wdc, cr.right, h), null_mut())
    };
    if !next.is_null() {
        bmp = replace_dc_bitmap(dc, bmp, next);
        BG.set((dc, bmp, key));
    }
    if style().glass() || opt(Opt::BarAcrylic) == 3 {
        // clear glass / native DWM acrylic: DWM shows its blur where the bar is black
        fill(dc, cr, 0, 0);
        if opt(Opt::BarAcrylic) == 3 && opt(Opt::NoTopLine) == 0 && !screentone::dissolve_active_for_bar() {
            if vert() {
                let x = if i18n::style::side() == i18n::style::Side::Left { cr.right - 1 } else { 0 };
                fill(dc, RECT { left: x, top: 0, right: x + 1, bottom: h }, pal().line, 0);
            } else {
                let edge = if at_top() { h - 1 } else { 0 };
                fill(dc, RECT { left: 0, top: edge, right: cr.right, bottom: edge + 1 }, pal().line, 0);
            }
        }
        return dc;
    }
    let flat = opt(Opt::FlatBg) != 0 || opt(Opt::BarGradPct) == 1;
    let grad_k = match opt(Opt::BarGradPct) {
        1 => 0.0,
        2 => 0.02,
        3 => 0.08,
        4 => 0.12,
        _ => 0.045,
    };
    if vert() || flat {
        fill(dc, cr, pal().bg, 0);
    } else {
        // frosted-glass look: a faint light catch under the top edge, then the panel colour fading in
        let lit = mix(pal().bg, pal().text, grad_k);
        for y in 0..h {
            fill(dc, RECT { left: 0, top: y, right: cr.right, bottom: y + 1 }, mix(lit, pal().bg, (y as f32 / sc(18) as f32).min(1.0)), 0);
        }
    }
    if opt(Opt::NoBackdrop) == 0 {
        winrust_common::style::backdrop(dc, cr, sc(100) as f32 / 100.0);
    }
    if st_on && !bg_bits.is_null() {
        GdiFlush();
        let px = std::slice::from_raw_parts_mut(bg_bits, (cr.right.max(1) * h.max(1)) as usize);
        let dot_c = screentone::theme_dot_color(pal().bg, pal().text, style().light());
        let cell = screentone::cell_px_logical(opt(Opt::ScreentoneScale)) * SCALE.get();
        screentone::apply_dib(
            px,
            cr.right.max(1) as usize,
            h.max(1) as usize,
            opt(Opt::ScreentoneMode),
            cell,
            screentone::opacity(opt(Opt::ScreentoneOpacity)),
            opt(Opt::ScreentoneTint),
            dot_c,
            pal().accent,
            None,
        );
    }
    if opt(Opt::NoTopLine) == 0 && !screentone::dissolve_active_for_bar() {
        if vert() {
            // the hairline faces the windows
            let x = if i18n::style::side() == i18n::style::Side::Left { cr.right - 1 } else { 0 };
            fill(dc, RECT { left: x, top: 0, right: x + 1, bottom: h }, pal().line, 0);
        } else {
            let edge = if at_top() { h - 1 } else { 0 }; // the hairline faces the windows
            fill(dc, RECT { left: 0, top: edge, right: cr.right, bottom: edge + 1 }, pal().line, 0);
            if !at_top() && !flat {
                fill(dc, RECT { left: 0, top: 1, right: cr.right, bottom: 2 }, mix(pal().bg, pal().text, 0.08), 0);
            }
        }
    }
    dc
}

pub(super) fn bar_fonts_key(scale: f32, ui: &str, icon: &str, icon_size: u8) -> u64 {
    key_of((scale.to_bits(), ui, icon, icon_size))
}

/// The bar's four fonts, made again only when the scale, icon size or style's faces change.
pub(super) unsafe fn bar_fonts() -> [HFONT; 4] {
    let icon_size = i18n::style::icon_size();
    let pct = match opt(Opt::FontPct) { 0 => 100, p => p as i32 }; // text only (#240)
    // the Oxid dock sizes its text and its symbols from its own height; the other styles: fixed text, symbols by the setting
    let (kt, kg) = if mac_dock() { mac::side() } else { (1.0, icon_size as f32 / 100.0) };
    let key = bar_fonts_key(SCALE.get(), ui_face(), winrust_common::style::icon_face(), icon_size) ^ pct as u64 ^ key_of((kt.to_bits(), kg.to_bits()));
    let [recent, older] = FONTS.get();
    if recent.1 == key {
        return recent.0;
    }
    if older.1 == key {
        FONTS.set([older, recent]); // the other scale's set (a bar on a monitor with its own DPI): kept, not remade per paint
        return older.0;
    }
    older.0.iter().filter(|f| !f.is_null()).for_each(|&f| {
        DeleteObject(f);
    });
    let (face, gface) = (wide(ui_face()), wide(winrust_common::style::icon_face()));
    let font = |f: &[u16], px: f32, wt: i32| CreateFontW(-((px * SCALE.get()).round() as i32).max(1), 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, 5, 0, f.as_ptr());
    let (txt, small) = ((13 * pct / 100) as f32 * kt, (12 * pct / 100) as f32 * kt);
    let fonts = [font(&face, txt, 400), font(&face, small, 400), font(&gface, (16.0 * kg).round(), 400), font(&face, txt, 600)];
    FONTS.set([(fonts, key), recent]);
    fonts
}

pub(super) fn clock_font_face() -> &'static str {
    match opt(Opt::ClockFontIdx) {
        1 => "Segoe UI Variable Display",
        2 => "Bahnschrift",
        3 => "Cascadia Mono",
        4 => "Consolas",
        5 => "Georgia",
        6 => "Calibri",
        _ => ui_face(),
    }
}

/// Dedicated taskbar clock font pair `[time_font, date_font]`, cached across paints and measurement.
pub(super) unsafe fn clock_fonts() -> [HFONT; 2] {
    thread_local! {
        static CLOCK_FONTS: Cell<[([HFONT; 2], u64); 2]> = const { Cell::new([([null_mut(); 2], 0); 2]) };
    }
    let pct = match opt(Opt::FontPct) { 0 => 100, p => p as i32 };
    let t_base: f32 = match opt(Opt::ClockTimeSize) {
        1 => 12.0,
        2 => 14.0,
        3 => 16.0,
        4 => 18.0,
        5 => 20.0,
        _ => 15.0,
    };
    let d_base: f32 = match opt(Opt::ClockDateSize) {
        1 => 10.0,
        2 => 11.0,
        3 => 12.0,
        4 => 14.0,
        _ => 11.0,
    };
    let t_wt = match opt(Opt::ClockWeight) {
        1 => 400,
        2 => 500,
        _ => 600,
    };
    let face_str = clock_font_face();
    let kt = if mac_dock() { mac::side().0 } else { 1.0 };
    let key = key_of((SCALE.get().to_bits(), face_str, t_base.to_bits(), d_base.to_bits(), t_wt, pct, kt.to_bits()));
    let [recent, older] = CLOCK_FONTS.get();
    if recent.1 == key {
        return recent.0;
    }
    if older.1 == key {
        CLOCK_FONTS.set([older, recent]);
        return older.0;
    }
    older.0.iter().filter(|f| !f.is_null()).for_each(|&f| { DeleteObject(f); });
    let face = wide(face_str);
    let make = |px: f32, wt: i32| CreateFontW(-((px * SCALE.get()).round() as i32).max(1), 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, 5, 0, face.as_ptr());
    let t_px = (t_base * pct as f32 / 100.0) * kt;
    let d_px = (d_base * pct as f32 / 100.0) * kt;
    let fonts = [make(t_px, t_wt), make(d_px, 400)];
    CLOCK_FONTS.set([(fonts, key), recent]);
    fonts
}

/// A layered window is driven either by SetLayeredWindowAttributes or by UpdateLayeredWindow; changing over takes a
/// fresh WS_EX_LAYERED. GetLayeredWindowAttributes succeeds only in the first mode.
pub(super) unsafe fn layer(hwnd: HWND, per_pixel: bool) {
    if (GetLayeredWindowAttributes(hwnd, null_mut(), null_mut(), null_mut()) != 0) == per_pixel {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !(WS_EX_LAYERED as isize));
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED as isize);
    }
    if !per_pixel {
        SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
    }
    InvalidateRect(hwnd, null(), 0);
}

/// The bar's back buffer. For per-pixel alpha it is a 32-bit DIB whose pixels `present` can read.
pub(crate) unsafe fn back_buffer(wdc: HDC, w: i32, h: i32, per_pixel: bool) -> (HBITMAP, *mut u32) {
    if !per_pixel {
        return (CreateCompatibleBitmap(wdc, w, h), null_mut());
    }
    let mut bmi: BITMAPINFO = zeroed();
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    (bmi.bmiHeader.biWidth, bmi.bmiHeader.biHeight) = (w.max(1), -h.max(1));
    (bmi.bmiHeader.biPlanes, bmi.bmiHeader.biBitCount) = (1, 32);
    let mut bits = null_mut();
    let bmp = CreateDIBSection(wdc, &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    (bmp, bits as *mut u32)
}

/// The background alone, taken before anything is drawn over it; empty without per-pixel alpha.
pub(crate) unsafe fn background(bits: *mut u32, w: i32, h: i32) -> Vec<u32> {
    if bits.is_null() {
        return Vec::new();
    }
    GdiFlush();
    let px = std::slice::from_raw_parts_mut(bits, (w.max(1) * h.max(1)) as usize);
    px.iter_mut().for_each(|p| *p &= 0x00FF_FFFF);
    px.to_vec()
}

/// One premultiplied pixel: the background fades to `a`, whatever was drawn over it stays solid. GDI leaves alpha 0
/// on what it draws, so a pixel counts as drawn when its colour differs from the background's.
pub(super) fn composite_pixel(bg: u32, fg: u32, a: u8) -> u32 {
    let (rgb, fa, a) = (fg & 0x00FF_FFFF, fg >> 24, a as u32);
    if fa == 0 {
        if rgb != bg {
            return 0xFF00_0000 | rgb;
        }
        let ch = |s: u32| (((bg >> s) & 255) * a / 255) << s;
        return (a << 24) | ch(16) | ch(8) | ch(0);
    }
    // drawn with alpha (icons): keep it, scaled-down background showing through the rest
    let out = fa + a * (255 - fa) / 255;
    let ch = |s: u32| {
        let less = ((bg >> s) & 255) * (255 - fa) * (255 - a) / (255 * 255);
        ((rgb >> s) & 255).saturating_sub(less).min(out) << s
    };
    (out << 24) | ch(16) | ch(8) | ch(0)
}

/// Puts the back buffer on screen: a plain copy, or with per-pixel alpha `alpha` of 255 for the background
/// (optionally modulated per pixel by `alpha_mask` for halftone edge dissolve).
pub(crate) unsafe fn present(hwnd: HWND, wdc: HDC, dc: HDC, bits: *mut u32, bg: &[u32], cr: RECT, alpha: u8) -> bool {
    present_masked(hwnd, wdc, dc, bits, bg, cr, alpha, None)
}

pub(crate) unsafe fn present_masked(
    hwnd: HWND,
    wdc: HDC,
    dc: HDC,
    bits: *mut u32,
    bg: &[u32],
    cr: RECT,
    alpha: u8,
    alpha_mask: Option<&[u8]>,
) -> bool {
    if bits.is_null() {
        return BitBlt(wdc, 0, 0, cr.right, cr.bottom, dc, 0, 0, SRCCOPY) != 0;
    }
    GdiFlush();
    let px = std::slice::from_raw_parts_mut(bits, bg.len());
    match alpha_mask {
        Some(m) if m.len() >= bg.len() => {
            px.iter_mut()
                .zip(bg)
                .zip(m)
                .for_each(|((p, &b), &am)| *p = composite_pixel(b, *p, (alpha as u32 * am as u32 / 255) as u8));
        }
        _ => {
            px.iter_mut().zip(bg).for_each(|(p, &b)| *p = composite_pixel(b, *p, alpha));
        }
    }
    let size = SIZE { cx: cr.right, cy: cr.bottom };
    let from = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    UpdateLayeredWindow(hwnd, null_mut(), null(), &size, dc, &from, 0, &blend, ULW_ALPHA) != 0
}

/// The background's alpha for the chosen bar opacity. Never 0: a layered window's fully clear pixels let clicks
/// through, and the bar's buttons must still take them at 0 %.
pub(crate) fn bar_alpha() -> u8 {
    ((255 * i18n::style::bar_opacity() as u32 / 100) as u8).max(1)
}

pub(super) unsafe fn paint(hwnd: HWND) {
    let _t = liquid::Span::new("bar-frame");
    let mut ps: PAINTSTRUCT = zeroed();
    let wdc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(hwnd, &mut cr);
    let h = cr.bottom;
    BUSY.set(false);
    let graph_bar = graph_edge::bar_active();
    let acrylic_mode = opt(Opt::BarAcrylic);
    let sw_acrylic = !graph_bar && matches!(acrylic_mode, 1 | 2);
    let dwm_acrylic = !graph_bar && acrylic_mode == 3;
    let alpha = if graph_bar || sw_acrylic || dwm_acrylic { 255 } else { bar_alpha() };
    let bar_dissolve = screentone::dissolve_active_for_bar() && !style().glass() && !dwm_acrylic;
    let per_px = sw_acrylic || (!dwm_acrylic && (alpha < 255 || bar_dissolve));
    let dc = CreateCompatibleDC(wdc);
    // glass: a DIB whose alpha the mask of solid shapes fills in before it is shown (mac.rs)
    let (bmp, bits) = if style().glass() { mac::dib(wdc, cr.right, h) } else { back_buffer(wdc, cr.right, h, per_px) };
    let old = SelectObject(dc, bmp);
    let _frame = style().glass().then(|| liquid::frame(dc, bits, cr.right, h));
    let bg = if style().glass() {
        let _b = liquid::Span::new("  bar-base");
        // the glass is made for where the bar stands, also while it slides in or out
        liquid::home(mac_dock().then(|| (bar_x_w().0, bar_top())));
        liquid::base(hwnd, bits, cr.right, h, mac::radius(h), liquid::Mat::Bar, true);
        liquid::home(None);
        Vec::new()
    } else if sw_acrylic {
        let ta = acrylic::bar_tint_alpha(acrylic_mode, opt(Opt::BarAcrylicTint));
        acrylic::fill_bar(hwnd, bits, cr.right, h, acrylic_mode, pal().bg, ta, BUSY.get());
        if screentone::active_for_bar() && !screentone::is_dissolve() && !bits.is_null() {
            let px = std::slice::from_raw_parts_mut(bits, (cr.right.max(1) * h.max(1)) as usize);
            let cell = screentone::cell_px_logical(opt(Opt::ScreentoneScale)) * SCALE.get();
            let dot_c = screentone::theme_dot_color(pal().bg, pal().text, style().light());
            screentone::apply_dib(
                px,
                cr.right.max(1) as usize,
                h.max(1) as usize,
                opt(Opt::ScreentoneMode),
                cell,
                screentone::opacity(opt(Opt::ScreentoneOpacity)),
                opt(Opt::ScreentoneTint),
                dot_c,
                pal().accent,
                None,
            );
        }
        if opt(Opt::NoTopLine) == 0 && !bar_dissolve {
            if vert() {
                let x = if i18n::style::side() == i18n::style::Side::Left { cr.right - 1 } else { 0 };
                fill_alpha(dc, RECT { left: x, top: 0, right: x + 1, bottom: h }, pal().line, 0.7, 0);
            } else {
                let edge = if at_top() { h - 1 } else { 0 };
                fill_alpha(dc, RECT { left: 0, top: edge, right: cr.right, bottom: edge + 1 }, pal().line, 0.7, 0);
            }
        }
        Vec::new()
    } else {
        // the background (gradient, facets, hairlines) is the same every frame: drawn once per size / style, then copied
        BitBlt(dc, 0, 0, cr.right, h, bg_layer(wdc, cr), 0, 0, SRCCOPY);
        background(bits, cr.right, h)
    };
    let _pm = winrust_common::dwrite::premultiplied_scope(!style().glass() && !sw_acrylic && !dwm_acrylic && (alpha < 255 || bar_dissolve));
    IN_BAR_PAINT.set(true);
    SetBkMode(dc, TRANSPARENT as i32);
    let [f_txt, f_small, f_glyph, f_bold] = bar_fonts();
    let of = SelectObject(dc, f_txt);

    'horiz: {

    if vert() {
        paint_vert(dc, cr, [f_txt, f_small, f_glyph, f_bold]);
        break 'horiz;
    }
    if mac_dock() {
        {
            let _c = liquid::Span::new("  bar-content");
            mac::paint(dc, cr, [f_txt, f_small, f_glyph, f_bold]);
        }
        let _w = liquid::Span::new("  bar-follow");
        mac::follow_width(hwnd);
        break 'horiz;
    }
    let l = layout(cr.right);
    let fg = GetForegroundWindow();
    let (top, bot) = (sc(4), h - sc(4));
    let mid = (top + bot) / 2;
    let cell = |x: i32, w: i32| RECT { left: x, top, right: x + w, bottom: bot };
    // a button being dragged follows the pointer (drawn last, on top); the others glide to their slots
    let dragging = BUTTON_DRAG.with_borrow(|d| d.as_ref().filter(|d| d.moved).map(|d| (d.button.clone(), d.cur_x - d.grab)));
    let hot = if dragging.is_some() { -1 } else { HOT.get() };
    let active_k = match opt(Opt::ActiveGlow) {
        1 => 0.0,
        2 => 0.06,
        3 => 0.25,
        _ => 0.12,
    };
    let active_bg = mix(pal().active, pal().accent, active_k); // the focused app's button
    let brad = btn_rad(8);

    paint_lead(dc, &l, hot, f_glyph, cell);

    // Start, pinned apps, open windows (center)
    SelectObject(dc, f_txt);
    BTNS.with_borrow(|btns| {
        let n = btns.len().min(PRIMARY_N.get());
        let keys: Vec<Option<DragButton>> = (0..n).map(|i| if i == 0 { None } else { key_for_button(&btns[i]) }).collect();
        let mut order: Vec<usize> = (0..n).collect();
        if let Some((d, _)) = &dragging {
            if let Some(p) = keys.iter().position(|k| k.as_ref() == Some(d)) { order.remove(p); order.push(p); }
        }
        for i in order {
            let b = &btns[i];
            let lifted = dragging.as_ref().is_some_and(|(d, _)| keys[i].as_ref() == Some(d));
            let x = if lifted {
                let x = dragging.as_ref().map_or(0, |d| d.1).clamp(l.x0, (l.apps.0 - l.bw).max(l.x0));
                SLIDE.with_borrow_mut(|v| if let Some(e) = v.iter_mut().find(|(k, _)| Some(k) == keys[i].as_ref()) { e.1 = x as f32 }); // dropping glides from here
                x
            } else if i == 0 { l.btn_pos(0) } else { slide_x(&keys[i], l.btn_pos(i as i32)) };
            let bw = l.btn_width(i as i32);
            let r = RECT { left: x, top, right: x + bw, bottom: bot };
            let labeled = show_labels() && i > 0 && !b.wins.is_empty() && bw > l.bw + sc(16);
            let act = b.wins.contains(&fg);
            let att = !act && FLASH.with_borrow(|f| b.wins.iter().any(|w| f.contains(w))); // flashing: lit until it is activated
            let (th, ta, tp) = (if lifted { 1.0 } else { hv(i as i32, hot == i as i32) }, hv(2000 + i as i32, act), press_t(i as i32));
            if th > 0.01 || (ta > 0.01 && opt(Opt::ActiveGlow) != 1) || tp > 0.0 {
                let hover_scale = match opt(Opt::HoverAlpha) { 1 => 0.35, 2 => 0.65, 4 => 0.0, _ => 1.0 };
                let th = th * hover_scale;
                let ta = if opt(Opt::ActiveGlow) == 1 { 0.0 } else { ta };
                if sw_acrylic {
                    if th > 0.01 || ta > 0.01 || tp > 0.0 {
                        let wash_c = if style().light() { rgb(0, 0, 0) } else { rgb(255, 255, 255) };
                        let base_c = if labeled { mix(wash_c, pal().accent, 0.10 * ta) } else { mix(wash_c, pal().accent, 0.18 * ta) };
                        let c = mix(base_c, pal().accent, 0.55 * tp);
                        let a = ((if labeled { 0.06 } else { 0.0 }) + th * 0.14 + ta * 0.14 + tp * 0.35).clamp(0.0, 0.85);
                        fill_alpha(dc, r, c, a, brad);
                    }
                } else {
                    let base = if dwm_acrylic { 0 } else if labeled { mix(pal().bg, pal().text, 0.05) } else { pal().bg };
                    if th > 0.01 || ta > 0.01 || tp > 0.0 {
                        let tab_c = mix(mix(mix(base, pal().hover, th), active_bg, ta), pal().accent, 0.5 * tp);
                        if bar_dissolve && !bits.is_null() {
                            GdiFlush();
                            let px = std::slice::from_raw_parts_mut(bits, (cr.right.max(1) * h.max(1)) as usize);
                            let cell = (screentone::cell_px_logical(opt(Opt::ScreentoneScale)) * 0.75 * SCALE.get()).max(3.5);
                            let st = (th * 0.72 + ta * 0.85 + tp * 0.95).clamp(0.0, 1.0);
                            screentone::draw_tab_dissolve(px, cr.right.max(1) as usize, h.max(1) as usize, r, tab_c, st, cell);
                        } else {
                            fill(dc, r, tab_c, brad);
                        }
                    }
                }
            } else if labeled && !dwm_acrylic {
                if sw_acrylic {
                    let wash_c = if style().light() { rgb(0, 0, 0) } else { rgb(255, 255, 255) };
                    fill_alpha(dc, r, wash_c, 0.06, brad);
                } else if bar_dissolve && !bits.is_null() {
                    GdiFlush();
                    let px = std::slice::from_raw_parts_mut(bits, (cr.right.max(1) * h.max(1)) as usize);
                    let cell = (screentone::cell_px_logical(opt(Opt::ScreentoneScale)) * 0.75 * SCALE.get()).max(3.5);
                    screentone::draw_tab_dissolve(px, cr.right.max(1) as usize, h.max(1) as usize, r, mix(pal().bg, pal().text, 0.14), 0.55, cell);
                } else {
                    fill(dc, r, mix(pal().bg, pal().text, 0.05), brad);
                }
            }
            if att {
                if bar_dissolve && !bits.is_null() {
                    GdiFlush();
                    let px = std::slice::from_raw_parts_mut(bits, (cr.right.max(1) * h.max(1)) as usize);
                    let cell = (screentone::cell_px_logical(opt(Opt::ScreentoneScale)) * 0.75 * SCALE.get()).max(3.5);
                    screentone::draw_tab_dissolve(px, cr.right.max(1) as usize, h.max(1) as usize, r, mix(pal().bg, pal().accent, 0.55), 0.85, cell);
                } else {
                    fill(dc, r, mix(pal().bg, pal().accent, 0.4), brad);
                }
            }
            if i == 0 {
                // Windows logo in four tiles, lit from the top left; grows a little on hover, squeezes on click
                start_logo(dc, (r.left + r.right) / 2, mid, ((icon_sc(8) as f32) * (1.0 + 0.12 * th) * (1.0 - 0.2 * tp)) as i32);
                continue;
            }
            let ic = match b.pin {
                Some(p) => PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| p.icon)),
                None => b.icon,
            };
            let ic = if ic.is_null() { b.wins.first().map_or(ic, |&w| icon_of(w)) } else { ic }; // a pin whose icon failed to load (#91)
            if labeled {
                let isz = (icon_px().min(labeled_icon_cap()).min((bot - top - sc(8)).max(sc(12))) as f32 * (1.0 - 0.10 * tp)) as i32;
                let ix = x + sc(8);
                task_icon(dc, ic, ix, mid - isz / 2 - sc(1) - (sc(1) as f32 * th) as i32, isz, att, &b.wins);
                let min = b.wins.iter().all(|&w| IsIconic(w) != 0);
                let tc = if act || att { pal().text } else if min { mix(pal().dim, pal().text, 0.3) } else { mix(pal().text, pal().dim, 0.15) };
                text(dc, &b.title, RECT { left: ix + isz + sc(6), top, right: x + bw - sc(8), bottom: bot - sc(2) }, tc, DT_LEFT);
                let pw = sc(8) + (sc(16) as f32 * ta) as i32;
                let py = bot - sc(4);
                let col = if act || att { pal().accent } else if min { mix(pal().dim, pal().bg, 0.45) } else { pal().dim };
                app_mark(dc, RECT { left: x + (bw - pw) / 2, top: py, right: x + (bw + pw) / 2, bottom: py + sc(3) }, bw, &b.wins, col, act || att, false);
            } else {
                // squeezes a little on click, lifts a pixel on hover; the size itself never changes
                let isz = (icon_px().min(bw - sc(6)).min(bot - top - sc(4)) as f32 * (1.0 - 0.10 * tp)) as i32;
                task_icon(dc, ic, x + (bw - isz) / 2, mid - isz / 2 - sc(2) - (sc(1) as f32 * th) as i32, isz, att, &b.wins);
                if !b.wins.is_empty() {
                    let min = b.wins.iter().all(|&w| IsIconic(w) != 0);
                    let pw = sc(6) + (sc(12) as f32 * ta) as i32; // the running-app pill stretches when its window is active
                    let py = bot - sc(4);
                    let col = if act || att { pal().accent } else if min { mix(pal().dim, pal().bg, 0.45) } else { pal().dim };
                    let pill = app_mark(dc, RECT { left: x + (bw - pw) / 2, top: py, right: x + (bw + pw) / 2, bottom: py + sc(3) }, bw, &b.wins, col, act || att, false);
                    if pill && b.wins.len() > 1 {
                        // a second, shorter pill: more than one window behind this button
                        let col = mark_color(&b.wins).map_or(col, |c| if act || att { c } else { mix(pal().bg, c, 0.65) });
                        fill(dc, RECT { left: x + (bw + pw) / 2 + sc(2), top: py, right: x + (bw + pw) / 2 + sc(5), bottom: py + sc(3) }, col, sc(3));
                    }
                }
            }
        }
        SLIDE.with_borrow_mut(|v| v.retain(|(k, _)| keys.iter().any(|x| x.as_ref() == Some(k)))); // closed windows leave no entry
    });

    // a hairline between the app buttons and the tray side
    if opt(Opt::NoSeparator) == 0 {
        fill(dc, RECT { left: l.apps.0 - sc(5), top: mid - sc(9), right: l.apps.0 - sc(5) + 1, bottom: mid + sc(9) }, pal().line, 0);
    }

    // tray apps
    let has_chevron = tray::chevron_shown();
    if has_chevron {
        glow(dc, TAPP, hot == TAPP, cell(l.apps.0, sc(24)), pal().bg, pal().hover, sc(8));
        SelectObject(dc, f_glyph);
        let open_tf = IsWindowVisible(TRAYFLY.get()) != 0;
        let turn = ease(hv(TF_KEY, open_tf)); // the chevron turns over as the flyout opens, and back
        let cc = cell(l.apps.0, sc(24));
        chevron(dc, (cc.left + cc.right) / 2, mid, icon_sc(5), if at_top() { 180.0 } else { 0.0 } + 180.0 * turn, mix(pal().text, pal().accent, turn));
    }
    SelectObject(dc, f_txt);
    let bar = bar_idx();
    TAPPS.with_borrow(|t| {
        for (k, &ix) in bar.iter().enumerate() {
            let (id, ti) = (k + 1, &t[ix]);
            let x = l.apps.0 + tray::tray_slot(k, has_chevron) as i32 * sc(24);
            glow(dc, TAPP + id as i32, hot == TAPP + id as i32, cell(x, sc(24)), pal().bg, pal().hover, sc(8));
            if !ti.icon.is_null() {
                let r = tray::main_icon_bounds(cr, x);
                let size = r.right - r.left;
                icon_contrast::draw(dc, r.left, r.top, ti.icon, size);
            }
        }
    });

    widgets::paint(dc, l.wid.0, top, bot);
    argus::place_tray(l.sys.0, l.sys.1, top, bot); // the tray stand-in Argus measures its strip's place from
    // system group: language on its own, then one pill for wifi + volume + battery (like Windows 11: they open one panel)
    paint_power(dc, &l, hot, f_glyph, |s, len| RECT { left: s, top, right: s + len, bottom: bot });
    let tb = RECT { left: l.sys.0, top, right: l.sys.1, bottom: bot };
    if lang_slot() > 0 {
        glow(dc, LANG, hot == LANG, cell(tb.left, sc(lang_slot())), pal().bg, pal().hover, sc(8));
    }
    let grp = RECT { left: tb.left + sc(lang_slot() + 2), top, right: tb.right, bottom: bot };
    let (tg, pg) = (hv(SYS_GRP, matches!(hot, WIFI_I | VOL_I | BAT_I) || fly::is_open(fly::Kind::Quick)), press_t(WIFI_I).max(press_t(VOL_I)).max(press_t(BAT_I)));
    if tg > 0.01 || pg > 0.0 {
        if matches!(opt(Opt::BarAcrylic), 1 | 2) {
            let wash_c = if style().light() { rgb(0, 0, 0) } else { rgb(255, 255, 255) };
            let c = mix(wash_c, pal().accent, 0.55 * pg);
            fill_alpha(dc, grp, c, (tg * 0.14 + pg * 0.35).clamp(0.0, 0.85), sc(8));
        } else {
            fill(dc, grp, mix(mix(pal().bg, pal().hover, tg), pal().accent, 0.5 * pg), sc(8));
        }
    }
    let x = tb.left + sc(lang_slot());
    SelectObject(dc, f_bold);
    if lang_slot() > 0 {
        paint_language(dc, cell(tb.left, sc(lang_slot())), pal().text);
    }
    net_icon(dc, x + sc(SYS_WIFI) / 2, mid, icon_sc(17), f_glyph);
    SelectObject(dc, f_glyph);
    let (vol, muted) = VOL.get();
    let vg = if muted || vol == 0 { "\u{E74F}" } else if vol < 34 { "\u{E993}" } else if vol < 67 { "\u{E994}" } else { "\u{E995}" };
    let xv = x + sc(SYS_WIFI);
    text(dc, vg, cell(xv, sc(SYS_VOL)), if muted { mute_icon_color() } else { pal().text }, DT_CENTER);
    let (pct, ac) = BAT.get();
    if pct >= 0 {
        let x = xv + sc(SYS_VOL);
        let col = battery_icon_color(pct, ac);
        let (bw, bh) = (icon_sc(SYS_BAT_W), icon_sc(11));
        let by = mid - bh / 2;
        fill(dc, RECT { left: x, top: by, right: x + bw, bottom: by + bh }, col, sc(4)); // outline
        if sw_acrylic {
            fill_alpha(dc, RECT { left: x + sc(1), top: by + sc(1), right: x + bw - sc(1), bottom: by + bh - sc(1) }, pal().bg, 0.65, sc(3));
        } else {
            fill(dc, RECT { left: x + sc(1), top: by + sc(1), right: x + bw - sc(1), bottom: by + bh - sc(1) }, mix(pal().bg, pal().hover, tg), sc(3));
        }
        battery_level(dc, RECT { left: x, top: by, right: x + bw, bottom: by + bh }, pct, ac, col);
        fill(dc, RECT { left: x + bw + sc(1), top: by + sc(3), right: x + bw + sc(3), bottom: by + bh - sc(3) }, col, sc(1)); // terminal nub
        SelectObject(dc, f_txt);
        text(dc, &format!("{pct}%"), cell(x + bw + sc(8), sc(SYS_BAT_PCT)), pal().text, DT_LEFT);
    }

    // time over the date; the cell is as wide as the wider line, so both share balanced air
    let cb = cell(l.clock.0, l.clock.1 - l.clock.0);
    glow(dc, CLOCK, hot == CLOCK || fly::is_open(fly::Kind::Cal) && !fly::month_only(), cb, pal().bg, pal().hover, brad);
    let (tm, dt) = clock_texts();
    let [f_tm, f_dt] = clock_fonts();
    let clk_c = clock_color();
    let dt_c = if opt(Opt::ClockColor) == 1 { mix(pal().dim, pal().accent, 0.45) } else { mix(pal().dim, pal().text, 0.35) };
    let align_f = match opt(Opt::ClockAlign) { 1 => DT_RIGHT, 2 => DT_LEFT, _ => DT_CENTER };
    let pad = sc(clock_pad_px()).min((cb.right - cb.left) / 4);
    let inner = RECT { left: cb.left + pad, right: cb.right - pad, ..cb };
    let gap = match opt(Opt::ClockGap) { 1 => -sc(2), 2 => sc(2), _ => 0 };
    if dt.is_empty() {
        SelectObject(dc, f_tm);
        text(dc, &tm, inner, clk_c, align_f);
    } else {
        let bh = cb.bottom - cb.top;
        let split = cb.top + ((bh * 55) / 100);
        SelectObject(dc, f_tm);
        text(dc, &tm, RECT { top: cb.top, bottom: (split - gap).max(cb.top + 1), ..inner }, clk_c, align_f);
        SelectObject(dc, f_dt);
        text(dc, &dt, RECT { top: (split - sc(2) + gap).min(cb.bottom - 1), bottom: cb.bottom, ..inner }, dt_c, align_f);
    }
    }

    IN_BAR_PAINT.set(false);
    if style().glass() {
        liquid::present(hwnd, dc, bits, cr.right, h);
    } else if sw_acrylic {
        BitBlt(wdc, 0, 0, cr.right, h, dc, 0, 0, SRCCOPY);
    } else {
        present(hwnd, wdc, dc, bits, &bg, cr, alpha);
    }
    screentone::sync_bar_skirt(hwnd);
    graph_edge::sync_bar_crest(hwnd);
    SelectObject(dc, of);
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    if BUSY.get() {
        SetTimer(hwnd, 4, 8, None); // next animation frame (~120 fps with timeBeginPeriod(1))
    } else {
        KillTimer(hwnd, 4);
    }
    // the charging bars move: a repaint per step, only while charging
    let (pct, ac) = BAT.get();
    if ac && CHARGING.load(Relaxed) && (0..100).contains(&pct) {
        SetTimer(hwnd, 9, CHARGE_STEP_MS as u32, None);
    } else {
        KillTimer(hwnd, 9);
    }
    EndPaint(hwnd, &ps);
}

/// The Windows logo of the Start button: four `t`-px tiles around (`cx`, `mid`), lit from the top left. Every bar draws
/// it this way, so it follows the Icons size on each monitor alike.
pub(super) unsafe fn start_logo(dc: HDC, cx: i32, mid: i32, t: i32) {
    let g = sc(1).max(1);
    let tint = [mix(pal().accent, pal().text, 0.35), mix(pal().accent, pal().text, 0.15), mix(pal().accent, pal().text, 0.15), pal().accent];
    for (k, (dx, dy)) in [(-1, -1), (0, -1), (-1, 0), (0, 0)].into_iter().enumerate() {
        let (px, py) = (cx + if dx < 0 { -t - g } else { g }, mid + if dy < 0 { -t - g } else { g });
        unsafe { fill(dc, RECT { left: px, top: py, right: px + t, bottom: py + t }, tint[k], sc(3)) };
    }
}

#[cfg(test)]
mod tests {
    use super::replace_dc_bitmap;
    use std::ptr::null_mut;
    use windows_sys::Win32::Graphics::Gdi::{CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetCurrentObject, GetDC, OBJ_BITMAP, ReleaseDC, SelectObject};

    #[test]
    fn replacing_cached_bg_bitmap_swaps_safely_and_keeps_old_on_null() {
        unsafe {
            let scr = GetDC(null_mut());
            let dc = CreateCompatibleDC(scr);
            let first = CreateCompatibleBitmap(scr, 16, 16);
            let second = CreateCompatibleBitmap(scr, 32, 16);
            ReleaseDC(null_mut(), scr);
            assert!(!dc.is_null() && !first.is_null() && !second.is_null());

            let stock = SelectObject(dc, first);
            assert_eq!(replace_dc_bitmap(dc, first, null_mut()), first);
            assert_eq!(GetCurrentObject(dc, OBJ_BITMAP as u32), first);

            let active = replace_dc_bitmap(dc, first, second);
            assert_eq!(active, second);
            assert_eq!(GetCurrentObject(dc, OBJ_BITMAP as u32), second);

            SelectObject(dc, stock);
            DeleteObject(second);
            DeleteDC(dc);
        }
    }
}
