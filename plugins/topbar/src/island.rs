//! topbar: the island, a small black pill in the middle of the top of the primary screen that stays out of the way.
//! At rest it is a tiny dim line (or nothing, or a pill with the clock: the setting), and clicks go through it.
//! It grows by itself only to say that something changed, for a second or two and still click-through:
//! the volume, the brightness, Caps Lock, the sound output, the charger, a new track, a reminder, a timer that ran out.
//! It opens when the pointer rests on the top edge of the screen over it: the track with its position and
//! previous / play-pause / next, or the time and date, and four buttons (mute, next sound output, screenshot, timer).
//! A click keeps it open (a second click lets it go), a right click closes it. It hides while a fullscreen app runs.
//!
//! The window is layered with per-pixel alpha (UpdateLayeredWindow): GDI draws the content on an opaque canvas,
//! GDI+ draws the pill's anti-aliased outline as a mask, and the mask becomes the alpha, so the corners stay smooth at
//! any size (a window region would be jagged).
use super::*;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyState};

const CLASS: &str = "topbar_island";
const TIMER: usize = 1;
const SNIP_TIMER: usize = 2; // the screenshot starts once the island is off the screen
const FRAME_MS: u32 = 8;
const WATCH_MS: u32 = 100; // at rest: the pointer, the volume and the timer are looked at this often; nothing is drawn
const POLL_MS: u64 = 1500; // an open island reads the media at least this often, whatever moves (the events below are faster)
const POLL_REST_MS: u64 = 6000; // a closed one only as a net under those events: each read costs some 10 ms of processor
/// How long the pointer rests on the edge before the island opens (IslandDelay): passing by does nothing.
fn dwell_ms() -> u64 {
    [240, 60, 600][crate::opt(Opt::IslandDelay).min(2) as usize]
}
/// The animation's pace (IslandSpeed): the spring runs on this many seconds per real second.
fn speed() -> f32 {
    [1.0, 1.8, 0.55][crate::opt(Opt::IslandSpeed).min(2) as usize]
}
fn stats() -> bool {
    crate::opt(Opt::IslandStats) != 0
}
const GRACE_MS: u64 = 220; // and may leave an open island this long without closing it
const IDLE_MS: u64 = 5000; // a pointer that lies still on the open island this long closes it: a player hides the pointer where it was left
const PIN_MS: u64 = 10_000; // default click pin duration; overridden by IslandPinSec
fn pin_ms() -> u64 {
    match crate::opt(Opt::IslandPinSec) {
        s @ 5..=120 => s as u64 * 1000,
        _ => PIN_MS,
    }
}
fn hud_ms(default_ms: u64) -> u64 {
    match crate::opt(Opt::IslandHudMs) {
        ms @ 800..=10_000 => ms as u64,
        _ => default_ms,
    }
}
fn isl_scale() -> f32 {
    match crate::opt(Opt::IslandScale) {
        p @ 75..=140 => p as f32 / 100.0,
        _ => 1.0,
    }
}
fn top_gap() -> f32 {
    match crate::opt(Opt::IslandTopGap) {
        1 => 0.0,
        2 => 4.0,
        3 => 8.0,
        4 => 12.0,
        5 => 16.0,
        _ => TOP_GAP,
    }
}
fn x_anchor_pct() -> f32 {
    match crate::opt(Opt::IslandXPos) {
        1 => 0.15,
        2 => 0.33,
        4 => 0.67,
        5 => 0.85,
        _ => 0.5,
    }
}
fn island_radius_px(h: i32) -> f32 {
    match crate::opt(Opt::IslandRadius) {
        1 => 0.5, // square
        2 => sc(16) as f32, // subtle 8px corner radius (diameter 16)
        3 => sc(32) as f32, // medium 16px corner radius
        4 => sc(48) as f32, // soft 24px corner radius
        5 => h as f32,      // full pill capsule
        _ => (h as f32).min(sc(if notch() { 40 } else { 52 }) as f32),
    }
}
const WM_MEDIA: u32 = WM_APP + 41; // a media event came in: show it now
const WM_KEYS: u32 = WM_APP + 42; // from the keyboard hook: wp 0 = a volume key, 1 = Caps Lock went down
const WM_CAPS: u32 = WM_APP + 43; // Caps Lock after that key: wp 1 = on
const WM_DESK_SW: u32 = WM_APP + 44; // virtual desktop switch triggered: wp = 1 right (+1), 0 left (-1)
const DESK_ANIM_MS: u64 = 580; // calm short-travel fade-in/out chevron sweep
const DESK_HOLD_MS: u64 = 640; // shrink back promptly once the chevron fades out

// sizes in logical px (width, height)
const NUB: (f32, f32) = (36.0, 4.0); // at rest
const COMPACT: (f32, f32) = (92.0, 24.0); // the clock (when asked for), a running timer
const COMPACT_WIDE: (f32, f32) = (172.0, 24.0); // the clock pill while music plays: the equalizer and the title
const COMPACT_STATS: (f32, f32) = (324.0, 24.0); // the clock pill with the PC's stats (IslandStats)

const ISLAND_FONTS: [&str; 8] = [
    "",
    "Segoe UI Variable Display",
    "Bahnschrift",
    "Cascadia Mono",
    "Consolas",
    "Georgia",
    "Trebuchet MS",
    "Calibri",
];

fn island_font_face() -> &'static str {
    let idx = crate::opt(Opt::IslandFontIdx) as usize;
    ISLAND_FONTS.get(idx).copied().filter(|s| !s.is_empty()).unwrap_or_else(winrust_common::style::sans_face)
}

fn organic_ear(w: i32, h: i32, lh: f32) -> i32 {
    if !notch() || crate::opt(Opt::IslandOrganic) == 0 || lh < 16.0 {
        return 0;
    }
    let want = match crate::opt(Opt::IslandEarPx) {
        e @ 6..=32 => e as i32,
        _ => 14,
    };
    sc(want).min((h - 2).max(0)).min(w / 2).max(0)
}
const HUD: (f32, f32) = (196.0, 28.0); // a change, shown for a moment
const EXPANDED: (f32, f32) = (304.0, 106.0); // with a player: track, position, controls
const EXPANDED_IDLE: (f32, f32) = (288.0, 82.0); // nothing playing: the time, the buttons, the date
const TOP_GAP: f32 = 5.0; // above a floating island
const NOTCH_EXTRA: f32 = 4.0; // a notch is a little taller: its top half sits under the screen edge
const NUB_ALPHA: f32 = 0.5;

const G_NOTE: &str = "\u{EC4F}";
const G_BELL: &str = "\u{EA8F}";
const G_KEYS: &str = "\u{E765}";
const G_SUN: &str = "\u{E706}";
const G_MUTE: &str = "\u{E74F}";
const G_OUTPUT: &str = "\u{E7F5}";
const G_SHOT: &str = "\u{E722}";
const G_TIMER: &str = "\u{E916}";

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Size {
    Hidden,
    Nub,
    Compact,
    Hud,
    Expanded,
}

/// What the open island's buttons do.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Btn {
    Seek,
    Prev,
    Play,
    Next,
    Mute,
    Output,
    Shot,
    Timer,
    Date, // the date under the clock: opens the month
}

/// Active desktop-switch banner with animated progressive chevron arrows.
struct DeskFlash {
    name: String,
    dir: i8, // +1 = moving right (>>>), -1 = moving left (<<<)
    started: u64,
    until: u64,
}

/// A change the island shows for a moment: an icon with a level (0..100) or, when the level is -1, a line of text.
struct Hud {
    glyph: &'static str,
    text: String,
    level: i32,
    until: u64,
}

struct State {
    hwnd: HWND,
    // the animated shape: current and velocity of width and height, logical px
    w: f32,
    h: f32,
    vw: f32,
    vh: f32,
    alpha: f32,       // the line at rest is dim, the rest opaque; 0 = off, hidden, or a fullscreen app
    hover: bool,      // the pointer opened it (after resting on the edge) and is still there
    pinned: bool,     // a click keeps it open, for PIN_MS
    block: bool,      // a right click or a still pointer closed it: it stays closed until the pointer has left
    enter: u64,       // when the pointer came into the island's zone (0: it is not there)
    left: u64,        // when it left
    pt: (i32, i32),   // where the pointer was last seen on the island
    moved: u64,       // and when it last moved there
    hot: Option<Btn>, // the button under the pointer
    hud: Option<Hud>,
    track: String, // the last title seen, to notice a new one
    phase: f32,    // the equalizer's animation clock
    shown: bool,
    blur_cleared: bool,
    through: bool,   // clicks go through the window (always, unless it is open)
    dirty: bool,     // something it shows changed: draw at the next step
    last_frame: u64, // the tick of the last animation step: the spring runs on real time
    last_draw: u64,
    last_poll: u64,
    last_watch: u64,
    last_top: u64,
    burst: u64,     // a volume key was pressed: look often until this tick
    timer_end: u64, // the tick the timer runs out at, 0 = no timer
    // what watch() saw last, to notice a change
    vol: Option<(i32, bool)>,
    out: String,
    ac: Option<bool>,
    bright: Option<i32>,
    no_lcd: bool,
    last_bright: u64,
    desk_id: Vec<u8>,
    desk_idx: Option<usize>,
    pending_desk_dir: i8,
    desk_flash: Option<DeskFlash>,
}

thread_local! {
    static ST: RefCell<State> = const { RefCell::new(State {
        hwnd: null_mut(), w: 0.0, h: 0.0, vw: 0.0, vh: 0.0, alpha: 0.0, hover: false, pinned: false, block: false, enter: 0, left: 0, pt: (0, 0), moved: 0,
        hot: None, hud: None, track: String::new(), phase: 0.0, shown: false, blur_cleared: false, through: true, dirty: false, last_frame: 0, last_draw: 0,
        last_poll: 0, last_watch: 0, last_top: 0, burst: 0, timer_end: 0, vol: None, out: String::new(), ac: None, bright: None,
        no_lcd: false, last_bright: 0, desk_id: Vec::new(), desk_idx: None, pending_desk_dir: 1, desk_flash: None,
    }) };
}
thread_local! {
    static DATE_W: Cell<i32> = const { Cell::new(0) }; // how wide the open island last drew its date line, window px (0: not drawn)
}
static POLLING: AtomicBool = AtomicBool::new(false);
static HWND_ISL: AtomicIsize = AtomicIsize::new(0); // for the media events' threads and the keyboard hook

impl State {
    fn flash(&mut self, glyph: &'static str, text: String, level: i32, ms: u64) {
        self.hud = Some(Hud { glyph, text, level, until: now() + ms });
        self.dirty = true;
    }
}

fn on() -> bool {
    crate::opt(Opt::Island) != 0
}
fn notch() -> bool {
    crate::opt(Opt::IslandNotch) != 0
}
/// What is left at rest: 0 the line, 1 nothing, 2 a pill with the clock.
fn rest_mode() -> u32 {
    crate::opt(Opt::IslandRest).min(2)
}
/// It shows changes by itself.
fn hud_on() -> bool {
    on() && crate::opt(Opt::IslandQuiet) == 0
}
fn media() -> Option<crate::quick::Media> {
    crate::quick::MEDIA.lock().ok().and_then(|m| m.clone())
}
fn now() -> u64 {
    unsafe { GetTickCount64() }
}

/// A fullscreen game, video or presentation, as Windows itself reports it (QUNS_BUSY / D3D fullscreen / presentation).
/// Not the bar's own rule: a maximized app must never hide the island.
/// Asked at most twice a second (it is not free, and every animation frame wants it).
unsafe fn fullscreen_app() -> bool {
    if crate::opt(Opt::IslandFullscreen) != 0 {
        return false; // asked to stay over games and videos too
    }
    // the bar's own look at the window in front comes first: Windows' answer below needs Explorer's taskbar, which is
    // not there under WinRust (it then says nothing at all, and the island stood over videos and games)
    if FULLSCREEN.load(Relaxed) {
        return true;
    }
    thread_local! { static FS: Cell<(u64, bool)> = const { Cell::new((0, false)) }; }
    let (at, v) = FS.get();
    if now().saturating_sub(at) < 250 {
        return v;
    }
    let bar = BAR.load(Relaxed) as HWND;
    let covers_bar = !bar.is_null()
        && crate::fullscreen_monitors(bar).iter().any(|&m| m == crate::barmon::rect());
    let v = covers_bar || crate::quns_fullscreen();
    FS.set((now(), v));
    v
}

/// Does the open island stay open? `over`: the pointer is on it; `quiet`: ms since the pointer last moved there, or
/// since it left; `pinned`: a click asked to keep it. Nothing keeps it open for good.
pub(crate) fn stays_open(over: bool, quiet: u64, pinned: bool) -> bool {
    quiet < if pinned { pin_ms() } else if over { IDLE_MS } else { GRACE_MS }
}

/// Which size the island wants now. Pure, so the rules have tests. `open`: the pointer opened it or a click keeps it
/// open; `hud`: it has a change to show; `rest`: the setting (rest_mode); `covered`: a maximized window is under it.
pub(crate) fn target(open: bool, hud: bool, rest: u32, timer: bool, covered: bool, stats: bool) -> Size {
    if open {
        Size::Expanded
    } else if hud {
        Size::Hud
    } else if timer {
        Size::Compact // its countdown: the user asked for it
    } else if stats && !covered {
        Size::Compact // the stats live in the clock pill, whatever is left at rest
    } else {
        match rest {
            1 => Size::Hidden,
            2 if !covered => Size::Compact,
            _ => Size::Nub, // also the clock pill over a maximized window: it would sit on the title bar or the tabs
        }
    }
}

