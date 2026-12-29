//! topbar: window cards with live DWM previews: the Alt+Tab grid and the previews above an app button (#92).
//! (split out of main.rs; shares its items through `super::*`)
use super::*;
use windows_sys::Win32::{
    Foundation::SIZE,
    Graphics::Dwm::{DWM_THUMBNAIL_PROPERTIES, DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE, DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail, DwmUpdateThumbnailProperties},
};

/// Card size and spacing before scaling (sc()).
pub(crate) const CARD_W: i32 = 220;
pub(crate) const CARD_H: i32 = 160;
pub(crate) const GAP: i32 = 10;
const TITLE: i32 = 28;
const MEDIA_H: i32 = 34; // bottom transport strip for media-playing apps (#572)
const PV_MEDIA_REFRESH: u32 = WM_APP + 52; // background SMTC read finished while preview is open

/// `n` cards of `cw` x `ch` in rows that fit `aw` x `ah`: the rows are balanced, a short last row is centered, and the
/// cards shrink (down to a third) when there are too many. Returns the card rects from (0,0) and the total width / height.
pub(crate) fn grid(n: usize, aw: i32, ah: i32, cw: i32, ch: i32, gap: i32) -> (Vec<RECT>, i32, i32) {
    if n == 0 {
        return (vec![], 0, 0);
    }
    let mut s = 1.0f32;
    let (w, h, rows, cols) = loop {
        let (w, h) = ((cw as f32 * s) as i32, (ch as f32 * s) as i32);
        let fit = ((aw + gap) / (w + gap)).max(1) as usize;
        let rows = n.div_ceil(fit);
        if rows as i32 * (h + gap) - gap <= ah || s < 0.35 {
            break (w, h, rows, n.div_ceil(rows));
        }
        s *= 0.9;
    };
    let (tw, th) = (cols as i32 * (w + gap) - gap, rows as i32 * (h + gap) - gap);
    let mut out = Vec::with_capacity(n);
    for r in 0..rows {
        let count = cols.min(n - r * cols);
        let x0 = (tw - (count as i32 * (w + gap) - gap)) / 2;
        for c in 0..count {
            let (x, y) = (x0 + c as i32 * (w + gap), r as i32 * (h + gap));
            out.push(RECT { left: x, top: y, right: x + w, bottom: y + h });
        }
    }
    (out, tw, th)
}

/// The little × in a card's top right corner.
pub(crate) fn close_rect(r: &RECT) -> RECT {
    let s = sc(TITLE) - sc(8);
    RECT { left: r.right - s - sc(4), top: r.top + sc(4), right: r.right - sc(4), bottom: r.top + sc(4) + s }
}

/// Compact Previous / Next workspace buttons positioned immediately left of the card's × button.
pub(crate) fn move_rects(r: &RECT) -> [RECT; 2] {
    let c = close_rect(r);
    let s = c.bottom - c.top;
    let gap = sc(2);
    let next = RECT { left: c.left - gap - s, top: c.top, right: c.left - gap, bottom: c.bottom };
    let prev = RECT { left: next.left - gap - s, top: c.top, right: next.left - gap, bottom: c.bottom };
    [prev, next]
}

pub(crate) const DESK_BAR_H: i32 = 76;
/// Transparent outer bleed apron around `SWWND` so metaball blobs and dissolving screentone dots
/// can spill freely outside the switcher panel edges without clipping.
pub(crate) const SW_BLEED: i32 = 88;

fn desk_pill_w(d: &vdesk::DeskInfo) -> i32 {
    let chars = d.name.chars().count().clamp(3, 18) as i32;
    sc(46 + chars * 7).clamp(sc(118), sc(188))
}

pub(crate) fn desk_bar_min_width(desks: &[vdesk::DeskInfo]) -> i32 {
    let pills: i32 = desks.iter().map(|d| desk_pill_w(d) + sc(10)).sum();
    pills + sc(64) + sc(28)
}

/// Lays out spacious desktop drop-zone cards + a `+` tile centered across the bottom strip (`y0..y0+bar_h`).
pub(crate) fn desk_bar_layout(desks: &[vdesk::DeskInfo], total_w: i32, y0: i32, bar_h: i32) -> (Vec<RECT>, RECT) {
    let card_h = sc(50);
    let py = y0 + (bar_h - card_h) / 2;
    let pb = py + card_h;
    let gap = sc(10);
    let add_w = sc(52);
    let pills_w: i32 = desks.iter().map(|d| desk_pill_w(d) + gap).sum();
    let group_w = pills_w + add_w;
    let mut x = ((total_w - group_w) / 2).max(sc(14));
    let mut out = Vec::with_capacity(desks.len());
    for d in desks {
        let w = desk_pill_w(d);
        out.push(RECT { left: x, top: py, right: x + w, bottom: pb });
        x += w + gap;
    }
    let plus = RECT { left: x, top: py, right: x + add_w, bottom: pb };
    (out, plus)
}

/// The pointer is on the close box of card `c`.
unsafe fn close_hot(host: HWND, c: &RECT) -> bool {
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    windows_sys::Win32::Graphics::Gdi::ScreenToClient(host, &mut pt);
    let x = close_rect(c);
    pt.x >= x.left && pt.x < x.right && pt.y >= x.top && pt.y < x.bottom
}

/// Where the preview goes inside a card: under the title row (and above the media strip when present).
fn preview_area_with(r: &RECT, media: bool) -> RECT {
    let bottom_pad = sc(8) + if media { sc(MEDIA_H) } else { 0 };
    RECT { left: r.left + sc(8), top: r.top + sc(TITLE), right: r.right - sc(8), bottom: r.bottom - bottom_pad }
}

/// Previous / Play-Pause / Next button rects in the bottom `MEDIA_H` strip of card `r`.
fn media_rects(r: &RECT) -> [RECT; 3] {
    let mh = sc(MEDIA_H);
    let cy = r.bottom - mh / 2;
    let cx = (r.left + r.right) / 2;
    let bh = sc(24);
    let bw = sc(30);
    let mid_w = sc(34);
    let step = sc(40);
    let mk = |x: i32, w: i32| RECT { left: x - w / 2, top: cy - bh / 2, right: x - w / 2 + w, bottom: cy - bh / 2 + bh };
    [mk(cx - step, bw), mk(cx, mid_w), mk(cx + step, bw)]
}

fn media_hit(r: &RECT, x: i32, y: i32) -> Option<u8> {
    media_rects(r).iter().position(|b| x >= b.left && x < b.right && y >= b.top && y < b.bottom).map(|i| i as u8)
}

pub(crate) fn card_at(rects: &[RECT], x: i32, y: i32) -> Option<usize> {
    rects.iter().position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
}

thread_local! {
    // Each popup owns copies of its icons until it is relaid out or closed.
    static CARD_ICONS: RefCell<HashMap<usize, Vec<HICON>>> = RefCell::new(HashMap::new());
}

unsafe fn load_card_icon(w: HWND) -> HICON {
    // A window that names its own icon (the tools of wintools share one exe) keeps it, as the bar button does.
    let res = win_relaunch_icon(w);
    if !res.is_empty() {
        let ic = relaunch_icon(&res, sc(48));
        if !ic.is_null() { return ic; }
    }
    let exe = exe_of(w);
    if is_app_frame(&exe) {
        let ic = store_icon_at(w, &win_aumid(w), sc(48));
        if !ic.is_null() { return ic; }
    }
    // Generic hosts represent many unrelated applications; preserve the window's icon.
    let shell_icon = if exe.is_empty() || is_host(&exe) { null_mut() } else { item_icon(&exe, sc(48)) };
    if !shell_icon.is_null() { return shell_icon; }
    let window_icon = icon_of(w);
    if window_icon.is_null() { null_mut() } else { CopyIcon(window_icon) }
}

pub(crate) struct Thumbnail {
    id: isize,
    destination: RECT,
}

fn fit_thumbnail(area: RECT, src: SIZE) -> Option<RECT> {
    let (w, h) = (area.right - area.left, area.bottom - area.top);
    if w <= 0 || h <= 0 || src.cx <= 0 || src.cy <= 0 { return None; }
    let k = (w as f32 / src.cx as f32).min(h as f32 / src.cy as f32).min(1.0);
    let (dw, dh) = (((src.cx as f32 * k) as i32).max(1), ((src.cy as f32 * k) as i32).max(1));
    let (x, y) = (area.left + (w - dw) / 2, area.top + (h - dh) / 2);
    Some(RECT { left: x, top: y, right: x + dw, bottom: y + dh })
}

/// DWM may draw a live or retained frame over a card. A successful registration alone does not mean a frame exists.
pub(crate) unsafe fn register(host: HWND, wins: &[HWND], rects: &[RECT]) -> Vec<Option<Thumbnail>> {
    register_cards(host, wins, rects, &[])
}

unsafe fn register_cards(host: HWND, wins: &[HWND], rects: &[RECT], media: &[bool]) -> Vec<Option<Thumbnail>> {
    let icons = wins.iter().map(|&w| load_card_icon(w)).collect();
    if let Some(old) = CARD_ICONS.with_borrow_mut(|all| all.insert(host as usize, icons)) {
        for icon in old { if !icon.is_null() { DestroyIcon(icon); } }
    }
    wins.iter().zip(rects).enumerate().map(|(k, (&w, r))| {
        let mut affinity = WDA_NONE;
        if GetWindowDisplayAffinity(w, &mut affinity) != 0 && affinity != WDA_NONE { return None; }
        let mut id = 0isize;
        if DwmRegisterThumbnail(host, w, &mut id) != 0 { return None; }
        let mut src = SIZE { cx: 0, cy: 0 };
        let destination = (DwmQueryThumbnailSourceSize(id, &mut src) >= 0).then(|| fit_thumbnail(preview_area_with(r, media.get(k).copied().unwrap_or(false)), src)).flatten();
        let Some(destination) = destination else {
            DwmUnregisterThumbnail(id);
            return None;
        };
        let p = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: destination,
            rcSource: zeroed(),
            opacity: 255,
            fVisible: 1,
            fSourceClientAreaOnly: 0,
        };
        if DwmUpdateThumbnailProperties(id, &p) < 0 {
            DwmUnregisterThumbnail(id);
            None
        } else {
            Some(Thumbnail { id, destination })
        }
    }).collect()
}

pub(crate) unsafe fn unregister(host: HWND, ids: &mut Vec<Option<Thumbnail>>) {
    if let Some(icons) = CARD_ICONS.with_borrow_mut(|all| all.remove(&(host as usize))) {
        for icon in icons { if !icon.is_null() { DestroyIcon(icon); } }
    }
    ids.drain(..).flatten().for_each(|thumb| {
        DwmUnregisterThumbnail(thumb.id);
    });
}

/// Paints the cards (background, title row with icon and close box, big icon where DWM shows no preview) of `host`.
/// `sel` gets the accent ring; a separately hovered Alt+Tab card also shows its close box.
pub(crate) unsafe fn paint(host: HWND, wins: &[HWND], rects: &[RECT], ids: &[Option<Thumbnail>], sel: Option<usize>, hover: Option<usize>) {
    paint_cards(host, wins, rects, ids, sel, hover, &[], None, None);
}

pub(crate) struct DeskBar<'a> {
    pub(crate) desks: &'a [vdesk::DeskInfo],
    pub(crate) rects: &'a [RECT],
    pub(crate) new_rect: Option<RECT>,
    pub(crate) hover: Option<usize>,
    pub(crate) new_hover: bool,
    pub(crate) status: Option<&'a str>,
    /// Active drag visual state `(card_idx, cursor_x, cursor_y, blob_t, card_dx, card_dy, show_blob)`.
    pub(crate) drag_anim: Option<(usize, f32, f32, f32, f32, f32, bool)>,
    /// True while the user is actively holding a dragged card (even if released card is easing home).
    pub(crate) dragging: bool,
    /// Upward drag-to-close progress (`0.0..=1.0`, armed at `1.0`).
    pub(crate) close_pull: f32,
}

/// Paints the WinRust Multitasking View (`SWWND`), applying `SwBackdrop`, `SwOpacity`, cached Acrylic/Blur pixels,
/// per-card workspace move arrows (`‹` `›`), and spacious drag-and-drop desktop zones at the bottom.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn paint_switcher(
    host: HWND,
    wins: &[HWND],
    rects: &[RECT],
    ids: &[Option<Thumbnail>],
    sel: Option<usize>,
    hover: Option<usize>,
    desks: &[vdesk::DeskInfo],
    desk_rects: &[RECT],
    new_desk_rect: Option<RECT>,
    desk_hover: Option<usize>,
    new_desk_hover: bool,
    status: Option<&str>,
    drag_anim: Option<(usize, f32, f32, f32, f32, f32, bool)>,
    dragging: bool,
    close_pull: f32,
) {
    let db = DeskBar { desks, rects: desk_rects, new_rect: new_desk_rect, hover: desk_hover, new_hover: new_desk_hover, status, drag_anim, dragging, close_pull };
    paint_cards(host, wins, rects, ids, sel, hover, &[], None, Some(&db));
}

type PlateCache = (i32, i32, u32, u32, u32, u32, u32, u32, u32, Vec<u32>);
thread_local! {
    /// Cached full-surface screentone overlay plate for the switcher so drag repaints do zero trig/sqrt work.
    static SW_PLATE_CACHE: RefCell<Option<PlateCache>> = const { RefCell::new(None) };
}

pub(crate) fn clear_switcher_plate_cache() {
    SW_PLATE_CACHE.set(None);
}

