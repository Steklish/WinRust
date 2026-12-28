//! Fuzzy path completion, keyboard folder-structure navigation, typo autocorrection,
//! and WinRust-themed dropdown popup (`RxAddrPop`) for `rust-explorer`'s address bar.
#![allow(unsafe_op_in_unsafe_fn)]

use super::*;
use std::cell::{Cell, RefCell};
use windows_sys::Win32::Graphics::Gdi::*;

const MAX_ROWS: usize = 9;
const ROW_H: i32 = 30;
const FOOT_H: i32 = 24;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MatchKind {
    Exact,
    Prefix,
    Substring,
    Typo,
    Fuzzy,
}

impl MatchKind {
    fn badge(self) -> &'static str {
        match self {
            MatchKind::Exact => "",
            MatchKind::Prefix => "",
            MatchKind::Substring => "match",
            MatchKind::Typo => "typo →",
            MatchKind::Fuzzy => "fuzzy",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct PathSuggestion {
    pub(crate) full_path: String,
    pub(crate) display_name: String,
    pub(crate) kind: MatchKind,
    pub(crate) is_dir: bool,
}

struct PopState {
    hwnd: HWND,
    owner_edit: HWND,
    items: Vec<PathSuggestion>,
    sel: Option<usize>,
    hover: Option<usize>,
    corrected_note: Option<String>,
    cycle_idx: Option<usize>,
}

thread_local! {
    static POP: RefCell<PopState> = const {
        RefCell::new(PopState {
            hwnd: ptr::null_mut(),
            owner_edit: ptr::null_mut(),
            items: Vec::new(),
            sel: None,
            hover: None,
            corrected_note: None,
            cycle_idx: None,
        })
    };
    static VISIBLE: Cell<bool> = const { Cell::new(false) };
    static SUPPRESS_REFRESH: Cell<bool> = const { Cell::new(false) };
}

// ---------- pure path matching & typo correction ----------

/// Expands leading `%VAR%` environment variables (e.g. `%APPDATA%\topbar`).
pub(crate) fn expand_env_prefix(raw: &str) -> String {
    let s = raw.trim().trim_matches('"');
    if let Some(rest) = s.strip_prefix('%') {
        if let Some(end) = rest.find('%') {
            let var = &rest[..end];
            if let Some(val) = env::var_os(var) {
                return format!("{}{}", val.to_string_lossy(), &rest[end + 1..]);
            }
        }
    }
    s.to_string()
}

/// Splits user input into `(parent_dir_with_trailing_sep, leaf_query)`.
pub(crate) fn split_path_input(raw: &str) -> (String, String) {
    let norm = expand_env_prefix(raw).replace('/', "\\");
    if norm.is_empty() {
        return (String::new(), String::new());
    }
    // Bare drive like "C:" -> list C:\
    if norm.len() == 2 && norm.as_bytes()[1] == b':' && norm.as_bytes()[0].is_ascii_alphabetic() {
        return (format!("{norm}\\"), String::new());
    }
    if let Some(pos) = norm.rfind('\\') {
        let base = &norm[..=pos];
        let leaf = &norm[pos + 1..];
        let base = if base.len() == 2 && base.as_bytes()[1] == b':' {
            format!("{base}\\")
        } else {
            base.to_string()
        };
        (base, leaf.to_string())
    } else {
        (String::new(), norm)
    }
}

/// Unicode-safe Damerau-Levenshtein distance (handles adjacent transpositions like `suers` -> `users`).
fn damerau_levenshtein(a: &str, b: &str) -> usize {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    let (n, m) = (ac.len(), bc.len());
    if n == 0 { return m; }
    if m == 0 { return n; }
    let w = m + 1;
    let mut dp = vec![0usize; (n + 1) * w];
    for i in 0..=n { dp[i * w] = i; }
    for j in 0..=m { dp[j] = j; }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(ac[i - 1] != bc[j - 1]);
            let mut best = (dp[(i - 1) * w + j] + 1)
                .min(dp[i * w + (j - 1)] + 1)
                .min(dp[(i - 1) * w + (j - 1)] + cost);
            if i > 1 && j > 1 && ac[i - 1] == bc[j - 2] && ac[i - 2] == bc[j - 1] {
                best = best.min(dp[(i - 2) * w + (j - 2)] + 1);
            }
            dp[i * w + j] = best;
        }
    }
    dp[n * w + m]
}