fn dims(s: Size, wide: bool, has_media: bool) -> (f32, f32) {
    let custom_w = match crate::opt(Opt::IslandExpandedW) {
        w @ 240..=520 => Some(w as f32),
        _ => None,
    };
    let custom_idle_h = match crate::opt(Opt::IslandIdleH) {
        h @ 18..=44 => h as f32,
        _ => COMPACT.1,
    };
    let (w, h) = match s {
        Size::Hidden => (NUB.0, 2.0),
        Size::Nub => NUB,
        Size::Compact if wide => (COMPACT_WIDE.0, custom_idle_h),
        Size::Compact if stats() => (COMPACT_STATS.0, custom_idle_h),
        Size::Compact => (COMPACT.0, custom_idle_h),
        Size::Hud => HUD,
        Size::Expanded if has_media => (custom_w.unwrap_or(EXPANDED.0), EXPANDED.1),
        Size::Expanded => (custom_w.map_or(EXPANDED_IDLE.0, |w| (w - 16.0).max(240.0)), EXPANDED_IDLE.1),
    };
    let k = isl_scale();
    // the notch's extra height is for what it shows; the line at rest stays as thin as it is
    (w * k, h * k + if notch() && !matches!(s, Size::Hidden | Size::Nub) { NOTCH_EXTRA } else { 0.0 })
}

/// One step of a critically-damped-ish spring toward `to` (Apple's island overshoots a touch: so does this).
pub(crate) fn spring(mut x: f32, mut v: f32, to: f32, dt: f32) -> (f32, f32) {
    const K: f32 = 700.0; // stiffness: open / close in about a quarter second
    const D: f32 = 48.0; // damping: a hint of overshoot
    // small fixed sub-steps: a late frame (50 ms) must not make the spring blow up
    let n = (dt / 0.004).ceil().max(1.0) as u32;
    let h = dt / n as f32;
    for _ in 0..n {
        v += (K * (to - x) - D * v) * h;
        x += v * h;
    }
    (x, v)
}

/// The window's top-left y in screen px: under a bar at the top, else at the screen edge (a notch touches it).
unsafe fn top_y() -> i32 {
    edge_y() + if notch() { 0 } else { sc(top_gap().round() as i32) }
}

/// The y the island's zone starts at: the screen's top edge, or the lower edge of a bar that is there.
unsafe fn edge_y() -> i32 {
    crate::barmon::top() + if at_top() { bar_h() } else { 0 }
}

/// The open island's buttons, in window px. With a player: its position line and previous, play / pause, next at the
/// left of the bottom row. Always: mute, the next sound output, a screenshot and the timer (wider while it runs: it
/// shows the time left) at the right, in the bottom row with a player and beside the clock without one. Without a player
/// the date line under the clock (`date_w` px wide, 0 when it is not drawn) opens the month; it stops short of the battery.
pub(crate) fn buttons(w: i32, h: i32, has_media: bool, timer: bool, date_w: i32) -> Vec<(RECT, Btn)> {
    let mut v = Vec::with_capacity(9);
    if !has_media && date_w > 0 {
        let cy = h - sc(19);
        v.push((RECT { left: sc(9), top: cy - sc(12), right: (sc(25) + date_w).min(w - sc(104)), bottom: cy + sc(12) }, Btn::Date));
    }
    let cy = h - sc(if has_media { 22 } else { 57 });
    let sq = |x: i32, d: i32| RECT { left: x, top: cy - d / 2, right: x + d, bottom: cy - d / 2 + d };
    if has_media {
        v.push((RECT { left: sc(14), top: h - sc(53), right: w - sc(14), bottom: h - sc(39) }, Btn::Seek));
        v.push((sq(sc(14), sc(26)), Btn::Prev));
        v.push((sq(sc(46), sc(30)), Btn::Play));
        v.push((sq(sc(82), sc(26)), Btn::Next));
    }
    let tw = sc(if timer { 54 } else { 26 });
    let mut x = w - sc(14) - tw;
    v.push((RECT { left: x, top: cy - sc(13), right: x + tw, bottom: cy - sc(13) + sc(26) }, Btn::Timer));
    for b in [Btn::Shot, Btn::Output, Btn::Mute] {
        x -= sc(32);
        v.push((sq(x, sc(26)), b));
    }
    v
}

/// How far below the island's top the month from its date starts, logical px: clear of the clock pill at rest.
fn month_gap() -> i32 {
    (COMPACT.1 + if notch() { NOTCH_EXTRA } else { 0.0 }) as i32 + 10
}

/// The open island is tall enough for its buttons (they appear once it has grown).
fn has_controls(h: i32) -> bool {
    h > sc(68)
}

fn hit(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

fn mmss(ms: i64) -> String {
    let s = (ms / 1000).max(0);
    format!("{}:{:02}", s / 60, s % 60)
}

/// Where the track is now: a playing one has moved on since its position was read.
fn pos_now(m: &crate::quick::Media) -> i64 {
    let on = if m.playing { crate::quick::wall_ms().saturating_sub(m.at) as i64 } else { 0 };
    (m.pos + on).clamp(0, m.len.max(0))
}

/// Creates the window once (on the bar's thread) and shows or hides it for the setting. Safe to call any time.
pub(crate) unsafe fn update() {
    if ST.with_borrow(|s| s.hwnd.is_null()) {
        if !on() {
            return; // nothing to make until it is switched on
        }
        let hi = GetModuleHandleW(null());
        let class = wide(CLASS);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: class.as_ptr(), ..zeroed() });
        // click-through until it is opened: at rest and while it shows a change it must never take a click
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let h = CreateWindowExW(ex, class.as_ptr(), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), hi, null());
        if h.is_null() {
            return;
        }
        ST.with_borrow_mut(|s| {
            s.hwnd = h;
            HWND_ISL.store(h as isize, Relaxed);
            (s.w, s.h) = (NUB.0 * 0.5, 2.0); // grows in from a dot
        });
    }
    poll_media();
    watch_media();
    let h = ST.with_borrow_mut(|s| {
        s.dirty = true;
        s.hwnd
    });
    SetTimer(h, TIMER, FRAME_MS, None); // step() fades it in or out and slows the timer when it rests
}

/// Reads the media session on a worker thread (WinRT calls wait); one at a time.
fn poll_media() {
    if POLLING.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        crate::quick::read_media();
        POLLING.store(false, Relaxed);
    });
}

/// Windows' media events: a new track, play / pause, or another player taking over are read and shown at once
/// (the poll alone showed them up to a second and a half late). The handlers run on WinRT's threads.
fn watch_media() {
    static WATCHING: AtomicBool = AtomicBool::new(false);
    if WATCHING.swap(true, Relaxed) {
        return;
    }
    std::thread::spawn(|| {
        use windows::Foundation::TypedEventHandler;
        use windows::Media::Control::{GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager};
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        let Ok(mgr) = Manager::RequestAsync().and_then(|a| a.join()) else {
            WATCHING.store(false, Relaxed);
            return; // the poll still works
        };
        fn refresh() {
            crate::quick::read_media();
            let h = HWND_ISL.load(Relaxed) as HWND;
            if !h.is_null() {
                unsafe { PostMessageW(h, WM_MEDIA, 0, 0) };
            }
        }
        // the session whose events we hear, with its two tokens; swapped when another player becomes current
        static CUR: std::sync::Mutex<Option<(Session, i64, i64)>> = std::sync::Mutex::new(None);
        fn hook(m: &Manager) {
            let mut cur = CUR.lock().unwrap();
            if let Some((old, a, b)) = cur.take() {
                let _ = old.RemoveMediaPropertiesChanged(a);
                let _ = old.RemovePlaybackInfoChanged(b);
            }
            if let Some(s) = crate::quick::preferred_session(m) {
                let a = s.MediaPropertiesChanged(&TypedEventHandler::new(|_, _| {
                    refresh();
                    Ok(())
                }));
                let b = s.PlaybackInfoChanged(&TypedEventHandler::new(|_, _| {
                    refresh();
                    Ok(())
                }));
                *cur = Some((s, a.unwrap_or(0), b.unwrap_or(0)));
            }
        }
        hook(&mgr);
        let _ = mgr.CurrentSessionChanged(&TypedEventHandler::new(|m: windows::core::Ref<Manager>, _| {
            if let Some(m) = m.as_ref() {
                hook(m);
            }
            refresh();
            Ok(())
        }));
        loop {
            std::thread::park(); // keeps the manager, and with it the subscription, alive
            let _ = &mgr;
        }
    });
}

/// A maximized window is under the island (on this screen, in front). Our own menus and the bar do not count:
/// the answer stays what it was while one of them has the focus.
unsafe fn covered() -> bool {
    thread_local! { static LAST: Cell<bool> = const { Cell::new(false) }; }
    let fg = GetForegroundWindow();
    let mut pid = 0;
    GetWindowThreadProcessId(fg, &mut pid);
    if fg.is_null() || pid == std::process::id() {
        return LAST.get();
    }
    let mut r: RECT = zeroed();
    GetWindowRect(fg, &mut r);
    let cx = crate::barmon::left() + crate::barmon::width() / 2;
    let v = IsZoomed(fg) != 0 && r.left <= cx && r.right > cx && r.top <= top_y() && r.bottom > top_y() + sc(16);
    LAST.set(v);
    v
}

/// A line the island shows for a few seconds. Does nothing while the island, or its showing of changes, is off,
/// and on any thread but the bar's.
fn announce(glyph: &'static str, text: &str, ms: u64) {
    if !hud_on() {
        return;
    }
    let h = ST.with_borrow_mut(|s| {
        if !s.hwnd.is_null() {
            s.flash(glyph, text.to_string(), -1, ms);
        }
        s.hwnd
    });
    if !h.is_null() {
        unsafe { SetTimer(h, TIMER, FRAME_MS, None) };
    }
}

/// A reminder fell due.
pub(crate) fn remind(text: &str) {
    announce(G_BELL, text, 6000);
}

/// A notification came in (the bar shows them itself when Explorer is not there to).
pub(crate) fn note(app: &str, text: &str) {
    let line = if text.is_empty() { app.to_string() } else { format!("{app}: {}", text.lines().next().unwrap_or("")) };
    announce(G_BELL, &line, 4000);
}

/// From the keyboard hook's thread: a volume key (0) or Caps Lock (1) went down.
pub(crate) fn keys(kind: usize) {
    let h = HWND_ISL.load(Relaxed) as HWND;
    if !h.is_null() {
        unsafe { PostMessageW(h, WM_KEYS, kind, 0) };
    }
}

/// Signals the `cyber-bg` live wallpaper daemon (if running) to fire its full-screen desktop-swap
/// chevron FX immediately via a named Win32 event (~50 ns, zero disk I/O).
unsafe fn signal_wallpaper_swap(right: bool) {
    use windows_sys::Win32::System::Threading::{OpenEventW, SetEvent};
    let name = wide(if right { "Local\\cyber-bg-desk-right" } else { "Local\\cyber-bg-desk-left" });
    let ev = OpenEventW(0x0002 /* EVENT_MODIFY_STATE */, 0, name.as_ptr());
    if !ev.is_null() {
        SetEvent(ev);
        CloseHandle(ev);
    }
}

/// Immediately triggers the directional progressive chevron animation in the island when switching desktops
/// (`delta > 0` points right `)))>`, `delta < 0` points left `<(((`). Safe to call from any thread.
pub(crate) fn desk_switched_dir(delta: isize) {
    if delta == 0 {
        return;
    }
    let right = delta > 0;
    unsafe { signal_wallpaper_swap(right) };
    let h = HWND_ISL.load(Relaxed) as HWND;
    if !h.is_null() {
        unsafe { PostMessageW(h, WM_DESK_SW, usize::from(right), 0) };
    }
}

fn vol_glyph(pct: i32) -> &'static str {
    match pct {
        0 => "\u{E992}",
        1..=33 => "\u{E993}",
        34..=66 => "\u{E994}",
        _ => "\u{E995}",
    }
}

