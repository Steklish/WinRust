//! topbar: clock texts, their settings, and the Discord badge.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

const ADVANCED: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const SECONDS: &str = "ShowSecondsInSystemClock";

thread_local! {
    pub(super) static SHOW_SECONDS: Cell<bool> = Cell::new(winrust_common::reg::get_dword(ADVANCED, SECONDS) == Some(1));
    pub(super) static DISCORD: RefCell<Vec<(HWND, u32)>> = const { RefCell::new(Vec::new()) }; // Discord windows with unread messages and how many
    pub(super) static CLOCK_CFG: Cell<(u64, (Option<i32>, Option<bool>))> = const { Cell::new((u64::MAX, (None, None))) };
}

pub(super) unsafe fn clock_texts() -> (String, String) {
    let (off, h24_pref) = clock_prefs();
    let h24 = match opt(Opt::Clock24h) {
        1 => true,
        2 => false,
        _ => h24_pref.unwrap_or(off.is_some()),
    };
    let t = display_now();
    let fmt = opt(Opt::ClockFormat);
    let seconds = if fmt == 2 { true } else if mac() { i18n::style::glass_cfg().seconds } else { SHOW_SECONDS.get() };
    let (tm, dt) = clock_texts_styled(&t, 0x0400, h24, seconds, opt(Opt::ClockDateStyle), opt(Opt::ClockWeekday));
    if fmt == 1 {
        (tm, String::new())
    } else if opt(Opt::ClockLayout) == 1 && !dt.is_empty() {
        let sep = match opt(Opt::ClockSep) {
            1 => " · ",
            2 => " — ",
            3 => " | ",
            _ => "  ",
        };
        (format!("{tm}{sep}{dt}"), String::new())
    } else {
        (tm, dt)
    }
}

pub(super) fn clock_color() -> u32 {
    match opt(Opt::ClockColor) {
        1 => pal().accent,
        2 => pal().dim,
        _ => pal().text,
    }
}

pub(super) fn toggle_seconds() {
    let show = !SHOW_SECONDS.get();
    if winrust_common::reg::set_dword(ADVANCED, SECONDS, u32::from(show)) {
        SHOW_SECONDS.set(show);
        unsafe { repaint_if_changed(BAR.load(Relaxed) as HWND, true) };
    }
}

/// The time and the date as `locale` (an LCID) formats them.
#[cfg(test)]
pub(super) unsafe fn clock_texts_of(locale: u32, seconds: bool) -> (String, String) {
    let mut t: SYSTEMTIME = zeroed();
    GetLocalTime(&mut t);
    clock_texts_for(&t, locale, false, seconds)
}

// Painting and measuring the bars use the same date on every tick, even with seconds on.
thread_local! {
    static CLOCK_DATE: RefCell<Option<((u32, u16, u16, u16, u32, u32), String)>> = const { RefCell::new(None) };
}

pub(super) fn clear_clock_date() { CLOCK_DATE.with_borrow_mut(|last| *last = None); }

/// Time and date of a SYSTEMTIME; `h24` formats the time as HH:mm, whatever the locale's short time looks like.
/// `secs` adds the seconds for either bar style.
#[cfg(test)]
pub(super) unsafe fn clock_texts_for(t: &SYSTEMTIME, locale: u32, h24: bool, secs: bool) -> (String, String) {
    clock_texts_styled(t, locale, h24, secs, 0, 0)
}

