//! Installed apps as Windows' own Start lists them: the shell's Apps folder. Store (MSIX) apps such as the new Outlook,
//! Settings, Calculator or Terminal have no Start Menu shortcut and their program sits in the protected WindowsApps folder
//! under a name of its own (Outlook is `olk.exe`), so a file name search never finds them: they are found here, by their
//! display name, and started by their app id.
//!
//! The matching and merging below is plain Rust and tests on any host; reading the Apps folder and starting an app need
//! the `apps` feature (COM through the `windows` crate).

/// How a search row names an Apps folder item: `shell:AppsFolder\<app id>`, the address Windows itself uses.
pub const ROW_PREFIX: &str = r"shell:AppsFolder\";

const START_MENU: &str = r"\start menu\programs\";
const START_MENU_STARTUP: &str = r"\start menu\programs\startup\";

/// One installed app: a Start Menu shortcut or an entry of the Apps folder.
#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub name: String,
    /// The search row that opens it: the shortcut's path, or `shell:AppsFolder\<app id>`.
    pub row: String,
    lower: String,
    initials: String,
}

impl App {
    fn with_row(name: String, row: String) -> Self {
        let lower = name.to_lowercase();
        let initials = initials(&lower);
        Self { name, row, lower, initials }
    }

    /// An Apps folder entry, by its display name and app id.
    pub fn new(name: impl Into<String>, id: impl AsRef<str>) -> Self {
        Self::with_row(name.into(), format!("{ROW_PREFIX}{}", id.as_ref()))
    }

    /// A Start Menu shortcut: its name is the file's.
    pub fn shortcut(path: impl Into<String>) -> Self {
        let path = path.into();
        let file = path.rsplit('\\').next().unwrap_or(&path);
        let name = file.get(..file.len().saturating_sub(4)).unwrap_or(file).to_string();
        Self::with_row(name, path)
    }
}

/// The first letter of every word: "visual studio code" -> "vsc".
pub fn initials(lower: &str) -> String {
    lower.split(|c: char| !c.is_alphanumeric()).filter_map(|w| w.chars().next()).collect()
}

/// The app id of a search row made by [`App::row`]; None for a file path or any other row.
pub fn id_of(row: &str) -> Option<&str> {
    let head = row.get(..ROW_PREFIX.len())?;
    head.eq_ignore_ascii_case(ROW_PREFIX).then(|| &row[ROW_PREFIX.len()..]).filter(|id| !id.is_empty())
}

/// An Apps folder id that is an app (a package's `Family!App`, a program path, a Windows component), not a document,
/// manual or web link the folder also lists.
pub fn is_app_id(id: &str) -> bool {
    id.contains('!') || id.as_bytes().last_chunk::<4>().is_some_and(|t| t.eq_ignore_ascii_case(b".exe")) || id.starts_with("Microsoft.Windows.")
}

/// A shortcut in a Start Menu programs folder (not one in its Startup folder): how desktop apps are found by file name.
pub fn is_start_menu_app(path: &str) -> bool {
    let l = path.to_lowercase();
    l.ends_with(".lnk") && l.contains(START_MENU) && !l.contains(START_MENU_STARTUP)
}

/// True for a `steam://rungameid/<appid>` launch row.
pub fn is_steam_game_url(row: &str) -> bool {
    steam_appid_of(row).is_some()
}

/// Extracts `<appid>` from `steam://rungameid/<appid>`.
pub fn steam_appid_of(row: &str) -> Option<&str> {
    let lower = row.trim();
    let rest = if lower.len() >= 18 && lower[..18].eq_ignore_ascii_case("steam://rungameid/") {
        &lower[18..]
    } else {
        return None;
    };
    let id = rest.split(['/', '?', '&', ' ']).next().unwrap_or("");
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

/// Extracts the `URL=` target from a Windows `.url` Internet Shortcut file.
pub fn parse_url_shortcut_target(text: &str) -> Option<String> {
    for line in text.lines() {
        let l = line.trim().strip_prefix('\u{feff}').unwrap_or(line.trim());
        if l.len() >= 4 && l[..4].eq_ignore_ascii_case("URL=") {
            let val = l[4..].trim();
            if !val.is_empty() {
                return Some(val.to_string());
            }
        }
    }
    None
}

/// Extracts all quoted string tokens from Valve VDF/ACF text, unescaping `\\` and `\"`.
fn vdf_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::<String>::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '"' {
            let mut s = String::new();
            while let Some(ch) = chars.next() {
                if ch == '\\' {
                    if let Some(esc) = chars.next() {
                        s.push(esc);
                    }
                } else if ch == '"' {
                    break;
                } else {
                    s.push(ch);
                }
            }
            tokens.push(s);
        }
    }
    tokens
}

/// Extracts all library folder paths from Steam's `libraryfolders.vdf`.
pub fn parse_steam_libraries(vdf: &str) -> Vec<String> {
    let mut out = Vec::new();
    let tokens = vdf_tokens(vdf);
    for i in 0..tokens.len().saturating_sub(1) {
        if tokens[i].eq_ignore_ascii_case("path") {
            let path = tokens[i + 1].trim().to_string();
            if !path.is_empty() && !out.iter().any(|p: &String| p.eq_ignore_ascii_case(&path)) {
                out.push(path);
            }
        }
    }
    out
}