/// Formats a 16-byte Windows GUID (mixed-endian) as uppercase `{XXXXXXXX-XXXX-XXXX-XXXX-XXXXXXXXXXXX}`.
pub(crate) fn format_guid(b: &[u8]) -> Option<String> {
    if b.len() != 16 {
        return None;
    }
    Some(format!(
        "{{{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    ))
}

/// Reads the current virtual desktop GUID, its index in `VirtualDesktopIDs`, and its custom name (e.g. `MID`, `OSHA`, `DESNA`) from the registry.
unsafe fn current_desktop() -> Option<(Vec<u8>, usize, String)> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegGetValueW};
    let root = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops");
    let get_bin = |val: &str| -> Option<Vec<u8>> {
        let name = wide(val);
        let mut buf = vec![0u8; 1024];
        let mut len = buf.len() as u32;
        let rc = RegGetValueW(HKEY_CURRENT_USER, root.as_ptr(), name.as_ptr(), RRF_RT_REG_BINARY, null_mut(), buf.as_mut_ptr().cast(), &mut len);
        (rc == 0).then(|| {
            buf.truncate(len as usize);
            buf
        })
    };
    let cur = get_bin("CurrentVirtualDesktop")?;
    let idx = get_bin("VirtualDesktopIDs")
        .and_then(|ids| ids.as_chunks::<16>().0.iter().position(|c| c.as_slice() == cur.as_slice()))
        .unwrap_or(0);
    let guid = format_guid(&cur)?;
    let dkey = wide(&format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops\Desktops\{guid}"));
    let nval = wide("Name");
    let mut sbuf = [0u16; 128];
    let mut slen = (sbuf.len() * 2) as u32;
    let src = RegGetValueW(HKEY_CURRENT_USER, dkey.as_ptr(), nval.as_ptr(), RRF_RT_REG_SZ, null_mut(), sbuf.as_mut_ptr().cast(), &mut slen);
    if src == 0 && slen >= 2 {
        let n = (slen as usize / 2).saturating_sub(1);
        let s = String::from_utf16_lossy(&sbuf[..n]).trim().to_string();
        if !s.is_empty() {
            return Some((cur, idx, s));
        }
    }
    Some((cur, idx, tf!("Рабочий стол {}", "Desktop {}", idx + 1)))
}

/// Looks for what the island shows by itself: virtual desktop switches, volume, sound output, charger, brightness, timer.
/// Cheap (no drawing, nothing asked of another process but the screen's brightness twice a second), called about
/// ten times a second.
unsafe fn watch(t: u64) {
    let desk = current_desktop();
    let (desk_changed, desk_switched, fire_wall_dir) = ST.with_borrow_mut(|s| {
        let Some((id, idx, label)) = desk else { return (false, false, None) };
        let open = s.hover || s.pinned;
        let switched = !s.desk_id.is_empty() && s.desk_id != id;
        let inferred_dir: i8 = match s.desk_idx {
            Some(old) if idx > old => 1,
            Some(old) if idx < old => -1,
            _ => s.pending_desk_dir,
        };
        s.desk_id = id;
        s.desk_idx = Some(idx);
        let recent_internal = s.desk_flash.as_ref().is_some_and(|df| t.saturating_sub(df.started) < 260);
        let wall_dir = (switched && !recent_internal).then_some(inferred_dir > 0);
        if switched && !open && hud_on() && crate::opt(Opt::IslandNoDeskAnim) == 0 {
            // Keep the animation start time if WM_DESK_SW already fired instants ago so the burst never jumps back.
            let started = s.desk_flash.as_ref()
                .filter(|df| t.saturating_sub(df.started) < 260)
                .map_or(t, |df| df.started);
            let dir = if recent_internal { s.pending_desk_dir } else { inferred_dir };
            s.pending_desk_dir = dir;
            s.desk_flash = Some(DeskFlash { name: label, dir, started, until: t + DESK_HOLD_MS });
            s.dirty = true;
            return (true, true, wall_dir);
        }
        (switched, false, wall_dir)
    });
    if let Some(right) = fire_wall_dir {
        signal_wallpaper_swap(right);
    }
    if desk_changed {
        crate::on_desktop_switch();
    }
    if desk_switched {
        crate::fly::close_if_detached();
        let h = ST.with_borrow(|s| s.hwnd);
        if !h.is_null() {
            SetTimer(h, TIMER, FRAME_MS, None);
        }
    }
    let rang = ST.with_borrow_mut(|s| {
        let rang = s.timer_end != 0 && t >= s.timer_end;
        if rang {
            s.timer_end = 0;
            s.flash(G_TIMER, t!("Таймер закончился", "Timer finished").to_string(), -1, 6000);
        }
        rang
    });
    if rang {
        windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(0x40);
    }
    if !hud_on() {
        return;
    }
    // The bar reads the volume once a second and whenever it changes it itself: that copy costs nothing. Asking the
    // sound device takes 5 ms, so it is asked only in the half second after a volume key, when the answer is news.
    if ST.with_borrow(|s| t < s.burst) {
        read_volume();
    }
    let vol = Some(VOL.get()).filter(|v| v.0 >= 0);
    let name = OUTPUT_NAME.with_borrow(Clone::clone);
    let (pct, ac) = BAT.get();
    let bright = ST.with_borrow(|s| !s.no_lcd && t.saturating_sub(s.last_bright) >= 500).then(crate::fly::brightness_fast);
    ST.with_borrow_mut(|s| {
        let open = s.hover || s.pinned; // an open island shows these in its own buttons
        if let Some(v) = vol {
            if s.out != name {
                if !s.out.is_empty() && !name.is_empty() && !open {
                    s.flash(G_OUTPUT, name.clone(), -1, 2400);
                }
                s.out = name;
            } else if s.vol.is_some_and(|old| old != v) && !open {
                if v.1 {
                    s.flash(G_MUTE, t!("Без звука", "Muted").to_string(), -1, 1600);
                } else {
                    s.flash(vol_glyph(v.0), String::new(), v.0, 1600);
                }
            }
            s.vol = Some(v);
        }
        let plugged = pct >= 0 && s.ac.is_some_and(|a| a != ac);
        if plugged && !open {
            let what = if ac { t!("Заряжается", "Charging") } else { t!("От батареи", "On battery") };
            s.flash(if ac { "\u{E83E}" } else { "\u{E83F}" }, format!("{what} {pct}%"), -1, 2400);
        }
        if pct >= 0 {
            s.ac = Some(ac);
        }
        if let Some(b) = bright {
            s.last_bright = t;
            match b {
                // the panel has one brightness on the charger and one on the battery: plugging in is not a change of it
                Some(b) => {
                    if s.bright.is_some_and(|old| old != b) && !open && !plugged {
                        s.flash(G_SUN, String::new(), b, 1600);
                    }
                    s.bright = Some(b);
                }
                None => s.no_lcd = true, // no such panel: do not ask again
            }
        }
    });
}

fn island_push_strength() -> u32 {
    match crate::opt(Opt::IslandPushStrength) {
        p @ 40..=200 => p,
        _ => 100,
    }
}

/// Publishes the expanded Dynamic Island's screen box into shared memory (`Local\winrust-island-lens`)
/// so `cyber-bg`'s DXGI overlay pushes underlying desktop/window pixels cleanly outward until minimized.
unsafe fn publish_island_lens(hwnd: HWND, lh: f32, lw: f32, fs: bool, alpha: f32) {
    use windows_sys::Win32::System::{
        Memory::{CreateFileMappingW, FILE_MAP_WRITE, MapViewOfFile, PAGE_READWRITE},
        SystemInformation::GetTickCount,
        Threading::{OpenEventW, SetEvent},
    };
    const WDA_EXCLUDEFROMCAPTURE: u32 = 0x0000_0011;
    const LENS_MAP: &str = "Local\\winrust-island-lens";
    const LENS_EV: &str = "Local\\winrust-island-lens-ev";

    struct LensIpc {
        _map: windows_sys::Win32::Foundation::HANDLE,
        ptr: *mut u32,
        excluded: bool,
        was_active: bool,
    }
    thread_local! {
        static LENS_IPC: RefCell<Option<LensIpc>> = const { RefCell::new(None) };
    }

    let k = isl_scale();
    let idle_h = match crate::opt(Opt::IslandIdleH) {
        h @ 18..=40 => h as f32,
        _ => COMPACT.1,
    };
    // Trigger smoothly once the island grows past compact/desk-flash height toward Expanded.
    let rest_h = (42.0 * k).max(idle_h * k + 4.0);
    let full_h = EXPANDED_IDLE.1 * k;
    let expand = ((lh - rest_h) / (full_h - rest_h).max(16.0)).clamp(0.0, 1.0);
    let detached = crate::island_morph::is_running() || crate::fly::quick_detached();
    let lens_on = crate::opt(Opt::IslandNoPushLens) == 0;
    let active = lens_on && !detached && !fs && alpha > 0.02 && expand > 0.005;

    LENS_IPC.with_borrow_mut(|slot| {
        if slot.is_none() {
            if !active {
                return; // don't even allocate shared memory until the island actually expands once
            }
            let h = CreateFileMappingW(
                windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE,
                null(),
                PAGE_READWRITE,
                0,
                9 * size_of::<u32>() as u32,
                wide(LENS_MAP).as_ptr(),
            );
            if h.is_null() {
                return;
            }
            let view = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, 9 * size_of::<u32>());
            if view.Value.is_null() {
                CloseHandle(h);
                return;
            }
            *slot = Some(LensIpc { _map: h, ptr: view.Value as *mut u32, excluded: false, was_active: false });
        }
        let Some(ipc) = slot.as_mut() else { return };
        if active {
            // Exclude island from DXGI capture BEFORE activating lens so zero dark border halo smears outward.
            if !ipc.excluded && !hwnd.is_null() {
                SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
                ipc.excluded = true;
            }
            let (cw_px, ch_px) = (sc(lw.round() as i32).max(2), sc(lh.round() as i32).max(2));
            let ear = organic_ear(cw_px, ch_px, lh);
            let (pad_x, pad_top_skirt, _) = dissolve_pad(lh);
            let win_w = cw_px + 2 * ear + 2 * pad_x;
            let sx = crate::barmon::left() + ((crate::barmon::width() - win_w) as f32 * x_anchor_pct()).round() as i32;
            let sy = top_y() - pad_top_skirt;
            let core_left = sx + pad_x + ear;
            let core_top = sy + pad_top_skirt;
            let core_right = core_left + cw_px;
            let core_bottom = core_top + ch_px;
            let radius_px = (island_radius_px(ch_px) * 0.5).round().max(0.0) as u32;
            let dst = std::slice::from_raw_parts_mut(ipc.ptr, 9);
            dst[1] = core_left as u32;
            dst[2] = core_top as u32;
            dst[3] = core_right as u32;
            dst[4] = core_bottom as u32;
            dst[5] = expand.to_bits();
            dst[6] = radius_px;
            dst[7] = GetTickCount();
            dst[8] = island_push_strength();
            std::sync::atomic::fence(std::sync::atomic::Ordering::Release);
            dst[0] = 1;
            if !ipc.was_active {
                ipc.was_active = true;
                let ev = OpenEventW(0x0002 /* EVENT_MODIFY_STATE */, 0, wide(LENS_EV).as_ptr());
                if !ev.is_null() {
                    SetEvent(ev);
                    CloseHandle(ev);
                }
            }
            // UIPI-safe Z-order guard: keep the expanded Dynamic Island strictly above `WinRustCyberBgScreenFx`.
            crate::graph_search::keep_above_screenfx(hwnd);
        } else if ipc.was_active || ipc.excluded {
            let dst = std::slice::from_raw_parts_mut(ipc.ptr, 9);
            dst[0] = 0;
            dst[5] = 0.0f32.to_bits();
            dst[7] = GetTickCount();
            ipc.was_active = false;
            if ipc.excluded && !hwnd.is_null() {
                SetWindowDisplayAffinity(hwnd, 0);
                ipc.excluded = false;
            }
            let ev = OpenEventW(0x0002 /* EVENT_MODIFY_STATE */, 0, wide(LENS_EV).as_ptr());
            if !ev.is_null() {
                SetEvent(ev);
                CloseHandle(ev);
            }
        }
    });
}

