//! topbar: the Alt+Tab grid.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

const WM_SW_DESK_DONE: u32 = WM_APP + 64; // wp: 0=move_ok, 1=move_fail, 2=created_desk, 3=switched_desk; lp: target_idx (or hwnd low bits)
const SW_DRAG_ANIM_TIMER: usize = 11; // smooth 80fps lerp for cursor blob, hover swell, and card nudge
const SW_CLOSE_DRAG_PX: i32 = 96; // logical px dragged upward to close a window card

/// Progress (`0.0..=1.0`) of an upward swipe-to-close drag gesture.
pub(super) fn drag_up_close_progress(start_y: i32, cur_y: i32, threshold: i32) -> f32 {
    if threshold <= 0 {
        return 0.0;
    }
    ((start_y - cur_y) as f32 / threshold as f32).clamp(0.0, 1.0)
}

/// True when a card has been dragged upward far enough to close on release.
pub(super) fn drag_up_close(start_y: i32, cur_y: i32, threshold: i32) -> bool {
    threshold > 0 && start_y - cur_y >= threshold
}

#[derive(Clone, Copy)]
struct CardDrag {
    card_idx: usize,
    hwnd: HWND,
    start: (i32, i32),
    cur: (i32, i32),
    active: bool,
}

#[derive(Clone, Copy)]
struct DragAnim {
    card_idx: usize,
    cur_x: f32,
    cur_y: f32,
    blob_t: f32,
    card_dx: f32,
    card_dy: f32,
    show_blob: bool,
    last_ms: u64,
}

thread_local! {
    pub(super) static SWWND: Cell<HWND> = const { Cell::new(null_mut()) }; // the Alt+Tab switcher
    pub(super) static SW: RefCell<(Vec<HWND>, usize)> = const { RefCell::new((Vec::new(), 0)) }; // its windows (z-order) and selection
    pub(super) static SW_MON: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) }; // the monitor it is shown on
    pub(super) static SW_CARDS: RefCell<(Vec<RECT>, Vec<Option<thumbs::Thumbnail>>)> = const { RefCell::new((Vec::new(), Vec::new())) }; // card rects, DWM previews
    pub(super) static SW_HOVER: Cell<Option<usize>> = const { Cell::new(None) };
    pub(super) static SW_CLOSE_PRESS: Cell<Option<HWND>> = const { Cell::new(None) };
    pub(super) static SW_ACT_PRESS: Cell<Option<SwPress>> = const { Cell::new(None) };
    static SW_DRAG: Cell<Option<CardDrag>> = const { Cell::new(None) };
    static SW_DRAG_ANIM: Cell<Option<DragAnim>> = const { Cell::new(None) };
    static SW_DRAG_PAINT_MS: Cell<u64> = const { Cell::new(0) };
    static SW_PLATE_RECT: Cell<RECT> = const { Cell::new(RECT { left: 0, top: 0, right: 0, bottom: 0 }) };
    static SW_MOVING_HWND: Cell<Option<(HWND, usize)>> = const { Cell::new(None) };
    pub(super) static SW_DESKS: RefCell<Vec<vdesk::DeskInfo>> = const { RefCell::new(Vec::new()) };
    pub(super) static SW_DESK_RECTS: RefCell<Vec<RECT>> = const { RefCell::new(Vec::new()) };
    pub(super) static SW_NEW_DESK_RECT: Cell<Option<RECT>> = const { Cell::new(None) };
    pub(super) static SW_DESK_HOVER: Cell<Option<usize>> = const { Cell::new(None) };
    pub(super) static SW_NEW_DESK_HOVER: Cell<bool> = const { Cell::new(false) };
    pub(super) static SW_STATUS: RefCell<Option<(String, u64)>> = const { RefCell::new(None) };
    // where the pointer was when the cards were laid out: a window appearing under a still pointer gets a WM_MOUSEMOVE,
    // which must not pick the card under it (#183, #116); None once the pointer really moved
    pub(super) static SW_PT: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
    // a game's cursor clip when the switcher opened, and its window: put back on close when we return to it
    pub(super) static SW_CLIP: Cell<Option<(RECT, HWND)>> = const { Cell::new(None) };
    // optional dimmed overlay shown behind the Multitasking View when `SwDim > 0`
    pub(super) static SW_DIM: Cell<HWND> = const { Cell::new(null_mut()) };
    // cached frosted Acrylic/Blur snapshot captured once on open (avoids DwmFlush stalls during Alt+Tab cycling)
    pub(super) static SW_BG: RefCell<Option<SwBackdropCache>> = const { RefCell::new(None) };
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SwPress {
    MovePrev(HWND),
    MoveNext(HWND),
    Desk(usize),
    NewDesk,
}

pub(super) struct SwBackdropCache {
    left: i32,
    top: i32,
    w: i32,
    h: i32,
    mode: u32,
    tint: u32,
    tint_a: u8,
    px: Vec<u32>,
}

/// Maps `SwDim` option (`0..=4`) to overlay alpha (`0` = off).
pub(crate) fn sw_dim_alpha(opt_val: u32) -> u8 {
    match opt_val {
        1 => 64,  // 25%
        2 => 115, // 45%
        3 => 166, // 65%
        4 => 204, // 80%
        _ => 0,
    }
}