pub(super) unsafe fn clock_texts_styled(t: &SYSTEMTIME, locale: u32, h24: bool, secs: bool, date_style: u32, weekday: u32) -> (String, String) {
    let time = if h24 {
        if secs { format!("{:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond) } else { format!("{:02}:{:02}", t.wHour, t.wMinute) }
    } else {
        let mut a = [0u16; 40];
        let n = GetTimeFormatW(locale, if secs { 0 } else { 2 }, t, null(), a.as_mut_ptr(), 40).max(1) as usize - 1; // TIME_NOSECONDS
        String::from_utf16_lossy(&a[..n])
    };
    let date = CLOCK_DATE.with_borrow_mut(|last| {
        let key = (locale, t.wYear, t.wMonth, t.wDay, date_style, weekday);
        if let Some((_, text)) = last.as_ref().filter(|(day, _)| *day == key) {
            return text.clone();
        }
        let mut b = [0u16; 64];
        let fmt_w = match date_style {
            1 => Some(wide("dd.MM.yyyy")),
            2 => Some(wide("d MMM")),
            3 => Some(wide("yyyy-MM-dd")),
            4 => Some(wide("MM/dd")),
            _ => None,
        };
        let m = match &fmt_w {
            Some(f) => GetDateFormatW(locale, 0, t, f.as_ptr(), b.as_mut_ptr(), 64),
            None => GetDateFormatW(locale, 1, t, null(), b.as_mut_ptr(), 64), // DATE_SHORTDATE
        };
        let mut text = if m > 1 { String::from_utf16_lossy(&b[..m as usize - 1]) } else { String::new() };
        if weekday == 1 || weekday == 2 {
            let wf = wide(if weekday == 2 { "dddd" } else { "ddd" });
            let mut wb = [0u16; 32];
            let wm = GetDateFormatW(locale, 0, t, wf.as_ptr(), wb.as_mut_ptr(), 32);
            if wm > 1 {
                let wtxt = String::from_utf16_lossy(&wb[..wm as usize - 1]);
                text = if text.is_empty() { wtxt } else { format!("{wtxt} {text}") };
            }
        }
        *last = Some((key, text.clone()));
        text
    });
    (time, date)
}

#[test]
fn clock_date_follows_the_displayed_day_and_locale() {
    let mut t: SYSTEMTIME = unsafe { zeroed() };
    (t.wYear, t.wMonth, t.wDay) = (2026, 12, 31);
    let before = unsafe { clock_texts_for(&t, 0x0409, true, true) };
    (t.wYear, t.wMonth, t.wDay) = (2027, 1, 1);
    let after = unsafe { clock_texts_for(&t, 0x0409, true, true) };
    assert_ne!(before.1, after.1);
    let localized = unsafe { clock_texts_for(&t, 0x0411, false, false) };
    clear_clock_date();
    assert!(CLOCK_DATE.with_borrow(Option::is_none));
    assert_eq!(localized, unsafe { clock_texts_for(&t, 0x0411, false, false) });
}

#[test]
fn seconds_change_time_without_changing_date() {
    let mut t: SYSTEMTIME = unsafe { zeroed() };
    (t.wYear, t.wMonth, t.wDay) = (2026, 1, 2);
    (t.wHour, t.wMinute, t.wSecond) = (9, 8, 7);
    let short = unsafe { clock_texts_for(&t, 0x0409, true, false) };
    let long = unsafe { clock_texts_for(&t, 0x0409, true, true) };
    assert_eq!(short.0, "09:08");
    assert_eq!(long.0, "09:08:07");
    assert_eq!(short.1, long.1);
}

/// %ProgramData%\WinRust\clock-offset.txt: hours from UTC to show instead of the system time zone ("8" = Beijing
/// time); absent or not a whole number from -12 to 14 = the system's local time. clock-24h.txt: "1" = 24-hour HH:mm,
/// "0" = the locale's format; absent = 24-hour when a fixed offset is set, the locale's format otherwise.
pub(super) fn clock_cfg_file(name: &str) -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(|p| PathBuf::from(p).join("WinRust").join(name))
}

pub(super) fn clock_offset_of(s: &str) -> Option<i32> {
    let s = s.trim();
    let s = s.strip_prefix("UTC").or_else(|| s.strip_prefix("GMT")).unwrap_or(s).trim();
    let n: i32 = s.parse().ok()?;
    (-12..=14).contains(&n).then_some(n)
}

/// (fixed UTC offset in hours, forced 24-hour setting), re-read at most once a second so the files can be edited live.
pub(super) fn clock_prefs() -> (Option<i32>, Option<bool>) {
    let sec = unsafe { GetTickCount64() / 1000 };
    CLOCK_CFG.with(|c| {
        let (at, v) = c.get();
        if at == sec {
            return v;
        }
        let read = |name: &str| clock_cfg_file(name).and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let off = clock_offset_of(&read("clock-offset.txt"));
        let h24 = match read("clock-24h.txt").trim().to_ascii_lowercase().as_str() {
            "" => None,
            "0" | "false" | "no" | "off" => Some(false),
            _ => Some(true),
        };
        let v = (off, h24);
        c.set((sec, v));
        v
    })
}

/// The time the bar shows: the system's local time, or UTC shifted by clock-offset.txt when that file sets one.
pub(crate) unsafe fn display_now() -> SYSTEMTIME {
    let (off, _) = clock_prefs();
    let Some(h) = off else {
        let mut t: SYSTEMTIME = zeroed();
        GetLocalTime(&mut t);
        return t;
    };
    let mut utc: SYSTEMTIME = zeroed();
    GetSystemTime(&mut utc);
    let (mut ft, mut shifted) = (zeroed::<FILETIME>(), zeroed::<SYSTEMTIME>());
    if SystemTimeToFileTime(&utc, &mut ft) == 0 {
        return utc;
    }
    let ticks = ((ft.dwHighDateTime as u64) << 32 | ft.dwLowDateTime as u64) as i64 + h as i64 * 3600 * 10_000_000;
    if ticks < 0 {
        return utc;
    }
    ft.dwLowDateTime = ticks as u32;
    ft.dwHighDateTime = (ticks >> 32) as u32;
    if FileTimeToSystemTime(&ft, &mut shifted) == 0 { utc } else { shifted }
}

pub(super) unsafe fn set_overlay(w: HWND, icon: HICON) {
    if IsWindow(w) == 0 { return; }
    let copy = if icon.is_null() { null_mut() } else { CopyIcon(icon) };
    if !icon.is_null() && copy.is_null() { return; }
    OVERLAYS.with_borrow_mut(|icons| {
        if let Some(i) = icons.iter().position(|&(h, _)| h == w) {
            DestroyIcon(icons.remove(i).1);
        }
        if !copy.is_null() {
            if icons.len() >= 512 { DestroyIcon(icons.remove(0).1); }
            icons.push((w, copy));
        }
    });
    let bar = BAR.load(Relaxed) as HWND;
    if !bar.is_null() { InvalidateRect(bar, null(), 0); }
    second::invalidate();
}

/// Discord's unread counts, from its windows' titles: the overlay badge it sets goes to Explorer's taskbar.
pub(super) unsafe fn refresh_discord() {
    let mut now = Vec::new();
    if opt(Opt::NoDiscordCount) == 0 {
        BTNS.with_borrow(|b| for &w in b.iter().flat_map(|b| &b.wins) {
            let title = win_title(w);
            if title.starts_with('(') && discord::is_discord(&exe_of(w)) {
                if let Some(n) = discord::title_count(&title).filter(|&n| n > 0) { now.push((w, n)); }
            }
        });
    }
    if DISCORD.with_borrow(|d| *d != now) {
        DISCORD.set(now);
        InvalidateRect(BAR.load(Relaxed) as HWND, null(), 0);
        second::invalidate();
    }
}

pub(super) fn discord_for(wins: &[HWND]) -> Option<u32> {
    DISCORD.with_borrow(|d| d.iter().filter(|(w, _)| wins.contains(w)).map(|&(_, n)| n).max())
}

pub(super) fn overlay_for(wins: &[HWND]) -> HICON {
    OVERLAYS.with_borrow(|icons| icons.iter().rev().find(|(w, _)| wins.contains(w)).map_or(null_mut(), |&(_, icon)| icon))
}