/// One frame: the spring, the fade, the window's place, the drawing; returns whether anything still moves.
unsafe fn step(fs: bool) -> bool {
    let m = media();
    let playing = m.as_ref().is_some_and(|m| m.playing);
    let t = now();
    let cov = covered();
    let show = hud_on();
    let (hwnd, moving, draw) = ST.with_borrow_mut(|s| {
        // a new track is named for a moment
        let title = m.as_ref().map(|m| m.title.clone()).unwrap_or_default();
        if !title.is_empty() && title != s.track && !s.track.is_empty() && show && crate::opt(Opt::IslandNoTrackHud) == 0 && !(s.hover || s.pinned) {
            s.flash(G_NOTE, title.clone(), -1, hud_ms(2600));
        }
        s.track = title;
        if s.hud.as_ref().is_some_and(|h| t >= h.until) {
            s.hud = None;
            s.dirty = true;
        }
        if s.desk_flash.as_ref().is_some_and(|df| t >= df.until) {
            s.desk_flash = None;
            s.dirty = true;
        }
        let timer = s.timer_end != 0;
        let has_desk = s.desk_flash.is_some();
        let has_hud = s.hud.is_some();
        let allow_fs_hud = crate::opt(Opt::IslandNoFsHud) == 0 && (has_hud || has_desk);
        let hide_fs = fs && !allow_fs_hud;
        let desk_animating = s.desk_flash.as_ref().is_some_and(|df| t.saturating_sub(df.started) < DESK_ANIM_MS);
        let size = target(s.hover || s.pinned, has_hud, rest_mode(), timer || has_desk, cov, stats());
        let wide = playing && !timer && !has_desk;
        let (mut tw, mut th) = dims(size, wide, m.is_some());
        if has_desk && size == Size::Compact {
            tw = tw.max(276.0 * isl_scale());
            th = th.max(40.0 * isl_scale());
        }
        // real elapsed time: a late WM_TIMER must not slow the animation down (clamped after a rest)
        let mut dt = (t.saturating_sub(s.last_frame) as f32 / 1000.0).clamp(0.004, 0.05) * speed();
        // Return to normal resting size briskly once a desktop swap or transient HUD finishes.
        if !has_desk && s.hud.is_none() && !(s.hover || s.pinned) && (s.w > tw + 2.0 || s.h > th + 1.0) {
            dt *= 2.0;
        }
        s.last_frame = t;
        (s.w, s.vw) = spring(s.w, s.vw, tw, dt);
        (s.h, s.vh) = spring(s.h, s.vh, th, dt);
        let ta = match size {
            _ if !on() || hide_fs => 0.0,
            Size::Hidden => 0.0,
            Size::Nub => NUB_ALPHA,
            _ => 1.0,
        };
        if hide_fs {
            s.alpha = 0.0; // hide immediately over fullscreen apps/videos/games when no HUD/flash is active
        } else {
            s.alpha += (ta - s.alpha) * if allow_fs_hud { 0.42 } else { 0.3 };
            if (s.alpha - ta).abs() < 0.01 {
                s.alpha = ta;
            }
        }
        if playing {
            s.phase += dt;
        }
        let settled = (s.w - tw).abs() < 0.3 && (s.h - th).abs() < 0.3 && s.vw.abs() < 1.0 && s.vh.abs() < 1.0 && s.alpha == ta;
        if settled {
            (s.w, s.h, s.vw, s.vh) = (tw, th, 0.0, 0.0);
        }
        // the equalizer moves in the clock pill while music plays; desktop chevron burst runs smoothly for DESK_ANIM_MS
        let graph_anim = crate::graph_edge::island_active() && crate::graph_search::warp_amp() > 0.01 && s.alpha > 0.0 && size != Size::Hidden && size != Size::Nub;
        let animating = !settled || desk_animating || graph_anim || (wide && size == Size::Compact && s.alpha > 0.0);
        // at rest the clock and the countdown are drawn once a second; the line never changes (drawn again now and
        // then all the same: the colours or the screen's scale may have)
        let every = if graph_anim { 33 } else if matches!(size, Size::Nub | Size::Hidden) { 10_000 } else { 1000 };
        let draw = animating || s.dirty || s.hover || t.saturating_sub(s.last_draw) >= every;
        if draw {
            s.last_draw = t;
            s.dirty = false;
        }
        (s.hwnd, animating, draw)
    });
    let (alpha, cur_w, cur_h) = ST.with_borrow(|s| (s.alpha, s.w, s.h));
    publish_island_lens(hwnd, cur_h, cur_w, fs, alpha);
    if crate::island_morph::is_running() || crate::fly::quick_detached() {
        if ST.with_borrow(|s| s.shown) {
            ShowWindow(hwnd, SW_HIDE);
            ST.with_borrow_mut(|s| s.shown = false);
        }
        return false;
    }
    if alpha <= 0.0 {
        if ST.with_borrow(|s| s.shown) {
            ShowWindow(hwnd, SW_HIDE);
            ST.with_borrow_mut(|s| s.shown = false);
        }
        return moving;
    }
    if draw {
        render(hwnd, m.as_ref(), moving);
    }
    if fs && alpha > 0.0 {
        // Ensure fullscreen HUD stays above borderless-fullscreen apps/games.
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
    moving
}

/// Today's next reminder, as "18:00 call mum".
fn next_reminder() -> Option<String> {
    let n = crate::rem::now();
    crate::rem::on_day((n.0, n.1, n.2)).into_iter().filter(|r| r.at > n).min_by_key(|r| r.at).map(|r| format!("{:02}:{:02} {}", r.at.3, r.at.4, r.text))
}

/// Outward halftone dissolve halo padding `(pad_x, pad_top, pad_bot)` in physical px.
fn dissolve_pad(lh: f32) -> (i32, i32, i32) {
    if crate::graph_edge::island_active() && lh >= 12.0 {
        let (px, pt, pb) = crate::graph_edge::island_pad_logical(notch());
        return (sc(px), sc(pt), sc(pb));
    }
    if !crate::screentone::dissolve_active_for_island() || lh < 12.0 {
        return (0, 0, 0);
    }
    let p = sc(crate::screentone::dissolve_skirt_px(crate::opt(Opt::ScreentoneOpacity)));
    (p, if notch() { 0 } else { p }, p)
}

struct IslSurface {
    dc: HDC,
    bmp: HBITMAP,
    old: *mut std::ffi::c_void,
    bits: *mut u32,
    w: i32,
    h: i32,
    mask: Vec<u8>,
}

thread_local! {
    static ISL_SURF: RefCell<Option<IslSurface>> = const { RefCell::new(None) };
}

/// Draws the island into a cached 32-bit top-down DIB and hands it to the layered window.
unsafe fn render(hwnd: HWND, m: Option<&crate::quick::Media>, animating: bool) {
    // Ensure legacy SWCA blur and SetWindowRgn clipping are cleared once so UpdateLayeredWindow
    // owns the full anti-aliased silhouette (rounded corners + organic concave notch ears).
    if !ST.with_borrow_mut(|s| std::mem::replace(&mut s.blur_cleared, true)) {
        SetWindowRgn(hwnd, null_mut(), 0);
        i18n::style::set_blur_mode(hwnd, 0, 0, 0);
    }
    let (lw, lh, alpha, phase, hot, timer_end) = ST.with_borrow(|s| (s.w, s.h, s.alpha, s.phase, s.hot, s.timer_end));
    let hud = ST.with_borrow(|s| s.hud.as_ref().map(|h| (h.glyph, h.text.clone(), h.level)));
    let desk_flash = ST.with_borrow(|s| s.desk_flash.as_ref().map(|df| (df.name.clone(), df.dir, now().saturating_sub(df.started))));
    let (w, h) = (sc(lw.round() as i32).max(2), sc(lh.round() as i32).max(2));
    let graph_isl = crate::graph_edge::island_active() && lh >= 12.0;
    let ear = if graph_isl { 0 } else { organic_ear(w, h, lh) };
    let (pad_x, pad_top_skirt, pad_bot) = dissolve_pad(lh);
    let core_w = w + 2 * ear;
    let win_w = core_w + 2 * pad_x;
    let win_h = h + pad_top_skirt + pad_bot;
    let sx = crate::barmon::left() + ((crate::barmon::width() - win_w) as f32 * x_anchor_pct()).round() as i32;
    let sy = top_y() - pad_top_skirt;

    let screen = GetDC(null_mut());
    if screen.is_null() {
        return;
    }
    let ok = ISL_SURF.with_borrow_mut(|slot| {
        let need_new = slot.as_ref().is_none_or(|sf| sf.w != win_w || sf.h != win_h || sf.dc.is_null() || sf.bmp.is_null());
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
            let dc = CreateCompatibleDC(screen);
            let mut bi: BITMAPINFO = zeroed();
            bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: win_w, biHeight: -win_h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..zeroed() };
            let mut bits: *mut std::ffi::c_void = null_mut();
            let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if dc.is_null() || bmp.is_null() || bits.is_null() {
                if !bmp.is_null() { DeleteObject(bmp); }
                if !dc.is_null() { DeleteDC(dc); }
                return false;
            }
            let old = SelectObject(dc, bmp);
            *slot = Some(IslSurface {
                dc,
                bmp,
                old,
                bits: bits as *mut u32,
                w: win_w,
                h: win_h,
                mask: vec![0u8; (win_w * win_h) as usize],
            });
        }
        true
    });
    if !ok {
        ReleaseDC(null_mut(), screen);
        return;
    }
    let (dc, bits_ptr, mut mask) = ISL_SURF.with_borrow_mut(|slot| {
        let sf = slot.as_mut().unwrap();
        let m = std::mem::take(&mut sf.mask);
        (sf.dc, sf.bits, m)
    });
    let n_px = (win_w * win_h) as usize;
    let px = std::slice::from_raw_parts_mut(bits_ptr, n_px);
    if mask.len() != n_px {
        mask.resize(n_px, 0);
    }

    // 1. the mask: organic Graph liquid-ink silhouette, concave sticky notch, plain notch, or floating pill
    //    shifted inside any outward dissolve apron so the core stays 100% solid & unclipped!
    let p = pal();
    let (bg, line, white, dim, accent) = if crate::mac() { (rgb(6, 6, 8), rgb(46, 46, 50), rgb(255, 255, 255), rgb(152, 152, 160), p.accent) } else { (p.bg, p.line, p.text, p.dim, p.accent) };
    let grown = if crate::opt(Opt::IslandFlat) != 0 { 1.0 } else { ((lh - NUB.1) / (COMPACT.1 - NUB.1)).clamp(0.0, 1.0) };
    let (bg, base_line) = (mix(mix(bg, white, 0.5), bg, grown), mix(mix(bg, white, 0.5), line, grown));
    let island_dissolve = !graph_isl && crate::screentone::dissolve_active_for_island() && lh >= 12.0;
    let (line, border_px) = if island_dissolve || graph_isl {
        (bg, 0.0) // let organic ink / halftone dissolve evaporate outward cleanly with zero wireframe box!
    } else {
        match crate::opt(Opt::IslandBorder) {
            1 => (bg, 0.0),                         // borderless flat island
            2 => (accent, sc(1).max(1) as f32),     // accent border
            3 => (mix(bg, white, 0.14), sc(1).max(1) as f32), // subtle rim
            _ => (base_line, sc(1).max(1) as f32),
        }
    };
    let wash = |k: f32| mix(bg, white, k);
    let dib = |c: u32| (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255); // COLORREF -> DIB pixel
    let bg_dib = dib(bg);
    let custom_op = crate::opt(Opt::IslandOpacity);
    let island_acrylic = crate::opt(Opt::IslandAcrylic);
    let use_sw_acrylic = !graph_isl && matches!(island_acrylic, 1 | 2) && lh >= 16.0;
    let radius = island_radius_px(h); // configurable corner diameter
    let mut inner_border_mask: Option<Vec<u8>> = None;

    if graph_isl {
        let time_s = (now() as f32 / 1000.0) * crate::graph_search::anim_speed();
        let dpr = crate::SCALE.get().max(1.0);
        crate::graph_edge::paint_island_graph_bg(
            px,
            &mut mask,
            win_w.max(1) as usize,
            win_h.max(1) as usize,
            pad_x as f32,
            pad_top_skirt as f32,
            pad_bot as f32,
            core_w as f32,
            h as f32,
            notch(),
            time_s,
            dpr,
            p.bg,
            p.text,
            p.accent,
            style().light() && !crate::mac(),
        );
    } else {
        px.fill(0);
        if pad_x > 0 || pad_top_skirt > 0 {
            windows_sys::Win32::Graphics::Gdi::SetWindowOrgEx(dc, -pad_x, -pad_top_skirt, null_mut());
        }
        if ear > 0 {
            gp_organic_notch(dc, core_w as f32, h as f32, radius, ear as f32, 0xFFFF_FFFF);
        } else {
            pill_mask(dc, w, h, radius, notch());
        }
        if pad_x > 0 || pad_top_skirt > 0 {
            windows_sys::Win32::Graphics::Gdi::SetWindowOrgEx(dc, 0, 0, null_mut());
        }
        for (dst, &src_p) in mask.iter_mut().zip(px.iter()) {
            *dst = (src_p >> 8 & 0xFF) as u8;
        }
    }

    if graph_isl {
        // Organic matte ink core & halftone dissolve already painted into `px` + `mask` above.
    } else if use_sw_acrylic {
        let ta = crate::acrylic::island_tint_alpha(island_acrylic, custom_op);
        let backdrop = crate::acrylic::island_backdrop(
            hwnd,
            sx,
            sy,
            win_w,
            win_h,
            island_acrylic,
            bg,
            ta,
            animating,
            crate::barmon::left(),
            crate::barmon::left() + crate::barmon::width(),
        );
        if border_px > 0.0 {
            px.fill(0);
            let inset = border_px;
            if ear > 0 {
                gp_organic_notch(dc, win_w as f32, h as f32 - inset, (radius - 2.0 * inset).max(0.5), (ear as f32 + inset).min(win_w as f32 * 0.25), 0xFFFF_FFFF);
            } else {
                let (iy, ih) = if notch() { (0.0, h as f32 - inset) } else { (inset, h as f32 - 2.0 * inset) };
                gp_rounded(dc, inset, iy, w as f32 - 2.0 * inset, ih, (radius - 2.0 * inset).max(0.5), notch(), 0xFFFF_FFFF);
            }
            let im: Vec<u8> = px.iter().map(|p| (p >> 8 & 0xFF) as u8).collect();
            crate::acrylic::blend_with_border(px, &backdrop, &im, dib(line));
            inner_border_mask = Some(im);
        } else {
            px.copy_from_slice(&backdrop);
        }
    } else if ear > 0 {
        if border_px > 0.0 {
            if !graph_isl && crate::screentone::active_for_island() && !island_dissolve && lh >= 12.0 {
                px.fill(0);
                let inset = border_px;
                gp_organic_notch(dc, win_w as f32, h as f32 - inset, (radius - 2.0 * inset).max(0.5), (ear as f32 + inset).min(win_w as f32 * 0.25), 0xFFFF_FFFF);
                let im: Vec<u8> = px.iter().map(|p| (p >> 8 & 0xFF) as u8).collect();
                crate::acrylic::blend_with_border(px, &vec![bg_dib; px.len()], &im, dib(line));
                inner_border_mask = Some(im);
            } else {
                px.fill(dib(line));
                let inset = border_px;
                gp_organic_notch(dc, win_w as f32, h as f32 - inset, (radius - 2.0 * inset).max(0.5), (ear as f32 + inset).min(win_w as f32 * 0.25), 0xFF00_0000 | bg_dib);
            }
        } else {
            px.fill(bg_dib);
        }
    } else if border_px > 0.0 {
        if !graph_isl && crate::screentone::active_for_island() && !island_dissolve && lh >= 12.0 {
            px.fill(0);
            let inset = border_px;
            let (iy, ih) = if notch() { (0.0, h as f32 - inset) } else { (inset, h as f32 - 2.0 * inset) };
            gp_rounded(dc, inset, iy, w as f32 - 2.0 * inset, ih, (radius - 2.0 * inset).max(0.5), notch(), 0xFFFF_FFFF);
            let im: Vec<u8> = px.iter().map(|p| (p >> 8 & 0xFF) as u8).collect();
            crate::acrylic::blend_with_border(px, &vec![bg_dib; px.len()], &im, dib(line));
            inner_border_mask = Some(im);
        } else {
            px.fill(dib(line));
            let inset = border_px;
            let (iy, ih) = if notch() { (0.0, h as f32 - inset) } else { (inset, h as f32 - 2.0 * inset) };
            gp_rounded(dc, inset, iy, w as f32 - 2.0 * inset, ih, (radius - 2.0 * inset).max(0.5), notch(), 0xFF00_0000 | bg_dib);
        }
    } else {
        px.fill(bg_dib);
    }
    if !graph_isl && crate::screentone::active_for_island() && !island_dissolve && lh >= 12.0 {
        let dot_c = crate::screentone::theme_dot_color(bg, white, style().light() && !crate::mac());
        let cell = crate::screentone::cell_px_logical(crate::opt(Opt::ScreentoneScale)) * crate::SCALE.get();
        crate::screentone::apply_dib(
            px,
            win_w.max(1) as usize,
            h.max(1) as usize,
            crate::opt(Opt::ScreentoneMode),
            cell,
            crate::screentone::opacity(crate::opt(Opt::ScreentoneOpacity)),
            crate::opt(Opt::ScreentoneTint),
            dot_c,
            accent,
            inner_border_mask.as_deref(),
        );
    }
    if ear + pad_x > 0 || pad_top_skirt > 0 {
        windows_sys::Win32::Graphics::Gdi::SetWindowOrgEx(dc, -(ear + pad_x), -pad_top_skirt, null_mut());
    }
    SetBkMode(dc, TRANSPARENT as i32);
    let fonts = island_fonts();
    let top_pad = if notch() { sc(NOTCH_EXTRA as i32) } else { 0 };
    let mid = top_pad + (h - top_pad) / 2;
    let (raw_time, _) = clock_texts();
    let time = if crate::opt(Opt::IslandShowSecs) == 0 {
        let parts: Vec<&str> = raw_time.split(':').collect();
        if parts.len() == 3 {
            // Preserve AM/PM suffix if present
            let tail = parts[2].split_once(' ').map(|(_, s)| format!(" {s}")).unwrap_or_default();
            format!("{}:{}{}", parts[0], parts[1], tail)
        } else {
            raw_time
        }
    } else {
        raw_time
    };
    let timer = timer_end != 0;
    let left_ms = timer_end.saturating_sub(now()) as i64 + 999;
    if lh > (COMPACT.1 + EXPANDED_IDLE.1) / 2.0 {
        // open
        let y = |v: i32| top_pad + sc(v);
        let btns = buttons(w, h, m.is_some(), timer, DATE_W.get());
        let muted = VOL.get().1;
        // what the button under the pointer does, in the place of the second line
        let label: Option<String> = match hot {
            Some(Btn::Seek) => m.filter(|m| m.len > 0).map(|m| format!("{} / {}", mmss(pos_now(m)), mmss(m.len))),
            Some(Btn::Mute) => Some(if muted { t!("Включить звук", "Unmute") } else { t!("Выключить звук", "Mute") }.to_string()),
            Some(Btn::Output) => Some(OUTPUT_NAME.with_borrow(|n| if n.is_empty() { t!("Устройство звука", "Sound output").to_string() } else { n.clone() })),
            Some(Btn::Shot) => Some(t!("Снимок экрана", "Screenshot").to_string()),
            Some(Btn::Timer) if timer => Some(t!("+5 мин, правый клик — стоп", "+5 min, right click stops").to_string()),
            Some(Btn::Timer) => Some(t!("Таймер: 5 мин", "Timer: 5 min").to_string()),
            _ => None,
        };
        match m {
            Some(m) => {
                // top row: a tile in the accent's tint, title over artist, the equalizer while it plays
                let art = RECT { left: sc(14), top: y(12), right: sc(50), bottom: y(48) };
                round_fill(dc, art, mix(bg, accent, 0.28), sc(18) as f32);
                SelectObject(dc, fonts.art);
                text(dc, G_NOTE, art, accent, DT_CENTER);
                let right = w - sc(if m.playing { 44 } else { 16 });
                SelectObject(dc, fonts.title);
                let title = if m.title.is_empty() { t!("Без названия", "Untitled", ja: "タイトルなし", pt: "Sem título", zh: "无标题", es: "Sin título", de: "Ohne Titel", fr: "Sans titre", tr: "Başlıksız", tw: "未命名") } else { &m.title };
                text(dc, title, RECT { left: sc(60), top: y(12), right, bottom: y(31) }, white, DT_LEFT);
                SelectObject(dc, fonts.small);
                text(dc, label.as_deref().unwrap_or(&m.artist), RECT { left: sc(60), top: y(31), right, bottom: y(47) }, dim, DT_LEFT);
                if m.playing {
                    equalizer(dc, w - sc(36), y(30), phase, accent);
                }
            }
            None => {
                // nothing playing: a big clock beside the buttons
                let end = btns.iter().filter(|(_, b)| *b != Btn::Date).map(|(r, _)| r.left).min().unwrap_or(w) - sc(6);
                SelectObject(dc, fonts.big);
                draw_styled_clock(dc, &time, RECT { left: sc(16), top: y(8), right: end, bottom: y(42) }, white, accent, dim, DT_LEFT, &fonts, true);
                // under them: the date and today's next reminder, the battery at the right
                let cy = h - sc(19);
                SelectObject(dc, fonts.small);
                match label {
                    Some(l) => text(dc, &l, RECT { left: sc(17), top: cy - sc(10), right: w - sc(16), bottom: cy + sc(10) }, dim, DT_LEFT),
                    None => {
                        let (pct, ac) = BAT.get();
                        let show_date = crate::opt(Opt::IslandNoDate) == 0;
                        let show_bat = pct >= 0 && crate::opt(Opt::IslandNoBat) == 0;
                        if show_date {
                            let line2 = match next_reminder() {
                                Some(r) => format!("{}   {r}", long_date()),
                                None => long_date(),
                            };
                            let right = w - sc(if show_bat { 92 } else { 16 });
                            DATE_W.set(text_size(dc, fonts.small, &line2).0.min(right - sc(17)));
                            // the date opens the month: under the pointer it lights up like a button
                            let date_hot = hot == Some(Btn::Date);
                            if let Some((r, _)) = btns.iter().find(|(_, b)| *b == Btn::Date).filter(|_| date_hot && has_controls(h)) {
                                round_fill(dc, *r, wash(0.16), (r.bottom - r.top) as f32);
                            }
                            text(dc, &line2, RECT { left: sc(17), top: cy - sc(10), right, bottom: cy + sc(10) }, if date_hot { white } else { dim }, DT_LEFT);
                        } else {
                            DATE_W.set(0);
                        }
                        if show_bat {
                            let bat_c = crate::battery_icon_color(pct, ac);
                            battery(dc, RECT { left: w - sc(100), top: cy - sc(10), right: w - sc(16), bottom: cy + sc(10) }, pct, ac, bat_c, dim, &fonts);
                        }
                    }
                }
            }
        }
        if has_controls(h) {
            for (r, b) in &btns {
                let d = (r.bottom - r.top) as f32;
                let is_hot = hot == Some(*b);
                SelectObject(dc, fonts.glyph);
                match b {
                    Btn::Date => {} // drawn with the date line above
                    Btn::Seek => {
                        let Some(m) = m.filter(|m| m.len > 0) else { continue };
                        let (cy, th) = ((r.top + r.bottom) / 2, sc(if is_hot { 5 } else { 3 }).max(2));
                        let bar = RECT { left: r.left, top: cy - th / 2, right: r.right, bottom: cy - th / 2 + th };
                        round_fill(dc, bar, wash(0.18), th as f32);
                        let x = r.left + ((r.right - r.left) as i64 * pos_now(m) / m.len) as i32;
                        round_fill(dc, RECT { right: x.max(r.left + th), ..bar }, if is_hot { accent } else { wash(0.85) }, th as f32);
                    }
                    Btn::Play => {
                        round_fill(dc, *r, if is_hot { mix(accent, white, 0.15) } else { accent }, d);
                        text(dc, if m.is_some_and(|m| m.playing) { "\u{E769}" } else { "\u{E768}" }, *r, on_accent(), DT_CENTER);
                    }
                    Btn::Prev | Btn::Next => {
                        if is_hot {
                            round_fill(dc, *r, wash(0.16), d);
                        }
                        text(dc, if *b == Btn::Prev { "\u{E892}" } else { "\u{E893}" }, *r, white, DT_CENTER);
                    }
                    Btn::Timer if timer => {
                        round_fill(dc, *r, mix(bg, accent, if is_hot { 0.6 } else { 0.45 }), d);
                        SelectObject(dc, fonts.semi);
                        text(dc, &mmss(left_ms), *r, white, DT_CENTER);
                    }
                    _ => {
                        let lit = *b == Btn::Mute && muted;
                        round_fill(dc, *r, if lit { mix(bg, accent, if is_hot { 0.6 } else { 0.45 }) } else { wash(if is_hot { 0.22 } else { 0.11 }) }, d);
                        let g = match b {
                            Btn::Mute if muted => G_MUTE,
                            Btn::Mute => "\u{E767}",
                            Btn::Output => G_OUTPUT,
                            Btn::Shot => G_SHOT,
                            _ => G_TIMER,
                        };
                        text(dc, g, *r, white, DT_CENTER);
                    }
                }
            }
        }
    } else if h > sc(16) {
        if let Some((glyph, line1, level)) = hud {
            // a change: its icon, then a level or a line of text
            SelectObject(dc, fonts.glyph);
            text(dc, glyph, RECT { left: sc(9), top: top_pad, right: sc(33), bottom: h }, white, DT_CENTER);
            if level >= 0 {
                let (x0, x1, th) = (sc(38), w - sc(48), sc(4).max(2));
                let bar = RECT { left: x0, top: mid - th / 2, right: x1, bottom: mid - th / 2 + th };
                round_fill(dc, bar, wash(0.2), th as f32);
                if level > 0 {
                    round_fill(dc, RECT { right: (x0 + (x1 - x0) * level.min(100) / 100).max(x0 + th), ..bar }, white, th as f32);
                }
                SelectObject(dc, fonts.small);
                text(dc, &format!("{level}%"), RECT { left: w - sc(46), top: top_pad, right: w - sc(12), bottom: h }, dim, DT_RIGHT);
            } else {
                SelectObject(dc, fonts.semi);
                text(dc, &line1, RECT { left: sc(38), top: top_pad, right: w - sc(14), bottom: h }, white, DT_LEFT);
            }
        } else if let Some((desk_name, dir, elapsed_ms)) = desk_flash {
            // 1. Full-island kinetic chevron overlay sweeping edge-to-edge behind the text (clipped cleanly by mask).
            let ch_mid_y = top_pad + (h - top_pad) / 2;
            draw_desk_chevrons(dc, -ear, w + ear, 0, h, ch_mid_y, dir, elapsed_ms, accent, white);
            // 2. Clock on the left (primary) and desktop name on the right (secondary/dim) floating above the overlay.
            draw_styled_clock(dc, &time, RECT { left: sc(18), top: top_pad, right: sc(96), bottom: h }, white, accent, dim, DT_LEFT, &fonts, false);
            SelectObject(dc, fonts.title);
            let dw = text_size(dc, fonts.title, &desk_name).0.min((w - sc(116)).max(0)).max(0);
            let dr = RECT { left: w - sc(18) - dw, top: top_pad, right: w - sc(18), bottom: h };
            text(dc, &desk_name, dr, mix(dim, white, 0.35), DT_RIGHT);
        } else if timer {
            SelectObject(dc, fonts.glyph);
            text(dc, G_TIMER, RECT { left: sc(8), top: top_pad, right: sc(32), bottom: h }, accent, DT_CENTER);
            SelectObject(dc, fonts.semi);
            text(dc, &mmss(left_ms), RECT { left: sc(30), top: top_pad, right: w - sc(10), bottom: h }, white, DT_CENTER);
        } else if let Some(m) = m.filter(|m| m.playing) {
            // the clock pill with music: the equalizer on the left, the title on the right
            equalizer(dc, sc(12), mid, phase, accent);
            SelectObject(dc, fonts.small);
            text(dc, &m.title, RECT { left: sc(38), top: top_pad, right: w - sc(12), bottom: h }, white, DT_LEFT);
        } else if stats() && lw > (COMPACT.0 + COMPACT_STATS.0) / 2.0 {
            // the clock, then the processor, the memory and the network
            draw_styled_clock(dc, &time, RECT { left: sc(14), top: top_pad, right: sc(86), bottom: h }, white, accent, dim, DT_LEFT, &fonts, false);
            SelectObject(dc, fonts.small);
            text(dc, &crate::widgets::island_stats(), RECT { left: sc(86), top: top_pad, right: w - sc(14), bottom: h }, dim, DT_RIGHT);
        } else {
            draw_styled_clock(dc, &time, RECT { left: 0, top: top_pad, right: w, bottom: h }, white, accent, dim, DT_CENTER, &fonts, false);
        }
    }
    if ear + pad_x > 0 || pad_top_skirt > 0 {
        windows_sys::Win32::Graphics::Gdi::SetWindowOrgEx(dc, 0, 0, null_mut());
    }

    // 3. coverage -> premultiplied alpha; GDI left alpha 0 everywhere, so it is set from the mask alone
    if island_dissolve {
        let cell = crate::screentone::cell_px_logical(crate::opt(Opt::ScreentoneScale)) * crate::SCALE.get();
        crate::screentone::apply_island_skirt_dissolve(
            &mut mask,
            px,
            win_w.max(1) as usize,
            win_h.max(1) as usize,
            pad_x.max(pad_bot).max(1) as f32,
            cell,
            crate::opt(Opt::ScreentoneTint),
            accent,
            notch(),
        );
    }
    let see = if (1..=100).contains(&custom_op) {
        custom_op
    } else if crate::mac() {
        100
    } else {
        i18n::style::bar_opacity().max(40) as u32 // a see-through bar must not make the island vanish
    };
    let a_fg = (alpha.clamp(0.0, 1.0) * 255.0) as u32;
    let a_all = if graph_isl {
        let g_op = crate::graph_search::blob_opacity();
        (alpha.clamp(0.0, 1.0) * 255.0 * g_op) as u32
    } else {
        (alpha.clamp(0.0, 1.0) * 255.0 * see as f32 / 100.0) as u32
    };
    let a_base = if use_sw_acrylic { a_fg } else { a_all };
    for (p, &c) in px.iter_mut().zip(mask.iter()) {
        let a = c as u32 * a_base / 255;
        let (r, g, b) = ((*p >> 16 & 255) * a / 255, (*p >> 8 & 255) * a / 255, (*p & 255) * a / 255);
        *p = a << 24 | r << 16 | g << 8 | b;
    }

    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    let (dst, size, src) = (POINT { x: sx, y: sy }, SIZE { cx: win_w, cy: win_h }, POINT { x: 0, y: 0 });
    UpdateLayeredWindow(hwnd, screen, &dst, &size, dc, &src, 0, &blend, ULW_ALPHA);
    if !ST.with_borrow(|s| s.shown) {
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
        ST.with_borrow_mut(|s| s.shown = true);
    }
    ISL_SURF.with_borrow_mut(|slot| {
        if let Some(sf) = slot.as_mut() {
            sf.mask = mask;
        }
    });
    ReleaseDC(null_mut(), screen);
}