/// Minimum Damerau-Levenshtein distance between `q` and any non-empty prefix of `target`.
fn prefix_damerau(q: &str, target: &str) -> usize {
    let ac: Vec<char> = q.chars().collect();
    let bc: Vec<char> = target.chars().collect();
    let (n, m) = (ac.len(), bc.len());
    if n == 0 { return 0; }
    if m == 0 { return n; }
    let w = m + 1;
    let mut dp = vec![0usize; (n + 1) * w];
    for i in 0..=n { dp[i * w] = i; }
    for j in 0..=m { dp[j] = j; }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(ac[i - 1] != bc[j - 1]);
            let mut best = (dp[(i - 1) * w + j] + 1)
                .min(dp[i * w + (j - 1)] + 1)
                .min(dp[(i - 1) * w + (j - 1)] + cost);
            if i > 1 && j > 1 && ac[i - 1] == bc[j - 2] && ac[i - 2] == bc[j - 1] {
                best = best.min(dp[(i - 2) * w + (j - 2)] + 1);
            }
            dp[i * w + j] = best;
        }
    }
    (1..=m).map(|j| dp[n * w + j]).min().unwrap_or(n)
}

fn subseq_score(q: &str, target: &str) -> Option<usize> {
    let mut ti = target.char_indices();
    let mut gap = 0usize;
    let mut last = 0usize;
    for qc in q.chars() {
        let mut found = None;
        for (idx, tc) in ti.by_ref() {
            if tc == qc {
                found = Some(idx);
                break;
            }
        }
        let pos = found?;
        gap += pos.saturating_sub(last);
        last = pos + qc.len_utf8();
    }
    Some(gap)
}

fn max_typo_dist(len: usize) -> usize {
    match len {
        0..=2 => 0,
        3..=4 => 1,
        5..=8 => 2,
        _ => 3.min(len / 2),
    }
}

/// Scores how well `name` matches `query`. Lower `(tier, dist, len)` is better.
pub(crate) fn fuzzy_score(query: &str, name: &str) -> Option<(MatchKind, usize, usize)> {
    let ql = query.trim().to_lowercase();
    let nl = name.to_lowercase();
    let qlen = ql.chars().count();
    let nlen = nl.chars().count();
    if ql.is_empty() {
        return Some((MatchKind::Prefix, 0, nlen));
    }
    if nl == ql {
        return Some((MatchKind::Exact, 0, nlen));
    }
    if nl.starts_with(&ql) {
        return Some((MatchKind::Prefix, 0, nlen));
    }
    if let Some(pos) = nl.find(&ql) {
        return Some((MatchKind::Substring, pos, nlen));
    }
    let lim = max_typo_dist(qlen);
    if lim > 0 {
        let d_full = damerau_levenshtein(&ql, &nl);
        let d_pref = if nlen > qlen { prefix_damerau(&ql, &nl) } else { d_full };
        let d = d_full.min(d_pref);
        if d > 0 && d <= lim {
            return Some((MatchKind::Typo, d, nlen));
        }
    }
    if qlen >= 2 {
        if let Some(gap) = subseq_score(&ql, &nl) {
            return Some((MatchKind::Fuzzy, gap, nlen));
        }
    }
    None
}

fn tier_rank(k: MatchKind) -> u8 {
    match k {
        MatchKind::Exact => 0,
        MatchKind::Prefix => 1,
        MatchKind::Substring => 2,
        MatchKind::Typo => 3,
        MatchKind::Fuzzy => 4,
    }
}

fn read_child_dirs(dir: &Path, include_hidden: bool) -> Vec<(String, bool)> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !include_hidden && name.starts_with('.') {
            continue;
        }
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        if is_dir {
            out.push((name, true));
        }
    }
    out
}