/// Crops a `w x h` DIB slice out of a larger cached snapshot if it covers `(x, y, w, h)`.
fn crop_backdrop(cache: &SwBackdropCache, x: i32, y: i32, w: i32, h: i32) -> Option<Vec<u32>> {
    if w <= 0 || h <= 0 || x < cache.left || y < cache.top || x + w > cache.left + cache.w || y + h > cache.top + cache.h {
        return None;
    }
    let ox = (x - cache.left) as usize;
    let oy = (y - cache.top) as usize;
    let (cw, wu, hu) = (cache.w as usize, w as usize, h as usize);
    let mut out = vec![0u32; wu * hu];
    for row in 0..hu {
        let src = (oy + row) * cw + ox;
        let dst = row * wu;
        out[dst..dst + wu].copy_from_slice(&cache.px[src..src + wu]);
    }
    Some(out)
}

/// Copies the cached frosted backdrop into `dc` at `(dx, dy, w, h)`. Returns `false` if unavailable.
pub(crate) unsafe fn draw_sw_backdrop(host: HWND, dc: HDC, dx: i32, dy: i32, w: i32, h: i32) -> bool {
    let mut wr: RECT = zeroed();
    if w <= 0 || h <= 0 || GetWindowRect(host, &mut wr) == 0 {
        return false;
    }
    let sx = wr.left + dx;
    let sy = wr.top + dy;
    let drawn = SW_BG.with_borrow(|slot| {
        let Some(c) = slot.as_ref() else { return false };
        let exact = c.left == sx && c.top == sy && c.w == w && c.h == h;
        let owned;
        let slice: &[u32] = if exact {
            &c.px
        } else {
            let Some(cropped) = crop_backdrop(c, sx, sy, w, h) else { return false };
            owned = cropped;
            &owned
        };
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
        SetDIBitsToDevice(dc, dx, dy, w as u32, h as u32, 0, 0, 0, h as u32, slice.as_ptr() as _, &bi, DIB_RGB_COLORS) != 0
    });
    drawn
}

unsafe extern "system" fn dim_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut r: RECT = zeroed();
            GetClientRect(hwnd, &mut r);
            fill(dc, r, mix(rgb(0, 0, 0), pal().bg, 0.35), 0);
            EndPaint(hwnd, &mut ps);
            0
        }
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
            if HOT.get() != TASKVIEW {
                SWITCHING.store(false, Relaxed);
                alt_done(true);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

unsafe fn ensure_dim_wnd() -> HWND {
    let existing = SW_DIM.get();
    if !existing.is_null() {
        return existing;
    }
    let hi = GetModuleHandleW(null());
    let cls = wide("topbar_sw_dim");
    RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(dim_proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: cls.as_ptr(), ..zeroed() });
    let hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED,
        cls.as_ptr(),
        null(),
        WS_POPUP,
        0, 0, 1, 1,
        null_mut(), null_mut(), hi, null(),
    );
    SW_DIM.set(hwnd);
    hwnd
}

fn collect_switcher_windows(prefer_mon: Option<RECT>) -> (Vec<HWND>, RECT) {
    unsafe {
        let mut v: Vec<HWND> = Vec::new();
        EnumWindows(Some(collect), &mut v as *mut _ as LPARAM); // z-order: the active window first, then the one before it
        // ... but the topmost band (always-on-top overlays) comes before every normal window there: tier it back (#549)
        let with_topmost: Vec<(HWND, bool)> = v.iter().map(|&w| (w, GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0)).collect();
        v = alt_order::switcher_order(&with_topmost, Some(GetForegroundWindow()));
        // per monitor: only the windows on the active/switcher monitor (when there is another one to switch to), shown on that monitor
        let [ml, mt, mr, mb] = crate::barmon::rect();
        let mut mon = prefer_mon.unwrap_or(RECT { left: ml, top: mt, right: mr, bottom: mb });
        if i18n::style::alttab_per_monitor() && !v.is_empty() {
            let of = |w: HWND| MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST);
            let m0 = if let Some(pm) = prefer_mon {
                MonitorFromRect(&pm, MONITOR_DEFAULTTONEAREST)
            } else {
                of(v[0])
            };
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(m0, &mut mi) != 0 {
                let same: Vec<HWND> = v.iter().copied().filter(|&w| of(w) == m0).collect();
                if prefer_mon.is_some() || same.len() > 1 {
                    v = same;
                    mon = mi.rcMonitor;
                }
            }
        }
        (v, mon)
    }
}

/// Refreshes the open Multitasking View in place after switching virtual desktops so it displays the
/// destination desktop's open windows (and keeps the desktop pill bar open even on an empty desktop).
pub(super) unsafe fn sw_refresh() {
    let sw = SWWND.get();
    if sw.is_null() || IsWindowVisible(sw) == 0 || SW_MOVING_HWND.get().is_some() {
        return;
    }
    let mon = SW_MON.get();
    let prefer_mon = (mon.right > mon.left && mon.bottom > mon.top).then_some(mon);
    let (new_wins, new_mon) = collect_switcher_windows(prefer_mon);
    let new_desks = vdesk::list_desktops();
    let same_wins = SW.with_borrow(|(v, _)| *v == new_wins);
    let same_desks = SW_DESKS.with_borrow(|ds| {
        ds.len() == new_desks.len()
            && ds.iter().zip(&new_desks).all(|(a, b)| a.idx == b.idx && a.current == b.current && a.name == b.name)
    });
    if same_wins && same_desks {
        return; // zero-flicker no-op when the settle timer fires after cards are already up to date
    }
    if SW_DRAG.take().is_some() {
        ReleaseCapture();
    }
    KillTimer(sw, SW_DRAG_ANIM_TIMER);
    SW_DRAG_ANIM.set(None);
    SW_DRAG_PAINT_MS.set(0);
    SW_CLOSE_PRESS.set(None);
    SW_ACT_PRESS.set(None);
    let sel = if new_wins.is_empty() { 0 } else { SW.with_borrow(|(_, i)| (*i).min(new_wins.len() - 1)) };
    SW.set((new_wins, sel));
    SW_MON.set(new_mon);
    sw_layout(sw);
    InvalidateRect(sw, null(), 0);
}