/// Draws a fast cached full-surface screentone background at `(dx, dy, w, h)` without recomputing dots every drag frame.
unsafe fn draw_cached_surface_screentone(mem: HDC, dx: i32, dy: i32, w: i32, h: i32, dpr: f32, bg: u32, text: u32, accent: u32, light: bool, strength: f32) {
    let Some(cfg) = winrust_common::screentone::config() else {
        SW_PLATE_CACHE.set(None);
        return;
    };
    if w <= 2 || h <= 2 {
        return;
    }
    let scale_k = (cfg.cell_px * dpr * 10.0).round() as u32;
    let alpha_k = (cfg.alpha * strength * 1000.0).round() as u32;
    let dot_c = winrust_common::screentone::theme_dot_color(bg, text, light);
    let key = (w, h, cfg.mode, scale_k, alpha_k, cfg.tint, bg, dot_c, accent);
    let cached = SW_PLATE_CACHE.with_borrow_mut(|slot| {
        let hit = slot.as_ref().is_some_and(|c| (c.0, c.1, c.2, c.3, c.4, c.5, c.6, c.7, c.8) == key);
        if !hit {
            let (wu, hu) = (w as usize, h as usize);
            let fill_px = 0xFF00_0000 | ((bg & 255) << 16) | (bg & 0xFF00) | ((bg >> 16) & 255);
            let mut px = vec![fill_px; wu * hu];
            winrust_common::screentone::apply_dib(&mut px, wu, hu, cfg, dpr, dot_c, accent, winrust_common::screentone::Shape::Surface, strength);
            *slot = Some((w, h, cfg.mode, scale_k, alpha_k, cfg.tint, bg, dot_c, accent, px));
        }
        slot.as_ref().map(|c| {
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
            SetDIBitsToDevice(mem, dx, dy, w as u32, h as u32, 0, 0, 0, h as u32, c.9.as_ptr() as _, &bi, DIB_RGB_COLORS) != 0
        })
    });
    let _ = cached;
}

thread_local! {
    static LAST_NUDGE: Cell<Option<(isize, i32, i32)>> = const { Cell::new(None) };
    static FIELD_GRID: RefCell<Vec<f32>> = const { RefCell::new(Vec::new()) };
    static THUMB_FONTS: RefCell<Option<(u64, HFONT, HFONT, HFONT)>> = const { RefCell::new(None) };
}

unsafe fn thumb_fonts() -> (HFONT, HFONT, HFONT) {
    let uf = ui_face();
    let gf = winrust_common::style::icon_face();
    let key = crate::paint::key_of((SCALE.get().to_bits(), uf, gf));
    THUMB_FONTS.with_borrow_mut(|slot| {
        if slot.as_ref().is_none_or(|c| c.0 != key) {
            if let Some((_, a, b, c)) = slot.take() {
                for h in [a, b, c] {
                    if !h.is_null() { DeleteObject(h); }
                }
            }
            let f = CreateFontW(-sc(12), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(uf).as_ptr());
            let fg = CreateFontW(-sc(13), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(gf).as_ptr());
            let f_sub = CreateFontW(-sc(10), 0, 0, 0, 400, 0, 0, 0, 1, 0, 0, 5, 0, wide(uf).as_ptr());
            *slot = Some((key, f, fg, f_sub));
        }
        let &(_, f, fg, f_sub) = slot.as_ref().unwrap();
        (f, fg, f_sub)
    })
}

pub(crate) fn clear_nudge_cache() {
    LAST_NUDGE.set(None);
}

/// Moves thumbnail `k`'s destination rect by `(dx, dy)` relative to its resting slot,
/// skipping redundant `DwmUpdateThumbnailProperties` calls when unchanged.
pub(crate) unsafe fn set_thumbnail_offset(ids: &[Option<Thumbnail>], k: usize, dx: i32, dy: i32) {
    let Some(Some(t)) = ids.get(k) else { return };
    if LAST_NUDGE.get() == Some((t.id, dx, dy)) {
        return;
    }
    let d = t.destination;
    let p = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY,
        rcDestination: RECT { left: d.left + dx, top: d.top + dy, right: d.right + dx, bottom: d.bottom + dy },
        rcSource: zeroed(),
        opacity: 255,
        fVisible: 1,
        fSourceClientAreaOnly: 0,
    };
    if DwmUpdateThumbnailProperties(t.id, &p) == 0 {
        LAST_NUDGE.set(Some((t.id, dx, dy)));
    }
}

/// Restores thumbnail `k` cleanly back to its resting slot.
pub(crate) unsafe fn reset_thumbnail_offset(ids: &[Option<Thumbnail>], k: usize) {
    set_thumbnail_offset(ids, k, 0, 0);
    LAST_NUDGE.set(None);
}