/// Resolves a possibly misspelled path segment-by-segment (e.g. `C:\Usres\Steklsh` -> `C:\Users\Steklish`).
/// Returns `(resolved_path, was_corrected)`.
pub(crate) fn resolve_fuzzy_path(raw: &str) -> Option<(PathBuf, bool)> {
    let expanded = expand_env_prefix(raw).replace('/', "\\");
    if expanded.is_empty() {
        return None;
    }
    let direct = PathBuf::from(&expanded);
    if direct.exists() {
        return Some((direct, false));
    }
    // Walk from the drive prefix segment by segment
    let parts: Vec<&str> = expanded.split('\\').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return None;
    }
    let first = parts[0];
    let mut cur = if first.len() == 2 && first.as_bytes()[1] == b':' && first.as_bytes()[0].is_ascii_alphabetic() {
        PathBuf::from(format!("{first}\\"))
    } else {
        return None;
    };
    if !cur.exists() {
        return None;
    }
    let mut corrected = false;
    for seg in &parts[1..] {
        let exact = cur.join(seg);
        if exact.exists() {
            cur = exact;
            continue;
        }
        let children = read_child_dirs(&cur, seg.starts_with('.'));
        let best = children
            .into_iter()
            .filter_map(|(name, _)| {
                let (kind, dist, len) = fuzzy_score(seg, &name)?;
                // Autocorrect only on strong matches (Exact/Prefix/Substring/Typo), not loose subsequence guesses
                (tier_rank(kind) <= 3).then_some((tier_rank(kind), dist, len, name))
            })
            .min_by(|a, b| (a.0, a.1, a.2, a.3.to_lowercase()).cmp(&(b.0, b.1, b.2, b.3.to_lowercase())));
        let Some((_, _, _, matched)) = best else {
            return None;
        };
        if !matched.eq_ignore_ascii_case(seg) {
            corrected = true;
        }
        cur = cur.join(matched);
    }
    Some((cur, corrected))
}

/// Computes fuzzy path suggestions for the current address bar text.
/// Automatically resolves typos in parent segments as well!
pub(crate) fn complete_path(raw: &str, max_items: usize) -> (Vec<PathSuggestion>, Option<String>) {
    let (base_raw, leaf) = split_path_input(raw);
    let mut corrected_note = None;

    let base_dir = if base_raw.is_empty() {
        // Relative to current explorer folder when user types just a folder name like "dowloads"
        let cur = cur_dir();
        if cur.is_dir() { cur } else { PathBuf::from("C:\\") }
    } else {
        let p = PathBuf::from(&base_raw);
        if p.is_dir() {
            p
        } else if let Some((fixed, was)) = resolve_fuzzy_path(&base_raw) {
            if was {
                corrected_note = Some(format!("Corrected base → {}", fixed.display()));
            }
            fixed
        } else {
            return (Vec::new(), None);
        }
    };

    let show_hidden = leaf.starts_with('.') || SHOW_HIDDEN.load(Relaxed);
    let entries = read_child_dirs(&base_dir, show_hidden);
    let mut ranked: Vec<(u8, usize, usize, String, PathSuggestion)> = Vec::new();
    for (name, is_dir) in entries {
        let Some((kind, dist, len)) = fuzzy_score(&leaf, &name) else { continue };
        let joined = base_dir.join(&name);
        let mut full = joined.to_string_lossy().into_owned();
        if is_dir && !full.ends_with('\\') {
            full.push('\\');
        }
        ranked.push((
            tier_rank(kind),
            dist,
            len,
            name.to_lowercase(),
            PathSuggestion { full_path: full, display_name: name, kind, is_dir },
        ));
    }
    ranked.sort_by(|a, b| (a.0, a.1, a.2, &a.3).cmp(&(b.0, b.1, b.2, &b.3)));
    let items: Vec<PathSuggestion> = ranked.into_iter().take(max_items).map(|x| x.4).collect();
    (items, corrected_note)
}

/// Returns the parent directory path with a trailing backslash (e.g. `C:\Users\Steklish\` -> `C:\Users\`).
pub(crate) fn parent_path_str(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches(['\\', '/']);
    let p = Path::new(trimmed);
    let parent = p.parent()?;
    let mut s = parent.to_string_lossy().into_owned();
    if !s.ends_with('\\') {
        s.push('\\');
    }
    Some(s)
}

// ---------- Win32 popup window ----------

pub(crate) fn is_visible() -> bool {
    VISIBLE.get()
}

pub(crate) fn hide() {
    VISIBLE.set(false);
    POP.with_borrow_mut(|st| {
        st.sel = None;
        st.hover = None;
        st.cycle_idx = None;
        if !st.hwnd.is_null() {
            unsafe { ShowWindow(st.hwnd, SW_HIDE) };
        }
    });
}

fn read_edit_text(edit: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(edit).max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        let n = GetWindowTextW(edit, buf.as_mut_ptr(), len as i32 + 1).max(0) as usize;
        String::from_utf16_lossy(&buf[..n])
    }
}