/// The battery glyph and its percent, right-aligned in `r`.
unsafe fn battery(dc: HDC, r: RECT, pct: i32, ac: bool, glyph_c: u32, text_c: u32, fonts: &Fonts) {
    SelectObject(dc, fonts.small);
    let pr = RECT { left: r.right - sc(40), ..r };
    text(dc, &format!("{pct}%"), pr, text_c, DT_RIGHT);
    SelectObject(dc, fonts.glyph);
    text(dc, if ac { "\u{E83E}" } else { "\u{E83F}" }, RECT { left: pr.left - sc(28), right: pr.left - sc(4), ..r }, glyph_c, DT_CENTER);
}

/// "Sun, 13 Dec" in the user's language.
unsafe fn long_date() -> String {
    let t = display_now();
    let mut b = [0u16; 64];
    let n = GetDateFormatW(0x0400, 0, &t, wide("ddd, d MMM").as_ptr(), b.as_mut_ptr(), 64).max(1) as usize - 1;
    String::from_utf16_lossy(&b[..n])
}

/// Four bars that bounce out of step, centred on `mid`, starting at `x`.
/// Computes progressive chevron animation state from elapsed time (`0..=DESK_ANIM_MS`):
/// returns `(slide_01, trail_alphas[3], head_alpha)` with a gentle short-distance glide and a
/// smooth fade-in from transparent → peak → fade-out back to transparent.
pub(crate) fn desk_chevron_state(elapsed_ms: u64, anim_ms: u64) -> (f32, [f32; 3], f32) {
    let p = (elapsed_ms as f32 / anim_ms.max(1) as f32).clamp(0.0, 1.0);
    let smooth = |a: f32, b: f32, x: f32| -> f32 {
        let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    // Gentle smooth ease so short travel looks silky even at lower FPS.
    let slide = smooth(0.0, 1.0, p);
    // Global transparent → visible → transparent envelope to prevent abrupt popping/flicker.
    let env_in = smooth(0.0, 0.24, p);
    let env_out = if p >= 1.0 { 0.0 } else { 1.0 - smooth(0.58, 1.0, p) };
    let env = env_in * env_out;

    // Progressive ribbon reveal matching the 4-stage reference graphic: head -> +1 -> +2 -> +3 trailing chevrons.
    let reveal = |start: f32, span: f32, peak: f32| -> f32 {
        smooth(start, start + span, p) * peak * env
    };
    let trails = [
        reveal(0.08, 0.14, 0.88), // closest trailing chevron
        reveal(0.18, 0.15, 0.64), // middle trailing chevron
        reveal(0.28, 0.16, 0.42), // farthest trailing chevron
    ];
    let head = if p >= 1.0 { 0.0 } else { env.max(0.0) };
    (slide, trails, head)
}

/// Draws huge anti-aliased GDI+ stacked kinetic chevron arrows as a full-island background overlay,
/// sweeping edge-to-edge across `[left..right]` and spanning the full height `y_top..y_bot`.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_desk_chevrons(dc: HDC, left: i32, right: i32, y_top: i32, y_bot: i32, cy: i32, dir: i8, elapsed_ms: u64, accent: u32, primary: u32) {
    use windows_sys::Win32::Graphics::GdiPlus::{GdipAddPathLine, GdipFillRectangle};
    if right <= left + 8 {
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);

    let (slide, trails, head_a) = desk_chevron_state(elapsed_ms, DESK_ANIM_MS);
    let d = if dir < 0 { -1.0_f32 } else { 1.0_f32 };
    let full_h = (y_bot - y_top).max(12) as f32;
    let span_w = (right - left) as f32;
    // Tall enough to fill the entire island (clipped smoothly by the pill / organic notch alpha mask).
    let hh = full_h * 0.68;
    let tip = full_h * 0.56;
    let head_w = full_h * 0.78;
    let tail_w = (full_h * 0.30).max(5.0);
    let gap = (full_h * 0.22).max(4.0);
    let step = tail_w + gap;

    // Short centered glide: enters from transparent, builds smoothly, and fades back out to transparent.
    let center_x = (left + right) as f32 * 0.5;
    let travel = span_w * 0.40;
    let head_back = center_x + d * ((slide - 0.5) * travel) - d * (head_w * 0.3);

    // Translucent overlay alpha so the clock and desktop name stay razor-sharp on top.
    let overlay_scale = 0.40_f32;
    let to_argb = |col: u32, a: f32| -> u32 {
        let aa = (a.clamp(0.0, 1.0) * overlay_scale * 255.0).round() as u32;
        let r = col & 255;
        let gg = (col >> 8) & 255;
        let b = (col >> 16) & 255;
        (aa << 24) | (r << 16) | (gg << 8) | b
    };

    let draw_ribbon = |x_back: f32, thick: f32, argb: u32| {
        if (argb >> 24) == 0 {
            return;
        }
        let mut path: *mut GpPath = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        let yt = cy as f32 - hh;
        let yb = cy as f32 + hh;
        let ym = cy as f32;
        let p0x = x_back;
        let p1x = x_back + d * thick;
        let p2x = x_back + d * (thick + tip);
        let p3x = x_back + d * thick;
        let p4x = x_back;
        let p5x = x_back + d * tip;
        GdipAddPathLine(path, p0x, yt, p1x, yt);
        GdipAddPathLine(path, p1x, yt, p2x, ym);
        GdipAddPathLine(path, p2x, ym, p3x, yb);
        GdipAddPathLine(path, p3x, yb, p4x, yb);
        GdipAddPathLine(path, p4x, yb, p5x, ym);
        GdipClosePathFigure(path);
        let mut br: *mut GpSolidFill = null_mut();
        GdipCreateSolidFill(argb, &mut br);
        GdipFillPath(g, br as *mut GpBrush, path);
        GdipDeleteBrush(br as *mut GpBrush);
        GdipDeletePath(path);
    };

    // Draw selected desktop-swap overlay style (synced with cyber-bg via topbar-island-swap-style.txt).
    let anim_style = crate::opt(Opt::IslandSwapStyle);
    let p_norm = (elapsed_ms as f32 / DESK_ANIM_MS.max(1) as f32).clamp(0.0, 1.0);
    let env_io = {
        let sm = |a: f32, b: f32, x: f32| {
            let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        sm(0.0, 0.24, p_norm) * if p_norm >= 1.0 { 0.0 } else { 1.0 - sm(0.58, 1.0, p_norm) }
    };
    let head_col = mix(accent, primary, 0.12);
    match anim_style {
        1 => {
            // 1: Organic Liquid Wave — viscous curved wave crest + trailing droplet
            let cx_w = left as f32 + span_w * (0.18 + 0.64 * if d > 0.0 { slide } else { 1.0 - slide });
            let bw = (span_w * 0.24).max(28.0);
            let mut path: *mut GpPath = null_mut();
            GdipCreatePath(FillModeAlternate, &mut path);
            let steps = 12usize;
            for s in 0..=steps {
                let u = s as f32 / steps as f32;
                let un = (s + 1).min(steps) as f32 / steps as f32;
                let y = y_top as f32 + u * full_h;
                let yn = y_top as f32 + un * full_h;
                let w1 = (u * 5.2 + p_norm * 6.5 * d).sin() * (full_h * 0.22);
                let w2 = (un * 5.2 + p_norm * 6.5 * d).sin() * (full_h * 0.22);
                GdipAddPathLine(path, cx_w + w1 - bw * 0.5, y, cx_w + w2 - bw * 0.5, yn);
            }
            for s in (0..=steps).rev() {
                let u = s as f32 / steps as f32;
                let un = s.saturating_sub(1) as f32 / steps as f32;
                let y = y_top as f32 + u * full_h;
                let yn = y_top as f32 + un * full_h;
                let w1 = (u * 5.2 + p_norm * 6.5 * d).sin() * (full_h * 0.22);
                let w2 = (un * 5.2 + p_norm * 6.5 * d).sin() * (full_h * 0.22);
                GdipAddPathLine(path, cx_w + w1 + bw * 0.5, y, cx_w + w2 + bw * 0.5, yn);
            }
            GdipClosePathFigure(path);
            let mut br: *mut GpSolidFill = null_mut();
            GdipCreateSolidFill(to_argb(head_col, env_io * 1.15), &mut br);
            GdipFillPath(g, br as *mut GpBrush, path);
            GdipDeleteBrush(br as *mut GpBrush);
            GdipDeletePath(path);
            // Trailing organic droplet lobe
            let dr = (full_h * 0.30).max(6.0);
            let dx_l = cx_w - d * (bw * 0.72);
            let dy_l = cy as f32 + (p_norm * 7.0).sin() * full_h * 0.14;
            let mut br2: *mut GpSolidFill = null_mut();
            GdipCreateSolidFill(to_argb(accent, env_io * 0.85), &mut br2);
            GdipFillEllipse(g, br2 as *mut GpBrush, dx_l - dr, dy_l - dr, dr * 2.0, dr * 2.0);
            GdipDeleteBrush(br2 as *mut GpBrush);
        }
        2 => {
            // 2: Dense Screentone Wave — rolling crest of crisp Ben-Day halftone dots
            let cx_w = left as f32 + span_w * (0.14 + 0.72 * if d > 0.0 { slide } else { 1.0 - slide });
            let bw = (span_w * 0.36).max(36.0);
            let cell = (full_h * 0.19).clamp(6.0, 11.0);
            let mut py = y_top as f32 + cell * 0.4;
            let mut row_i = 0usize;
            while py < y_bot as f32 {
                let x_off = if row_i % 2 == 1 { cell * 0.5 } else { 0.0 };
                let mut px_d = (cx_w - bw).max(left as f32) + x_off;
                let px_end = (cx_w + bw).min(right as f32);
                while px_d < px_end {
                    let fall = (1.0 - (px_d - cx_w).abs() / bw.max(1.0)).clamp(0.0, 1.0) * env_io;
                    let r_dot = cell * 0.56 * fall.sqrt();
                    if r_dot > 0.6 {
                        let mut br: *mut GpSolidFill = null_mut();
                        GdipCreateSolidFill(to_argb(head_col, (fall * 1.45).min(1.0)), &mut br);
                        GdipFillEllipse(g, br as *mut GpBrush, px_d - r_dot, py - r_dot, r_dot * 2.0, r_dot * 2.0);
                        GdipDeleteBrush(br as *mut GpBrush);
                    }
                    px_d += cell;
                }
                py += cell * 0.85;
                row_i += 1;
            }
        }
        3 => {
            // 3: Glitch Scan / Slice Wipe — stepped horizontal slice bars + crisp scanline
            let cx_w = left as f32 + span_w * (0.16 + 0.68 * if d > 0.0 { slide } else { 1.0 - slide });
            let strips = 6usize;
            let sh = full_h / strips as f32;
            for k in 0..strips {
                let h = (((k as f32 + 1.0) * 17.3 + (p_norm * 5.0).floor() * 5.7).sin() * 43758.5).fract().abs();
                if h < 0.22 {
                    continue;
                }
                let sw = span_w * (0.08 + 0.22 * h);
                let ox = (h - 0.5) * span_w * 0.24;
                let mut br: *mut GpSolidFill = null_mut();
                GdipCreateSolidFill(to_argb(mix(accent, primary, 0.22 * h), env_io * (0.7 + 0.6 * h)), &mut br);
                GdipFillRectangle(g, br as *mut GpBrush, cx_w + ox - sw * 0.5, y_top as f32 + k as f32 * sh, sw, sh * 0.86);
                GdipDeleteBrush(br as *mut GpBrush);
            }
            let mut br_l: *mut GpSolidFill = null_mut();
            GdipCreateSolidFill(to_argb(primary, env_io * 1.15), &mut br_l);
            GdipFillRectangle(g, br_l as *mut GpBrush, cx_w - 1.5, y_top as f32, 3.0, full_h);
            GdipDeleteBrush(br_l as *mut GpBrush);
        }
        4 => {
            // 4: Displacement Wave sheen — curved glossy refraction band + trailing ripple arcs
            let cx_w = left as f32 + span_w * (0.12 + 0.76 * if d > 0.0 { slide } else { 1.0 - slide });
            for (off_k, w_k, a_k) in [(-0.18f32, 0.14f32, 0.36f32), (0.0, 0.22, 0.92), (0.16, 0.09, 0.44)] {
                let bx = cx_w + d * span_w * off_k;
                let bw = (span_w * w_k).max(10.0);
                let mut path: *mut GpPath = null_mut();
                GdipCreatePath(FillModeAlternate, &mut path);
                let steps = 10usize;
                for s in 0..=steps {
                    let u = s as f32 / steps as f32;
                    let un = (s + 1).min(steps) as f32 / steps as f32;
                    let y = y_top as f32 + u * full_h;
                    let yn = y_top as f32 + un * full_h;
                    let b1 = (u * std::f32::consts::PI).sin() * (full_h * 0.36) * d;
                    let b2 = (un * std::f32::consts::PI).sin() * (full_h * 0.36) * d;
                    GdipAddPathLine(path, bx + b1 - bw * 0.5, y, bx + b2 - bw * 0.5, yn);
                }
                for s in (0..=steps).rev() {
                    let u = s as f32 / steps as f32;
                    let un = s.saturating_sub(1) as f32 / steps as f32;
                    let y = y_top as f32 + u * full_h;
                    let yn = y_top as f32 + un * full_h;
                    let b1 = (u * std::f32::consts::PI).sin() * (full_h * 0.36) * d;
                    let b2 = (un * std::f32::consts::PI).sin() * (full_h * 0.36) * d;
                    GdipAddPathLine(path, bx + b1 + bw * 0.5, y, bx + b2 + bw * 0.5, yn);
                }
                GdipClosePathFigure(path);
                let mut br: *mut GpSolidFill = null_mut();
                let c = if off_k == 0.0 { mix(accent, primary, 0.45) } else { head_col };
                GdipCreateSolidFill(to_argb(c, env_io * a_k), &mut br);
                GdipFillPath(g, br as *mut GpBrush, path);
                GdipDeleteBrush(br as *mut GpBrush);
                GdipDeletePath(path);
            }
        }
        _ => {
            // 0: Draw trailing ribbons back-to-front so the stacked kinetic trail builds behind the bold lead chevron.
            for i in (0..3).rev() {
                let a = trails[i];
                if a > 0.01 {
                    let x_b = head_back - d * (step * (i as f32 + 1.0));
                    let c = mix(accent, primary, 0.08 * (2 - i) as f32);
                    draw_ribbon(x_b, tail_w, to_argb(c, a));
                }
            }
            draw_ribbon(head_back, head_w, to_argb(head_col, head_a));
        }
    }

    GdipDeleteGraphics(g);
}

unsafe fn equalizer(dc: HDC, x: i32, mid: i32, phase: f32, c: u32) {
    let (bw, gap, maxh) = (sc(3).max(2), sc(2).max(1), sc(14) as f32);
    for i in 0..4 {
        let k = (phase * (5.0 + i as f32 * 1.7) + i as f32 * 1.3).sin() * 0.5 + 0.5;
        let bh = (maxh * (0.3 + 0.7 * k)).round() as i32;
        let bx = x + i * (bw + gap);
        round_fill(dc, RECT { left: bx, top: mid - bh / 2, right: bx + bw, bottom: mid - bh / 2 + bh }, c, bw as f32);
    }
}

/// An anti-aliased rounded rectangle in `c` (GDI+), whatever the style: the island is always round.
unsafe fn round_fill(dc: HDC, r: RECT, c: u32, d: f32) {
    let argb = 0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255);
    gp_rounded(dc, r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32, d, false, argb);
}