/// Extracts `(appid, name)` from a Steam `appmanifest_<id>.acf`, skipping runtimes & redistributables.
pub fn parse_steam_manifest(acf: &str) -> Option<(String, String)> {
    let mut appid: Option<String> = None;
    let mut name: Option<String> = None;
    let tokens = vdf_tokens(acf);
    for i in 0..tokens.len().saturating_sub(1) {
        let key = &tokens[i];
        let val = tokens[i + 1].trim();
        if key.eq_ignore_ascii_case("appid") && appid.is_none() && !val.is_empty() && val.bytes().all(|b| b.is_ascii_digit()) {
            appid = Some(val.to_string());
        } else if key.eq_ignore_ascii_case("name") && name.is_none() && !val.is_empty() {
            name = Some(val.to_string());
        }
        if appid.is_some() && name.is_some() {
            break;
        }
    }
    let (id, n) = (appid?, name?);
    let low = n.to_lowercase();
    if low.contains("redistributable")
        || low.starts_with("proton ")
        || low == "proton"
        || low.starts_with("steam linux runtime")
        || low.starts_with("steamworks common")
    {
        return None;
    }
    Some((id, n))
}

/// Steam's install folder from registry (`HKCU\Software\Valve\Steam\SteamPath`) or standard location.
pub fn steam_dir() -> Option<std::path::PathBuf> {
    if let Some(p) = crate::reg::get_text(r"HKCU\Software\Valve\Steam", "SteamPath") {
        let path = std::path::PathBuf::from(p.replace('/', "\\"));
        if path.is_dir() {
            return Some(path);
        }
    }
    let fallback = std::path::PathBuf::from(r"C:\Program Files (x86)\Steam");
    fallback.is_dir().then_some(fallback)
}

/// Path to `steam.exe`, if installed (used as icon fallback for `steam://` rows without a `.url` file).
pub fn steam_exe() -> Option<std::path::PathBuf> {
    steam_dir().map(|d| d.join("steam.exe")).filter(|p| p.is_file())
}

/// Scans Start Menu `Steam\*.url` shortcuts and every Steam library's `steamapps\appmanifest_*.acf`
/// across all drives (including exFAT drives like `D:\SteamLibrary` that the NTFS indexer skips).
pub fn steam_games() -> Vec<App> {
    use std::collections::{HashMap, HashSet};
    let mut url_by_appid = HashMap::<String, (String, String)>::new(); // appid -> (name, .url path)
    for var in ["APPDATA", "ProgramData"] {
        let Some(base) = std::env::var_os(var) else { continue };
        let dir = std::path::PathBuf::from(base).join(r"Microsoft\Windows\Start Menu\Programs\Steam");
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if !p.extension().is_some_and(|x| x.eq_ignore_ascii_case("url")) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else { continue };
            let Some(url) = parse_url_shortcut_target(&text) else { continue };
            let Some(id) = steam_appid_of(&url) else { continue };
            let name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
            url_by_appid.entry(id.to_string()).or_insert((name, p.to_string_lossy().into_owned()));
        }
    }

    let mut libs = Vec::<std::path::PathBuf>::new();
    let mut push_lib = |p: std::path::PathBuf| {
        if p.is_dir() && !libs.iter().any(|x| x.to_string_lossy().eq_ignore_ascii_case(&p.to_string_lossy())) {
            libs.push(p);
        }
    };
    if let Some(root) = steam_dir() {
        let vdf = root.join("steamapps").join("libraryfolders.vdf");
        if let Ok(text) = std::fs::read_to_string(&vdf) {
            for lib in parse_steam_libraries(&text) {
                push_lib(std::path::PathBuf::from(lib));
            }
        }
        push_lib(root);
    }
    // Also discover any standalone X:\SteamLibrary folders (covers exFAT/portable libraries).
    for ch in crate::search::drive_letters() {
        push_lib(std::path::PathBuf::from(format!(r"{ch}:\SteamLibrary")));
    }

    let mut out = Vec::<App>::new();
    let mut seen = HashSet::<String>::new();
    // Prefer Start Menu .url entries first because they carry each game's real .ico icon.
    for (_, (name, url_path)) in &url_by_appid {
        let low = name.to_lowercase();
        if seen.insert(low) {
            out.push(App {
                lower: name.to_lowercase(),
                initials: initials(&name.to_lowercase()),
                name: name.clone(),
                row: url_path.clone(),
            });
        }
    }
    for lib in libs {
        let steamapps = lib.join("steamapps");
        for e in std::fs::read_dir(steamapps).into_iter().flatten().flatten() {
            let p = e.path();
            let fname = p.file_name().unwrap_or_default().to_string_lossy();
            if !(fname.len() > 16
                && fname[..12].eq_ignore_ascii_case("appmanifest_")
                && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("acf")))
            {
                continue;
            }
            let Ok(acf) = std::fs::read_to_string(&p) else { continue };
            let Some((appid, name)) = parse_steam_manifest(&acf) else { continue };
            let low = name.to_lowercase();
            if seen.insert(low.clone()) {
                out.push(App {
                    lower: low.clone(),
                    initials: initials(&low),
                    name,
                    row: format!("steam://rungameid/{appid}"),
                });
            }
        }
    }
    out
}