pub(super) unsafe fn alt_tab(back: bool) {
    let sw = SWWND.get();
    if IsWindowVisible(sw) == 0 {
        let (v, mon) = collect_switcher_windows(None);
        let n = v.len();
        if n == 0 {
            return SWITCHING.store(false, Relaxed);
        }
        SW.set((v, if n == 1 { 0 } else if back { n - 1 } else { 1 }));
        SW_MON.set(mon);
        // a game in mouse-look clips the pointer to a pixel at its center and re-clips it while it keeps the focus, so the
        // pointer snaps back the moment it leaves the cards. Take the focus (as the system switcher does) so the game lets
        // the pointer go anywhere, and release the clip too in case it keeps it without the focus.
        let mut c: RECT = zeroed();
        let fg = GetForegroundWindow();
        SW_CLIP.set(None);
        if GetClipCursor(&mut c) != 0 && clipped(&c) {
            SW_CLIP.set(Some((c, fg)));
            ClipCursor(null());
            SetTimer(sw, SW_CLIP_TIMER, 10, None);
        }
        sw_layout(sw);
        if SW_CLIP.get().is_some() {
            let ex = GetWindowLongW(sw, GWL_EXSTYLE) as u32;
            SetWindowLongW(sw, GWL_EXSTYLE, (ex & !WS_EX_NOACTIVATE) as i32);
            force_fg(sw);
        }
    } else {
        SW.with_borrow_mut(|(v, i)| {
            if v.is_empty() {
                *i = 0;
            } else {
                *i = if back { (*i + v.len() - 1) % v.len() } else { (*i + 1) % v.len() };
            }
        });
    }
    InvalidateRect(sw, null(), 0);
}