/// The pill's shape in white on black: `d` is the corner diameter; a notch keeps square top corners.
unsafe fn pill_mask(dc: HDC, w: i32, h: i32, d: f32, square_top: bool) {
    gp_rounded(dc, 0.0, 0.0, w as f32, h as f32, d, square_top, 0xFFFF_FFFF);
}

/// Organic MacBook/iOS-style notch with concave C1-continuous fillet ears blending into the top screen edge.
unsafe fn gp_organic_notch(dc: HDC, w: f32, h: f32, d: f32, ear: f32, argb: u32) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let e = ear.max(1.0).min(h - 1.0).min(w * 0.25);
    let iw = (w - 2.0 * e).max(2.0);
    let r = (d / 2.0).max(0.5).min(h - e).min(iw / 2.0);
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    // Top-left concave fillet: center (0, e), 270 deg (0, 0) -> 360 deg (e, e)
    GdipAddPathArc(path, -e, 0.0, 2.0 * e, 2.0 * e, 270.0, 90.0);
    // Left vertical wall -> bottom-left convex arc
    GdipAddPathArc(path, e, h - 2.0 * r, 2.0 * r, 2.0 * r, 180.0, -90.0);
    // Bottom edge -> bottom-right convex arc
    GdipAddPathArc(path, e + iw - 2.0 * r, h - 2.0 * r, 2.0 * r, 2.0 * r, 90.0, -90.0);
    // Right vertical wall -> top-right concave fillet: center (w, e), 180 deg (e+iw, e) -> 270 deg (w, 0)
    GdipAddPathArc(path, w - e, 0.0, 2.0 * e, 2.0 * e, 180.0, 90.0);
    GdipClosePathFigure(path);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb, &mut br);
    GdipFillPath(g, br as *mut GpBrush, path);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