/// This account's Start Menu programs folders, lower case and ending in `\`: the all-users one (ProgramData) and the
/// user's own (APPDATA), the two Start itself lists. Empty when neither variable is set.
pub fn own_start_menus() -> Vec<String> {
    ["ProgramData", "APPDATA"]
        .iter()
        .filter_map(|v| std::env::var(v).ok().filter(|b| !b.is_empty()))
        .map(|b| format!(r"{}\microsoft\windows\start menu\programs\", b.trim_end_matches('\\').to_lowercase()))
        .collect()
}

/// [`is_start_menu_app`] in one of `menus` ([`own_start_menus`]): the file search also finds the Start Menus of every
/// other account on the PC (other people, service accounts), which are not this user's apps. Any Start Menu counts when
/// `menus` is empty.
fn is_own_start_menu_app(path: &str, menus: &[String]) -> bool {
    is_start_menu_app(path) && (menus.is_empty() || menus.iter().any(|m| path.to_lowercase().starts_with(m.as_str())))
}

/// How well a name matches the query, both lower-case: 0 the name starts with it, 1 a word does, 2 the word initials do
/// ("vsc" = Visual Studio Code), 3 it is somewhere inside; None = no match. `q_chars` is `q.chars().count()`.
pub fn score_pre(lower: &str, initials: &str, q: &str, q_chars: usize) -> Option<u8> {
    if q.is_empty() {
        return None;
    }
    if lower.starts_with(q) {
        Some(0)
    } else if lower.split(|c: char| !c.is_alphanumeric()).any(|w| !w.is_empty() && w.starts_with(q)) {
        Some(1)
    } else if q_chars >= 2 && initials.starts_with(q) {
        Some(2)
    } else if lower.contains(q) {
        Some(3)
    } else {
        None
    }
}

/// The level a [`score_pre`] score ranks at once launches count: the name starting with the query (0) and a later word
/// doing so (1) are one level, so "ch" puts Google Chrome, started every day, above Character Map, never started; the
/// order within it is launches first, then the score. The same holds for the scores of a query typed in the other
/// keyboard layout (Start adds 4 to them).
pub fn rank_level(score: u8) -> u8 {
    match score {
        0 | 1 => 0,
        4 | 5 => 4,
        s => s,
    }
}

/// [`score_pre`] for the whole query; a query of several words that does not match as a whole still matches (as 3) when
/// every word does on its own ("code visual").
fn score_query(lower: &str, initials: &str, terms: &[&str]) -> Option<u8> {
    let q = terms.join(" ");
    score_pre(lower, initials, &q, q.chars().count())
        .or_else(|| (terms.len() > 1 && terms.iter().all(|t| score_pre(lower, initials, t, t.chars().count()).is_some())).then_some(3))
}

/// The most Apps folder rows one query adds: one typed letter must not push every file off the card.
pub const MAX_APP_ROWS: usize = 8;

/// Joins the Start Menu shortcuts and the Apps folder entries into one list of apps: an Apps folder entry with the name
/// of a shortcut is left out (the shortcut stays: it can be shown in its folder and run as administrator), and so is
/// anything that is no app (documents, web links) or an uninstaller.
pub fn join(shortcuts: impl IntoIterator<Item = String>, folder: impl IntoIterator<Item = (String, String)>) -> Vec<App> {
    let mut v: Vec<App> = shortcuts.into_iter().filter(|p| is_start_menu_app(p)).map(App::shortcut).collect();
    let mut names: std::collections::HashSet<String> = v.iter().map(|a| a.lower.clone()).collect();
    for (name, id) in folder {
        if is_app_id(&id) && names.insert(name.to_lowercase()) {
            v.push(App::new(name, id));
        }
    }
    v.retain(|a| !a.lower.contains("uninstall"));
    v
}

/// The app rows for query `q`, best first: the Start Menu shortcuts in `found` (they are taken out of it) together with the
/// apps in `apps` that match by name, initials included ("vsc", "vs code"), which the file name search misses. An app
/// whose row or name a shortcut in `found` already has is left out, and so is a second shortcut of the same name (the
/// all-users and the user's Start Menu can both have one). Shortcuts in other accounts' Start Menus stay in `found` as
/// plain files. Order: match quality, then shorter names.
pub fn app_rows(found: &mut Vec<String>, apps: &[App], q: &str) -> Vec<String> {
    app_rows_in(found, apps, q, &own_start_menus(), |_| 0)
}

/// [`app_rows`] with the apps launched more often first among equally good matches ([`rank_level`]), as Start orders
/// them: `uses` gives the launches of an app by its lower-case name (`usage::count`). A weaker match still comes after:
/// an app found only by its initials or by letters inside a word stays below any whose word starts with the query.
pub fn app_rows_by(found: &mut Vec<String>, apps: &[App], q: &str, uses: impl Fn(&str) -> u32) -> Vec<String> {
    app_rows_in(found, apps, q, &own_start_menus(), uses)
}

fn app_rows_in(found: &mut Vec<String>, apps: &[App], q: &str, menus: &[String], uses: impl Fn(&str) -> u32) -> Vec<String> {
    use std::cmp::Reverse;
    let lower_q = q.to_lowercase();
    let terms: Vec<&str> = lower_q.split_whitespace().collect();
    if terms.is_empty() {
        return vec![];
    }
    let mut rows: Vec<(u8, Reverse<u32>, u8, usize, String, String)> = vec![]; // (level, launches, score, name length, lower name, row)
    let mut i = 0;
    while i < found.len() {
        if !is_own_start_menu_app(&found[i], menus) {
            i += 1;
            continue;
        }
        let p = found.remove(i);
        let file = p.rsplit('\\').next().unwrap_or(&p);
        let stem = file.get(..file.len().saturating_sub(4)).unwrap_or(file).to_lowercase();
        let s = score_query(&stem, &initials(&stem), &terms).unwrap_or(3); // the service matched it: at least "inside"
        rows.push((rank_level(s), Reverse(uses(&stem)), s, stem.chars().count(), stem, p));
    }
    let mut extra: Vec<(u8, Reverse<u32>, u8, usize, String, String)> = apps
        .iter()
        .filter(|a| !rows.iter().any(|r| r.4 == a.lower || r.5.eq_ignore_ascii_case(&a.row)))
        .filter_map(|a| {
            let s = score_query(&a.lower, &a.initials, &terms)?;
            Some((rank_level(s), Reverse(uses(&a.lower)), s, a.lower.chars().count(), a.lower.clone(), a.row.clone()))
        })
        .collect();
    extra.sort();
    extra.dedup_by(|a, b| a.4 == b.4); // one row per name: the Apps folder can list a name twice
    extra.truncate(MAX_APP_ROWS);
    rows.extend(extra);
    rows.sort();
    rows.dedup_by(|a, b| a.4 == b.4); // same name: same score and launches, so next to each other after the sort
    rows.into_iter().map(|r| r.5).collect()
}

/// The name a launch of search row `row` is counted under (lower case), as Start counts it: a shortcut's file name, an
/// Apps folder entry's display name (`name` looks it up). None for a row that is no app.
pub fn usage_name(row: &str, name: impl FnOnce(&str) -> Option<String>) -> Option<String> {
    if id_of(row).is_some() || is_steam_game_url(row) {
        return name(row).map(|n| n.to_lowercase());
    }
    if row.to_ascii_lowercase().ends_with(".url") && row.to_lowercase().contains(START_MENU) {
        let file = row.rsplit('\\').next().unwrap_or(row);
        return Some(file.get(..file.len().saturating_sub(4)).unwrap_or(file).to_lowercase());
    }
    is_start_menu_app(row).then(|| {
        let file = row.rsplit('\\').next().unwrap_or(row);
        file.get(..file.len().saturating_sub(4)).unwrap_or(file).to_lowercase()
    })
}

#[cfg(feature = "apps")]
pub use shell::*;

#[cfg(feature = "apps")]
mod shell {
    use super::App;
    use std::sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}};
    use std::time::{Duration, Instant};
    use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};
    use windows::Win32::UI::Shell::{
        ACTIVATEOPTIONS, ApplicationActivationManager, BHID_EnumItems, FOLDERID_AppsFolder, IApplicationActivationManager, IEnumShellItems, IShellItem,
        KF_FLAG_DEFAULT, SHGetKnownFolderItem, SIGDN, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING,
    };
    use windows::core::PCWSTR;

    // Shell objects belong to the thread that made them; the apartment is left on every return.
    struct Apartment(bool);
    impl Apartment {
        fn new() -> Self {
            Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() })
        }
    }
    impl Drop for Apartment {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    /// (display name, app id) of everything in the shell's Apps folder (what the Windows Start menu lists).
    pub fn apps_folder() -> Vec<(String, String)> {
        let mut out = vec![];
        unsafe {
            let _com = Apartment::new();
            let Ok(folder) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None) else { return out };
            let Ok(en) = folder.BindToHandler::<_, IEnumShellItems>(None, &BHID_EnumItems) else { return out };
            loop {
                let mut items = [None];
                let mut got = 0u32;
                if en.Next(&mut items, Some(&mut got)).is_err() || got == 0 {
                    break;
                }
                let Some(it) = items[0].take() else { break };
                let name = |k: SIGDN| {
                    it.GetDisplayName(k).ok().map(|p| {
                        let s = p.to_string().unwrap_or_default();
                        CoTaskMemFree(Some(p.0 as *const _));
                        s
                    })
                };
                if let (Some(n), Some(id)) = (name(SIGDN_NORMALDISPLAY), name(SIGDN_PARENTRELATIVEPARSING)) {
                    out.push((n, id));
                }
            }
        }
        out
    }

    /// Starts a Store app by its app id through the activation manager. This works without Explorer as the shell, where
    /// `shell:AppsFolder\<id>` handed to ShellExecute fails with "class not registered". false = it did not start.
    pub fn activate(aumid: &str) -> bool {
        let id: Vec<u16> = aumid.encode_utf16().chain([0]).collect();
        unsafe {
            let _com = Apartment::new();
            CoCreateInstance::<_, IApplicationActivationManager>(&ApplicationActivationManager, None, CLSCTX_ALL)
                .and_then(|m| m.ActivateApplication(PCWSTR(id.as_ptr()), PCWSTR::null(), ACTIVATEOPTIONS(0)))
                .is_ok()
        }
    }

    /// The program file the Apps folder id of a desktop app names: the id is that path, often below a known folder
    /// ("{6D809377-6AF0-444B-8957-A3773F02200E}\VideoLAN\VLC\vlc.exe" is in Program Files). None for Store apps.
    pub fn program_path(id: &str) -> Option<String> {
        use windows::Win32::System::Com::CLSIDFromString;
        use windows::Win32::UI::Shell::SHGetKnownFolderPath;
        if id.get(1..3) == Some(r":\") {
            return Some(id.to_string());
        }
        let (guid, rest) = id.strip_prefix('{')?.split_once(r"}\")?;
        let g: Vec<u16> = format!("{{{guid}}}").encode_utf16().chain([0]).collect();
        unsafe {
            let folder = CLSIDFromString(PCWSTR(g.as_ptr())).ok()?;
            let p = SHGetKnownFolderPath(&folder, KF_FLAG_DEFAULT, None).ok()?;
            let base = p.to_string().ok();
            CoTaskMemFree(Some(p.0 as *const _));
            Some(format!(r"{}\{rest}", base?))
        }
    }

    /// The .lnk files of the Start Menu programs folders, the machine's and the user's.
    fn start_menu_shortcuts() -> Vec<String> {
        fn walk(dir: &std::path::Path, depth: u8, out: &mut Vec<String>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let p = e.path();
                if depth < 4 && e.file_type().is_ok_and(|t| t.is_dir()) {
                    walk(&p, depth + 1, out);
                } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) {
                    out.push(p.to_string_lossy().into_owned());
                }
            }
        }
        let mut out = vec![];
        for var in ["ProgramData", "APPDATA"] {
            if let Some(b) = std::env::var_os(var) {
                walk(&std::path::PathBuf::from(b).join(r"Microsoft\Windows\Start Menu\Programs"), 0, &mut out);
            }
        }
        out
    }

    /// The apps worth searching for: the Start Menu shortcuts, the Apps folder (Store apps),
    /// and installed Steam games across every library (including non-NTFS drives).
    pub fn load() -> Vec<App> {
        let mut v = super::join(start_menu_shortcuts(), apps_folder());
        let mut seen: std::collections::HashSet<String> = v.iter().map(|a| a.lower.clone()).collect();
        for g in super::steam_games() {
            if seen.insert(g.lower.clone()) {
                v.push(g);
            }
        }
        v
    }

    static CACHE: Mutex<Option<(Instant, Arc<Vec<App>>)>> = Mutex::new(None);
    static LOADING: AtomicBool = AtomicBool::new(false);

    fn store(apps: Vec<App>) -> Arc<Vec<App>> {
        let apps = Arc::new(apps);
        *CACHE.lock().unwrap() = Some((Instant::now(), apps.clone()));
        apps
    }

    /// The apps read last, reading them now (a few hundred ms, so never on a window thread) when nothing was read yet.
    pub fn catalog() -> Arc<Vec<App>> {
        if let Some((_, apps)) = CACHE.lock().unwrap().as_ref() {
            return apps.clone();
        }
        store(load())
    }

    /// Reads the apps again on a thread of its own when the last read is older than `age` (apps get installed and
    /// removed while the program runs). Returns at once.
    pub fn refresh_if_older(age: Duration) {
        let stale = CACHE.lock().unwrap().as_ref().is_none_or(|(at, _)| at.elapsed() >= age);
        if !stale || LOADING.swap(true, Ordering::AcqRel) {
            return;
        }
        let spawned = std::thread::Builder::new().spawn(|| {
            store(load());
            LOADING.store(false, Ordering::Release);
        });
        if spawned.is_err() {
            LOADING.store(false, Ordering::Release);
        }
    }

    /// The display name of the app search row `row`, from the apps read last.
    pub fn name_of(row: &str) -> Option<String> {
        CACHE.lock().unwrap().as_ref()?.1.iter().find(|a| a.row.eq_ignore_ascii_case(row)).map(|a| a.name.clone())
    }
}