unsafe fn set_edit_text(edit: HWND, s: &str) {
    SUPPRESS_REFRESH.set(true);
    let wide_s = w(s);
    SetWindowTextW(edit, wide_s.as_ptr());
    let len = s.encode_utf16().count() as isize;
    SendMessageW(edit, EM_SETSEL, len as usize, len);
    SUPPRESS_REFRESH.set(false);
}

/// Refreshes suggestions for `edit` (called when user types in address bar).
pub(crate) unsafe fn refresh(edit: HWND, force_open: bool) {
    if SUPPRESS_REFRESH.get() || ui::asking() || desk() {
        if ui::asking() {
            hide();
        }
        return;
    }
    let raw = read_edit_text(edit);
    if !force_open && raw.trim().is_empty() {
        hide();
        return;
    }
    if raw.trim_start().starts_with('?') {
        hide();
        return;
    }
    let (items, note) = complete_path(&raw, MAX_ROWS);
    if items.is_empty() {
        hide();
        return;
    }
    POP.with_borrow_mut(|st| {
        st.owner_edit = edit;
        st.items = items;
        st.sel = None;
        st.hover = None;
        st.corrected_note = note;
        st.cycle_idx = None;
    });
    show_popup(edit);
}

/// Handles `Tab` / `Shift+Tab`: completes/cycles fuzzy suggestions and drills into folders.
pub(crate) unsafe fn handle_tab(edit: HWND, back: bool) {
    if ui::asking() || desk() {
        return;
    }
    if !is_visible() {
        refresh(edit, true);
    }
    let target = POP.with_borrow_mut(|st| {
        if st.items.is_empty() {
            return None;
        }
        let n = st.items.len();
        let next = match st.sel.or(st.cycle_idx) {
            None => if back { n - 1 } else { 0 },
            Some(i) => if back { (i + n - 1) % n } else { (i + 1) % n },
        };
        st.sel = Some(next);
        st.cycle_idx = Some(next);
        Some(st.items[next].full_path.clone())
    });
    if let Some(path) = target {
        set_edit_text(edit, &path);
        // Immediately show subfolders if there's only 1 unambiguous match? Keep selection list visible while cycling!
        let hw = POP.with_borrow(|st| st.hwnd);
        if !hw.is_null() {
            InvalidateRect(hw, ptr::null(), 0);
        }
    }
}

/// Moves selection up (`-1`) or down (`+1`) in the dropdown.
pub(crate) unsafe fn handle_arrow(edit: HWND, delta: isize) -> bool {
    if ui::asking() || desk() {
        return false;
    }
    if !is_visible() {
        refresh(edit, true);
        return is_visible();
    }
    POP.with_borrow_mut(|st| {
        if st.items.is_empty() {
            return;
        }
        let n = st.items.len() as isize;
        let cur = st.sel.map_or(if delta > 0 { -1 } else { n }, |i| i as isize);
        let next = (cur + delta).rem_euclid(n) as usize;
        st.sel = Some(next);
        let hw = st.hwnd;
        if !hw.is_null() {
            InvalidateRect(hw, ptr::null(), 0);
        }
    });
    true
}

/// `→`: when dropdown has a selected folder, drills into it immediately and shows its children!
pub(crate) unsafe fn handle_step_in(edit: HWND) -> bool {
    if !is_visible() {
        return false;
    }
    let path = POP.with_borrow(|st| {
        let i = st.sel?;
        st.items.get(i).map(|it| it.full_path.clone())
    });
    let Some(path) = path else { return false };
    set_edit_text(edit, &path);
    refresh(edit, true);
    true
}

/// Steps up to the parent folder in the address bar and refreshes suggestions for its siblings.
pub(crate) unsafe fn handle_step_up(edit: HWND) -> bool {
    let raw = read_edit_text(edit);
    let Some(parent) = parent_path_str(&raw) else { return false };
    set_edit_text(edit, &parent);
    refresh(edit, true);
    true
}

/// Returns the currently highlighted suggestion path if the dropdown is visible with an active selection.
pub(crate) fn selected_path() -> Option<String> {
    if !is_visible() {
        return None;
    }
    POP.with_borrow(|st| st.sel.and_then(|i| st.items.get(i)).map(|it| it.full_path.clone()))
}