/// Draws the island clock using the selected `IslandClockStyle`.
#[allow(clippy::too_many_arguments)]
unsafe fn draw_styled_clock(dc: HDC, time: &str, r: RECT, white: u32, accent: u32, dim: u32, align: u32, fonts: &Fonts, big: bool) {
    let cs = crate::opt(Opt::IslandClockStyle);
    let base_font = if big { fonts.big } else { fonts.semi };
    let font = match cs {
        3 => if big { fonts.big_light } else { fonts.small_light },
        4 => if big { fonts.big_mono } else { fonts.mono },
        _ => base_font,
    };
    SelectObject(dc, font);
    match cs {
        1 | 2 => {
            if let Some((hh, rest)) = time.split_once(':') {
                let hw = text_size(dc, font, hh).0;
                let cw = text_size(dc, font, ":").0;
                let rw = text_size(dc, font, rest).0;
                let tot = hw + cw + rw;
                let x0 = if align & DT_CENTER != 0 { (r.left + r.right - tot) / 2 } else { r.left };
                let hc = if cs == 2 { accent } else { white };
                let cc = if cs == 1 { accent } else { dim };
                text(dc, hh, RECT { left: x0, right: x0 + hw + 2, ..r }, hc, DT_LEFT);
                text(dc, ":", RECT { left: x0 + hw, right: x0 + hw + cw + 2, ..r }, cc, DT_LEFT);
                text(dc, rest, RECT { left: x0 + hw + cw, right: r.right, ..r }, white, DT_LEFT);
                return;
            }
        }
        5 => {
            let tw = text_size(dc, font, time).0;
            let dot = sc(if big { 6 } else { 4 }).max(3);
            let gap = sc(6);
            let x0 = if align & DT_CENTER != 0 { (r.left + r.right - (tw + gap + dot)) / 2 } else { r.left };
            let cy = (r.top + r.bottom) / 2;
            round_fill(dc, RECT { left: x0, top: cy - dot / 2, right: x0 + dot, bottom: cy - dot / 2 + dot }, accent, dot as f32);
            text(dc, time, RECT { left: x0 + dot + gap, right: r.right, ..r }, white, DT_LEFT);
            return;
        }
        _ => {}
    }
    text(dc, time, r, white, align);
}

unsafe fn gp_rounded(dc: HDC, x: f32, y: f32, w: f32, h: f32, d: f32, square_top: bool, argb: u32) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        // no GDI+: a plain GDI round rect (jagged, but there)
        let b = CreateSolidBrush((argb >> 16 & 255) | (argb & 0xFF00) | (argb & 255) << 16);
        let (ob, op) = (SelectObject(dc, b), SelectObject(dc, GetStockObject(NULL_PEN)));
        RoundRect(dc, x as i32, y as i32, (x + w) as i32 + 1, (y + h) as i32 + 1, d as i32, d as i32);
        SelectObject(dc, ob);
        SelectObject(dc, op);
        DeleteObject(b);
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let d = d.min(w).min(h).max(0.5);
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    if square_top {
        // straight across the top edge, round at the bottom
        windows_sys::Win32::Graphics::GdiPlus::GdipAddPathLine(path, x, y, x + w, y);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    } else {
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    }
    GdipClosePathFigure(path);
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(argb, &mut br);
    GdipFillPath(g, br as *mut GpBrush, path);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(path);
    GdipDeleteGraphics(g);
}

struct Fonts {
    big: HFONT,
    big_light: HFONT,
    big_mono: HFONT,
    semi: HFONT,
    small_light: HFONT,
    mono: HFONT,
    title: HFONT,
    small: HFONT,
    glyph: HFONT,
    art: HFONT,
}

thread_local! {
    static FONTS: RefCell<Option<(Fonts, u64)>> = const { RefCell::new(None) };
}

/// The island's fonts, made again when the scale or chosen font changes.
unsafe fn island_fonts() -> Fonts {
    let face_str = island_font_face();
    let key = crate::paint::key_of((SCALE.get().to_bits(), face_str));
    FONTS.with_borrow_mut(|f| {
        if f.as_ref().is_none_or(|(_, k)| *k != key) {
            if let Some((old, _)) = f.take() {
                for h in [old.big, old.big_light, old.big_mono, old.semi, old.small_light, old.mono, old.title, old.small, old.glyph, old.art] {
                    DeleteObject(h);
                }
            }
            let (face, mface, gface) = (wide(face_str), wide("Cascadia Mono"), wide(winrust_common::style::icon_face()));
            let font = |f: &[u16], px: i32, wt: i32| CreateFontW(-sc(px), 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, 5, 0, f.as_ptr());
            *f = Some((Fonts {
                big: font(&face, 24, 600),
                big_light: font(&face, 26, 300),
                big_mono: font(&mface, 22, 500),
                semi: font(&face, 12, 600),
                small_light: font(&face, 13, 300),
                mono: font(&mface, 12, 500),
                title: font(&face, 13, 600),
                small: font(&face, 11, 400),
                glyph: font(&gface, 13, 400),
                art: font(&gface, 17, 400),
            }, key));
        }
        let (x, _) = f.as_ref().unwrap();
        Fonts {
            big: x.big, big_light: x.big_light, big_mono: x.big_mono,
            semi: x.semi, small_light: x.small_light, mono: x.mono,
            title: x.title, small: x.small, glyph: x.glyph, art: x.art,
        }
    })
}

/// The pointer over the island, in window px. An open island keeps a margin around it and the strip up to the screen
/// edge. A closed one that shows something (a change, the clock, a countdown) takes its own rectangle and that strip;
/// the line at rest, or nothing at all, takes a short stretch of the very edge of the screen: the place a pointer
/// thrown at the top of the screen lands in, and nothing else is there.
unsafe fn pointer_in(hwnd: HWND, open: bool) -> Option<(i32, i32)> {
    if crate::island_morph::is_running() || crate::fly::quick_detached() {
        return None;
    }
    let mut p: POINT = zeroed();
    GetCursorPos(&mut p);
    let edge = edge_y();
    let (shown, tall) = ST.with_borrow(|s| (s.shown, s.h >= 16.0));
    let mut r: RECT = zeroed();
    if shown {
        GetWindowRect(hwnd, &mut r);
    }
    if shown && (open || tall) {
        let m = if open { sc(8) } else { 0 };
        return (p.x >= r.left - m && p.x < r.right + m && p.y >= edge && p.y < r.bottom + m).then(|| (p.x - r.left, p.y - r.top));
    }
    let cx = crate::barmon::left() + ((crate::barmon::width() as f32) * x_anchor_pct()).round() as i32;
    ((p.x - cx).abs() <= sc(28) && p.y >= edge && p.y < edge + sc(3).max(2)).then_some((-1, -1))
}

/// Clicks go through the island (on) or reach it (off).
unsafe fn set_through(h: HWND, on: bool) {
    if ST.with_borrow_mut(|s| std::mem::replace(&mut s.through, on)) != on {
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        SetWindowLongW(h, GWL_EXSTYLE, (if on { ex | WS_EX_TRANSPARENT } else { ex & !WS_EX_TRANSPARENT }) as i32);
    }
}

/// The sound goes to the next output in the list (with two of them: to the other one).
fn next_output() {
    let d = winrust_common::audio::devices(false);
    if d.len() > 1 {
        let cur = d.iter().position(|x| x.default).unwrap_or(0);
        winrust_common::audio::set_default(&d[(cur + 1) % d.len()].id);
    }
}