/// Unicode-safe Damerau-Levenshtein edit distance (handles adjacent transpositions like "chorme" -> "chrome").
pub fn damerau_levenshtein(a: &str, b: &str) -> usize {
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

/// Unicode-safe minimum Damerau-Levenshtein edit distance between `q` and any non-empty prefix of `target`.
/// Lets partial typos like "telw" match "telegram" (distance 1 to prefix "tele").
pub fn prefix_damerau_levenshtein(q: &str, target: &str) -> usize {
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

/// Maximum allowed edit distance for a query of `len` characters.
#[inline]
pub fn max_typo_dist(len: usize) -> usize {
    match len {
        0..=1 => 0,
        2..=4 => 1,
        5..=8 => 2,
        _ => 3.min(len / 2),
    }
}

/// Maximum allowed edit distance for **prefix** fuzzy matching (stricter at length 2 to avoid noise).
#[inline]
fn max_prefix_typo_dist(len: usize) -> usize {
    match len {
        0..=2 => 0,
        3..=4 => 1,
        5..=8 => 2,
        _ => 3.min(len / 2),
    }
}

/// Returns the best matching app typo correction `(display_name, matched_word, edit_distance)`.
/// Checks full app name, individual words, and word prefixes (e.g. "telw" -> "telegram" via "tele");
/// ignores exact matches (`dist == 0`).
pub fn best_typo_suggestion<'a>(
    q: &str,
    candidates: impl IntoIterator<Item = (&'a str, &'a str, u32)>,
) -> Option<(&'a str, String, usize)> {
    let ql = q.trim().to_lowercase();
    let qlen = ql.chars().count();
    let limit = max_typo_dist(qlen);
    let prefix_limit = max_prefix_typo_dist(qlen);
    if limit == 0 {
        return None;
    }
    let qfirst = ql.chars().next();
    // Sort key: (distance, is_prefix_only, first_char_differs, inv_uses, len_diff)
    let mut best: Option<(usize, u8, u8, u32, usize, &'a str, String)> = None;
    for (display, lower, uses) in candidates {
        let mut local_best: Option<(usize, u8, String)> = None;
        let mut consider = |dist: usize, is_prefix: u8, word: &str| {
            if dist == 0 {
                return;
            }
            let max_d = if is_prefix != 0 { prefix_limit } else { limit };
            if dist > max_d {
                return;
            }
            let cand_key = (dist, is_prefix);
            if local_best.as_ref().is_none_or(|b| cand_key < (b.0, b.1)) {
                local_best = Some((dist, is_prefix, word.to_string()));
            }
        };

        // Full app name (exact or prefix fuzzy)
        let d_full = damerau_levenshtein(&ql, lower);
        consider(d_full, 0, lower);
        if prefix_limit > 0 && lower.chars().count() > qlen {
            let dp = prefix_damerau_levenshtein(&ql, lower);
            consider(dp, 1, lower);
        }

        // Individual words inside the app name (exact or prefix fuzzy)
        for word in lower.split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 2) {
            let wlen = word.chars().count();
            if wlen.abs_diff(qlen) <= limit {
                consider(damerau_levenshtein(&ql, word), 0, word);
            }
            if prefix_limit > 0 && wlen > qlen {
                consider(prefix_damerau_levenshtein(&ql, word), 1, word);
            }
        }

        let Some((dist, is_prefix, matched_word)) = local_best else {
            continue;
        };
        let same_first = u8::from(matched_word.chars().next() != qfirst);
        let len_diff = matched_word.chars().count().abs_diff(qlen);
        let key = (dist, is_prefix, same_first, u32::MAX - uses, len_diff, display, matched_word);
        if best.as_ref().is_none_or(|b| (key.0, key.1, key.2, key.3, key.4) < (b.0, b.1, b.2, b.3, b.4)) {
            best = Some(key);
        }
    }
    best.map(|(d, _, _, _, _, name, word)| (name, word, d))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Start Menus of a user called Alice, whatever account runs the tests.
    fn alice() -> Vec<String> {
        vec![
            r"c:\programdata\microsoft\windows\start menu\programs\".to_string(),
            r"c:\users\alice\appdata\roaming\microsoft\windows\start menu\programs\".to_string(),
        ]
    }

    fn store_apps() -> Vec<App> {
        vec![
            App::new("Outlook", "Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows"),
            App::new("Calculator", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
            App::new("Settings", "windows.immersivecontrolpanel_cw5n1h2txyewy!microsoft.windows.immersivecontrolpanel"),
            App::new("Visual Studio Code", r"{6D809377-6AF0-444B-8957-A3773F02200E}\Microsoft VS Code\Code.exe"),
            App::new("Terminal", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"),
        ]
    }

    #[test]
    fn outlook_store_app_comes_before_its_helper_files() {
        // what rust-search answers for "outlook" on a machine with the new Outlook and Office installed
        let mut found = vec![
            r"C:\Program Files\Microsoft Office\root\Office16\OutlookUriHandler\OutlookUriLauncher.exe".to_string(),
            r"C:\Program Files\WindowsApps\microsoft.windowscommunicationsapps_16005.14326.22342.0_x64__8wekyb3d8bbwe\HxOutlook.exe".to_string(),
            r"C:\Program Files\TeamViewer\outlook".to_string(),
        ];
        let rows = app_rows(&mut found, &store_apps(), "outlook");
        assert_eq!(rows, vec![r"shell:AppsFolder\Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows".to_string()]);
        assert_eq!(found.len(), 3, "file results stay below, untouched");
    }

    #[test]
    fn start_menu_shortcuts_and_store_apps_rank_together() {
        let mut found = vec![
            r"D:\Tools\code.exe".to_string(),
            r"C:\Users\Alice\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Visual Studio Code\Visual Studio Code.lnk".to_string(),
            r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Startup\Code Helper.lnk".to_string(),
        ];
        let rows = app_rows_in(&mut found, &store_apps(), "code", &alice(), |_| 0);
        // the shortcut wins over the Apps folder entry of the same name, and a Startup entry is no app
        assert_eq!(rows, vec![r"C:\Users\Alice\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Visual Studio Code\Visual Studio Code.lnk".to_string()]);
        assert_eq!(found, vec![r"D:\Tools\code.exe".to_string(), r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Startup\Code Helper.lnk".to_string()]);
    }

    #[test]
    fn join_prefers_shortcuts_and_drops_non_apps() {
        let apps = join(
            [
                r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Visual Studio Code\Visual Studio Code.lnk".to_string(),
                r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Startup\Helper.lnk".to_string(),
                r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Tool\Uninstall Tool.lnk".to_string(),
            ],
            [
                ("Visual Studio Code".to_string(), "Microsoft.VisualStudioCode".to_string()),
                ("Outlook".to_string(), "Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows".to_string()),
                ("Tool Readme".to_string(), r"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\Tool\readme.txt".to_string()),
            ],
        );
        let rows: Vec<&str> = apps.iter().map(|a| a.row.as_str()).collect();
        assert_eq!(rows, vec![
            r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Visual Studio Code\Visual Studio Code.lnk",
            r"shell:AppsFolder\Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows",
        ]);
    }

    #[test]
    fn a_shortcut_the_file_search_misses_is_found_by_initials() {
        // rust-search needs every word in the file name: "vs code" does not find "Visual Studio Code.lnk"
        let lnk = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Visual Studio Code\Visual Studio Code.lnk";
        let apps = join([lnk.to_string()], []);
        assert_eq!(app_rows(&mut vec![], &apps, "vs code"), vec![lnk.to_string()]);
        // and when the search did return it, it is one row, not two
        assert_eq!(app_rows_in(&mut vec![lnk.to_string()], &apps, "code", &alice(), |_| 0), vec![lnk.to_string()]);
    }

    #[test]
    fn other_accounts_start_menus_are_not_apps_and_a_name_shows_once() {
        let mine = r"C:\Users\Alice\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\System Tools\Control Panel.lnk";
        let all = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Control Panel.lnk";
        let bob = r"C:\Users\Bob\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\System Tools\Control Panel.lnk";
        let service = r"C:\Windows\ServiceProfiles\LocalService\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\System Tools\Control Panel.lnk";
        let mut found = vec![bob.to_string(), mine.to_string(), service.to_string(), all.to_string()];
        let rows = app_rows_in(&mut found, &[], "control", &alice(), |_| 0);
        assert_eq!(rows, vec![all.to_string()], "one Control Panel, from this account's Start");
        assert_eq!(found, vec![bob.to_string(), service.to_string()], "the others stay plain file results");
        // no Start Menu known: every one counts, still once
        assert_eq!(app_rows_in(&mut vec![bob.to_string(), service.to_string()], &[], "control", &[], |_| 0).len(), 1);
    }

    #[test]
    fn prefix_beats_word_start_beats_initials() {
        let apps = vec![App::new("Microsoft Teams", "MSTeams_8wekyb3d8bbwe!MSTeams"), App::new("Terminal", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App")];
        let rows = app_rows(&mut vec![], &apps, "te");
        assert_eq!(rows[0], r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App");
        assert_eq!(rows[1], r"shell:AppsFolder\MSTeams_8wekyb3d8bbwe!MSTeams");
        assert_eq!(app_rows(&mut vec![], &store_apps(), "vsc"), vec![r"shell:AppsFolder\{6D809377-6AF0-444B-8957-A3773F02200E}\Microsoft VS Code\Code.exe".to_string()]);
    }

    #[test]
    fn apps_launched_more_often_lead_among_equal_matches() {
        let apps = vec![
            App::new("Termius", "Termius.App!App"),
            App::new("Terminal", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App"),
            App::new("Microsoft Teams", "MSTeams_8wekyb3d8bbwe!MSTeams"),
        ];
        let used = |n: &str| match n { "terminal" => 40, "microsoft teams" => 500, _ => 0 };
        let rows = app_rows_by(&mut vec![], &apps, "te", used);
        // a word of each starts with "te": the most launched first, Teams although its name starts with "Microsoft"
        assert_eq!(rows, vec![
            r"shell:AppsFolder\MSTeams_8wekyb3d8bbwe!MSTeams".to_string(),
            r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".to_string(),
            r"shell:AppsFolder\Termius.App!App".to_string(),
        ]);
        // never launched: the name starting with it first, then shorter names, as before
        assert_eq!(app_rows(&mut vec![], &apps, "te"), vec![
            r"shell:AppsFolder\Termius.App!App".to_string(),
            r"shell:AppsFolder\Microsoft.WindowsTerminal_8wekyb3d8bbwe!App".to_string(),
            r"shell:AppsFolder\MSTeams_8wekyb3d8bbwe!MSTeams".to_string(),
        ]);
    }

    #[test]
    fn launches_never_lift_a_weaker_kind_of_match() {
        let apps = vec![App::new("Google Chrome", "Chrome"), App::new("Character Map", "charmap.exe"), App::new("Snipping Tool", "Snip!App")];
        let used = |n: &str| match n { "google chrome" => 7, "snipping tool" => 900, _ => 0 };
        let row = |id: &str| format!("{ROW_PREFIX}{id}");
        // "ch": Chrome (a word starts with it, 7 launches) above Character Map (the name does, none)
        assert_eq!(app_rows_by(&mut vec![], &apps, "ch", used), vec![row("Chrome"), row("charmap.exe")]);
        // "ip" is only inside "Snipping": however often it is started it stays below a word match
        let apps = vec![App::new("Snipping Tool", "Snip!App"), App::new("IP Scanner", "ipscan.exe")];
        assert_eq!(app_rows_by(&mut vec![], &apps, "ip", used), vec![row("ipscan.exe"), row("Snip!App")]);
    }

    #[test]
    fn launches_count_under_the_name_start_uses() {
        let lnk = r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Visual Studio Code\Visual Studio Code.lnk";
        assert_eq!(usage_name(lnk, |_| None), Some("visual studio code".to_string()));
        let row = r"shell:AppsFolder\Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows";
        assert_eq!(usage_name(row, |_| Some("Outlook".into())), Some("outlook".to_string()));
        assert_eq!(usage_name(r"D:\Docs\report.pdf", |_| None), None);
        assert_eq!(usage_name(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Startup\Sync.lnk", |_| None), None);
    }

    #[test]
    fn every_word_may_match_on_its_own_and_empty_matches_nothing() {
        assert_eq!(app_rows(&mut vec![], &store_apps(), "code visual").len(), 1);
        assert!(app_rows(&mut vec![], &store_apps(), "   ").is_empty());
        assert!(app_rows(&mut vec![], &store_apps(), "zzz").is_empty());
    }

    #[test]
    fn one_letter_adds_a_bounded_number_of_rows() {
        let many: Vec<App> = (0..30).map(|i| App::new(format!("App {i}"), format!("Pkg{i}!App"))).collect();
        assert_eq!(app_rows(&mut vec![], &many, "a").len(), MAX_APP_ROWS);
    }

    #[test]
    fn ids_and_rows() {
        assert!(is_app_id("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"));
        assert!(is_app_id(r"C:\Tools\tool.EXE"));
        assert!(is_app_id("Microsoft.Windows.Explorer"));
        assert!(!is_app_id("https://support.microsoft.com"));
        assert!(!is_app_id(r"{7C5A40EF-A0FB-4BFC-874A-C0F2E0B9FA8E}\App\Readme.txt"));
        let a = App::new("Calculator", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App");
        assert_eq!(id_of(&a.row), Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"));
        let l = App::shortcut(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Visual Studio Code.lnk");
        assert_eq!(l.name, "Visual Studio Code");
        assert_eq!(id_of(&l.row), None);
        assert_eq!(id_of(r"SHELL:APPSFOLDER\X!Y"), Some("X!Y"));
        assert_eq!(id_of(r"C:\Windows\notepad.exe"), None);
        assert_eq!(id_of(ROW_PREFIX), None);
        assert_eq!(id_of("é"), None); // no panic on a short multi-byte row
    }

    #[test]
    fn scorer() {
        let s = |n: &str, q: &str| score_pre(n, &initials(n), q, q.chars().count());
        assert_eq!(s("visual studio code", "vis"), Some(0));
        assert_eq!(s("visual studio code", "cod"), Some(1));
        assert_eq!(s("visual studio code", "vsc"), Some(2));
        assert_eq!(s("calculator", "cul"), Some(3));
        assert_eq!(s("calculator", "xyz"), None);
        assert_eq!(s("calculator", ""), None);
        assert_eq!(s("v", "v"), Some(0));
    }

    #[test]
    fn typo_detector_finds_transpositions_and_skips_unrelated() {
        assert_eq!(damerau_levenshtein("chorme", "chrome"), 1);
        assert_eq!(damerau_levenshtein("telgram", "telegram"), 1);
        assert_eq!(damerau_levenshtein("calcualtor", "calculator"), 1);
        let apps = [
            ("Google Chrome", "google chrome", 25u32),
            ("Telegram", "telegram", 12),
            ("Visual Studio Code", "visual studio code", 40),
            ("Calculator", "calculator", 3),
        ];
        let s1 = best_typo_suggestion("chorme", apps.iter().copied()).unwrap();
        assert_eq!(s1.0, "Google Chrome");
        assert_eq!(s1.1, "chrome");
        let s2 = best_typo_suggestion("telgram", apps.iter().copied()).unwrap();
        assert_eq!(s2.0, "Telegram");
        assert_eq!(s2.1, "telegram");
        // Prefix typos: "telw" is 1 edit from "tele" (prefix of "telegram")
        assert_eq!(prefix_damerau_levenshtein("telw", "telegram"), 1);
        let s3 = best_typo_suggestion("telw", apps.iter().copied()).unwrap();
        assert_eq!(s3.0, "Telegram");
        assert_eq!(s3.1, "telegram");
        let s4 = best_typo_suggestion("tleg", apps.iter().copied()).unwrap();
        assert_eq!(s4.0, "Telegram");
        let s5 = best_typo_suggestion("chom", apps.iter().copied()).unwrap();
        assert_eq!(s5.0, "Google Chrome");
        assert_eq!(s5.1, "chrome");
        // Exact prefix is dist 0 and must not be flagged as a typo
        assert!(best_typo_suggestion("tele", apps.iter().copied()).is_none());
        assert!(best_typo_suggestion("zz", apps.iter().copied()).is_none());
        assert!(best_typo_suggestion("zzzzzzzzzz", apps.iter().copied()).is_none());
    }

    #[test]
    fn steam_parsers_extract_libraries_games_and_urls() {
        let vdf = r#"
"libraryfolders"
{
	"0" { "path"		"C:\\Program Files (x86)\\Steam" }
	"1" { "path"		"D:\\SteamLibrary" }
}
"#;
        assert_eq!(parse_steam_libraries(vdf), vec![r"C:\Program Files (x86)\Steam", r"D:\SteamLibrary"]);
        let game = r#""AppState" { "appid" "1422450" "name" "Deadlock" }"#;
        let redist = r#""AppState" { "appid" "228980" "name" "Steamworks Common Redistributables" }"#;
        assert_eq!(
            parse_steam_manifest("\"AppState\"\n{\n\t\"appid\"\t\"1422450\"\n\t\"name\"\t\"Deadlock\"\n}\n"),
            Some(("1422450".into(), "Deadlock".into()))
        );
        assert!(parse_steam_manifest("\"AppState\"\n{\n\t\"appid\"\t\"228980\"\n\t\"name\"\t\"Steamworks Common Redistributables\"\n}\n").is_none());
        let _ = (game, redist);
        let url_file = "[InternetShortcut]\r\nURL=steam://rungameid/1422450\r\nIconFile=C:\\foo.ico\r\n";
        assert_eq!(parse_url_shortcut_target(url_file).as_deref(), Some("steam://rungameid/1422450"));
        assert_eq!(steam_appid_of("steam://rungameid/1422450"), Some("1422450"));
        assert!(steam_appid_of("https://store.steampowered.com").is_none());
    }
}