unsafe fn ensure_popup(owner_edit: HWND) -> HWND {
    let existing = POP.with_borrow(|st| st.hwnd);
    if !existing.is_null() {
        return existing;
    }
    let inst = GetModuleHandleW(ptr::null());
    let cls = w("RxAddrPop");
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(pop_proc),
        hInstance: inst,
        hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
        lpszClassName: cls.as_ptr(),
        ..std::mem::zeroed()
    });
    let root = GetAncestor(owner_edit, GA_ROOT);
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        cls.as_ptr(),
        ptr::null(),
        WS_POPUP,
        0, 0, 1, 1,
        root,
        ptr::null_mut(),
        inst,
        ptr::null(),
    );
    POP.with_borrow_mut(|st| st.hwnd = hwnd);
    hwnd
}

unsafe fn show_popup(edit: HWND) {
    let hwnd = ensure_popup(edit);
    if hwnd.is_null() {
        return;
    }
    let tab = GetParent(edit);
    let mut er: RECT = std::mem::zeroed();
    if GetWindowRect(tab, &mut er) == 0 {
        return;
    }
    let mut edr: RECT = std::mem::zeroed();
    GetWindowRect(edit, &mut edr);
    let n = POP.with_borrow(|st| st.items.len());
    let x = edr.left - ui::sc(38);
    let w_px = ((er.right - ui::sc(12)) - x).max(ui::sc(280));
    let h_px = ui::sc(6) + n as i32 * ui::sc(ROW_H) + ui::sc(FOOT_H) + ui::sc(4);
    let y = edr.bottom + ui::sc(9);
    let corner: i32 = ui::explorer_corner_pref();
    let _ = windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(hwnd, 33, &corner as *const _ as _, 4);
    SetWindowPos(hwnd, HWND_TOPMOST, x, y, w_px, h_px, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    VISIBLE.set(true);
    InvalidateRect(hwnd, ptr::null(), 0);
}

unsafe fn paint_popup(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let wdc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut cr);
    let dc = CreateCompatibleDC(wdc);
    let bmp = CreateCompatibleBitmap(wdc, cr.right.max(1), cr.bottom.max(1));
    let old = SelectObject(dc, bmp);

    // Outer border & background following global WinRust palette
    let pal = ui::pal();
    let br_line = CreateSolidBrush(pal.line);
    FillRect(dc, &cr, br_line);
    DeleteObject(br_line);
    let inner = RECT { left: 1, top: 1, right: cr.right - 1, bottom: cr.bottom - 1 };
    let br_bg = CreateSolidBrush(pal.bg);
    FillRect(dc, &inner, br_bg);
    DeleteObject(br_bg);
    crate::prefs::paint_screentone_accent(dc, inner, pal.dim, pal.accent, false, 0.36);

    let f_txt = ui::font(13, 400, ui::ui_face()) as HFONT;
    let f_sm = ui::font(11, 400, ui::ui_face()) as HFONT;
    let f_ic = ui::font(13, 400, winrust_common::style::icon_face()) as HFONT;
    let of = SelectObject(dc, f_txt);
    SetBkMode(dc, TRANSPARENT as i32);

    let (items, sel, hover, note) = POP.with_borrow(|st| (st.items.clone(), st.sel, st.hover, st.corrected_note.clone()));
    let rh = ui::sc(ROW_H);
    let top0 = ui::sc(5);
    for (i, it) in items.iter().enumerate() {
        let ry = top0 + i as i32 * rh;
        let row = RECT { left: ui::sc(6), top: ry, right: cr.right - ui::sc(6), bottom: ry + rh - ui::sc(2) };
        let active = sel == Some(i) || hover == Some(i);
        if active {
            let bg = ui::mix(pal.bg, pal.accent, if sel == Some(i) { 0.24 } else { 0.14 });
            let br = CreateSolidBrush(bg);
            FillRect(dc, &row, br);
            DeleteObject(br);
            let bar = RECT { left: row.left, top: row.top + ui::sc(5), right: row.left + ui::sc(3), bottom: row.bottom - ui::sc(5) };
            let bb = CreateSolidBrush(pal.accent);
            FillRect(dc, &bar, bb);
            DeleteObject(bb);
        }
        SelectObject(dc, f_ic);
        SetTextColor(dc, if active || it.is_dir { pal.accent } else { pal.dim });
        let mut ir = RECT { left: row.left + ui::sc(8), top: row.top, right: row.left + ui::sc(28), bottom: row.bottom };
        DrawTextW(dc, w(if it.is_dir { "\u{E8B7}" } else { "\u{E8A5}" }).as_ptr(), -1, &mut ir, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(dc, f_txt);
        SetTextColor(dc, if active { pal.text } else { ui::mix(pal.text, pal.dim, 0.18) });
        let mut tr = RECT { left: row.left + ui::sc(32), top: row.top, right: row.right - ui::sc(64), bottom: row.bottom };
        DrawTextW(dc, w(&it.display_name).as_ptr(), -1, &mut tr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
        let badge = it.kind.badge();
        if !badge.is_empty() {
            SelectObject(dc, f_sm);
            SetTextColor(dc, if it.kind == MatchKind::Typo { pal.accent } else { pal.dim });
            let mut br = RECT { left: row.right - ui::sc(62), top: row.top, right: row.right - ui::sc(8), bottom: row.bottom };
            DrawTextW(dc, w(badge).as_ptr(), -1, &mut br, DT_RIGHT | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        }
    }

    let fy = cr.bottom - ui::sc(FOOT_H);
    let sep = RECT { left: ui::sc(8), top: fy, right: cr.right - ui::sc(8), bottom: fy + 1 };
    let sb = CreateSolidBrush(pal.line);
    FillRect(dc, &sep, sb);
    DeleteObject(sb);
    SelectObject(dc, f_sm);
    SetTextColor(dc, if note.is_some() { pal.accent } else { pal.dim });
    let foot = note.as_deref().unwrap_or("Tab complete · ↑↓ pick · → enter · Alt+← up · ↵ open");
    let mut fr = RECT { left: ui::sc(12), top: fy + 1, right: cr.right - ui::sc(12), bottom: cr.bottom };
    DrawTextW(dc, w(foot).as_ptr(), -1, &mut fr, DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);

    BitBlt(wdc, 0, 0, cr.right, cr.bottom, dc, 0, 0, SRCCOPY);
    SelectObject(dc, of);
    for f in [f_txt, f_sm, f_ic] { DeleteObject(f); }
    SelectObject(dc, old);
    DeleteObject(bmp);
    DeleteDC(dc);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn pop_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let y = ((lp >> 16) & 0xFFFF) as i16 as i32;
    let row_at = |yy: i32| -> Option<usize> {
        let top0 = ui::sc(5);
        let rh = ui::sc(ROW_H).max(1);
        if yy < top0 { return None; }
        let idx = ((yy - top0) / rh) as usize;
        POP.with_borrow(|st| (idx < st.items.len()).then_some(idx))
    };
    match msg {
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_ERASEBKGND => 1,
        WM_PAINT => { paint_popup(hwnd); 0 }
        WM_MOUSEMOVE => {
            let h = row_at(y);
            if POP.with_borrow_mut(|st| std::mem::replace(&mut st.hover, h) != h) {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            if let Some(i) = row_at(y) {
                let picked = POP.with_borrow(|st| (st.owner_edit, st.items.get(i).map(|it| it.full_path.clone())));
                if let (edit, Some(path)) = picked {
                    set_edit_text(edit, &path);
                    hide();
                    let root = GetAncestor(edit, GA_ROOT);
                    PostMessageW(root, WM_GO, 13, 0);
                }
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
    fn splits_windows_and_forward_slash_paths() {
        assert_eq!(split_path_input(r"C:\Users\Stek"), (r"C:\Users\".into(), "Stek".into()));
        assert_eq!(split_path_input(r"C:/Users/"), (r"C:\Users\".into(), "".into()));
        assert_eq!(split_path_input("C:"), (r"C:\".into(), "".into()));
    }

    #[test]
    fn fuzzy_scores_prefix_typo_and_subsequence() {
        assert_eq!(fuzzy_score("users", "Users").unwrap().0, MatchKind::Exact);
        assert_eq!(fuzzy_score("usr", "Users").unwrap().0, MatchKind::Typo);
        assert_eq!(fuzzy_score("stek", "Steklish").unwrap().0, MatchKind::Prefix);
        assert_eq!(fuzzy_score("steklsh", "Steklish").unwrap().0, MatchKind::Typo);
        assert_eq!(fuzzy_score("dowloads", "Downloads").unwrap().0, MatchKind::Typo);
        assert_eq!(fuzzy_score("dtp", "Desktop").unwrap().0, MatchKind::Fuzzy);
    }

    #[test]
    fn parent_path_steps_up_cleanly() {
        assert_eq!(parent_path_str(r"C:\Users\Steklish\").as_deref(), Some(r"C:\Users\"));
        assert_eq!(parent_path_str(r"C:\Users").as_deref(), Some(r"C:\"));
    }
}