/// The button of the open island at this window point.
unsafe fn button_at(x: i32, y: i32) -> Option<(RECT, Btn)> {
    let (lw, lh, timer) = ST.with_borrow(|s| (s.w, s.h, s.timer_end != 0));
    let (w, hh) = (sc(lw as i32), sc(lh as i32));
    if !has_controls(hh) {
        return None;
    }
    let ear = organic_ear(w, hh, lh);
    let (pad_x, pad_top_skirt, _) = dissolve_pad(lh);
    buttons(w, hh, media().is_some(), timer, DATE_W.get()).into_iter().find(|(r, _)| hit(r, x - ear - pad_x, y - pad_top_skirt))
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp == TIMER => {
            let t = now();
            let fs = fullscreen_app();
            // The pointer is asked for, not waited for: the window takes no mouse messages while clicks go through it.
            let was_open = ST.with_borrow(|s| s.hover || s.pinned);
            let over = if on() && !fs { pointer_in(h, was_open) } else { None };
            let hot = over.filter(|_| was_open).and_then(|(x, y)| button_at(x, y)).map(|(_, b)| b);
            // a pressed button is a drag (a window carried to the top edge) or a click meant for what is under the line
            // (a click on the open island never gets here as one: it is open already)
            let pressed = GetAsyncKeyState(1) < 0 || GetAsyncKeyState(2) < 0;
            let mut pt: POINT = zeroed();
            GetCursorPos(&mut pt);
            let (changed, waiting, open) = ST.with_borrow_mut(|s| {
                if fs {
                    // A game or video has the screen: close interactive hover/pin, and only wipe transient HUD
                    // when the user explicitly disabled fullscreen HUD popups.
                    (s.hover, s.pinned) = (false, false);
                    if crate::opt(Opt::IslandNoFsHud) != 0 {
                        s.hud = None;
                    }
                }
                match over {
                    Some(_) => {
                        s.left = 0;
                        if s.enter == 0 {
                            s.enter = t; // the rest starts
                            s.moved = t;
                        }
                        if s.pt != (pt.x, pt.y) {
                            (s.pt, s.moved) = ((pt.x, pt.y), t);
                        }
                        if pressed && !s.hover && !s.pinned {
                            s.block = true; // that click was for the tab or title bar under the line: not until the pointer has left
                        }
                    }
                    None => {
                        (s.enter, s.block) = (0, false);
                        if s.left == 0 {
                            s.left = t;
                        }
                    }
                }
                let quiet = t.saturating_sub(if over.is_some() { s.moved } else { s.left });
                if s.pinned && !stays_open(over.is_some(), quiet, true) {
                    s.pinned = false;
                }
                let hover = if s.hover {
                    let stays = !s.block && stays_open(over.is_some(), quiet, s.pinned && over.is_some());
                    if !stays && over.is_some() {
                        s.block = true; // closed under a pointer that lies there: not again until it has left
                    }
                    stays
                } else {
                    crate::opt(Opt::IslandNoHover) == 0 && over.is_some() && !s.block && !pressed && t.saturating_sub(s.enter) >= dwell_ms()
                };
                let c = s.hover != hover || s.hot != hot;
                (s.hover, s.hot) = (hover, hot);
                (c, over.is_some() && !hover && !s.block, hover || s.pinned)
            });
            set_through(h, !open);
            if ST.with_borrow(|s| t.saturating_sub(s.last_watch) >= 80) {
                ST.with_borrow_mut(|s| s.last_watch = t);
                watch(t);
            }
            let moving = step(fs) || changed;
            // full frame rate only while the shape moves; the equalizer alone gets 20 fps; at rest ten looks a second
            let (hover, alpha, burst) = ST.with_borrow(|s| (s.hover, s.alpha, t < s.burst));
            let shape_moves = ST.with_borrow(|s| s.vw.abs() > 1.0 || s.vh.abs() > 1.0 || (s.alpha > 0.0 && s.alpha < 1.0 && s.alpha != NUB_ALPHA));
            let ms = if shape_moves || changed {
                FRAME_MS
            } else if waiting || burst {
                FRAME_MS * 2 // the pointer rests on the edge, or the volume is about to change
            } else if moving {
                50 // only the equalizer moves
            } else if hover {
                FRAME_MS * 4 // watching the pointer over the buttons
            } else {
                if ST.with_borrow_mut(|s| {
                    let due = t.saturating_sub(s.last_top) >= 1000;
                    if due {
                        s.last_top = t;
                    }
                    due
                }) {
                    retop(h);
                }
                WATCH_MS
            };
            // the media is read on time whatever moves: the equalizer's 50 ms ticks used to skip the poll for good
            if ST.with_borrow(|s| t.saturating_sub(s.last_poll) >= if s.hover || s.pinned { POLL_MS } else { POLL_REST_MS }) {
                ST.with_borrow_mut(|s| s.last_poll = t);
                poll_media();
            }
            if !on() && alpha == 0.0 {
                KillTimer(h, TIMER); // switched off: nothing runs until update() is called again
            } else {
                SetTimer(h, TIMER, ms, None);
            }
            0
        }
        WM_TIMER if wp == SNIP_TIMER => {
            KillTimer(h, SNIP_TIMER);
            PostMessageW(BAR.load(Relaxed) as HWND, SNIP, 1, 0); // follow the PrtSc capture preference
            0
        }
        WM_MEDIA => {
            ST.with_borrow_mut(|s| s.dirty = true);
            SetTimer(h, TIMER, FRAME_MS, None); // the new track at once
            0
        }
        WM_KEYS => {
            if hud_on() {
                if wp == 1 {
                    // Caps Lock switches after the hook has let the key through. A thread's own picture of the keys is
                    // taken when its queue is made, so a fresh thread reads the new state for certain.
                    let hw = h as isize;
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(40));
                        PostMessageW(hw as HWND, WM_CAPS, (GetKeyState(0x14) & 1) as usize, 0);
                    });
                } else {
                    ST.with_borrow_mut(|s| s.burst = now() + 500);
                    SetTimer(h, TIMER, FRAME_MS * 2, None);
                }
            }
            0
        }
        WM_CAPS => {
            if hud_on() {
                ST.with_borrow_mut(|s| s.flash(G_KEYS, if wp == 1 { t!("Caps Lock включён", "Caps Lock on") } else { t!("Caps Lock выключен", "Caps Lock off") }.to_string(), -1, 1500));
                SetTimer(h, TIMER, FRAME_MS, None);
            }
            0
        }
        WM_DESK_SW => {
            crate::on_desktop_switch();
            if hud_on() && crate::opt(Opt::IslandNoDeskAnim) == 0 {
                let dir: i8 = if wp != 0 { 1 } else { -1 };
                let label = current_desktop().map(|(_, _, n)| n).unwrap_or_default();
                let t = now();
                ST.with_borrow_mut(|s| {
                    s.pending_desk_dir = dir;
                    if !(s.hover || s.pinned) {
                        let name = if !label.is_empty() {
                            label
                        } else {
                            s.desk_flash.as_ref().map(|df| df.name.clone()).unwrap_or_default()
                        };
                        s.desk_flash = Some(DeskFlash { name, dir, started: t, until: t + DESK_HOLD_MS });
                        s.dirty = true;
                    }
                });
                crate::fly::close_if_detached();
                SetTimer(h, TIMER, FRAME_MS, None);
            } else {
                crate::fly::close_if_detached();
            }
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16 & 0xFFFF) as i16 as i32);
            match button_at(x, y) {
                Some((_, Btn::Prev)) => crate::quick::media(0),
                Some((_, Btn::Play)) => crate::quick::media(1),
                Some((_, Btn::Next)) => crate::quick::media(2),
                Some((r, Btn::Seek)) => crate::quick::seek(((x - r.left) as f32 / (r.right - r.left).max(1) as f32).clamp(0.0, 1.0)),
                Some((_, Btn::Mute)) => {
                    toggle_mute();
                    ST.with_borrow_mut(|s| s.vol = None); // its own doing: nothing to announce
                }
                Some((_, Btn::Output)) => next_output(),
                Some((_, Btn::Shot)) => {
                    // out of the picture first: the screen is copied as it is
                    ST.with_borrow_mut(|s| {
                        (s.hover, s.pinned, s.block, s.alpha, s.shown) = (false, false, true, 0.0, false);
                        s.hud = None;
                    });
                    ShowWindow(h, SW_HIDE);
                    SetTimer(h, SNIP_TIMER, 120, None);
                }
                Some((_, Btn::Timer)) => ST.with_borrow_mut(|s| {
                    let t = now();
                    s.timer_end = if s.timer_end == 0 { t + 300_000 } else { (s.timer_end + 300_000).min(t + 7_200_000) };
                }),
                Some((_, Btn::Date)) => {
                    // the island folds away, and the month opens under where it rests (the line or the clock pill)
                    ST.with_borrow_mut(|s| {
                        (s.hover, s.pinned, s.block) = (false, false, true);
                        s.hud = None;
                    });
                    let mut r: RECT = zeroed();
                    GetWindowRect(h, &mut r);
                    crate::fly::toggle_month((r.left + r.right) / 2, top_y() + sc(month_gap()));
                }
                None => {
                    if crate::opt(Opt::IslandClickSpot) == 0 {
                        // Open Quick Settings in the exact same spot as pressing Win+A!
                        ST.with_borrow_mut(|s| {
                            (s.hover, s.pinned, s.block, s.alpha, s.shown) = (false, false, true, 0.0, false);
                            s.hud = None;
                        });
                        set_through(h, true);
                        ShowWindow(h, SW_HIDE);
                        crate::fly::toggle_quick();
                    } else {
                        let (lw, lh) = ST.with_borrow(|s| (s.w, s.h));
                        let (w, hh) = (sc(lw.round() as i32).max(2), sc(lh.round() as i32).max(2));
                        let ear = organic_ear(w, hh, lh);
                        let (pad_x, pad_top_skirt, pad_bot) = dissolve_pad(lh);
                        let mut r: RECT = zeroed();
                        GetWindowRect(h, &mut r);
                        let ix = r.left + ear + pad_x;
                        let iy = r.top + pad_top_skirt;
                        let iw = (r.right - r.left - 2 * (ear + pad_x)).max(24);
                        let ih = (r.bottom - r.top - pad_top_skirt - pad_bot).max(16);
                        let rad_d = island_radius_px(ih);
                        let p = pal();
                        let (bg, line, white, accent) = if crate::mac() { (rgb(6, 6, 8), rgb(46, 46, 50), rgb(255, 255, 255), p.accent) } else { (p.bg, p.line, p.text, p.accent) };
                        let (border_c, border_px) = match crate::opt(Opt::IslandBorder) {
                            1 => (bg, 0.0),
                            2 => (accent, sc(1).max(1) as f32),
                            3 => (mix(bg, white, 0.14), sc(1).max(1) as f32),
                            _ => (line, sc(1).max(1) as f32),
                        };
                        ST.with_borrow_mut(|s| {
                            (s.hover, s.pinned, s.block, s.alpha, s.shown) = (false, false, true, 0.0, false);
                            s.hud = None;
                        });
                        set_through(h, true);
                        ShowWindow(h, SW_HIDE);
                        crate::island_morph::start(ix, iy, iw, ih, rad_d, bg, border_c, border_px, speed());
                    }
                }
            }
            ST.with_borrow_mut(|s| (s.dirty, s.moved) = (true, now())); // a click is the pointer at work, like a move
            SetTimer(h, TIMER, FRAME_MS, None);
            0
        }
        WM_RBUTTONUP => {
            ST.with_borrow_mut(|s| {
                if s.hot == Some(Btn::Timer) && s.timer_end != 0 {
                    s.timer_end = 0; // on the running timer: stop it
                } else {
                    (s.hover, s.pinned, s.block) = (false, false, true); // anywhere else: close
                    s.hud = None;
                }
                s.dirty = true;
            });
            SetTimer(h, TIMER, FRAME_MS, None);
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

/// Wakes the island for a change it should show at once (fullscreen came or went); does nothing while it is off.
pub(crate) unsafe fn wake() {
    let h = ST.with_borrow(|s| s.hwnd);
    if !h.is_null() {
        retop(h);
        SetTimer(h, TIMER, FRAME_MS, None);
    }
}

/// Another app may have put itself in the top band: take the top again (no move, no size, no activation).
unsafe fn retop(h: HWND) {
    if ST.with_borrow(|s| s.shown) {
        SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_mixed_endian_virtual_desktop_guid() {
        let bytes: [u8; 16] = [0x07, 0xE6, 0x82, 0xEC, 0x49, 0x78, 0x58, 0x4F, 0xBB, 0x90, 0x46, 0x6B, 0xC4, 0xEE, 0xA0, 0x37];
        assert_eq!(format_guid(&bytes).as_deref(), Some("{EC82E607-7849-4F58-BB90-466BC4EEA037}"));
        assert_eq!(format_guid(&bytes[..8]), None);
    }

    #[test]
    fn opens_only_when_asked_and_shows_changes_small() {
        for rest in 0..3 {
            assert_eq!(target(true, false, rest, false, false, false), Size::Expanded);
            assert_eq!(target(true, true, rest, true, true, false), Size::Expanded);
            assert_eq!(target(false, true, rest, false, true, false), Size::Hud);
            assert_eq!(target(false, false, rest, true, true, false), Size::Compact); // a running timer shows its countdown
        }
    }

    #[test]
    fn at_rest_it_is_a_line_nothing_or_the_clock() {
        assert_eq!(target(false, false, 0, false, false, false), Size::Nub);
        assert_eq!(target(false, false, 1, false, false, false), Size::Hidden);
        assert_eq!(target(false, false, 2, false, false, false), Size::Compact);
        // the clock gets out of a maximized window's way
        assert_eq!(target(false, false, 2, false, true, false), Size::Nub);
        assert_eq!(target(false, false, 1, false, false, true), Size::Compact); // the stats show even with nothing at rest
        assert_eq!(target(false, false, 1, false, true, true), Size::Hidden); // not on a maximized window's title bar
        assert_eq!(target(false, false, 1, false, true, false), Size::Hidden);
    }

    #[test]
    fn nothing_keeps_it_open_for_good() {
        assert!(stays_open(true, 1000, false)); // the pointer is at work on it
        assert!(!stays_open(true, IDLE_MS, false)); // the pointer was left lying on it
        assert!(stays_open(false, 100, false) && !stays_open(false, GRACE_MS, false)); // the pointer left
        for over in [false, true] {
            assert!(stays_open(over, IDLE_MS, true)); // a click keeps it longer
            assert!(!stays_open(over, PIN_MS, true)); // but not for good
        }
    }

    #[test]
    fn the_line_at_rest_is_tiny() {
        assert!(NUB.0 <= 40.0 && NUB.1 <= 4.0 && NUB_ALPHA <= 0.5);
    }

    #[test]
    fn spring_settles_on_the_target() {
        let (mut x, mut v) = (0.0f32, 0.0f32);
        let mut peak = 0.0f32;
        for _ in 0..120 {
            (x, v) = spring(x, v, 100.0, 1.0 / 60.0);
            peak = peak.max(x);
        }
        assert!((x - 100.0).abs() < 0.5, "x = {x}");
        assert!(peak < 110.0, "overshoots too much: {peak}");
    }

    #[test]
    fn buttons_sit_inside_the_open_island_and_apart() {
        for (size, has_media) in [(EXPANDED, true), (EXPANDED_IDLE, false)] {
            for (timer, date_w) in [(false, 0), (true, 0), (false, sc(140)), (true, sc(400))] {
                let (w, h) = (sc(size.0 as i32), sc(size.1 as i32));
                let b = buttons(w, h, has_media, timer, date_w);
                // the date is a button only without a player, and only once it has been drawn
                assert_eq!(b.len(), if has_media { 8 } else if date_w > 0 { 5 } else { 4 });
                assert!(b.iter().all(|(r, _)| r.left >= 0 && r.right <= w && r.top >= 0 && r.bottom <= h && r.left < r.right));
                for (i, (a, _)) in b.iter().enumerate() {
                    for (c, _) in &b[i + 1..] {
                        assert!(a.right <= c.left || c.right <= a.left || a.bottom <= c.top || c.bottom <= a.top, "{timer} {has_media}");
                    }
                }
            }
        }
    }

    #[test]
    fn desk_chevron_progresses_through_four_stages() {
        let (s0, t0, h0) = desk_chevron_state(0, 580);
        let (s1, t1, h1) = desk_chevron_state(90, 580);
        let (s2, t2, _) = desk_chevron_state(155, 580);
        let (s3, t3, _) = desk_chevron_state(300, 580);
        let (s4, t4, h4) = desk_chevron_state(580, 580);
        assert!(s0 < s1 && s1 < s2 && s2 < s3 && s3 < s4);
        assert_eq!(t0, [0.0, 0.0, 0.0], "starts completely transparent");
        assert_eq!(h0, 0.0, "head fades in from transparent");
        assert!(t1[0] > 0.05 && t1[1] == 0.0 && t1[2] == 0.0, "stage 2 adds first trail");
        assert!(t2[1] > 0.1 && t2[2] == 0.0, "stage 3 adds second trail");
        assert!(t3[0] > 0.3 && t3[1] > 0.3 && t3[2] > 0.1, "stage 4 shows all three trails");
        assert_eq!(t4, [0.0, 0.0, 0.0], "trails fade cleanly to transparent at end");
        assert_eq!(h4, 0.0, "head fades cleanly to transparent at end");
        assert!(h1 > 0.4, "head rises smoothly mid-sweep");
    }

    #[test]
    fn minutes_and_seconds() {
        assert_eq!((mmss(0), mmss(59_999), mmss(600_000), mmss(-5)), ("0:00".into(), "0:59".into(), "10:00".into(), "0:00".into()));
    }
}