#[inline]
fn smoothstep_f(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn sd_round_box(px: f32, py: f32, hx: f32, hy: f32, rad: f32) -> f32 {
    let qx = px.abs() - hx + rad;
    let qy = py.abs() - hy + rad;
    let ex = qx.max(0.0);
    let ey = qy.max(0.0);
    (ex * ex + ey * ey).sqrt() + qx.max(qy).min(0.0) - rad
}

/// Computes how far the dragged window card nudges relative to the target desktop zone (or cursor).
/// When `GraphMultitask` is enabled, gently pushes the origin card away from the drag vector instead
/// of pulling it forward, matching the repulsive push-away blob animation.
pub(crate) fn drag_card_nudge_mode(card: &RECT, target_center: (i32, i32), over_desk: bool, push_away: bool) -> (i32, i32) {
    let cx = (card.left + card.right) as f32 * 0.5;
    let cy = (card.top + card.bottom) as f32 * 0.5;
    let dx = target_center.0 as f32 - cx;
    let dy = target_center.1 as f32 - cy;
    let dist = (dx * dx + dy * dy).sqrt();
    if dist < 4.0 {
        return (0, 0);
    }
    let max_pull = if over_desk { sc(38) as f32 } else { sc(24) as f32 };
    let mag = (dist * if over_desk { 0.14 } else { 0.09 }).min(max_pull);
    let sign = if push_away { -0.85 } else { 1.0 };
    ((dx / dist * mag * sign).round() as i32, (dy / dist * mag * sign).round() as i32)
}

pub(crate) fn drag_card_nudge(card: &RECT, target_center: (i32, i32), over_desk: bool) -> (i32, i32) {
    drag_card_nudge_mode(card, target_center, over_desk, opt(Opt::GraphMultitask) != 0)
}

#[inline]
fn metaball_field_fast(
    x: f32,
    y: f32,
    win_c: (f32, f32),
    win_half: (f32, f32),
    desk_c: (f32, f32),
    desk_half: (f32, f32),
    seg_dx: f32,
    seg_dy: f32,
    inv_seg_l2: f32,
    inv_falloff: f32,
    inv_bridge_r: f32,
    bridge_w: f32,
    rad: f32,
    time_s: f32,
) -> f32 {
    // Time-shifting organic domain warp (evaluated only on the 4x4 coarse grid for near-zero CPU cost).
    let wx = x
        + (y * 0.036 + x * 0.011 + time_s * 1.65).sin() * 9.0
        + (y * 0.019 - time_s * 1.10).cos() * 3.5;
    let wy = y
        + (x * 0.032 - y * 0.013 - time_s * 1.35).cos() * 9.0
        + (x * 0.017 + time_s * 0.95).sin() * 3.5;

    let d1 = sd_round_box(wx - win_c.0, wy - win_c.1, win_half.0, win_half.1, rad);
    let d2 = sd_round_box(wx - desk_c.0, wy - desk_c.1, desk_half.0, desk_half.1, rad);
    let t1 = (1.0 - (d1 * inv_falloff).max(0.0)).clamp(0.0, 1.0);
    let t2 = (1.0 - (d2 * inv_falloff).max(0.0)).clamp(0.0, 1.0);

    let gb = if bridge_w > 0.001 {
        let u = (((wx - win_c.0) * seg_dx + (wy - win_c.1) * seg_dy) * inv_seg_l2).clamp(0.0, 1.0);
        let px = win_c.0 + seg_dx * u - wx;
        let py = win_c.1 + seg_dy * u - wy;
        let d_seg = (px * px + py * py).sqrt();
        let tb = (1.0 - d_seg * inv_bridge_r).clamp(0.0, 1.0);
        bridge_w * tb * tb
    } else {
        0.0
    };

    t1 * t1 + t2 * t2 + gb
}

/// Repulsive push-away potential field for `Opt::GraphMultitask`:
/// the initial window blob is shifted away from the dragged cursor blob and smoothly carved/indented
/// on the side facing the cursor, returning `(origin_phi, cursor_phi)` so the origin blob visibly
/// recoils and parts as you drag the window toward another desktop.
#[inline]
pub(crate) fn metaball_push_field_fast(
    x: f32,
    y: f32,
    orig_c: (f32, f32),
    orig_half: (f32, f32),
    cursor_c: (f32, f32),
    cursor_half: (f32, f32),
    inv_falloff: f32,
    push_shift: f32,
    repel_strength: f32,
    rad: f32,
    time_s: f32,
) -> (f32, f32) {
    let wx = x
        + (y * 0.032 + x * 0.011 + time_s * 1.45).sin() * 8.0
        + (y * 0.017 - time_s * 0.95).cos() * 3.0;
    let wy = y
        + (x * 0.029 - y * 0.012 - time_s * 1.20).cos() * 8.0
        + (x * 0.015 + time_s * 0.85).sin() * 3.0;

    let pdx = orig_c.0 - cursor_c.0;
    let pdy = orig_c.1 - cursor_c.1;
    let plen = (pdx * pdx + pdy * pdy).sqrt().max(1.0);
    let shifted_c = (
        orig_c.0 + (pdx / plen) * push_shift,
        orig_c.1 + (pdy / plen) * push_shift,
    );

    let d_orig = sd_round_box(wx - shifted_c.0, wy - shifted_c.1, orig_half.0, orig_half.1, rad);
    let d_cur = sd_round_box(wx - cursor_c.0, wy - cursor_c.1, cursor_half.0, cursor_half.1, rad);

    let t_orig = (1.0 - (d_orig * inv_falloff).max(0.0)).clamp(0.0, 1.0);
    let t_cur = (1.0 - (d_cur * inv_falloff).max(0.0)).clamp(0.0, 1.0);

    // Push away / indent the origin blob wherever the cursor blob approaches it.
    let origin_phi = (t_orig * t_orig - repel_strength * t_cur * t_cur).max(0.0);
    let cursor_phi = t_cur * t_cur;
    (origin_phi, cursor_phi)
}

#[cfg(test)]
pub(crate) fn metaball_push_field(
    x: f32,
    y: f32,
    orig_c: (f32, f32),
    orig_half: (f32, f32),
    cursor_c: (f32, f32),
    cursor_half: (f32, f32),
    falloff: f32,
    rad: f32,
) -> (f32, f32) {
    metaball_push_field_fast(
        x, y, orig_c, orig_half, cursor_c, cursor_half,
        1.0 / falloff, 14.0, 0.78, rad, 0.0,
    )
}

/// Draws an organic liquid-ink blob outline with dissolving 45° Ben-Day halftone dots around the
/// multitasking plate into the transparent `SW_BLEED` apron (zero hard-edge clipping).
unsafe fn draw_switcher_blob_outline(
    frame: &mut preview_material::Frame,
    client_w: i32,
    client_h: i32,
    plate: RECT,
    bg_col: u32,
    text_col: u32,
    accent_col: u32,
    light: bool,
) {
    let dpr = sc(100) as f32 / 100.0;
    let cx = (plate.left + plate.right) as f32 * 0.5;
    let cy = (plate.top + plate.bottom) as f32 * 0.5;
    let hx = (plate.right - plate.left) as f32 * 0.5;
    let hy = (plate.bottom - plate.top) as f32 * 0.5;
    let rad = (sc(20) as f32).min(hx).min(hy);
    let band = (sc(40) as f32).max(16.0);
    let st_cfg = winrust_common::screentone::config();
    let use_st = st_cfg.is_some() && opt(Opt::GraphNoScreentone) == 0;
    let cell = st_cfg.map_or(7.0 * dpr, |c| (c.cell_px * dpr).clamp(3.0, 24.0));
    let inv_cell = 1.0 / cell;
    let cos45 = 0.707_106_77_f32;
    let dc = cos45 * inv_cell;
    let dot_edge = (0.78 * inv_cell).clamp(0.045, 0.16);
    let dot_col = winrust_common::screentone::theme_dot_color(bg_col, text_col, light);
    let (ar, ag, ab) = ((accent_col & 255) as f32, ((accent_col >> 8) & 255) as f32, ((accent_col >> 16) & 255) as f32);
    let (dr, dg, db) = ((dot_col & 255) as f32, ((dot_col >> 8) & 255) as f32, ((dot_col >> 16) & 255) as f32);
    let (br, bgc, bb) = ((bg_col & 255) as f32, ((bg_col >> 8) & 255) as f32, ((bg_col >> 16) & 255) as f32);
    let use_acc = st_cfg.is_none_or(|c| c.tint != 0);
    let (dot_r, dot_g, dot_b) = if use_acc { (ar, ag, ab) } else { (dr, dg, db) };

    let (color, mut mask) = frame.raw_bits_mut();
    let stride = client_w as usize * 4;
    let max_out = band * 1.15;
    let warp_amp = 10.5 * dpr * crate::graph_search::warp_amp();

    for y in 0..client_h {
        let fy = y as f32 + 0.5;
        let row = y as usize * stride;
        let mut rx = -fy * cos45 * inv_cell;
        let mut ry = fy * cos45 * inv_cell;
        let sy_w = (fy * 0.011).sin() * warp_amp;
        let cy_w = (fy * 0.017 + 1.4).cos() * (warp_amp * 0.42);
        for x in 0..client_w {
            let fx = x as f32 + 0.5;
            let crx = rx;
            let cry = ry;
            rx += dc;
            ry += dc;
            // Quick interior skip: only paint the organic rim and outer halftone apron.
            let inside_x = fx > plate.left as f32 + 8.0 && fx < plate.right as f32 - 8.0;
            let inside_y = fy > plate.top as f32 + 8.0 && fy < plate.bottom as f32 - 8.0;
            if inside_x && inside_y {
                continue;
            }
            let wx = fx - cx + sy_w + (fx * 0.0085).cos() * (warp_amp * 0.35);
            let wy = fy - cy + cy_w + (fx * 0.012 + 0.7).sin() * (warp_amp * 0.75);
            let d = sd_round_box(wx, wy, hx + 6.0 * dpr, hy + 6.0 * dpr, rad);
            if d > max_out || d < -10.0 * dpr {
                continue;
            }
            let (sr, sg, sb, sa) = if d <= 0.0 {
                let rim = smoothstep_f(-8.0 * dpr, 0.0, d);
                (
                    br * (1.0 - rim * 0.38) + ar * (rim * 0.38),
                    bgc * (1.0 - rim * 0.38) + ag * (rim * 0.38),
                    bb * (1.0 - rim * 0.38) + ab * (rim * 0.38),
                    0.92,
                )
            } else if d <= 5.0 * dpr {
                (
                    br * 0.45 + ar * 0.55,
                    bgc * 0.45 + ag * 0.55,
                    bb * 0.45 + ab * 0.55,
                    smoothstep_f(5.0 * dpr, 0.5 * dpr, d) * 0.90,
                )
            } else if use_st {
                let t = (1.0 - (d - 4.0 * dpr) / band).clamp(0.0, 1.0);
                if t <= 0.02 {
                    continue;
                }
                let r_dot = 0.68 * t.sqrt();
                let max_d = r_dot + dot_edge;
                let lx = crx - crx.floor() - 0.5;
                let ly = cry - cry.floor() - 0.5;
                let d2 = lx * lx + ly * ly;
                if d2 >= max_d * max_d {
                    continue;
                }
                let cov = smoothstep_f(max_d, r_dot - dot_edge, d2.sqrt());
                if cov <= 0.01 {
                    continue;
                }
                (dot_r, dot_g, dot_b, cov * 0.85 * t)
            } else {
                continue;
            };
            let off = row + x as usize * 4;
            if let Some(m) = mask.as_deref_mut() {
                let dst_a = m[off] as f32 * (1.0 / 255.0);
                let out_a = sa + dst_a * (1.0 - sa);
                if out_a <= 0.004 {
                    continue;
                }
                if dst_a <= 0.004 {
                    color[off] = sb.round().clamp(0.0, 255.0) as u8;
                    color[off + 1] = sg.round().clamp(0.0, 255.0) as u8;
                    color[off + 2] = sr.round().clamp(0.0, 255.0) as u8;
                } else {
                    let inv = 1.0 / out_a;
                    let kd = dst_a * (1.0 - sa) * inv;
                    let ks = sa * inv;
                    color[off] = (color[off] as f32 * kd + sb * ks).round().clamp(0.0, 255.0) as u8;
                    color[off + 1] = (color[off + 1] as f32 * kd + sg * ks).round().clamp(0.0, 255.0) as u8;
                    color[off + 2] = (color[off + 2] as f32 * kd + sr * ks).round().clamp(0.0, 255.0) as u8;
                }
                m[off] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// Push-away drag renderer for `Opt::GraphMultitask`: draws the origin window blob being shoved
/// away / indented by the cursor blob, with dissolving 45° Ben-Day dots around both contours.
unsafe fn draw_metaball_push_away(
    frame: &mut preview_material::Frame,
    client_w: i32,
    client_h: i32,
    orig_r: RECT,
    cursor_r: RECT,
    falloff: f32,
    bg_col: u32,
    text_col: u32,
    accent_col: u32,
    light: bool,
) {
    let pad = (falloff * 1.25).ceil() as i32;
    let left = orig_r.left.min(cursor_r.left).saturating_sub(pad).max(0);
    let top = orig_r.top.min(cursor_r.top).saturating_sub(pad).max(0);
    let right = (orig_r.right.max(cursor_r.right) + pad).min(client_w);
    let bottom = (orig_r.bottom.max(cursor_r.bottom) + pad).min(client_h);
    let (bw, bh) = (right - left, bottom - top);
    if bw <= 2 || bh <= 2 {
        return;
    }

    let orig_c = ((orig_r.left + orig_r.right) as f32 * 0.5, (orig_r.top + orig_r.bottom) as f32 * 0.5);
    let orig_half = ((orig_r.right - orig_r.left) as f32 * 0.5 + sc(6) as f32, (orig_r.bottom - orig_r.top) as f32 * 0.5 + sc(6) as f32);
    let cursor_c = ((cursor_r.left + cursor_r.right) as f32 * 0.5, (cursor_r.top + cursor_r.bottom) as f32 * 0.5);
    let cursor_half = ((cursor_r.right - cursor_r.left) as f32 * 0.5 + sc(4) as f32, (cursor_r.bottom - cursor_r.top) as f32 * 0.5 + sc(4) as f32);
    let rad = sc(16) as f32;
    let inv_falloff = 1.0 / falloff;
    let dist = ((orig_c.0 - cursor_c.0).powi(2) + (orig_c.1 - cursor_c.1).powi(2)).sqrt();
    let prox = (1.0 - dist / (falloff * 5.2)).clamp(0.0, 1.0);
    let push_shift = sc(18) as f32 * (0.35 + 0.65 * prox);
    let repel = 0.62 + 0.34 * prox;

    static PUSH_EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let time_s = PUSH_EPOCH.get_or_init(std::time::Instant::now).elapsed().as_secs_f32();
    const STEP: usize = 4;
    let gw = (bw as usize + STEP - 1) / STEP + 1;
    let gh = (bh as usize + STEP - 1) / STEP + 1;

    let dpr = sc(100) as f32 / 100.0;
    let st_cfg = winrust_common::screentone::config();
    let use_st = st_cfg.is_some() && opt(Opt::GraphNoScreentone) == 0;
    let cell = st_cfg.map_or(6.0 * dpr, |c| (c.cell_px * dpr).clamp(3.0, 24.0));
    let inv_cell = 1.0 / cell;
    let cos45 = 0.707_106_77_f32;
    let dc = cos45 * inv_cell;
    let dot_edge = (0.78 * inv_cell).clamp(0.045, 0.16);
    let dot_col = winrust_common::screentone::theme_dot_color(bg_col, text_col, light);
    let (ar, ag, ab) = ((accent_col & 255) as f32, ((accent_col >> 8) & 255) as f32, ((accent_col >> 16) & 255) as f32);
    let (dr, dg, db) = ((dot_col & 255) as f32, ((dot_col >> 8) & 255) as f32, ((dot_col >> 16) & 255) as f32);
    let (br, bgc, bb) = ((bg_col & 255) as f32, ((bg_col >> 8) & 255) as f32, ((bg_col >> 16) & 255) as f32);
    let (dot_r, dot_g, dot_b) = if st_cfg.is_none_or(|c| c.tint != 0) { (ar, ag, ab) } else { (dr, dg, db) };

    let mut og = vec![0.0f32; gw * gh];
    let mut cg = vec![0.0f32; gw * gh];
    for gy in 0..gh {
        let fy = (top + (gy * STEP) as i32) as f32;
        let row = gy * gw;
        for gx in 0..gw {
            let fx = (left + (gx * STEP) as i32) as f32;
            let (po, pc) = metaball_push_field_fast(
                fx, fy, orig_c, orig_half, cursor_c, cursor_half,
                inv_falloff, push_shift, repel, rad, time_s,
            );
            og[row + gx] = po;
            cg[row + gx] = pc;
        }
    }

    let thresh_outer = if use_st { 0.24_f32 } else { 0.45_f32 };
    let thresh_core = 0.58_f32;
    let inv_band = 1.0 / (thresh_core - thresh_outer);
    let inv_step = 1.0 / STEP as f32;
    let (color, mut mask) = frame.raw_bits_mut();
    let stride = client_w as usize * 4;

    for ly in 0..bh as usize {
        let gy = ly / STEP;
        let ty = (ly - gy * STEP) as f32 * inv_step;
        let grow0 = gy * gw;
        let grow1 = grow0 + gw;
        let fy = (top + ly as i32) as f32;
        let mut rx = (left as f32 * cos45 - fy * cos45) * inv_cell;
        let mut ry = (left as f32 * cos45 + fy * cos45) * inv_cell;
        let prow = (top + ly as i32) as usize * stride + left as usize * 4;
        for lx in 0..bw as usize {
            let gx = lx / STEP;
            let tx = (lx - gx * STEP) as f32 * inv_step;
            let o0 = og[grow0 + gx] + (og[grow0 + gx + 1] - og[grow0 + gx]) * tx;
            let o1 = og[grow1 + gx] + (og[grow1 + gx + 1] - og[grow1 + gx]) * tx;
            let po = o0 + (o1 - o0) * ty;
            let c0 = cg[grow0 + gx] + (cg[grow0 + gx + 1] - cg[grow0 + gx]) * tx;
            let c1 = cg[grow1 + gx] + (cg[grow1 + gx + 1] - cg[grow1 + gx]) * tx;
            let pc = c0 + (c1 - c0) * ty;
            let crx = rx;
            let cry = ry;
            rx += dc;
            ry += dc;
            let phi = po.max(pc);
            if phi <= thresh_outer {
                continue;
            }
            let is_cursor = pc >= po;
            let (fr, fg, fb) = if is_cursor {
                (br * 0.42 + ar * 0.58, bgc * 0.42 + ag * 0.58, bb * 0.42 + ab * 0.58)
            } else {
                (br * 0.72 + ar * 0.28, bgc * 0.72 + ag * 0.28, bb * 0.72 + ab * 0.28)
            };
            let (sr, sg, sb, sa) = if use_st {
                if phi >= thresh_core {
                    (fr, fg, fb, 0.90)
                } else {
                    let t = ((phi - thresh_outer) * inv_band).clamp(0.0, 1.0);
                    let r_dot = 0.72 * t.sqrt();
                    let max_d = r_dot + dot_edge;
                    let cx_d = crx - crx.floor() - 0.5;
                    let cy_d = cry - cry.floor() - 0.5;
                    let d2 = cx_d * cx_d + cy_d * cy_d;
                    if d2 >= max_d * max_d {
                        continue;
                    }
                    let cov = smoothstep_f(max_d, r_dot - dot_edge, d2.sqrt());
                    if cov <= 0.008 {
                        continue;
                    }
                    (dot_r, dot_g, dot_b, cov * 0.90)
                }
            } else {
                let cov = smoothstep_f(0.46, 0.52, phi);
                if cov <= 0.008 {
                    continue;
                }
                (fr, fg, fb, cov * 0.90)
            };
            let off = prow + lx * 4;
            if let Some(m) = mask.as_deref_mut() {
                let dst_a = m[off] as f32 * (1.0 / 255.0);
                let out_a = sa + dst_a * (1.0 - sa);
                if out_a <= 0.004 {
                    continue;
                }
                if dst_a <= 0.004 {
                    color[off] = sb.round().clamp(0.0, 255.0) as u8;
                    color[off + 1] = sg.round().clamp(0.0, 255.0) as u8;
                    color[off + 2] = sr.round().clamp(0.0, 255.0) as u8;
                } else {
                    let inv = 1.0 / out_a;
                    let kd = dst_a * (1.0 - sa) * inv;
                    let ks = sa * inv;
                    color[off] = (color[off] as f32 * kd + sb * ks).round().clamp(0.0, 255.0) as u8;
                    color[off + 1] = (color[off + 1] as f32 * kd + sg * ks).round().clamp(0.0, 255.0) as u8;
                    color[off + 2] = (color[off + 2] as f32 * kd + sr * ks).round().clamp(0.0, 255.0) as u8;
                }
                m[off] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

#[cfg(test)]
#[inline]
pub(crate) fn metaball_field(
    x: f32,
    y: f32,
    win_c: (f32, f32),
    win_half: (f32, f32),
    desk_c: (f32, f32),
    desk_half: (f32, f32),
    falloff: f32,
    rad: f32,
) -> f32 {
    let seg_dx = desk_c.0 - win_c.0;
    let seg_dy = desk_c.1 - win_c.1;
    let l2 = seg_dx * seg_dx + seg_dy * seg_dy;
    let seg_len = l2.sqrt();
    let max_bridge = falloff * 7.5;
    let prox = (1.0 - seg_len / max_bridge).clamp(0.0, 1.0);
    let bridge_r = falloff * (0.48 + 0.34 * prox);
    let inv_seg_l2 = if l2 > 1e-4 { 1.0 / l2 } else { 0.0 };
    metaball_field_fast(
        x, y, win_c, win_half, desk_c, desk_half,
        seg_dx, seg_dy, inv_seg_l2, 1.0 / falloff, 1.0 / bridge_r, prox * 0.68, rad, 0.0,
    )
}

/// Fast borderless metaball compositor writing directly into `preview_material::Frame`'s BGRA +
/// coverage buffers (zero extra DIB allocations or BitBlt copies). Evaluates the potential field
/// on a 4×4 coarse grid with bilinear interpolation (~16× faster than per-pixel). When global
/// screentone is enabled, the blob dissolves outward through shrinking 45° Ben-Day dots straight
/// into the transparent bleed apron outside the switcher window; otherwise it draws a crisp
/// hard-edged organic shape with no outline border.
/// Smoothly interpolates the cursor metaball blob between resting (`blob_t = 0.0`) and
/// expanded desktop-hover merge size (`blob_t = 1.0`), anchored directly under `(ex, ey)`.
pub(crate) fn metaball_cursor_rect_blend(ex: f32, ey: f32, blob_t: f32) -> (RECT, f32) {
    let t = blob_t.clamp(0.0, 1.0);
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    let hw = lerp(sc(44) as f32, sc(76) as f32).round() as i32;
    let hh = lerp(sc(24) as f32, sc(48) as f32).round() as i32;
    let falloff = lerp(sc(58) as f32, sc(118) as f32);
    let cx = ex.round() as i32;
    let cy = ey.round() as i32;
    (RECT { left: cx - hw, top: cy - hh, right: cx + hw, bottom: cy + hh }, falloff)
}

/// Keeps the second metaball blob anchored directly under the cursor `(ex, ey)`.
/// When hovering over a desktop drop zone (`over_desk`), expands its radius and falloff enough
/// to swell and merge organically with the dragged window blob.
#[cfg(test)]
pub(crate) fn metaball_cursor_rect(ex: i32, ey: i32, over_desk: bool) -> (RECT, f32) {
    metaball_cursor_rect_blend(ex as f32, ey as f32, if over_desk { 1.0 } else { 0.0 })
}

unsafe fn draw_metaball_bridge(
    frame: &mut preview_material::Frame,
    client_w: i32,
    client_h: i32,
    win_r: RECT,
    desk_r: RECT,
    falloff: f32,
    bg_col: u32,
    text_col: u32,
    accent_col: u32,
    light: bool,
) {
    let pad = (falloff * 1.15).ceil() as i32;
    let left = win_r.left.min(desk_r.left).saturating_sub(pad).max(0);
    let top = win_r.top.min(desk_r.top).saturating_sub(pad).max(0);
    let right = (win_r.right.max(desk_r.right) + pad).min(client_w);
    let bottom = (win_r.bottom.max(desk_r.bottom) + pad).min(client_h);
    let (bw, bh) = (right - left, bottom - top);
    if bw <= 2 || bh <= 2 {
        return;
    }

    let win_c = ((win_r.left + win_r.right) as f32 * 0.5, (win_r.top + win_r.bottom) as f32 * 0.5);
    let win_half = ((win_r.right - win_r.left) as f32 * 0.5 + sc(6) as f32, (win_r.bottom - win_r.top) as f32 * 0.5 + sc(6) as f32);
    let desk_c = ((desk_r.left + desk_r.right) as f32 * 0.5, (desk_r.top + desk_r.bottom) as f32 * 0.5);
    let desk_half = ((desk_r.right - desk_r.left) as f32 * 0.5 + sc(6) as f32, (desk_r.bottom - desk_r.top) as f32 * 0.5 + sc(6) as f32);
    let rad = sc(16) as f32;

    let seg_dx = desk_c.0 - win_c.0;
    let seg_dy = desk_c.1 - win_c.1;
    let l2 = seg_dx * seg_dx + seg_dy * seg_dy;
    let seg_len = l2.sqrt();
    let max_bridge = falloff * 7.5;
    let prox = (1.0 - seg_len / max_bridge).clamp(0.0, 1.0);
    let bridge_r = falloff * (0.48 + 0.34 * prox);
    let inv_seg_l2 = if l2 > 1e-4 { 1.0 / l2 } else { 0.0 };
    let inv_falloff = 1.0 / falloff;
    let inv_bridge_r = 1.0 / bridge_r;
    let bridge_w = prox * 0.68;

    static DRAG_EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let time_s = DRAG_EPOCH.get_or_init(std::time::Instant::now).elapsed().as_secs_f32();
    const STEP: usize = 4;
    let gw = (bw as usize + STEP - 1) / STEP + 1;
    let gh = (bh as usize + STEP - 1) / STEP + 1;

    FIELD_GRID.with_borrow_mut(|grid| {
        let need = gw * gh;
        if grid.len() < need {
            grid.resize(need, 0.0);
        }
        for gy in 0..gh {
            let fy = (top + (gy * STEP) as i32) as f32;
            let row = gy * gw;
            for gx in 0..gw {
                let fx = (left + (gx * STEP) as i32) as f32;
                grid[row + gx] = metaball_field_fast(
                    fx, fy, win_c, win_half, desk_c, desk_half,
                    seg_dx, seg_dy, inv_seg_l2, inv_falloff, inv_bridge_r, bridge_w, rad, time_s,
                );
            }
        }

        let dpr = sc(100) as f32 / 100.0;
        let st_cfg = winrust_common::screentone::config();
        let use_st = st_cfg.is_some();
        let cell = st_cfg.map_or(6.0, |c| (c.cell_px * dpr).clamp(3.0, 24.0));
        let inv_cell = 1.0 / cell;
        let cos45 = 0.707_106_77_f32;
        let dc = cos45 * inv_cell;
        let dot_edge = (0.78 * inv_cell).clamp(0.045, 0.16);
        let st_tint = st_cfg.map_or(1, |c| c.tint);
        let dot_col = winrust_common::screentone::theme_dot_color(bg_col, text_col, light);

        // Windows COLORREF is 0x00BBGGRR.
        let (ar, ag, ab) = ((accent_col & 255) as f32, ((accent_col >> 8) & 255) as f32, ((accent_col >> 16) & 255) as f32);
        let (dr, dg, db) = ((dot_col & 255) as f32, ((dot_col >> 8) & 255) as f32, ((dot_col >> 16) & 255) as f32);
        let (br, bgc, bb) = ((bg_col & 255) as f32, ((bg_col >> 8) & 255) as f32, ((bg_col >> 16) & 255) as f32);
        let fill_k = 0.36_f32;
        let (fr, fg, fb) = (
            br * (1.0 - fill_k) + ar * fill_k,
            bgc * (1.0 - fill_k) + ag * fill_k,
            bb * (1.0 - fill_k) + ab * fill_k,
        );
        let (dot_r, dot_g, dot_b) = match st_tint {
            0 => (dr, dg, db),
            _ => (ar, ag, ab),
        };

        let thresh_outer = if use_st { 0.30_f32 } else { 0.468_f32 };
        let thresh_core = 0.62_f32;
        let inv_band = 1.0 / (thresh_core - thresh_outer);
        let aa = 0.032_f32;

        let (color, mut mask) = frame.raw_bits_mut();
        let stride = client_w as usize * 4;
        let inv_step = 1.0 / STEP as f32;

        for ly in 0..bh as usize {
            let gy = ly / STEP;
            let ty = (ly - gy * STEP) as f32 * inv_step;
            let grow0 = gy * gw;
            let grow1 = grow0 + gw;
            let fy = (top + ly as i32) as f32;
            let mut rx = (left as f32 * cos45 - fy * cos45) * inv_cell;
            let mut ry = (left as f32 * cos45 + fy * cos45) * inv_cell;
            let prow = (top + ly as i32) as usize * stride + left as usize * 4;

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

                if phi <= thresh_outer {
                    continue;
                }

                let (src_r, src_g, src_b, src_a) = if use_st {
                    if phi >= thresh_core {
                        (fr, fg, fb, 0.94_f32)
                    } else {
                        let t = ((phi - thresh_outer) * inv_band).clamp(0.0, 1.0);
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
                        if cov <= 0.008 {
                            continue;
                        }
                        (dot_r, dot_g, dot_b, cov * 0.92)
                    }
                } else {
                    let cov = smoothstep_f(0.50 - aa, 0.50 + aa, phi);
                    if cov <= 0.008 {
                        continue;
                    }
                    (fr, fg, fb, cov * 0.94)
                };

                let off = prow + lx * 4;
                if let Some(m) = mask.as_deref_mut() {
                    let dst_a = m[off] as f32 * (1.0 / 255.0);
                    let out_a = src_a + dst_a * (1.0 - src_a);
                    if out_a <= 0.004 {
                        continue;
                    }
                    if dst_a <= 0.004 {
                        // Transparent bleed apron: write un-premultiplied color + alpha; Frame::present() premultiplies.
                        color[off] = src_b.round().clamp(0.0, 255.0) as u8;
                        color[off + 1] = src_g.round().clamp(0.0, 255.0) as u8;
                        color[off + 2] = src_r.round().clamp(0.0, 255.0) as u8;
                        m[off] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
                    } else {
                        let inv_out = 1.0 / out_a;
                        let k_dst = dst_a * (1.0 - src_a) * inv_out;
                        let k_src = src_a * inv_out;
                        color[off] = (color[off] as f32 * k_dst + src_b * k_src).round().clamp(0.0, 255.0) as u8;
                        color[off + 1] = (color[off + 1] as f32 * k_dst + src_g * k_src).round().clamp(0.0, 255.0) as u8;
                        color[off + 2] = (color[off + 2] as f32 * k_dst + src_r * k_src).round().clamp(0.0, 255.0) as u8;
                        m[off] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
                    }
                } else {
                    let ic = 1.0 - src_a;
                    color[off] = (color[off] as f32 * ic + src_b * src_a).round().clamp(0.0, 255.0) as u8;
                    color[off + 1] = (color[off + 1] as f32 * ic + src_g * src_a).round().clamp(0.0, 255.0) as u8;
                    color[off + 2] = (color[off + 2] as f32 * ic + src_r * src_a).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    });
}

/// `media` says which cards belong to the playing media session and carry the transport strip (#572).
unsafe fn paint_cards(host: HWND, wins: &[HWND], rects: &[RECT], ids: &[Option<Thumbnail>], sel: Option<usize>, hover: Option<usize>, media: &[bool], media_hot: Option<(usize, u8)>, desk_bar: Option<&DeskBar<'_>>) {
    let is_switcher = desk_bar.is_some();
    let multi_desks = desk_bar.is_some_and(|db| db.desks.len() >= 2);
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(host, &mut ps);
    let mut r: RECT = zeroed();
    GetClientRect(host, &mut r);
    let bleed = if is_switcher { sc(SW_BLEED) } else { 0 };
    let plate = RECT { left: bleed, top: bleed, right: (r.right - bleed).max(bleed), bottom: (r.bottom - bleed).max(bleed) };
    let (plate_w, plate_h) = (plate.right - plate.left, plate.bottom - plate.top);
    let sw_mode = if is_switcher { opt(Opt::SwBackdrop) } else { 0 };
    let sw_op = if is_switcher { opt(Opt::SwOpacity) } else { 0 };
    let sw_acrylic = matches!(sw_mode, 1 | 2);
    // For the switcher, keep the outer bleed apron 100% transparent so metaball blobs can overflow outside the plate.
    let bg_alpha = if is_switcher {
        Some((0, 0))
    } else {
        (opt(Opt::PreviewGlass) != 0).then_some((224, 251))
    };
    let plate_alpha = if sw_acrylic {
        255u8
    } else if (1..=95).contains(&sw_op) {
        (255 * sw_op / 100) as u8
    } else if opt(Opt::PreviewGlass) != 0 {
        251u8
    } else {
        255u8
    };
    let Some(mut frame) = preview_material::Frame::new_with_alpha(host, dc, r, bg_alpha) else {
        EndPaint(host, &ps);
        return;
    };
    let plate_rad = if style().square() { 0 } else { sc(18) };
    if is_switcher {
        frame.fill_mask(plate, plate_alpha, plate_rad);
    }
    let mem = frame.dc();
    if is_switcher {
        let saved = SaveDC(mem);
        let prgn = if plate_rad > 0 {
            CreateRoundRectRgn(plate.left, plate.top, plate.right + 1, plate.bottom + 1, plate_rad, plate_rad)
        } else {
            CreateRectRgn(plate.left, plate.top, plate.right, plate.bottom)
        };
        if !prgn.is_null() {
            SelectClipRgn(mem, prgn);
        }
        if sw_acrylic {
            if !switcher::draw_sw_backdrop(host, mem, plate.left, plate.top, plate_w, plate_h) {
                fill(mem, plate, pal().bg, sc(18));
            }
            let dot_c = winrust_common::screentone::theme_dot_color(pal().bg, pal().text, style().light());
            winrust_common::screentone::paint_dc_raw(
                mem as _,
                [plate.left + 1, plate.top + 1, (plate.right - 1).max(plate.left + 1), (plate.bottom - 1).max(plate.top + 1)],
                sc(100) as f32 / 100.0,
                dot_c,
                pal().accent,
                winrust_common::screentone::Shape::Surface,
                0.80,
            );
        } else if winrust_common::screentone::config().is_some() {
            draw_cached_surface_screentone(mem, plate.left, plate.top, plate_w, plate_h, sc(100) as f32 / 100.0, pal().bg, pal().text, pal().accent, style().light(), 1.0);
        } else {
            fill(mem, plate, pal().line, sc(18));
            fill(mem, RECT { left: plate.left + 1, top: plate.top + 1, right: plate.right - 1, bottom: plate.bottom - 1 }, pal().bg, sc(18));
        }
        RestoreDC(mem, saved);
        if !prgn.is_null() {
            DeleteObject(prgn);
        }
    } else if winrust_common::screentone::config().is_some() {
        draw_cached_surface_screentone(mem, 0, 0, r.right, r.bottom, sc(100) as f32 / 100.0, pal().bg, pal().text, pal().accent, style().light(), 1.0);
    } else {
        fill(mem, r, pal().line, sc(18));
        fill(mem, RECT { left: 1, top: 1, right: r.right - 1, bottom: r.bottom - 1 }, pal().bg, sc(18));
    }
    if is_switcher && opt(Opt::GraphMultitask) != 0 {
        draw_switcher_blob_outline(&mut frame, r.right, r.bottom, plate, pal().bg, pal().text, pal().accent, style().light());
    }
    // Smoothly animated drag pull/push + cursor metaball blob (zero instant snaps on desktop hover or release).
    let drag_state: Option<(usize, i32, i32, RECT, RECT, RECT, f32, bool)> = desk_bar.and_then(|db| {
        let (dk, ex, ey, blob_t, dx_f, dy_f, show_blob) = db.drag_anim?;
        let orig = *rects.get(dk)?;
        let (ndx, ndy) = (dx_f.round() as i32, dy_f.round() as i32);
        let nudged = RECT { left: orig.left + ndx, top: orig.top + ndy, right: orig.right + ndx, bottom: orig.bottom + ndy };
        let (cursor_blob, falloff) = metaball_cursor_rect_blend(ex, ey, blob_t);
        Some((dk, ndx, ndy, orig, nudged, cursor_blob, falloff, show_blob))
    });
    let close_pull = desk_bar.map_or(0.0, |db| db.close_pull.clamp(0.0, 1.0));
    if let Some((dk, ndx, ndy, orig, nudged, cursor_blob, falloff, show_blob)) = drag_state {
        set_thumbnail_offset(ids, dk, ndx, ndy);
        if show_blob && close_pull < 0.45 {
            if opt(Opt::GraphMultitask) != 0 {
                draw_metaball_push_away(&mut frame, r.right, r.bottom, orig, cursor_blob, falloff, pal().bg, pal().text, pal().accent, style().light());
            } else {
                draw_metaball_bridge(&mut frame, r.right, r.bottom, nudged, cursor_blob, falloff, pal().bg, pal().text, pal().accent, style().light());
            }
        }
    }
    let mem = frame.dc();
    let (f, fg, f_sub) = thumb_fonts();
    let of = SelectObject(mem, f);
    SetBkMode(mem, TRANSPARENT as i32);
    for (k, (&w, orig_c)) in wins.iter().zip(rects).enumerate() {
        let shifted;
        let c = match drag_state {
            Some((dk, ndx, ndy, ..)) if dk == k => {
                shifted = RECT { left: orig_c.left + ndx, top: orig_c.top + ndy, right: orig_c.right + ndx, bottom: orig_c.bottom + ndy };
                &shifted
            }
            _ => orig_c,
        };
        let on = sel == Some(k);
        let pointed = hover == Some(k);
        let is_dragged = drag_state.is_some_and(|(dk, ..)| dk == k);
        let drag_close = if is_dragged { close_pull } else { 0.0 };
        let frame_accent = if drag_close > 0.08 {
            mix(pal().accent, 0x001C_2BC4, drag_close)
        } else {
            pal().accent
        };
        let media_here = media.get(k).copied().unwrap_or(false);
        let inner = RECT { left: c.left + sc(2), top: c.top + sc(2), right: c.right - sc(2), bottom: c.bottom - sc(2) };
        if sw_acrylic {
            if on || is_dragged {
                fill_alpha(mem, *c, frame_accent, 0.92, sc(12));
                fill_alpha(mem, inner, if drag_close > 0.08 { mix(pal().active, 0x001C_2BC4, drag_close * 0.28) } else { pal().active }, 0.78, sc(10));
            } else if pointed {
                fill_alpha(mem, *c, mix(pal().hover, pal().text, 0.25), 0.72, sc(12));
                fill_alpha(mem, inner, pal().hover, 0.62, sc(10));
            } else {
                fill_alpha(mem, inner, pal().hover, 0.42, sc(10));
            }
        } else {
            if on || is_dragged {
                fill(mem, *c, frame_accent, sc(12));
            } else if pointed {
                fill(mem, *c, mix(pal().hover, pal().text, 0.25), sc(12));
                frame.opaque(*c, sc(12));
            } else {
                frame.opaque(inner, sc(10));
            }
            let inner_col = if drag_close > 0.08 {
                mix(if on { pal().active } else { pal().hover }, 0x001C_2BC4, drag_close * 0.22)
            } else if on {
                pal().active
            } else {
                pal().hover
            };
            fill(mem, inner, inner_col, sc(10));
        }
        if on || pointed {
            let tr = RECT { left: inner.left, top: inner.top, right: inner.right, bottom: (inner.top + sc(TITLE)).min(inner.bottom) };
            winrust_common::screentone::paint_dc_raw(
                mem as _,
                [tr.left, tr.top, tr.right, tr.bottom],
                sc(100) as f32 / 100.0,
                pal().text,
                pal().accent,
                winrust_common::screentone::Shape::RightFade,
                if on { 0.72 } else { 0.42 },
            );
        }
        let ic = CARD_ICONS.with_borrow(|all| all.get(&(host as usize)).and_then(|icons| icons.get(k)).copied().unwrap_or(null_mut()));
        let ic = if ic.is_null() { LoadIconW(null_mut(), IDI_APPLICATION) } else { ic };
        let t = sc(TITLE);
        DrawIconEx(mem, c.left + sc(8), c.top + (t - sc(16)) / 2, ic, sc(16), sc(16), 0, null_mut(), DI_NORMAL);
        let x = close_rect(c);
        let [mp, mn] = move_rects(c);
        let show_move = (on || pointed) && multi_desks;
        let title_r = if show_move { mp.left - sc(4) } else { x.left - sc(4) };
        text(mem, &win_title(w), RECT { left: c.left + sc(30), top: c.top, right: title_r, bottom: c.top + t }, pal().text, 0);
        if show_move {
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            windows_sys::Win32::Graphics::Gdi::ScreenToClient(host, &mut pt);
            for (br, glyph) in [(mp, "\u{2039}"), (mn, "\u{203A}")] {
                let hot_m = pt.x >= br.left && pt.x < br.right && pt.y >= br.top && pt.y < br.bottom;
                if hot_m {
                    fill(mem, br, pal().accent, sc(4));
                    frame.opaque(br, sc(4));
                } else {
                    fill(mem, br, mix(pal().hover, pal().text, 0.08), sc(4));
                }
                text(mem, glyph, br, if hot_m { on_accent() } else { pal().dim }, DT_CENTER);
            }
        }
        if on || pointed || drag_close > 0.08 {
            // red under the pointer, like every Windows close box (#610), or while dragging up to close
            let hot = close_hot(host, c) || drag_close >= 0.45;
            if hot {
                fill(mem, x, 0x001C_2BC4, sc(4));
                frame.opaque(x, sc(4));
            }
            text(mem, "\u{2715}", x, if hot { 0x00FF_FFFF } else { pal().text }, DT_CENTER);
        }
        if drag_close >= 0.25 {
            let armed = drag_close >= 1.0;
            let badge_w = sc(198).min((c.right - c.left).max(sc(120)));
            let badge_h = sc(24);
            let bx = (c.left + c.right - badge_w) / 2;
            let by = (c.top - badge_h - sc(6)).max(sc(6));
            let badge = RECT { left: bx, top: by, right: bx + badge_w, bottom: by + badge_h };
            let bg = if armed { 0x001C_2BC4 } else { mix(pal().bg, 0x001C_2BC4, 0.35) };
            fill_alpha(mem, badge, bg, if armed { 0.94 } else { 0.84 }, sc(12));
            frame.opaque(badge, sc(12));
            let label = if armed {
                t!("✕  Отпустите, чтобы закрыть", "✕  Release to close")
            } else {
                t!("↑  Потяните вверх, чтобы закрыть", "↑  Drag up to close")
            };
            text(mem, label, badge, 0x00FF_FFFF, DT_CENTER);
        }
        // Some windows register a thumbnail without supplying pixels. Paint the large icon anyway,
        // entirely under the destination so a frame, when available, covers it without a second icon showing.
        // Shift the fallback large icon with the nudged dragged card when DWM has no live frame.
        let a = ids.get(k).and_then(Option::as_ref).map_or_else(
            || preview_area_with(c, media_here),
            |thumb| match drag_state {
                Some((dk, ndx, ndy, ..)) if dk == k => RECT {
                    left: thumb.destination.left + ndx,
                    top: thumb.destination.top + ndy,
                    right: thumb.destination.right + ndx,
                    bottom: thumb.destination.bottom + ndy,
                },
                _ => thumb.destination,
            },
        );
        let s = sc(48).min(a.right - a.left).min(a.bottom - a.top);
        if s > 0 {
            DrawIconEx(mem, (a.left + a.right - s) / 2, (a.top + a.bottom - s) / 2, ic, s, s, 0, null_mut(), DI_NORMAL);
        }
        if media_here {
            let playing = crate::quick::MEDIA.lock().unwrap().as_ref().is_some_and(|m| m.playing);
            let sep_y = c.bottom - sc(MEDIA_H);
            fill(mem, RECT { left: c.left + sc(8), top: sep_y, right: c.right - sc(8), bottom: sep_y + 1 }, pal().line, 0);
            SelectObject(mem, fg);
            for (j, br) in media_rects(c).into_iter().enumerate() {
                let hot_btn = media_hot == Some((k, j as u8));
                let bg = if hot_btn && j == 1 {
                    Some(pal().accent)
                } else if hot_btn {
                    Some(mix(pal().hover, pal().text, 0.14))
                } else if j == 1 {
                    Some(mix(pal().hover, pal().text, 0.07))
                } else {
                    None
                };
                if let Some(bg) = bg {
                    fill(mem, br, bg, sc(6));
                }
                let glyph = match j { 0 => "\u{E892}", 2 => "\u{E893}", _ if playing => "\u{E769}", _ => "\u{E768}" };
                let ink = if hot_btn && j == 1 { on_accent() } else { pal().text };
                text(mem, glyph, br, ink, DT_CENTER);
            }
            SelectObject(mem, f);
        }
    }
    if let Some(db) = desk_bar {
        let dragging = db.dragging;
        let sep_y = plate.bottom - sc(DESK_BAR_H);
        fill(mem, RECT { left: plate.left + sc(14), top: sep_y, right: plate.right - sc(14), bottom: sep_y + 1 }, mix(pal().line, pal().text, 0.10), 0);
        if let Some(msg) = db.status {
            let sr = RECT { left: plate.left + sc(14), top: sep_y - sc(18), right: plate.right - sc(14), bottom: sep_y - sc(2) };
            text(mem, msg, sr, pal().accent, DT_CENTER);
        }
        for (i, (desk, dr)) in db.desks.iter().zip(db.rects.iter()).enumerate() {
            let drop_hot = dragging && db.hover == Some(i) && !desk.current;
            let click_hot = !dragging && db.hover == Some(i);
            let inner = RECT { left: dr.left + sc(2), top: dr.top + sc(2), right: dr.right - sc(2), bottom: dr.bottom - sc(2) };
            if drop_hot {
                fill(mem, *dr, pal().accent, sc(12));
                fill_alpha(mem, inner, mix(pal().accent, pal().bg, 0.45), 0.92, sc(10));
            } else if dragging && !desk.current {
                fill_alpha(mem, *dr, pal().accent, 0.42, sc(12));
                fill_alpha(mem, inner, pal().active, if sw_acrylic { 0.72 } else { 0.90 }, sc(10));
            } else if click_hot {
                fill_alpha(mem, *dr, mix(pal().hover, pal().text, 0.28), 0.72, sc(12));
                fill_alpha(mem, inner, pal().hover, if sw_acrylic { 0.68 } else { 0.95 }, sc(10));
            } else if desk.current {
                fill_alpha(mem, *dr, pal().accent, 0.55, sc(12));
                fill_alpha(mem, inner, pal().active, if sw_acrylic { 0.68 } else { 0.92 }, sc(10));
            } else {
                fill_alpha(mem, *dr, mix(pal().line, pal().text, 0.14), 0.45, sc(12));
                fill_alpha(mem, inner, mix(pal().bg, pal().hover, 0.75), if sw_acrylic { 0.52 } else { 0.90 }, sc(10));
            }
            if !sw_acrylic {
                frame.opaque(*dr, sc(12));
            }
            if drop_hot || (dragging && !desk.current) {
                winrust_common::screentone::paint_dc_raw(
                    mem as _,
                    [inner.left, inner.top, inner.right, inner.bottom],
                    sc(100) as f32 / 100.0,
                    pal().text,
                    pal().accent,
                    winrust_common::screentone::Shape::RightFade,
                    if drop_hot { 0.85 } else { 0.40 },
                );
            }
            let caption = if i < 9 { format!("{}  {}", i + 1, desk.name) } else { desk.name.clone() };
            let title_r = RECT { left: dr.left + sc(10), top: dr.top + sc(7), right: dr.right - sc(10), bottom: dr.top + sc(27) };
            let sub_r = RECT { left: dr.left + sc(10), top: dr.top + sc(27), right: dr.right - sc(10), bottom: dr.bottom - sc(6) };
            let ink = if drop_hot { on_accent() } else if desk.current { pal().text } else { mix(pal().text, pal().dim, 0.15) };
            text(mem, &caption, title_r, ink, DT_CENTER);
            let sub_txt = if drop_hot {
                t!("Отпустите для переноса", "Release to move")
            } else if dragging && !desk.current {
                t!("Перетащите сюда", "Drop here")
            } else if desk.current {
                t!("Текущий", "Current")
            } else {
                t!("Клик — перейти", "Click to switch")
            };
            let sub_col = if drop_hot { on_accent() } else if desk.current || (dragging && !desk.current) { pal().accent } else { pal().dim };
            SelectObject(mem, f_sub);
            text(mem, sub_txt, sub_r, sub_col, DT_CENTER);
            SelectObject(mem, f);
        }
        if let Some(nr) = db.new_rect {
            let inner_n = RECT { left: nr.left + sc(2), top: nr.top + sc(2), right: nr.right - sc(2), bottom: nr.bottom - sc(2) };
            if db.new_hover {
                fill(mem, nr, pal().accent, sc(12));
                fill_alpha(mem, inner_n, pal().accent, 0.85, sc(10));
            } else {
                fill_alpha(mem, nr, mix(pal().line, pal().text, 0.14), 0.45, sc(12));
                fill_alpha(mem, inner_n, mix(pal().bg, pal().hover, 0.75), if sw_acrylic { 0.52 } else { 0.90 }, sc(10));
            }
            if !sw_acrylic {
                frame.opaque(nr, sc(12));
            }
            let plus_r = RECT { left: nr.left, top: nr.top + sc(5), right: nr.right, bottom: nr.top + sc(28) };
            let sub_n = RECT { left: nr.left, top: nr.top + sc(28), right: nr.right, bottom: nr.bottom - sc(5) };
            text(mem, "+", plus_r, if db.new_hover { on_accent() } else { pal().text }, DT_CENTER);
            SelectObject(mem, f_sub);
            text(mem, t!("Новый", "New"), sub_n, if db.new_hover { on_accent() } else { pal().dim }, DT_CENTER);
            SelectObject(mem, f);
        }
    }
    SelectObject(mem, of);
    frame.present(dc);
    EndPaint(host, &ps);
}

// ---------- previews above an app button ----------

#[derive(Clone)]
enum PreviewCard {
    Window(HWND),
    Group {
        members: Vec<(HWND, RECT)>,
        work: RECT,
        focus: HWND,
    },
}

impl PreviewCard {
    fn is_group(&self) -> bool {
        matches!(self, PreviewCard::Group { .. })
    }

    fn window_hwnd(&self) -> Option<HWND> {
        match *self {
            PreviewCard::Window(w) => Some(w),
            PreviewCard::Group { .. } => None,
        }
    }
}

#[derive(Default)]
struct PvState {
    cards: Vec<PreviewCard>,
    rects: Vec<RECT>,
    thumbs: Vec<Vec<Option<Thumbnail>>>,
    icons: Vec<Vec<HICON>>,
    sep_y: Option<i32>,
    sel: Option<usize>,
    media: Vec<bool>,
    media_hot: Option<(usize, u8)>,
    cx: i32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum PreviewHold {
    Hover, // hides 300 ms after the pointer leaves both the preview and its button
    WaitingRelease, // opened from a menu header: ignore releasing the click that opened it
    Pinned(isize), // stays up until hovered, Escape, another flyout, focus change, or an outside click
}

#[derive(Clone, Copy)]
struct HoldInput {
    inside: bool,
    on_btn: bool,
    down: bool,
    esc: bool,
    fly_open: bool,
    fg: isize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HoldStep {
    Keep(PreviewHold, u64),
    Hide,
}

fn step_hold(hold: PreviewHold, away: u64, now: u64, i: HoldInput) -> HoldStep {
    if i.fly_open {
        return HoldStep::Hide; // never leave a preview sitting behind an open menu or flyout
    }
    match hold {
        PreviewHold::Hover => {
            if i.inside || i.on_btn {
                HoldStep::Keep(PreviewHold::Hover, 0)
            } else if away == 0 {
                HoldStep::Keep(PreviewHold::Hover, now)
            } else if now.saturating_sub(away) > 300 {
                HoldStep::Hide // a short grace period: the pointer crosses the gap between the button and the previews
            } else {
                HoldStep::Keep(PreviewHold::Hover, away)
            }
        }
        PreviewHold::WaitingRelease => {
            if i.esc {
                HoldStep::Hide
            } else if i.down {
                HoldStep::Keep(PreviewHold::WaitingRelease, 0)
            } else if i.inside || i.on_btn {
                HoldStep::Keep(PreviewHold::Hover, 0)
            } else {
                HoldStep::Keep(PreviewHold::Pinned(i.fg), 0)
            }
        }
        PreviewHold::Pinned(saved_fg) => {
            if i.esc || (!i.inside && (i.down || i.fg != saved_fg)) {
                HoldStep::Hide
            } else if i.inside || i.on_btn {
                HoldStep::Keep(PreviewHold::Hover, 0)
            } else {
                HoldStep::Keep(PreviewHold::Pinned(saved_fg), 0)
            }
        }
    }
}

pub(crate) unsafe fn mouse_down() -> bool {
    (GetAsyncKeyState(VK_LBUTTON as i32) | GetAsyncKeyState(VK_RBUTTON as i32) | GetAsyncKeyState(VK_MBUTTON as i32)) < 0
}

thread_local! {
    pub(crate) static PVWND: Cell<HWND> = const { Cell::new(null_mut()) };
    static PV: RefCell<PvState> = RefCell::new(PvState::default());
    static PV_GEN: Cell<u64> = const { Cell::new(0) }; // bumped on every layout/hide so WM_PAINT never overwrites newer state
    static PV_BTN: Cell<i32> = const { Cell::new(NONE) };
    static PV_AWAY: Cell<u64> = const { Cell::new(0) };
    static PV_HOLD: Cell<PreviewHold> = const { Cell::new(PreviewHold::Hover) };
}

/// Which of `wins` belong to the active SMTC media session: only these cards carry the transport strip, so the
/// controls never sit on a window the media does not belong to. The session names its app (an AppUserModelID or exe);
/// when several windows of that app could be the player and the track title is distinctive, only the windows whose own
/// title carries the track count.
unsafe fn media_for(wins: &[HWND]) -> Vec<bool> {
    let Some(m) = crate::quick::MEDIA.lock().ok().and_then(|g| g.clone()) else {
        return vec![false; wins.len()];
    };
    let matched: Vec<bool> = wins.iter().map(|&w| crate::quick::media_matches_app(&m.app_id, &exe_of(w), &win_aumid(w))).collect();
    if matched.iter().filter(|&&on| on).count() > 1 && m.title.trim().len() >= 4 {
        let titles: Vec<String> = wins.iter().map(|&w| win_title(w)).collect();
        narrow_by_title(&matched, &titles, &m.title)
    } else {
        matched
    }
}

/// Narrows `matched` to the windows whose title carries the track, when that leaves some but not all of them out
/// (none: the player names the track differently than the window does; all: it is no distinction). `matched` and
/// `titles` run parallel.
fn narrow_by_title(matched: &[bool], titles: &[String], track: &str) -> Vec<bool> {
    let needle = track.trim().to_lowercase();
    let narrowed: Vec<bool> = matched.iter().zip(titles).map(|(&on, t)| on && t.to_lowercase().contains(&needle)).collect();
    let of = matched.iter().filter(|&&on| on).count();
    let with = narrowed.iter().filter(|&&on| on).count();
    if with > 0 && with < of { narrowed } else { matched.to_vec() }
}

/// The session's flags lifted to card order: a group card never carries the transport strip, a window card
/// carries it when its window belongs to the session. Runs parallel to `cards`, so the painter, the hit tests
/// and the refresh all index by card.
fn media_flags(cards: &[PreviewCard]) -> Vec<bool> {
    let flags = unsafe { media_for(&pv_window_hwnds(cards)) };
    let mut k = 0;
    cards.iter().map(|c| if c.window_hwnd().is_some() { k += 1; flags[k - 1] } else { false }).collect()
}

fn pv_window_hwnds(cards: &[PreviewCard]) -> Vec<HWND> {
    cards.iter().filter_map(PreviewCard::window_hwnd).collect()
}

/// Pure layout for preview popup cards: group cards (if any) on top, optional horizontal divider, window cards below.
/// Returns `(card_rects, sep_y, total_w, total_h)` with `pad` included on all four sides.
fn layout_pv_rects(group_n: usize, win_n: usize, aw: i32, ah: i32, cw: i32, group_ch: i32, win_ch: i32, gap: i32, pad: i32) -> (Vec<RECT>, Option<i32>, i32, i32) {
    if group_n == 0 {
        let (mut rects, tw, th) = grid(win_n, aw, ah, cw, win_ch, gap);
        for r in &mut rects {
            *r = RECT { left: r.left + pad, top: r.top + pad, right: r.right + pad, bottom: r.bottom + pad };
        }
        return (rects, None, tw + 2 * pad, th + 2 * pad);
    }
    if win_n == 0 {
        let (mut rects, tw, th) = grid(group_n, aw, ah, cw, group_ch, gap);
        for r in &mut rects {
            *r = RECT { left: r.left + pad, top: r.top + pad, right: r.right + pad, bottom: r.bottom + pad };
        }
        return (rects, None, tw + 2 * pad, th + 2 * pad);
    }
    let half_h = ((ah - gap) / 2).max(1);
    let (mut g_rects, gw, gh) = grid(group_n, aw, half_h, cw, group_ch, gap);
    let (mut w_rects, ww, wh) = grid(win_n, aw, half_h, cw, win_ch, gap);
    let tw = gw.max(ww);
    let gx0 = pad + (tw - gw) / 2;
    let wx0 = pad + (tw - ww) / 2;
    let wy0 = pad + gh + gap;
    for r in &mut g_rects {
        *r = RECT { left: r.left + gx0, top: r.top + pad, right: r.right + gx0, bottom: r.bottom + pad };
    }
    for r in &mut w_rects {
        *r = RECT { left: r.left + wx0, top: r.top + wy0, right: r.right + wx0, bottom: r.bottom + wy0 };
    }
    let sep_y = pad + gh + gap / 2;
    g_rects.extend(w_rects);
    (g_rects, Some(sep_y), tw + 2 * pad, gh + gap + wh + 2 * pad)
}

fn group_canvas(card: &RECT, work: RECT) -> Option<RECT> {
    let area = preview_area_with(card, false);
    fit_thumbnail(area, SIZE { cx: work.right - work.left, cy: work.bottom - work.top })
}

fn group_pane_rect(canvas: RECT, work: RECT, pane: RECT, gap: i32) -> Option<RECT> {
    let c = [canvas.left, canvas.top, canvas.right, canvas.bottom];
    let w = [work.left, work.top, work.right, work.bottom];
    let p = [pane.left, pane.top, pane.right, pane.bottom];
    snap_group::project_pane(c, w, p, gap).map(|r| RECT { left: r[0], top: r[1], right: r[2], bottom: r[3] })
}

fn app_label(exe: &str, title: &str) -> String {
    if exe.is_empty() || is_host(exe) {
        return title.trim().to_string();
    }
    let stem = std::path::Path::new(exe).file_stem().and_then(|s| s.to_str()).unwrap_or("");
    if stem.is_empty() {
        return title.trim().to_string();
    }
    let mut chars = stem.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().collect::<String>() + chars.as_str())
}

unsafe fn group_title(members: &[(HWND, RECT)]) -> String {
    let mut names: Vec<String> = Vec::new();
    for &(w, _) in members {
        let exe = exe_of(w);
        let name = app_label(&exe, &win_title(w));
        if !name.is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            names.push(name);
        }
    }
    let base = t!("Группа", "Group", ja: "グループ", pt: "Grupo", zh: "组");
    if names.is_empty() {
        format!("{base} ({})", members.len())
    } else if names.len() == 1 {
        format!("{base} · {} ({})", names[0], members.len())
    } else {
        format!("{base} · {}", names.join(", "))
    }
}

unsafe fn release_pv(state: &mut PvState) {
    for group in state.icons.drain(..) {
        for icon in group {
            if !icon.is_null() {
                DestroyIcon(icon);
            }
        }
    }
    for group in state.thumbs.drain(..) {
        for thumb in group.into_iter().flatten() {
            DwmUnregisterThumbnail(thumb.id);
        }
    }
}

unsafe fn register_one_thumb(host: HWND, w: HWND, area: RECT) -> Option<Thumbnail> {
    let mut affinity = WDA_NONE;
    if GetWindowDisplayAffinity(w, &mut affinity) != 0 && affinity != WDA_NONE {
        return None;
    }
    let mut id = 0isize;
    if DwmRegisterThumbnail(host, w, &mut id) != 0 {
        return None;
    }
    let mut src = SIZE { cx: 0, cy: 0 };
    let destination = (DwmQueryThumbnailSourceSize(id, &mut src) >= 0).then(|| fit_thumbnail(area, src)).flatten();
    let Some(destination) = destination else {
        DwmUnregisterThumbnail(id);
        return None;
    };
    let p = DWM_THUMBNAIL_PROPERTIES {
        dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_SOURCECLIENTAREAONLY,
        rcDestination: destination,
        rcSource: zeroed(),
        opacity: 255,
        fVisible: 1,
        fSourceClientAreaOnly: 0,
    };
    if DwmUpdateThumbnailProperties(id, &p) < 0 {
        DwmUnregisterThumbnail(id);
        None
    } else {
        Some(Thumbnail { id, destination })
    }
}

unsafe fn register_pv_cards(host: HWND, cards: &[PreviewCard], rects: &[RECT], media: &[bool]) -> (Vec<Vec<Option<Thumbnail>>>, Vec<Vec<HICON>>) {
    let mut thumbs = Vec::with_capacity(cards.len());
    let mut icons = Vec::with_capacity(cards.len());
    for (k, (card, r)) in cards.iter().zip(rects).enumerate() {
        match card {
            PreviewCard::Window(w) => {
                icons.push(vec![load_card_icon(*w)]);
                thumbs.push(vec![register_one_thumb(host, *w, preview_area_with(r, media.get(k).copied().unwrap_or(false)))]);
            }
            PreviewCard::Group { members, work, .. } => {
                let mut m_icons = Vec::with_capacity(members.len());
                let mut m_thumbs = Vec::with_capacity(members.len());
                let canvas = group_canvas(r, *work);
                let gap = sc(1).max(1);
                for &(mw, mr) in members {
                    m_icons.push(load_card_icon(mw));
                    let thumb = canvas
                        .and_then(|cv| group_pane_rect(cv, *work, mr, gap))
                        .and_then(|slot| register_one_thumb(host, mw, slot));
                    m_thumbs.push(thumb);
                }
                icons.push(m_icons);
                thumbs.push(m_thumbs);
            }
        }
    }
    (thumbs, icons)
}

unsafe fn draw_snap_icon(dc: HDC, x: i32, y: i32, size: i32, work: RECT, members: &[(HWND, RECT)], col: u32) {
    let canvas = RECT { left: x, top: y, right: x + size, bottom: y + size };
    for &(_, mr) in members {
        if let Some(p) = group_pane_rect(canvas, work, mr, sc(1).max(1)) {
            fill(dc, p, col, sc(1));
        }
    }
}

unsafe fn paint_pv(host: HWND, p: &PvState) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(host, &mut ps);
    let mut r: RECT = zeroed();
    GetClientRect(host, &mut r);
    let Some(frame) = preview_material::Frame::new(host, dc, r, opt(Opt::PreviewGlass) != 0) else {
        EndPaint(host, &ps);
        return;
    };
    let mem = frame.dc();
    fill(mem, r, pal().line, sc(18));
    fill(mem, RECT { left: 1, top: 1, right: r.right - 1, bottom: r.bottom - 1 }, pal().bg, sc(18));
    let dot_c = winrust_common::screentone::theme_dot_color(pal().bg, pal().text, style().light());
    winrust_common::screentone::paint_dc_raw(
        mem as _,
        [1, 1, (r.right - 1).max(1), (r.bottom - 1).max(1)],
        sc(100) as f32 / 100.0,
        dot_c,
        pal().accent,
        winrust_common::screentone::Shape::Surface,
        1.0,
    );
    let (f, fg, _f_sub) = thumb_fonts();
    let of = SelectObject(mem, f);
    SetBkMode(mem, TRANSPARENT as i32);
    if let Some(sy) = p.sep_y {
        let sep = RECT { left: sc(GAP) + sc(6), top: sy, right: r.right - sc(GAP) - sc(6), bottom: sy + 1 };
        fill(mem, sep, pal().line, 0);
        frame.opaque(sep, 0);
    }
    for (k, (card, c)) in p.cards.iter().zip(&p.rects).enumerate() {
        let on = p.sel == Some(k);
        let inner = RECT { left: c.left + sc(2), top: c.top + sc(2), right: c.right - sc(2), bottom: c.bottom - sc(2) };
        if on {
            fill(mem, *c, pal().accent, sc(12));
        } else {
            frame.opaque(inner, sc(10));
        }
        fill(mem, inner, if on { pal().active } else { pal().hover }, sc(10));
        if on {
            let tr = RECT { left: inner.left, top: inner.top, right: inner.right, bottom: (inner.top + sc(TITLE)).min(inner.bottom) };
            winrust_common::screentone::paint_dc_raw(
                mem as _,
                [tr.left, tr.top, tr.right, tr.bottom],
                sc(100) as f32 / 100.0,
                pal().text,
                pal().accent,
                winrust_common::screentone::Shape::RightFade,
                0.68,
            );
        }
        let t = sc(TITLE);
        let x = close_rect(c);
        match card {
            PreviewCard::Window(w) => {
                let ic = p.icons.get(k).and_then(|v| v.first()).copied().unwrap_or(null_mut());
                let ic = if ic.is_null() { LoadIconW(null_mut(), IDI_APPLICATION) } else { ic };
                DrawIconEx(mem, c.left + sc(8), c.top + (t - sc(16)) / 2, ic, sc(16), sc(16), 0, null_mut(), DI_NORMAL);
                text(mem, &win_title(*w), RECT { left: c.left + sc(30), top: c.top, right: x.left - sc(4), bottom: c.top + t }, pal().text, 0);
                if on {
                    let hot = close_hot(host, c);
                    if hot {
                        fill(mem, x, 0x001C_2BC4, sc(4));
                        frame.opaque(x, sc(4));
                    }
                    text(mem, "\u{2715}", x, if hot { 0x00FF_FFFF } else { pal().text }, DT_CENTER);
                }
                let a = p.thumbs.get(k).and_then(|v| v.first()).and_then(Option::as_ref).map_or_else(|| preview_area_with(c, p.media.get(k).copied().unwrap_or(false)), |thumb| thumb.destination);
                let s = sc(48).min(a.right - a.left).min(a.bottom - a.top);
                if s > 0 {
                    DrawIconEx(mem, (a.left + a.right - s) / 2, (a.top + a.bottom - s) / 2, ic, s, s, 0, null_mut(), DI_NORMAL);
                }
                if p.media.get(k).copied().unwrap_or(false) {
                    let playing = crate::quick::MEDIA.lock().unwrap().as_ref().is_some_and(|m| m.playing);
                    let sep_y = c.bottom - sc(MEDIA_H);
                    fill(mem, RECT { left: c.left + sc(8), top: sep_y, right: c.right - sc(8), bottom: sep_y + 1 }, pal().line, 0);
                    SelectObject(mem, fg);
                    for (j, br) in media_rects(c).into_iter().enumerate() {
                        let hot_btn = p.media_hot == Some((k, j as u8));
                        let bg = if hot_btn && j == 1 {
                            Some(pal().accent)
                        } else if hot_btn {
                            Some(mix(pal().hover, pal().text, 0.14))
                        } else if j == 1 {
                            Some(mix(pal().hover, pal().text, 0.07))
                        } else {
                            None
                        };
                        if let Some(bg) = bg {
                            fill(mem, br, bg, sc(6));
                        }
                        let glyph = match j { 0 => "\u{E892}", 2 => "\u{E893}", _ if playing => "\u{E769}", _ => "\u{E768}" };
                        let ink = if hot_btn && j == 1 { on_accent() } else { pal().text };
                        text(mem, glyph, br, ink, DT_CENTER);
                    }
                    SelectObject(mem, f);
                }
            }
            PreviewCard::Group { members, work, .. } => {
                let icon_sz = sc(14).max(10);
                draw_snap_icon(mem, c.left + sc(8), c.top + (t - icon_sz) / 2, icon_sz, *work, members, if on { pal().accent } else { pal().dim });
                let title = group_title(members);
                text(mem, &title, RECT { left: c.left + sc(30), top: c.top, right: x.left - sc(4), bottom: c.top + t }, pal().text, 0);
                if on {
                    let hot = close_hot(host, c);
                    if hot {
                        fill(mem, x, 0x001C_2BC4, sc(4));
                        frame.opaque(x, sc(4));
                    }
                    text(mem, "\u{2715}", x, if hot { 0x00FF_FFFF } else { pal().text }, DT_CENTER);
                }
                if let Some(canvas) = group_canvas(c, *work) {
                    let recess = mix(pal().bg, pal().line, 0.35);
                    fill(mem, canvas, recess, sc(6));
                    let gap = sc(1).max(1);
                    let pane_bg = mix(pal().hover, pal().bg, 0.35);
                    for (mi, &(_, mr)) in members.iter().enumerate() {
                        let Some(slot) = group_pane_rect(canvas, *work, mr, gap) else { continue };
                        fill(mem, slot, pal().line, sc(3));
                        let inner_slot = RECT { left: slot.left + 1, top: slot.top + 1, right: (slot.right - 1).max(slot.left + 1), bottom: (slot.bottom - 1).max(slot.top + 1) };
                        fill(mem, inner_slot, pane_bg, sc(2));
                        let ic = p.icons.get(k).and_then(|v| v.get(mi)).copied().unwrap_or(null_mut());
                        let ic = if ic.is_null() { LoadIconW(null_mut(), IDI_APPLICATION) } else { ic };
                        let a = p.thumbs.get(k).and_then(|v| v.get(mi)).and_then(Option::as_ref).map_or(slot, |thumb| thumb.destination);
                        let s = sc(28).min(a.right - a.left).min(a.bottom - a.top);
                        if s > 0 {
                            DrawIconEx(mem, (a.left + a.right - s) / 2, (a.top + a.bottom - s) / 2, ic, s, s, 0, null_mut(), DI_NORMAL);
                        }
                    }
                }
            }
        }
    }
    SelectObject(mem, of);
    frame.present(dc);
    EndPaint(host, &ps);
}

/// Shows the windows (and any snap groups containing them) of app button `btn` as live previews above it.
/// False when it has no windows (the caller shows the tip).
pub(crate) unsafe fn show_preview(btn: i32, cx: i32) -> bool {
    show_preview_inner(btn, cx, false)
}

/// Same as `show_preview`, but waits for the pointer to reach it (instead of hiding after 300 ms) so triggering from a tall menu header works (#713).
pub(crate) unsafe fn show_preview_pinned(btn: i32, cx: i32) -> bool {
    show_preview_inner(btn, cx, true)
}

unsafe fn show_preview_inner(btn: i32, cx: i32, pinned: bool) -> bool {
    let mut wins: Vec<HWND> = BTNS.with_borrow(|b| b.get(btn as usize).map(|b| b.wins.clone()).unwrap_or_default()).into_iter().filter(|&w| IsWindow(w) != 0).collect();
    crate::buttons::in_seen_order(&mut wins);
    let pv = PVWND.get();
    if wins.is_empty() || pv.is_null() || btn <= 0 {
        return false;
    }
    let groups = snap_group::groups_for_windows(&wins);
    let mut cards: Vec<PreviewCard> = Vec::with_capacity(groups.len() + wins.len());
    for g in groups {
        let focus = g.members.iter().map(|m| m.hwnd).find(|w| wins.contains(w)).unwrap_or(g.members[0].hwnd);
        let members = g.members.into_iter().map(|m| (m.hwnd, m.rect)).collect();
        cards.push(PreviewCard::Group { members, work: g.work, focus });
    }
    for w in wins {
        cards.push(PreviewCard::Window(w));
    }
    let hold = if pinned {
        if mouse_down() { PreviewHold::WaitingRelease } else { PreviewHold::Pinned(GetForegroundWindow() as isize) }
    } else {
        PreviewHold::Hover
    };
    PV_BTN.set(btn);
    PV_AWAY.set(0);
    PV_HOLD.set(hold);
    layout_cards(pv, cards, cx);
    SetTimer(pv, 1, if pinned { 50 } else { 150 }, None); // hides it once the pointer has left (or the user clicks away when pinned)
    // Refresh SMTC in the background so media controls work even when Dynamic Island / Quick Settings haven't polled yet.
    let pv_raw = pv as usize;
    std::thread::spawn(move || {
        crate::quick::read_media();
        unsafe { PostMessageW(pv_raw as HWND, PV_MEDIA_REFRESH, 0, 0); }
    });
    true
}

unsafe fn layout_cards(pv: HWND, cards: Vec<PreviewCard>, cx: i32) {
    let media = media_flags(&cards);
    let group_n = cards.iter().filter(|c| c.is_group()).count();
    let win_n = cards.len() - group_n;
    let pad = sc(GAP);
    let (ml, mt, scw, sch) = (crate::barmon::left(), crate::barmon::top(), crate::barmon::width(), crate::barmon::height());
    let group_ch = sc(CARD_H);
    let win_ch = sc(CARD_H + if media.iter().any(|&b| b) { MEDIA_H } else { 0 });
    let (rects, sep_y, w, h) = layout_pv_rects(group_n, win_n, scw - sc(16) - 2 * pad, sch / 2, sc(CARD_W), group_ch, win_ch, sc(GAP), pad);
    let mut old = PV.take();
    let epoch = PV_GEN.get().wrapping_add(1);
    PV_GEN.set(epoch);
    release_pv(&mut old);
    SetWindowRgn(pv, CreateRoundRectRgn(0, 0, w + 1, h + 1, rr(18), rr(18)), 1);
    if vert() {
        let y = (cx - h / 2).min(mt + sch - h - sc(4)).max(mt + sc(4));
        SetWindowPos(pv, HWND_TOPMOST, side_x(w), y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    } else {
        let x = (cx - w / 2).min(ml + scw - w - sc(4)).max(ml + sc(4));
        SetWindowPos(pv, HWND_TOPMOST, x, if at_top() { mt + bar_h() - bar_off() + sc(6) } else { bar_top() + bar_off() - h - sc(6) }, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    let (thumbs, icons) = register_pv_cards(pv, &cards, &rects, &media);
    if PV_GEN.get() == epoch {
        PV.set(PvState { cards, rects, thumbs, icons, sep_y, sel: None, media, media_hot: None, cx });
        InvalidateRect(pv, null(), 0);
    } else {
        let mut stale = PvState { thumbs, icons, ..PvState::default() };
        release_pv(&mut stale);
    }
}

/// The app button whose previews are open (NONE: none are).
pub(crate) fn preview_of() -> i32 {
    PV_BTN.get()
}

pub(crate) unsafe fn hide_preview() {
    let pv = PVWND.get();
    if !pv.is_null() && IsWindowVisible(pv) != 0 {
        KillTimer(pv, 1);
        ShowWindow(pv, SW_HIDE);
    }
    let mut old = PV.take();
    PV_GEN.set(PV_GEN.get().wrapping_add(1));
    release_pv(&mut old);
    PV_BTN.set(NONE);
    PV_AWAY.set(0);
    PV_HOLD.set(PreviewHold::Hover);
}

pub(crate) unsafe extern "system" fn pv_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp & 0xffff) as i16 as i32, (lp >> 16) as i16 as i32);
    match msg {
        WM_PAINT => {
            let epoch = PV_GEN.get();
            let mut state = PV.take();
            paint_pv(hwnd, &state);
            if PV_GEN.get() == epoch {
                PV.set(state);
            } else {
                release_pv(&mut state);
            }
        }
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        PV_MEDIA_REFRESH => {
            if IsWindowVisible(hwnd) == 0 { return 0; }
            let (cards, had_media, cx) = PV.with_borrow(|p| (p.cards.clone(), p.media.clone(), p.cx));
            if cards.is_empty() { return 0; }
            if media_flags(&cards) != had_media {
                layout_cards(hwnd, cards, cx);
            } else if had_media.iter().any(|&b| b) {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_MOUSEMOVE => {
            let changed = PV.with_borrow_mut(|p| {
                let k = card_at(&p.rects, x, y);
                let mh = k.filter(|&idx| p.media.get(idx).copied().unwrap_or(false)).and_then(|idx| media_hit(&p.rects[idx], x, y).map(|b| (idx, b)));
                let c = p.sel != k || p.media_hot != mh;
                p.sel = k;
                p.media_hot = mh;
                c
            });
            thread_local!(static ON_X: Cell<bool> = const { Cell::new(false) });
            let on_x = PV.with_borrow(|p| card_at(&p.rects, x, y).is_some_and(|k| close_hot(hwnd, &p.rects[k])));
            if ON_X.replace(on_x) != on_x || changed {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_LBUTTONUP | WM_MBUTTONUP => {
            if msg == WM_LBUTTONUP && PV_HOLD.get() == PreviewHold::WaitingRelease {
                // a header click released over a card (e.g. top bar or multi-row grid) must not pick or close that window
                PV_HOLD.set(PreviewHold::Hover);
                PV_AWAY.set(0);
                SetTimer(hwnd, 1, 150, None);
                return 0;
            }
            let Some((k, card, r, media)) = PV.with_borrow(|p| card_at(&p.rects, x, y).map(|k| (k, p.cards[k].clone(), p.rects[k], p.media.get(k).copied().unwrap_or(false)))) else { return 0 };
            if msg == WM_LBUTTONUP && media {
                if let Some(j) = media_hit(&r, x, y) {
                    crate::quick::media(j);
                    InvalidateRect(hwnd, null(), 0);
                    return 0;
                }
            }
            let c = close_rect(&r);
            let is_close = msg == WM_MBUTTONUP || (x >= c.left && x < c.right && y >= c.top && y < c.bottom);
            match card {
                PreviewCard::Group { members, focus, .. } => {
                    let member_hwnds: Vec<HWND> = members.iter().map(|&(w, _)| w).collect();
                    if is_close {
                        for &w in &member_hwnds {
                            close_window(w);
                        }
                        let mut rest = PV.with_borrow(|p| p.cards.clone());
                        if k < rest.len() && rest[k].is_group() {
                            rest.remove(k);
                        }
                        rest.retain(|card| match card {
                            PreviewCard::Window(w) => !member_hwnds.contains(w),
                            PreviewCard::Group { .. } => true,
                        });
                        if rest.is_empty() {
                            hide_preview();
                        } else {
                            let mut wr: RECT = zeroed();
                            GetWindowRect(hwnd, &mut wr);
                            layout_cards(hwnd, rest, if vert() { (wr.top + wr.bottom) / 2 } else { (wr.left + wr.right) / 2 });
                        }
                    } else {
                        hide_preview();
                        bring_group(&member_hwnds, Some(focus));
                    }
                }
                PreviewCard::Window(w) => {
                    if is_close {
                        close_window(w);
                        let mut rest = PV.with_borrow(|p| p.cards.clone());
                        if rest.is_empty() {
                            return 0;
                        }
                        if k < rest.len() && rest[k].window_hwnd() == Some(w) {
                            rest.remove(k);
                        } else {
                            rest.retain(|card| card.window_hwnd() != Some(w));
                        }
                        let mut pruned = Vec::with_capacity(rest.len());
                        for card in rest {
                            match card {
                                PreviewCard::Group { mut members, work, focus } => {
                                    members.retain(|&(mw, _)| mw != w);
                                    if members.len() >= 2 {
                                        let next_focus = if members.iter().any(|&(mw, _)| mw == focus) { focus } else { members[0].0 };
                                        pruned.push(PreviewCard::Group { members, work, focus: next_focus });
                                    }
                                }
                                other => pruned.push(other),
                            }
                        }
                        if pruned.is_empty() {
                            hide_preview();
                        } else {
                            let mut wr: RECT = zeroed();
                            GetWindowRect(hwnd, &mut wr);
                            layout_cards(hwnd, pruned, if vert() { (wr.top + wr.bottom) / 2 } else { (wr.left + wr.right) / 2 });
                        }
                    } else {
                        hide_preview();
                        bring(w);
                    }
                }
            }
        }
        WM_TIMER if wp == 1 => {
            let mut pt = POINT { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            let mut wr: RECT = zeroed();
            GetWindowRect(hwnd, &mut wr);
            let inside = pt.x >= wr.left && pt.x < wr.right && pt.y >= wr.top && pt.y < wr.bottom;
            let hold = PV_HOLD.get();
            let input = HoldInput {
                inside,
                on_btn: HOT.get() == PV_BTN.get(),
                down: hold != PreviewHold::Hover && mouse_down(),
                esc: hold != PreviewHold::Hover && GetAsyncKeyState(VK_ESCAPE as i32) < 0,
                fly_open: fly::any_open(),
                fg: if hold != PreviewHold::Hover { GetForegroundWindow() as isize } else { 0 },
            };
            match step_hold(hold, PV_AWAY.get(), now_ms(), input) {
                HoldStep::Keep(next, away) => {
                    PV_HOLD.set(next);
                    PV_AWAY.set(away);
                    if hold != PreviewHold::Hover && next == PreviewHold::Hover {
                        SetTimer(hwnd, 1, 150, None);
                    }
                }
                HoldStep::Hide => hide_preview(),
            }
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metaball_cursor_blob_stays_centered_and_expands_on_desktop_hover() {
        let (idle_r, idle_f) = metaball_cursor_rect(300, 400, false);
        let (desk_r, desk_f) = metaball_cursor_rect(300, 400, true);
        assert_eq!((idle_r.left + idle_r.right) / 2, 300);
        assert_eq!((idle_r.top + idle_r.bottom) / 2, 400);
        assert_eq!((desk_r.left + desk_r.right) / 2, 300);
        assert_eq!((desk_r.top + desk_r.bottom) / 2, 400);
        assert!(desk_r.right - desk_r.left > idle_r.right - idle_r.left);
        assert!(desk_r.bottom - desk_r.top > idle_r.bottom - idle_r.top);
        assert!(desk_f > idle_f);
    }

    #[test]
    fn metaball_field_merges_when_close_and_separates_when_far() {
        let win_c = (200.0, 100.0);
        let win_h = (100.0, 70.0);
        let desk_h = (70.0, 26.0);
        let falloff = 62.0;
        let rad = 16.0;
        // Close together: midpoint crosses merge threshold cleanly.
        let near_mid = metaball_field(200.0, 175.0, win_c, win_h, (200.0, 250.0), desk_h, falloff, rad);
        // Far apart: midpoint stays well below threshold (two separate blobs).
        let far_mid = metaball_field(200.0, 500.0, win_c, win_h, (200.0, 900.0), desk_h, falloff, rad);
        assert!(near_mid > 0.56, "close blobs should merge (got {near_mid})");
        assert!(far_mid < 0.20, "far blobs should stay separated (got {far_mid})");
    }

    #[test]
    fn drag_card_nudge_pulls_toward_target() {
        let card = RECT { left: 100, top: 100, right: 300, bottom: 260 };
        let (dx, dy) = drag_card_nudge_mode(&card, (400, 460), true, false);
        assert!(dx > 0 && dy > 0, "classic nudge must pull toward bottom-right target");
        let (px, py) = drag_card_nudge_mode(&card, (400, 460), true, true);
        assert!(px < 0 && py < 0, "graph push-away nudge must recoil away from bottom-right target");
        assert!(dx.hypot_like(dy) <= 40.0);
        trait Hypot { fn hypot_like(self, o: Self) -> f32; }
        impl Hypot for i32 { fn hypot_like(self, o: i32) -> f32 { ((self * self + o * o) as f32).sqrt() } }
    }

    #[test]
    fn metaball_push_field_indents_initial_blob_near_cursor() {
        let orig_c = (200.0, 200.0);
        let orig_h = (90.0, 60.0);
        let cur_h = (52.0, 32.0);
        let (near_orig, near_cur) = metaball_push_field(260.0, 200.0, orig_c, orig_h, (270.0, 200.0), cur_h, 72.0, 16.0);
        let (far_orig, _) = metaball_push_field(260.0, 200.0, orig_c, orig_h, (600.0, 600.0), cur_h, 72.0, 16.0);
        assert!(near_orig < far_orig, "approaching cursor blob must reduce/push away initial blob potential ({near_orig} vs {far_orig})");
        assert!(near_cur > 0.7, "cursor blob itself should stay strongly visible ({near_cur})");
    }
    use super::{RECT, SIZE, fit_thumbnail, grid};

    #[test]
    fn native_frame_is_centered_and_can_hide_the_icon_underneath() {
        let area = RECT { left: 10, top: 28, right: 210, bottom: 128 };
        let skinny = fit_thumbnail(area, SIZE { cx: 30, cy: 300 }).unwrap();
        assert_eq!((skinny.left, skinny.top, skinny.right, skinny.bottom), (105, 28, 115, 128));
        assert!(fit_thumbnail(area, SIZE { cx: 0, cy: 0 }).is_none());
        let small = fit_thumbnail(area, SIZE { cx: 20, cy: 20 }).unwrap();
        assert_eq!((small.left, small.top, small.right, small.bottom), (100, 68, 120, 88));
    }

    #[test]
    fn closing_a_popup_releases_its_icon_copies() {
        unsafe {
            use super::*;
            let host = 1usize as HWND;
            let icon = CopyIcon(LoadIconW(null_mut(), IDI_APPLICATION));
            assert!(!icon.is_null());
            CARD_ICONS.with_borrow_mut(|all| { all.insert(host as usize, vec![icon]); });
            unregister(host, &mut Vec::new());
            assert!(CARD_ICONS.with_borrow(|all| !all.contains_key(&(host as usize))));
            let mut info: ICONINFO = zeroed();
            assert_eq!(GetIconInfo(icon, &mut info), 0);
        }
    }

    #[test]
    fn grid_balances_rows_and_centers_the_last_one() {
        // 5 cards of 100 in 350 px: at most 3 fit per row -> 2 rows of 3 + 2, the 2 centered under the 3
        let (r, tw, th) = grid(5, 350, 1000, 100, 50, 10);
        assert_eq!((tw, th), (320, 110));
        assert_eq!(r[0].left, 0);
        assert_eq!(r[3].left, 55);
        assert_eq!(r[4].top, 60);
    }

    #[test]
    fn grid_shrinks_cards_when_they_do_not_fit() {
        let (r, _, th) = grid(40, 500, 200, 100, 50, 10);
        assert_eq!(r.len(), 40);
        assert!(th <= 200, "{th}");
        assert!(r[0].right < 100);
    }

    #[test]
    fn media_strip_sits_below_preview_area_without_overlap() {
        use super::{CARD_H, CARD_W, MEDIA_H, media_hit, media_rects, preview_area_with};
        let card = RECT { left: 10, top: 10, right: 10 + CARD_W, bottom: 10 + CARD_H + MEDIA_H };
        let pv = preview_area_with(&card, true);
        let btns = media_rects(&card);
        assert!(btns[0].right <= btns[1].left && btns[1].right <= btns[2].left);
        for (i, b) in btns.iter().enumerate() {
            assert!(b.top >= pv.bottom, "button {i} overlaps preview area");
            assert!(b.bottom <= card.bottom && b.left >= card.left && b.right <= card.right);
            assert_eq!(media_hit(&card, (b.left + b.right) / 2, (b.top + b.bottom) / 2), Some(i as u8));
        }
        assert_eq!(media_hit(&card, card.left + 2, card.top + 2), None);
    }

    #[test]
    fn grid_of_nothing_is_empty() {
        assert_eq!(grid(0, 100, 100, 10, 10, 1).0.len(), 0);
    }

    #[test]
    fn pinned_preview_waits_for_release_then_dismisses_cleanly() {
        use super::{HoldInput, HoldStep, PreviewHold, step_hold};
        let idle = HoldInput { inside: false, on_btn: false, down: false, esc: false, fly_open: false, fg: 42 };
        // while the opening click is still held, wait without hiding even outside the popup
        assert_eq!(step_hold(PreviewHold::WaitingRelease, 0, 100, HoldInput { down: true, ..idle }), HoldStep::Keep(PreviewHold::WaitingRelease, 0));
        // released inside hands straight off to normal hover; released outside pins with the current foreground window
        assert_eq!(step_hold(PreviewHold::WaitingRelease, 0, 120, HoldInput { inside: true, ..idle }), HoldStep::Keep(PreviewHold::Hover, 0));
        assert_eq!(step_hold(PreviewHold::WaitingRelease, 0, 120, idle), HoldStep::Keep(PreviewHold::Pinned(42), 0));
        // pinned stays visible well past the 300 ms hover grace period until the pointer enters or the user dismisses it
        assert_eq!(step_hold(PreviewHold::Pinned(42), 0, 5_000, idle), HoldStep::Keep(PreviewHold::Pinned(42), 0));
        assert_eq!(step_hold(PreviewHold::Pinned(42), 0, 5_100, HoldInput { down: true, ..idle }), HoldStep::Hide);
        assert_eq!(step_hold(PreviewHold::Pinned(42), 0, 5_100, HoldInput { fg: 99, ..idle }), HoldStep::Hide);
        assert_eq!(step_hold(PreviewHold::Pinned(42), 0, 5_100, HoldInput { esc: true, ..idle }), HoldStep::Hide);
        assert_eq!(step_hold(PreviewHold::Pinned(42), 0, 5_100, HoldInput { fly_open: true, ..idle }), HoldStep::Hide);
        // clicking or hovering inside (or back on the bar button) switches to hover instead of hiding
        assert_eq!(step_hold(PreviewHold::Pinned(42), 0, 5_100, HoldInput { inside: true, down: true, ..idle }), HoldStep::Keep(PreviewHold::Hover, 0));
        assert_eq!(step_hold(PreviewHold::Pinned(42), 0, 5_100, HoldInput { on_btn: true, ..idle }), HoldStep::Keep(PreviewHold::Hover, 0));
        // once in hover mode, the 300 ms grace period hides it after leaving, and any open flyout hides it at once
        assert_eq!(step_hold(PreviewHold::Hover, 0, 5_200, idle), HoldStep::Keep(PreviewHold::Hover, 5_200));
        assert_eq!(step_hold(PreviewHold::Hover, 5_200, 5_500, idle), HoldStep::Keep(PreviewHold::Hover, 5_200));
        assert_eq!(step_hold(PreviewHold::Hover, 5_200, 5_501, idle), HoldStep::Hide);
        assert_eq!(step_hold(PreviewHold::Hover, 0, 5_200, HoldInput { inside: true, fly_open: true, ..idle }), HoldStep::Hide);
    }

    #[test]
    fn layout_pv_rects_places_groups_above_windows_with_separator() {
        use super::layout_pv_rects;
        // 1 group card + 2 window cards: group centered on top row, separator between, 2 windows below.
        let (rects, sep, tw, th) = layout_pv_rects(1, 2, 1000, 600, 220, 160, 160, 10, 10);
        assert_eq!(rects.len(), 3);
        let sep_y = sep.expect("divider expected when both groups and windows exist");
        assert_eq!(tw, 470); // 10 + 220 + 10 + 220 + 10
        assert_eq!(th, 350); // 10 + 160 + 10 + 160 + 10
        assert!(rects[0].bottom <= sep_y && sep_y <= rects[1].top);
        assert_eq!(rects[0].left, 125); // centered over 450px width
        assert_eq!(rects[1].left, 10);
        assert_eq!(rects[2].left, 240);
        // No group cards: no separator.
        let (only_wins, no_sep, _, _) = layout_pv_rects(0, 2, 1000, 600, 220, 160, 160, 10, 10);
        assert_eq!(only_wins.len(), 2);
        assert!(no_sep.is_none());
    }

    #[test]
    fn app_label_uses_window_title_for_generic_hosts() {
        use super::app_label;
        assert_eq!(app_label(r"c:\windows\system32\applicationframehost.exe", "Calculator"), "Calculator");
        assert_eq!(app_label(r"c:\program files\code\code.exe", "main.rs - VS Code"), "Code");
        assert_eq!(app_label("", "Untitled"), "Untitled");
    }

    #[test]
    fn dwm_allows_two_thumbnails_for_same_host_and_source() {
        unsafe {
            use super::*;
            let hi = GetModuleHandleW(null());
            let host = CreateWindowExW(WS_EX_NOACTIVATE, wide("STATIC").as_ptr(), null(), WS_POPUP, -28000, -26000, 240, 160, null_mut(), null_mut(), hi, null());
            let src = CreateWindowExW(WS_EX_NOACTIVATE, wide("STATIC").as_ptr(), wide("ThumbSrc").as_ptr(), WS_POPUP | WS_VISIBLE, -27000, -26000, 200, 120, null_mut(), null_mut(), hi, null());
            assert!(!host.is_null() && !src.is_null());
            let mut id1 = 0isize;
            let mut id2 = 0isize;
            let hr1 = DwmRegisterThumbnail(host, src, &mut id1);
            let hr2 = DwmRegisterThumbnail(host, src, &mut id2);
            if hr1 == 0 { DwmUnregisterThumbnail(id1); }
            if hr2 == 0 { DwmUnregisterThumbnail(id2); }
            DestroyWindow(src);
            DestroyWindow(host);
            assert_eq!(hr1, 0, "first DwmRegisterThumbnail failed: {hr1:#x}");
            assert_eq!(hr2, 0, "second DwmRegisterThumbnail for same pair failed: {hr2:#x}");
            assert_ne!(id1, id2);
        }
    }

    #[test]
    fn the_track_title_picks_the_window_it_plays_in() {
        use super::narrow_by_title;
        let matched = [true, true];
        let titles = vec!["Neon River - YouTube — Chrome".to_string(), "Downloads — Chrome".to_string()];
        assert_eq!(narrow_by_title(&matched, &titles, "Neon River"), vec![true, false]);
        // no window carries the track (the player names it differently): the whole app keeps the transport
        assert_eq!(narrow_by_title(&matched, &titles, "Some other song"), matched.to_vec());
        let both = vec!["Neon River".to_string(), "Neon River (live)".to_string()];
        assert_eq!(narrow_by_title(&matched, &both, "Neon River"), matched.to_vec());
        // one window of the app is never narrowed: the session already belongs to that app alone
        assert_eq!(narrow_by_title(&[true], &["Downloads — Chrome".to_string()], "Neon River"), vec![true]);
        assert_eq!(narrow_by_title(&[false, false], &titles, "Neon River"), vec![false, false]);
    }
}