/// Sizes the switcher for its windows (centered on its monitor) and puts the live previews on the cards.
pub(super) unsafe fn sw_layout(sw: HWND) {
    SW_HOVER.set(None);
    SW_DESK_HOVER.set(None);
    SW_NEW_DESK_HOVER.set(false);
    SW_PT.set(Some(cursor()));
    let desks = vdesk::list_desktops();
    let bar_h = sc(thumbs::DESK_BAR_H);
    let bleed = sc(thumbs::SW_BLEED);
    let mon = SW_MON.get();
    let (scr, sch) = (mon.right - mon.left, mon.bottom - mon.top);
    let pad = sc(thumbs::GAP) + sc(4);
    let wins = SW.with_borrow(|(v, _)| v.clone());
    let k = if opt(Opt::BigAltTab) != 0 { 5 } else { 3 }; // halves: bigger than the hover previews (#190)
    let (mut rects, tw, th) = thumbs::grid(wins.len(), scr * 9 / 10 - 2 * pad, (sch * 8 / 10 - 2 * pad - bar_h).max(sc(120)), sc(thumbs::CARD_W * k / 2), sc(thumbs::CARD_H * k / 2), sc(thumbs::GAP));
    rects.iter_mut().for_each(|r| *r = RECT { left: r.left + pad, top: r.top + pad, right: r.right + pad, bottom: r.bottom + pad });
    let min_w = thumbs::desk_bar_min_width(&desks) + 2 * pad;
    let (w, h) = (tw.max(min_w - 2 * pad) + 2 * pad, th + 2 * pad + bar_h);
    if w > tw + 2 * pad {
        let shift = (w - (tw + 2 * pad)) / 2;
        rects.iter_mut().for_each(|r| { r.left += shift; r.right += shift; });
    }
    let (mut desk_rects, mut new_desk_rect) = thumbs::desk_bar_layout(&desks, w, h - bar_h, bar_h);
    // Offset client coordinates by the transparent outer bleed apron so metaball blobs can overflow outside the plate.
    rects.iter_mut().for_each(|r| { r.left += bleed; r.top += bleed; r.right += bleed; r.bottom += bleed; });
    desk_rects.iter_mut().for_each(|r| { r.left += bleed; r.top += bleed; r.right += bleed; r.bottom += bleed; });
    new_desk_rect.left += bleed;
    new_desk_rect.top += bleed;
    new_desk_rect.right += bleed;
    new_desk_rect.bottom += bleed;
    SW_PLATE_RECT.set(RECT { left: bleed, top: bleed, right: bleed + w, bottom: bleed + h });
    SW_DESKS.set(desks);
    SW_DESK_RECTS.set(desk_rects);
    SW_NEW_DESK_RECT.set(Some(new_desk_rect));
    let (wx, wy) = (mon.left + (scr - w) / 2, mon.top + (sch - h) / 2);
    SW_CARDS.with_borrow_mut(|(_, ids)| thumbs::unregister(sw, ids));
    thumbs::clear_switcher_plate_cache();
    thumbs::clear_nudge_cache();
    // DWMWCP_DONOTROUND (1) + no window region: lets the transparent outer bleed apron hold overflowing blobs unclipped.
    let corner: i32 = 1;
    let _ = DwmSetWindowAttribute(sw, 33, &corner as *const i32 as _, 4);
    SetWindowRgn(sw, null_mut(), 1);
    let bd_mode = opt(Opt::SwBackdrop);
    if matches!(bd_mode, 1 | 2) {
        let tint_a = acrylic::bar_tint_alpha(bd_mode, opt(Opt::SwOpacity));
        let need_cap = SW_BG.with_borrow(|slot| match slot {
            None => true,
            Some(c) => {
                c.mode != bd_mode
                    || c.tint != pal().bg
                    || c.tint_a != tint_a
                    || wx < c.left
                    || wy < c.top
                    || wx + w > c.left + c.w
                    || wy + h > c.top + c.h
            }
        });
        if need_cap {
            let px = acrylic::snapshot_rect(wx, wy, w, h, bd_mode, pal().bg, tint_a);
            SW_BG.set(Some(SwBackdropCache { left: wx, top: wy, w, h, mode: bd_mode, tint: pal().bg, tint_a, px }));
        }
    } else {
        SW_BG.set(None);
    }
    let dim_a = sw_dim_alpha(opt(Opt::SwDim));
    if dim_a > 0 {
        let dim = ensure_dim_wnd();
        if !dim.is_null() {
            SetLayeredWindowAttributes(dim, 0, dim_a, LWA_ALPHA);
            SetWindowPos(dim, HWND_TOPMOST, mon.left, mon.top, scr, sch, SWP_NOACTIVATE | SWP_SHOWWINDOW);
            InvalidateRect(dim, null(), 0);
        }
    } else if !SW_DIM.get().is_null() {
        ShowWindow(SW_DIM.get(), SW_HIDE);
    }
    SetWindowPos(sw, HWND_TOPMOST, wx - bleed, wy - bleed, w + 2 * bleed, h + 2 * bleed, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    let ids = thumbs::register(sw, &wins, &rects);
    SW_CARDS.set((rects, ids));
}

/// Request a normal close without activating the target. The app may cancel, so wait for its window to go away.
pub(super) unsafe fn alt_close(index: usize) {
    let w = SW.with_borrow(|(v, _)| v.get(index).copied());
    if let Some(w) = w {
        PostMessageW(w, WM_CLOSE, 0, 0);
    }
}

/// Moves window at `index` in the switcher to virtual desktop `target_idx` (0-based)
/// safely on a background COM thread (unregisters its DWM thumbnail first to avoid crashes).
pub(super) unsafe fn alt_move_to(index: usize, target_idx: usize) {
    if SW_MOVING_HWND.get().is_some() {
        return; // serialize moves so two COM calls never race each other
    }
    let Some(w) = SW.with_borrow(|(v, _)| v.get(index).copied()) else { return };
    if IsWindow(w) == 0 {
        return;
    }
    let desks = vdesk::list_desktops();
    let Some(dest) = desks.get(target_idx).cloned() else { return };
    if dest.current {
        SW_CARDS.with_borrow(|(_, ids)| thumbs::reset_thumbnail_offset(ids, index));
        SW_STATUS.set(Some((tf!("Уже на {}", "Already on {}", dest.name), now_ms() + 1400)));
        InvalidateRect(SWWND.get(), null(), 0);
        return;
    }
    let sw = SWWND.get() as isize;
    let hw = w as isize;
    // Unregister live DWM thumbnails before reparenting the window across desktops.
    KillTimer(sw as HWND, SW_DRAG_ANIM_TIMER);
    SW_DRAG_ANIM.set(None);
    SW_CARDS.with_borrow_mut(|(_, ids)| thumbs::unregister(sw as HWND, ids));
    SW_MOVING_HWND.set(Some((w, target_idx)));
    SW_STATUS.set(Some((tf!("Перенос → {}…", "Moving → {}…", dest.name), now_ms() + 3000)));
    InvalidateRect(sw as HWND, null(), 0);
    std::thread::spawn(move || {
        let ok = vdesk::move_window_to_desktop(hw as HWND, target_idx);
        PostMessageW(sw as HWND, WM_SW_DESK_DONE, usize::from(!ok), target_idx as isize);
    });
}

/// Moves window at `index` to the previous (`-1`) or next (`+1`) workspace with wraparound.
pub(super) unsafe fn alt_move_step(index: usize, delta: isize) {
    let desks = vdesk::list_desktops();
    let cur = desks.iter().position(|d| d.current).unwrap_or(0);
    if let Some(next) = vdesk::wrapped_target(cur, desks.len(), delta) {
        alt_move_to(index, next);
    }
}

/// Creates a new workspace on a background COM thread and refreshes the drop zones inside the switcher.
pub(super) unsafe fn alt_new_desktop() {
    let sw = SWWND.get() as isize;
    std::thread::spawn(move || {
        if vdesk::create_desktop() {
            PostMessageW(sw as HWND, WM_SW_DESK_DONE, 2, 0);
        }
    });
}

pub(super) fn sw_status_text() -> Option<String> {
    let now = unsafe { now_ms() };
    SW_STATUS.with_borrow(|s| s.as_ref().filter(|(_, until)| now < *until).map(|(t, _)| t.clone()))
}

pub(super) unsafe fn sw_remove_window(w: HWND) {
    let empty = SW.with_borrow_mut(|(v, i)| {
        let index = v.iter().position(|&candidate| candidate == w)?;
        v.remove(index);
        *i = (*i - usize::from(index < *i)).min(v.len().saturating_sub(1));
        Some(v.is_empty())
    });
    if empty == Some(true) {
        alt_done(true);
        SWITCHING.store(false, Relaxed);
    } else if empty == Some(false) {
        sw_layout(SWWND.get());
        InvalidateRect(SWWND.get(), null(), 0);
    }
}

/// Alt released: switch to the selected window (restored if minimized). Esc: just close.
pub(super) unsafe fn alt_done(cancel: bool) {
    ShowWindow(SWWND.get(), SW_HIDE);
    let dim = SW_DIM.get();
    if !dim.is_null() {
        ShowWindow(dim, SW_HIDE);
    }
    SW_BG.set(None);
    KillTimer(SWWND.get(), SW_CLIP_TIMER);
    KillTimer(SWWND.get(), SW_OUTSIDE_TIMER);
    KillTimer(SWWND.get(), SW_DRAG_ANIM_TIMER);
    SW_HOVER.set(None);
    SW_CLOSE_PRESS.set(None);
    SW_ACT_PRESS.set(None);
    if SW_DRAG.take().is_some() {
        ReleaseCapture();
    }
    SW_DRAG_ANIM.set(None);
    SW_DRAG_PAINT_MS.set(0);
    thumbs::clear_nudge_cache();
    SW_MOVING_HWND.set(None);
    SW_DESK_HOVER.set(None);
    SW_NEW_DESK_HOVER.set(false);
    SW_STATUS.set(None);
    SW_CARDS.with_borrow_mut(|(r, ids)| {
        thumbs::unregister(SWWND.get(), ids);
        r.clear();
    });
    let (v, i) = SW.take();
    let target = v.get(i).copied().filter(|&w| !cancel && IsWindowVisible(w) != 0);
    if let Some(w) = target {
        if w as isize != FS_WND.get() {
            FS_LEFT.set(now_ms()); // the user left the fullscreen window: no settling wait (#269)
        }
        bring(w);
    }
    // we took the focus and made the switcher activatable because a game was clipping the pointer: put the style back,
    // return the focus to that game on Esc, and give it its mouse-look clip back when we stay on / return to it
    if let Some((c, fg)) = SW_CLIP.take() {
        let sw = SWWND.get();
        let ex = GetWindowLongW(sw, GWL_EXSTYLE) as u32;
        SetWindowLongW(sw, GWL_EXSTYLE, (ex | WS_EX_NOACTIVATE) as i32);
        let return_to_game = cancel && IsWindowVisible(fg) != 0;
        if return_to_game {
            force_fg(fg);
        }
        if return_to_game || target == Some(fg) {
            ClipCursor(&c);
        }
    }
}

/// Advances the smooth exponential easing for the dragged card nudge, cursor metaball position,
/// and hover-swell radius. Stops `SW_DRAG_ANIM_TIMER` automatically once converged.
unsafe fn step_drag_anim(hwnd: HWND) {
    let Some(mut a) = SW_DRAG_ANIM.get() else {
        KillTimer(hwnd, SW_DRAG_ANIM_TIMER);
        return;
    };
    let now = now_ms();
    let dt = (now.saturating_sub(a.last_ms) as f32 / 1000.0).clamp(0.004, 0.05);
    a.last_ms = now;

    let drag_active = SW_DRAG.get().filter(|d| d.active);
    let (tx, ty, tb, tdx, tdy) = if let Some(d) = drag_active {
        let dh = SW_DESK_HOVER.get();
        let over_desk = dh.is_some();
        let up_px = d.start.1 - d.cur.1;
        if !over_desk && up_px > sc(12) {
            // Swipe-up-to-close: lift the card straight upward following the pointer.
            let max_lift = sc(120) as f32;
            let lift = -((up_px as f32 * 0.78).min(max_lift));
            let drift_x = ((d.cur.0 - d.start.0) as f32 * 0.16).clamp(-(sc(28) as f32), sc(28) as f32);
            (d.cur.0 as f32, d.cur.1 as f32, 0.0, drift_x, lift)
        } else {
            let tcenter = SW_DESK_RECTS.with_borrow(|rs| {
                dh.and_then(|di| rs.get(di))
                    .map(|dr| ((dr.left + dr.right) / 2, (dr.top + dr.bottom) / 2))
            }).unwrap_or(d.cur);
            let (ndx, ndy) = SW_CARDS.with_borrow(|(rs, _)| {
                rs.get(d.card_idx).map_or((0, 0), |orig| thumbs::drag_card_nudge(orig, tcenter, over_desk))
            });
            (d.cur.0 as f32, d.cur.1 as f32, if over_desk { 1.0 } else { 0.0 }, ndx as f32, ndy as f32)
        }
    } else {
        (a.cur_x, a.cur_y, 0.0, 0.0, 0.0)
    };

    let k_cur = 1.0 - (-dt * 28.0).exp();
    let k_blob = 1.0 - (-dt * 11.5).exp();
    let k_card = 1.0 - (-dt * 12.5).exp();

    a.cur_x += (tx - a.cur_x) * k_cur;
    a.cur_y += (ty - a.cur_y) * k_cur;
    a.blob_t += (tb - a.blob_t) * k_blob;
    a.card_dx += (tdx - a.card_dx) * k_card;
    a.card_dy += (tdy - a.card_dy) * k_card;

    let done_pos = (tx - a.cur_x).abs() < 0.35 && (ty - a.cur_y).abs() < 0.35;
    let done_blob = (tb - a.blob_t).abs() < 0.008;
    let done_card = (tdx - a.card_dx).abs() < 0.25 && (tdy - a.card_dy).abs() < 0.25;

    if done_pos { a.cur_x = tx; a.cur_y = ty; }
    if done_blob { a.blob_t = tb; }
    if done_card { a.card_dx = tdx; a.card_dy = tdy; }

    SW_DRAG_PAINT_MS.set(now);
    if drag_active.is_none() && done_card && done_blob {
        SW_DRAG_ANIM.set(None);
        KillTimer(hwnd, SW_DRAG_ANIM_TIMER);
        SW_CARDS.with_borrow(|(_, ids)| thumbs::reset_thumbnail_offset(ids, a.card_idx));
        InvalidateRect(hwnd, null(), 0);
        return;
    }
    SW_DRAG_ANIM.set(Some(a));
    // Keep the timer running while dragging so the live metaball distortion phase shifts smoothly.
    if drag_active.is_none() && done_pos && done_blob && done_card {
        KillTimer(hwnd, SW_DRAG_ANIM_TIMER);
    }
    InvalidateRect(hwnd, null(), 0);
}

pub(super) unsafe extern "system" fn sw_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp & 0xffff) as i16 as i32, (lp >> 16) as i16 as i32);
    let in_rect = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    let at = || SW_CARDS.with_borrow(|(r, _)| thumbs::card_at(r, x, y));
    let close_at = |k| SW_CARDS.with_borrow(|(r, _)| in_rect(&thumbs::close_rect(&r[k])));
    let move_at = |k| SW_CARDS.with_borrow(|(r, _)| {
        let [p, n] = thumbs::move_rects(&r[k]);
        if in_rect(&p) { Some(0u8) } else if in_rect(&n) { Some(1u8) } else { None }
    });
    let desk_at = || SW_DESK_RECTS.with_borrow(|rs| rs.iter().position(in_rect));
    let new_desk_at = || SW_NEW_DESK_RECT.get().is_some_and(|r| in_rect(&r));
    let close_shown = |k| SW_HOVER.get() == Some(k) || SW.with_borrow(|(_, i)| *i == k);
    let multi_desks = || SW_DESKS.with_borrow(|d| d.len() >= 2);
    match msg {
        WM_SW_DESK_DONE => {
            if wp == 3 {
                if IsWindowVisible(hwnd) != 0 {
                    SW_STATUS.set(None);
                    sw_refresh();
                    crate::on_desktop_switch();
                }
                return 0;
            }
            if wp == 2 {
                if IsWindowVisible(hwnd) != 0 {
                    let count = vdesk::list_desktops().len();
                    SW_STATUS.set(Some((tf!("Создан стол {}", "Created desktop {}", count), now_ms() + 1500)));
                    sw_layout(hwnd);
                    InvalidateRect(hwnd, null(), 0);
                }
                return 0;
            }
            let pending = SW_MOVING_HWND.take();
            if IsWindowVisible(hwnd) == 0 {
                return 0;
            }
            if wp == 0 && let Some((w, target_idx)) = pending {
                let name = vdesk::list_desktops().get(target_idx).map(|d| d.name.clone()).unwrap_or_default();
                let msg = tf!("Перенесено → {}", "Moved → {}", name);
                island::note(&win_title(w), &msg);
                SW_STATUS.set(Some((msg, now_ms() + 1600)));
                sw_remove_window(w);
            } else {
                SW_STATUS.set(Some((t!("Не удалось перенести окно", "Could not move window").to_string(), now_ms() + 1800)));
                sw_layout(hwnd);
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_PAINT => SW.with_borrow(|(v, sel)| {
            SW_CARDS.with_borrow(|(r, ids)| {
                SW_DESKS.with_borrow(|desks| {
                    SW_DESK_RECTS.with_borrow(|drects| {
                        let drag_anim = SW_DRAG_ANIM.get().map(|a| (a.card_idx, a.cur_x, a.cur_y, a.blob_t, a.card_dx, a.card_dy, a.show_blob));
                        let dragging = SW_DRAG.get().is_some_and(|d| d.active);
                        let close_pull = SW_DRAG.get()
                            .filter(|d| d.active && SW_DESK_HOVER.get().is_none())
                            .map_or(0.0, |d| drag_up_close_progress(d.start.1, d.cur.1, sc(SW_CLOSE_DRAG_PX)));
                        thumbs::paint_switcher(
                            hwnd,
                            v,
                            r,
                            ids,
                            Some(*sel),
                            SW_HOVER.get(),
                            desks,
                            drects,
                            SW_NEW_DESK_RECT.get(),
                            SW_DESK_HOVER.get(),
                            SW_NEW_DESK_HOVER.get(),
                            sw_status_text().as_deref(),
                            drag_anim,
                            dragging,
                            close_pull,
                        );
                    });
                });
            });
        }),
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        WM_MOUSEMOVE => {
            if let Some(mut d) = SW_DRAG.get() {
                let dist = (x - d.start.0).abs().max((y - d.start.1).abs());
                let activated = !d.active && dist >= sc(6);
                if activated {
                    d.active = true;
                }
                let moved = (x - d.cur.0).abs().max((y - d.cur.1).abs());
                d.cur = (x, y);
                SW_DRAG.set(Some(d));
                if d.active {
                    let dh = desk_at();
                    SW_DESK_HOVER.set(dh);
                    SW_NEW_DESK_HOVER.set(false);
                    let now = now_ms();
                    if activated || SW_DRAG_ANIM.get().is_none() {
                        SW_DRAG_ANIM.set(Some(DragAnim {
                            card_idx: d.card_idx,
                            cur_x: x as f32,
                            cur_y: y as f32,
                            blob_t: if dh.is_some() { 1.0 } else { 0.0 },
                            card_dx: 0.0,
                            card_dy: 0.0,
                            show_blob: true,
                            last_ms: now,
                        }));
                    }
                    // Keep the smooth drag animation timer running (~60 fps) while dragging or easing.
                    SetTimer(hwnd, SW_DRAG_ANIM_TIMER, 16, None);
                    if activated || moved >= sc(4) && now.saturating_sub(SW_DRAG_PAINT_MS.get()) >= 16 {
                        step_drag_anim(hwnd);
                    }
                }
                return 0;
            }
            if SW_PT.get().is_some_and(|p| nudged(p, cursor(), sc(10))) {
                return 0;
            }
            SW_PT.set(None);
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            let hit = at();
            let dh = desk_at();
            let nh = new_desk_at();
            let hover_changed = (SW_HOVER.replace(hit) != hit)
                | (SW_DESK_HOVER.replace(dh) != dh)
                | (SW_NEW_DESK_HOVER.replace(nh) != nh);
            // Hovering never changes the selected/top window — drag a card onto a desktop zone to move, or click to switch.
            thread_local!(static ON_BTN: Cell<u8> = const { Cell::new(0) });
            let on_btn = match hit {
                Some(k) if close_at(k) => 1,
                Some(k) => match move_at(k) { Some(0) => 2, Some(1) => 3, _ => 0 },
                None => 0,
            };
            if ON_BTN.replace(on_btn) != on_btn || hover_changed {
                InvalidateRect(hwnd, null(), 0);
            }
        }
        WM_MOUSELEAVE => {
            if SW_DRAG.get().is_some() {
                return 0;
            }
            let c1 = SW_HOVER.take().is_some();
            let c2 = SW_DESK_HOVER.take().is_some();
            let c3 = SW_NEW_DESK_HOVER.replace(false);
            if c1 || c2 || c3 { InvalidateRect(hwnd, null(), 0); }
        }
        WM_LBUTTONDOWN => {
            if let Some(di) = desk_at() {
                SW_CLOSE_PRESS.set(None);
                SW_DRAG.set(None);
                SW_ACT_PRESS.set(Some(SwPress::Desk(di)));
                return 0;
            }
            if new_desk_at() {
                SW_CLOSE_PRESS.set(None);
                SW_DRAG.set(None);
                SW_ACT_PRESS.set(Some(SwPress::NewDesk));
                return 0;
            }
            if let Some(k) = at() {
                if close_shown(k) {
                    if close_at(k) {
                        SW_ACT_PRESS.set(None);
                        SW_DRAG.set(None);
                        SW_CLOSE_PRESS.set(SW.with_borrow(|(v, _)| v.get(k).copied()));
                        return 0;
                    }
                    if multi_desks() && let Some(m) = move_at(k) {
                        SW_CLOSE_PRESS.set(None);
                        SW_DRAG.set(None);
                        let hw = SW.with_borrow(|(v, _)| v.get(k).copied());
                        SW_ACT_PRESS.set(hw.map(|h| if m == 0 { SwPress::MovePrev(h) } else { SwPress::MoveNext(h) }));
                        return 0;
                    }
                }
                if let Some(w) = SW.with_borrow(|(v, _)| v.get(k).copied()) {
                    SW_CLOSE_PRESS.set(None);
                    SW_ACT_PRESS.set(None);
                    SW_DRAG.set(Some(CardDrag { card_idx: k, hwnd: w, start: (x, y), cur: (x, y), active: false }));
                    SetCapture(hwnd);
                    return 0;
                }
            }
            let plate = SW_PLATE_RECT.get();
            if !in_rect(&plate) {
                SW_CLOSE_PRESS.set(None);
                SW_ACT_PRESS.set(None);
                SW_DRAG.set(None);
                SWITCHING.store(false, Relaxed);
                alt_done(true);
                return 0;
            }
            SW_CLOSE_PRESS.set(None);
            SW_ACT_PRESS.set(None);
            SW_DRAG.set(None);
        }
        WM_LBUTTONUP => {
            if let Some(d) = SW_DRAG.take() {
                ReleaseCapture();
                if d.active {
                    SW_DESK_HOVER.set(None);
                    if let Some(di) = desk_at() {
                        if SW.with_borrow(|(v, _)| v.get(d.card_idx) == Some(&d.hwnd)) {
                            alt_move_to(d.card_idx, di);
                        }
                    } else if drag_up_close(d.start.1, y, sc(SW_CLOSE_DRAG_PX)) {
                        KillTimer(hwnd, SW_DRAG_ANIM_TIMER);
                        SW_DRAG_ANIM.set(None);
                        SW_CARDS.with_borrow(|(_, ids)| thumbs::reset_thumbnail_offset(ids, d.card_idx));
                        if SW.with_borrow(|(v, _)| v.get(d.card_idx) == Some(&d.hwnd)) {
                            alt_close(d.card_idx);
                        }
                        InvalidateRect(hwnd, null(), 0);
                    } else {
                        // Ease the card & thumbnail smoothly back to its resting slot instead of snapping.
                        if let Some(mut a) = SW_DRAG_ANIM.get() {
                            a.show_blob = false;
                            a.last_ms = now_ms();
                            SW_DRAG_ANIM.set(Some(a));
                            SetTimer(hwnd, SW_DRAG_ANIM_TIMER, 12, None);
                        } else {
                            SW_CARDS.with_borrow(|(_, ids)| thumbs::reset_thumbnail_offset(ids, d.card_idx));
                        }
                        InvalidateRect(hwnd, null(), 0);
                    }
                    return 0;
                }
                // Plain click (not dragged): select this window and switch to it.
                if let Some(k) = at() {
                    SW.with_borrow_mut(|(_, i)| *i = k);
                    SWITCHING.store(false, Relaxed);
                    if GetAsyncKeyState(VK_MENU as i32) < 0 {
                        keys(&[0xE8]);
                    }
                    alt_done(false);
                }
                return 0;
            }
            let pressed_close = SW_CLOSE_PRESS.take();
            let pressed_act = SW_ACT_PRESS.take();
            if let Some(act) = pressed_act {
                match act {
                    SwPress::Desk(di) => {
                        if desk_at() == Some(di) {
                            // Keep Multitasking View open and refresh it to show the destination desktop's windows.
                            let sw_h = hwnd as isize;
                            std::thread::spawn(move || {
                                vdesk::switch_to_desktop(di);
                                std::thread::sleep(std::time::Duration::from_millis(60));
                                PostMessageW(sw_h as HWND, WM_SW_DESK_DONE, 3, di as isize);
                            });
                        }
                    }
                    SwPress::NewDesk => {
                        if new_desk_at() {
                            alt_new_desktop();
                        }
                    }
                    SwPress::MovePrev(w) | SwPress::MoveNext(w) => {
                        if let Some(k) = at() {
                            let want = if matches!(act, SwPress::MovePrev(_)) { 0 } else { 1 };
                            if move_at(k) == Some(want) && SW.with_borrow(|(v, _)| v.get(k) == Some(&w)) {
                                alt_move_step(k, if want == 0 { -1 } else { 1 });
                            }
                        }
                    }
                }
                return 0;
            }
            let Some(k) = at() else { return 0 };
            if let Some(w) = pressed_close {
                if close_at(k) && SW.with_borrow(|(v, _)| v.get(k) == Some(&w)) {
                    alt_close(k);
                }
            } else {
                SW.with_borrow_mut(|(_, i)| *i = k);
                SWITCHING.store(false, Relaxed);
                if GetAsyncKeyState(VK_MENU as i32) < 0 {
                    keys(&[0xE8]); // Alt is still down: its release must not open the menu bar of the app we switch to
                }
                alt_done(false);
            }
        }
        WM_RBUTTONUP => {
            // Right-click a workspace pill to jump straight to that workspace while keeping Multitasking View open.
            if let Some(di) = desk_at() {
                let sw_h = hwnd as isize;
                std::thread::spawn(move || {
                    vdesk::switch_to_desktop(di);
                    std::thread::sleep(std::time::Duration::from_millis(60));
                    PostMessageW(sw_h as HWND, WM_SW_DESK_DONE, 3, di as isize);
                });
                return 0;
            }
        }
        WM_MBUTTONUP => { if let Some(k) = at() { alt_close(k); } }
        WM_MOUSEWHEEL => alt_tab((wp >> 16) as i16 > 0),
        WM_TIMER if wp == SW_CLIP_TIMER => { ClipCursor(null()); }
        WM_TIMER if wp == SW_DRAG_ANIM_TIMER => { step_drag_anim(hwnd); }
        // shortcut: polled, so a touchpad tap under 30 ms can be missed; use a mouse hook if that shows up
        WM_TIMER if wp == SW_OUTSIDE_TIMER => {
            let (p, mut r) = (cursor(), zeroed::<RECT>());
            GetWindowRect(hwnd, &mut r);
            let plate = SW_PLATE_RECT.get();
            let pr = if plate.right > plate.left && plate.bottom > plate.top {
                RECT { left: r.left + plate.left, top: r.top + plate.top, right: r.left + plate.right, bottom: r.top + plate.bottom }
            } else {
                r
            };
            let outside = p.0 < pr.left || p.0 >= pr.right || p.1 < pr.top || p.1 >= pr.bottom;
            // Never close the switcher while actively dragging a card out past the window border.
            // the Task View button closes it itself: closing here too would let its release open the grid again
            if SW_DRAG.get().is_none() && outside && HOT.get() != TASKVIEW && thumbs::mouse_down() {
                SWITCHING.store(false, Relaxed);
                alt_done(true);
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
    fn sw_dim_alpha_maps_cleanly() {
        assert_eq!(sw_dim_alpha(0), 0);
        assert_eq!(sw_dim_alpha(1), 64);
        assert_eq!(sw_dim_alpha(2), 115);
        assert_eq!(sw_dim_alpha(3), 166);
        assert_eq!(sw_dim_alpha(4), 204);
        assert_eq!(sw_dim_alpha(99), 0);
    }

    #[test]
    fn drag_up_close_triggers_above_threshold() {
        assert!(!drag_up_close(400, 460, 96));
        assert!(!drag_up_close(400, 320, 96));
        assert!(drag_up_close(400, 304, 96));
        assert!(drag_up_close(400, 220, 96));
        assert_eq!(drag_up_close_progress(400, 450, 96), 0.0);
        assert!((drag_up_close_progress(400, 352, 96) - 0.5).abs() < 0.01);
        assert_eq!(drag_up_close_progress(400, 200, 96), 1.0);
    }

    #[test]
    fn crop_backdrop_extracts_exact_subrect() {
        let mut px = Vec::new();
        for y in 0..4u32 {
            for x in 0..5u32 {
                px.push(y * 10 + x);
            }
        }
        let cache = SwBackdropCache { left: 100, top: 200, w: 5, h: 4, mode: 1, tint: 0, tint_a: 128, px };
        assert_eq!(crop_backdrop(&cache, 102, 201, 2, 2), Some(vec![12, 13, 22, 23]));
        assert_eq!(crop_backdrop(&cache, 99, 200, 2, 2), None);
        assert_eq!(crop_backdrop(&cache, 104, 200, 2, 2), None);
    }
}
