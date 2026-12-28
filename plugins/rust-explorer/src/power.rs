//! The shut-down box behind Alt+F4 on the desktop (#189): a custom-painted WinRust popup that follows
//! the shared theme palette (`colors.txt`), global corner radius, font, and Win11 Acrylic backdrop.
#![allow(unsafe_op_in_unsafe_fn)]
use crate::{ui, w};
use std::{
    cell::RefCell,
    ptr,
    sync::atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst},
};
use winrust_common::{power::Action, style, t};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{
        Dwm::{DwmExtendFrameIntoClientArea, DwmSetWindowAttribute},
        Gdi::*,
        GdiPlus::*,
    },
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::MARGINS,
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::{
            TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME,
            VK_RETURN, VK_SPACE, VK_TAB, VK_UP,
        },
        WindowsAndMessaging::*,
    },
};

static OPEN: AtomicBool = AtomicBool::new(false); // one box at a time
static BOX: AtomicIsize = AtomicIsize::new(0); // its window while it is on screen

/// Top to bottom. The first one has the focus, like in Explorer's box: Alt+F4, Enter shuts down.
const ACTIONS: [Action; 4] = [Action::ShutDown, Action::Restart, Action::Sleep, Action::SignOut];
const FIRST_ID: i32 = 101;
const WM_MOUSELEAVE: u32 = 0x02A3;

fn action_of(id: i32) -> Option<Action> {
    usize::try_from(id - FIRST_ID).ok().and_then(|i| ACTIONS.get(i)).copied()
}

/// `&` marks the key that picks the line.
fn label(a: Action) -> &'static str {
    match a {
        Action::ShutDown => t!("&Завершение работы", "&Shut down", ja: "シャットダウン(&U)", pt: "&Desligar", zh: "关机(&U)", es: "&Apagar", de: "&Herunterfahren", fr: "&Arrêter", tr: "&Bilgisayarı kapat", tw: "關機(&U)"),
        Action::Restart => t!("&Перезагрузка", "&Restart", ja: "再起動(&R)", pt: "&Reiniciar", zh: "重启(&R)", es: "&Reiniciar", de: "&Neu starten", fr: "&Redémarrer", tr: "&Yeniden başlat", tw: "重新啟動(&R)"),
        Action::Sleep => t!("&Сон", "S&leep", ja: "スリープ(&S)", pt: "&Suspender", zh: "睡眠(&S)", es: "&Suspender", de: "&Energie sparen", fr: "Mi&se en veille", tr: "&Uyku", tw: "睡眠(&S)"),
        Action::SignOut => t!("&Выйти из системы", "Sign &out", ja: "サインアウト(&O)", pt: "S&air", zh: "注销(&O)", es: "Cerrar s&esión", de: "&Abmelden", fr: "Se dé&connecter", tr: "&Oturumu kapat", tw: "登出(&O)"),
    }
}

/// Removes the `&` mnemonic marker and returns `(display_text, shortcut_char)`.
fn clean_label(a: Action) -> (String, Option<char>) {
    let raw = label(a);
    if let Some((before, after)) = raw.split_once('&') {
        let key = after.chars().next();
        (format!("{before}{after}"), key)
    } else {
        (raw.to_string(), None)
    }
}

fn glyph(a: Action) -> &'static str {
    match a {
        Action::ShutDown => "\u{E7E8}",
        Action::Restart => "\u{E777}",
        Action::Sleep => "\u{E708}",
        Action::SignOut => {
            if style::icon_face() == "Segoe Fluent Icons" { "\u{F3B1}" } else { "\u{E8AC}" }
        }
    }
}

const LOGICAL_W: i32 = 360;
const LOGICAL_H: i32 = 344;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    Row(usize),
    Cancel,
    Close,
}

struct State {
    sel: usize,
    hover: Option<Hit>,
    result: Option<Action>,
    dpi: u32,
    done: bool,
    tracking: bool,
}

thread_local! {
    static DLG: RefCell<State> = const { RefCell::new(State { sel: 0, hover: None, result: None, dpi: 96, done: false, tracking: false }) };
}

fn sc(v: i32, dpi: u32) -> i32 {
    (v as f32 * dpi.max(96) as f32 / 96.0).round() as i32
}

fn rc(l: i32, t: i32, r: i32, b: i32) -> RECT {
    RECT { left: l, top: t, right: r, bottom: b }
}

fn row_rect(i: usize, dpi: u32) -> RECT {
    let x0 = sc(18, dpi);
    let x1 = sc(LOGICAL_W - 18, dpi);
    let y = sc(76 + i as i32 * 52, dpi);
    rc(x0, y, x1, y + sc(46, dpi))
}

fn cancel_rect(dpi: u32) -> RECT {
    rc(sc(LOGICAL_W - 18 - 88, dpi), sc(294, dpi), sc(LOGICAL_W - 18, dpi), sc(326, dpi))
}

fn close_rect(dpi: u32) -> RECT {
    rc(sc(LOGICAL_W - 42, dpi), sc(12, dpi), sc(LOGICAL_W - 14, dpi), sc(40, dpi))
}

fn hit_test(x: i32, y: i32, dpi: u32) -> Option<Hit> {
    let inside = |r: RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    if inside(close_rect(dpi)) {
        return Some(Hit::Close);
    }
    if inside(cancel_rect(dpi)) {
        return Some(Hit::Cancel);
    }
    for i in 0..ACTIONS.len() {
        if inside(row_rect(i, dpi)) {
            return Some(Hit::Row(i));
        }
    }
    None
}

unsafe fn round_path(x: f32, y: f32, w: f32, h: f32, d: f32) -> *mut GpPath {
    let mut path: *mut GpPath = ptr::null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    let d = d.min(w).min(h);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    path
}

unsafe fn fill_alpha(dc: HDC, r: RECT, color: u32, alpha: f32, rad: i32) {
    let rad = if style::style().square() || ui::explorer_corner_pref() == 1 { 0 } else { rad };
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    if w <= 0.0 || h <= 0.0 || a == 0 { return; }
    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() { return; }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let argb = (a << 24) | ((color & 255) << 16) | (color & 0xFF00) | ((color >> 16) & 255);
    let mut br: *mut GpSolidFill = ptr::null_mut();
    GdipCreateSolidFill(argb, &mut br);
    if rad <= 0 {
        GdipFillRectangle(g, br as *mut GpBrush, r.left as f32, r.top as f32, w, h);
    } else {
        let p = round_path(r.left as f32, r.top as f32, w, h, rad as f32);
        GdipFillPath(g, br as *mut GpBrush, p);
        GdipDeletePath(p);
    }
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeleteGraphics(g);
}

unsafe fn stroke_alpha(dc: HDC, r: RECT, color: u32, alpha: f32, rad: i32, width: f32) {
    let rad = if style::style().square() || ui::explorer_corner_pref() == 1 { 0 } else { rad };
    let (w, h) = ((r.right - r.left) as f32 - width, (r.bottom - r.top) as f32 - width);
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    if w <= 0.0 || h <= 0.0 || a == 0 { return; }
    let mut g: *mut GpGraphics = ptr::null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() { return; }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let argb = (a << 24) | ((color & 255) << 16) | (color & 0xFF00) | ((color >> 16) & 255);
    let mut pen: *mut GpPen = ptr::null_mut();
    GdipCreatePen1(argb, width, UnitPixel, &mut pen);
    let (x, y) = (r.left as f32 + width * 0.5, r.top as f32 + width * 0.5);
    if rad <= 0 {
        GdipDrawRectangle(g, pen, x, y, w, h);
    } else {
        let p = round_path(x, y, w, h, rad as f32);
        GdipDrawPath(g, pen, p);
        GdipDeletePath(p);
    }
    GdipDeletePen(pen);
    GdipDeleteGraphics(g);
}

unsafe fn apply_frame(hwnd: HWND) {
    let p = style::pal();
    let light = style::style().light();
    let dark: i32 = (!light) as i32;
    DwmSetWindowAttribute(hwnd, 20, &dark as *const _ as _, 4);
    let corners = ui::explorer_corner_pref();
    DwmSetWindowAttribute(hwnd, 33, &corners as *const _ as _, 4);
    let border: u32 = p.line;
    DwmSetWindowAttribute(hwnd, 34, &border as *const _ as _, 4);
    let acrylic = ui::acrylic_on();
    let backdrop: i32 = if acrylic { 3 } else { 0 };
    DwmSetWindowAttribute(hwnd, 38, &backdrop as *const _ as _, 4);
    let m = if acrylic { -1 } else { 0 };
    DwmExtendFrameIntoClientArea(hwnd, &MARGINS { cxLeftWidth: m, cxRightWidth: m, cyTopHeight: m, cyBottomHeight: m });
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let wdc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut cr);
    let (sel, hover, dpi) = DLG.with_borrow(|s| (s.sel, s.hover, s.dpi));
    let acrylic = ui::acrylic_on();
    let p = style::pal();
    let wash_c = if style::style().light() { 0x0000_0000 } else { 0x00FF_FFFF };
    let rad = |v: i32| if ui::explorer_corner_pref() == 1 || style::style().square() { 0 } else { sc(v, dpi) };

    let (dc, bmp, bits) = if acrylic {
        let dc = CreateCompatibleDC(wdc);
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = cr.right.max(1);
        bmi.bmiHeader.biHeight = -cr.bottom.max(1);
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        let mut bits: *mut std::ffi::c_void = ptr::null_mut();
        let bmp = CreateDIBSection(wdc, &bmi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        (dc, bmp, bits as *mut u32)
    } else {
        (CreateCompatibleDC(wdc), CreateCompatibleBitmap(wdc, cr.right, cr.bottom), ptr::null_mut())
    };
    let old = SelectObject(dc, bmp);
    let bg_br = CreateSolidBrush(p.bg);
    FillRect(dc, &cr, bg_br);
    DeleteObject(bg_br);
    let bg_ref = if !bits.is_null() {
        GdiFlush();
        let px = std::slice::from_raw_parts_mut(bits, (cr.right.max(1) * cr.bottom.max(1)) as usize);
        px.iter_mut().for_each(|v| *v &= 0x00FF_FFFF);
        px.to_vec()
    } else {
        Vec::new()
    };

    let _pm = winrust_common::dwrite::premultiplied_scope(acrylic);
    SetBkMode(dc, TRANSPARENT as i32);

    let make_font = |px: i32, wt: i32, face: &str| {
        CreateFontW(-sc(px, dpi), 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, 5, 0, w(face).as_ptr())
    };
    let f_title = make_font(12, 400, style::ui_face());
    let f_head = make_font(15, 600, style::ui_face());
    let f_item = make_font(14, 500, style::ui_face());
    let f_small = make_font(12, 400, style::ui_face());
    let f_icon = make_font(16, 400, style::icon_face());
    let f_close = make_font(11, 400, style::icon_face());
    let of = SelectObject(dc, f_title);

    // Header title + prompt
    let title = t!("Завершение работы Windows", "Shut Down Windows", ja: "Windows のシャットダウン", pt: "Desligar o Windows", zh: "关闭 Windows", es: "Apagar Windows", de: "Windows herunterfahren", fr: "Arrêter Windows", tr: "Windows'u Kapat", tw: "關閉 Windows");
    let heading = t!("Что должен сделать компьютер?", "What do you want the computer to do?", ja: "コンピューターの操作を選んでください", pt: "O que você deseja que o computador faça?", zh: "希望计算机做什么？", es: "¿Qué quieres que haga el equipo?", de: "Was soll der Computer tun?", fr: "Que voulez-vous faire avec l’ordinateur ?", tr: "Bilgisayar ne yapsın?", tw: "您要電腦執行什麼動作？");
    ui::text(dc, title, rc(sc(20, dpi), sc(14, dpi), sc(LOGICAL_W - 48, dpi), sc(34, dpi)), p.dim, DT_LEFT);
    SelectObject(dc, f_head);
    ui::text(dc, heading, rc(sc(20, dpi), sc(34, dpi), sc(LOGICAL_W - 20, dpi), sc(62, dpi)), p.text, DT_LEFT);

    // Close × button
    let cl = close_rect(dpi);
    if hover == Some(Hit::Close) {
        fill_alpha(dc, cl, wash_c, if acrylic { 0.12 } else { 0.08 }, rad(12));
    }
    SelectObject(dc, f_close);
    ui::text(dc, "\u{E711}", cl, if hover == Some(Hit::Close) { p.text } else { p.dim }, DT_CENTER);

    // 4 action rows
    for (i, &a) in ACTIONS.iter().enumerate() {
        let r = row_rect(i, dpi);
        let is_sel = i == sel;
        let is_hot = hover == Some(Hit::Row(i));
        let row_d = rad(18);
        if is_sel {
            fill_alpha(dc, r, p.accent, if is_hot { 0.28 } else { 0.21 }, row_d);
            stroke_alpha(dc, r, p.accent, if is_hot { 0.62 } else { 0.45 }, row_d, 1.0);
            let bar = rc(r.left + sc(5, dpi), r.top + sc(13, dpi), r.left + sc(8, dpi), r.bottom - sc(13, dpi));
            fill_alpha(dc, bar, p.accent, 0.95, rad(4));
        } else {
            fill_alpha(dc, r, wash_c, if is_hot { 0.11 } else { 0.055 }, row_d);
            stroke_alpha(dc, r, wash_c, if is_hot { 0.16 } else { 0.09 }, row_d, 1.0);
        }
        SelectObject(dc, f_icon);
        ui::text(dc, glyph(a), rc(r.left + sc(14, dpi), r.top, r.left + sc(44, dpi), r.bottom), if is_sel { p.accent } else { p.text }, DT_CENTER);
        let (txt, key) = clean_label(a);
        SelectObject(dc, f_item);
        ui::text(dc, &txt, rc(r.left + sc(50, dpi), r.top, r.right - sc(44, dpi), r.bottom), p.text, DT_LEFT);
        if let Some(ch) = key {
            SelectObject(dc, f_small);
            ui::text(dc, &ch.to_uppercase().to_string(), rc(r.right - sc(38, dpi), r.top, r.right - sc(14, dpi), r.bottom), if is_sel { ui::mix(p.dim, p.text, 0.35) } else { p.dim }, DT_RIGHT);
        }
    }

    // Cancel button
    let cr_btn = cancel_rect(dpi);
    let chot = hover == Some(Hit::Cancel);
    fill_alpha(dc, cr_btn, wash_c, if chot { 0.14 } else { 0.075 }, rad(14));
    stroke_alpha(dc, cr_btn, wash_c, if chot { 0.22 } else { 0.12 }, rad(14), 1.0);
    SelectObject(dc, f_small);
    ui::text(dc, t!("Отмена", "Cancel", ja: "キャンセル", pt: "Cancelar", zh: "取消", es: "Cancelar", de: "Abbrechen", fr: "Annuler", tr: "İptal", tw: "取消"), cr_btn, if chot { p.text } else { ui::mix(p.text, p.dim, 0.25) }, DT_CENTER);

    // Subtle crisp outer border when non-acrylic
    if !acrylic {
        stroke_alpha(dc, cr, p.line, 1.0, 0, 1.0);
    }

    if !bits.is_null() && !bg_ref.is_empty() {
        GdiFlush();
        let tint_a: u32 = ui::explorer_tint_alpha();
        let px = std::slice::from_raw_parts_mut(bits, bg_ref.len());
        for (px_v, &b) in px.iter_mut().zip(&bg_ref) {
            let (rgb, fa) = (*px_v & 0x00FF_FFFF, *px_v >> 24);
            if fa == 0 {
                if rgb != b {
                    *px_v = 0xFF00_0000 | rgb;
                } else {
                    let ch = |s: u32| (((b >> s) & 255) * tint_a / 255) << s;
                    *px_v = (tint_a << 24) | ch(16) | ch(8) | ch(0);
                }
            } else {
                let out = fa + tint_a * (255 - fa) / 255;
                let ch = |s: u32| {
                    let less = ((b >> s) & 255) * (255 - fa) * (255 - tint_a) / (255 * 255);
                    ((rgb >> s) & 255).saturating_sub(less).min(out) << s
                };
                *px_v = (out << 24) | ch(16) | ch(8) | ch(0);
            }
        }
    }
    BitBlt(wdc, 0, 0, cr.right, cr.bottom, dc, 0, 0, SRCCOPY);

    SelectObject(dc, of);
    for f in [f_title, f_head, f_item, f_small, f_icon, f_close] {
        DeleteObject(f as _);
    }
    SelectObject(dc, old);
    DeleteObject(bmp as _);
    DeleteDC(dc);
    EndPaint(hwnd, &ps);
}

unsafe fn finish(hwnd: HWND, picked: Option<Action>) {
    DLG.with_borrow_mut(|s| {
        s.result = picked;
        s.done = true;
    });
    DestroyWindow(hwnd);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_CREATE => {
            BOX.store(hwnd as isize, SeqCst);
            let dpi = GetDpiForWindow(hwnd).max(96);
            DLG.with_borrow_mut(|s| {
                s.dpi = dpi;
                s.sel = 0;
                s.hover = None;
                s.result = None;
                s.done = false;
                s.tracking = false;
            });
            apply_frame(hwnd);
            let mut pt: POINT = std::mem::zeroed();
            GetCursorPos(&mut pt);
            let mon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = std::mem::zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(mon, &mut mi);
            let (ww, wh) = (sc(LOGICAL_W, dpi), sc(LOGICAL_H, dpi));
            let x = (mi.rcWork.left + mi.rcWork.right - ww) / 2;
            let y = (mi.rcWork.top + mi.rcWork.bottom - wh) / 2;
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, ww, wh, SWP_SHOWWINDOW);
            SetForegroundWindow(hwnd);
            0
        }
        WM_ERASEBKGND => 1,
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
            let (dpi, need_track, changed) = DLG.with_borrow_mut(|s| {
                let h = hit_test(x, y, s.dpi);
                let ch = s.hover != h;
                s.hover = h;
                if let Some(Hit::Row(i)) = h {
                    s.sel = i;
                }
                let nt = !s.tracking;
                s.tracking = true;
                (s.dpi, nt, ch)
            });
            if need_track {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut tme);
            }
            if changed {
                InvalidateRect(hwnd, ptr::null(), 0);
            }
            let _ = dpi;
            0
        }
        WM_MOUSELEAVE => {
            DLG.with_borrow_mut(|s| {
                s.hover = None;
                s.tracking = false;
            });
            InvalidateRect(hwnd, ptr::null(), 0);
            0
        }
        WM_LBUTTONUP => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, (lp >> 16) as i16 as i32);
            let dpi = DLG.with_borrow(|s| s.dpi);
            match hit_test(x, y, dpi) {
                Some(Hit::Row(i)) => finish(hwnd, ACTIONS.get(i).copied()),
                Some(Hit::Cancel | Hit::Close) => finish(hwnd, None),
                None => {}
            }
            0
        }
        WM_KEYDOWN => {
            let key = wp as u16;
            match key {
                VK_ESCAPE => finish(hwnd, None),
                VK_RETURN | VK_SPACE => {
                    let sel = DLG.with_borrow(|s| s.sel);
                    finish(hwnd, ACTIONS.get(sel).copied());
                }
                VK_UP => {
                    DLG.with_borrow_mut(|s| s.sel = (s.sel + ACTIONS.len() - 1) % ACTIONS.len());
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                VK_DOWN | VK_TAB => {
                    DLG.with_borrow_mut(|s| s.sel = (s.sel + 1) % ACTIONS.len());
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                VK_HOME => {
                    DLG.with_borrow_mut(|s| s.sel = 0);
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                VK_END => {
                    DLG.with_borrow_mut(|s| s.sel = ACTIONS.len() - 1);
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                _ => {}
            }
            0
        }
        WM_CHAR => {
            if let Some(ch) = char::from_u32(wp as u32) {
                let low: String = ch.to_lowercase().collect();
                if let Some(&a) = ACTIONS.iter().find(|&&a| {
                    clean_label(a).1.is_some_and(|k| k.to_lowercase().collect::<String>() == low)
                }) {
                    finish(hwnd, Some(a));
                }
            }
            0
        }
        WM_ACTIVATE => {
            if (wp & 0xFFFF) == WA_INACTIVE as usize && !DLG.with_borrow(|s| s.done) {
                finish(hwnd, None);
            }
            0
        }
        WM_DESTROY => {
            BOX.store(0, SeqCst);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

/// Shows the themed dialog and pumps its own message loop until dismissed.
unsafe fn show() -> Result<Option<Action>, String> {
    ui::gdiplus_start();
    let inst = GetModuleHandleW(ptr::null());
    let cls = w("WinRustPowerDialog");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        hInstance: inst,
        hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
        lpszClassName: cls.as_ptr(),
        ..std::mem::zeroed()
    };
    RegisterClassW(&wc);
    let title = w(t!("Завершение работы Windows", "Shut Down Windows", ja: "Windows のシャットダウン", pt: "Desligar o Windows", zh: "关闭 Windows", es: "Apagar Windows", de: "Windows herunterfahren", fr: "Arrêter Windows", tr: "Windows'u Kapat", tw: "關閉 Windows"));
    let hwnd = CreateWindowExW(
        WS_EX_TOPMOST,
        cls.as_ptr(),
        title.as_ptr(),
        WS_POPUP | WS_CLIPCHILDREN,
        0,
        0,
        LOGICAL_W,
        LOGICAL_H,
        ptr::null_mut(),
        ptr::null_mut(),
        inst,
        ptr::null(),
    );
    if hwnd.is_null() {
        return Err("CreateWindowExW failed".into());
    }
    let mut msg: MSG = std::mem::zeroed();
    while GetMessageW(&mut msg, ptr::null_mut(), 0, 0) > 0 {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    Result::Ok(DLG.with_borrow(|s| s.result))
}

/// Opens the box, or brings the open one to the front. Returns at once: the box has its own thread, so the desktop keeps
/// working and Sleep (which returns only after wake-up) blocks nothing.
pub fn ask() {
    if OPEN.swap(true, SeqCst) {
        let h = BOX.load(SeqCst) as HWND;
        if !h.is_null() {
            unsafe { SetForegroundWindow(h) };
        }
        return;
    }
    std::thread::spawn(|| {
        let picked = unsafe { show() };
        OPEN.store(false, SeqCst); // before the action: after a sleep the box must open again at once
        let done = picked.and_then(|a| a.map_or(Result::Ok(()), |a| a.run().map_err(|e| e.to_string())));
        if let Err(e) = done {
            let text = w(&format!("{}\n{e}", t!("Не получилось.", "That did not work.", ja: "操作できませんでした。", pt: "Não foi possível concluir.", zh: "操作失败。", es: "No funcionó.", de: "Das hat nicht funktioniert.", fr: "Cette opération a échoué.", tr: "İşe yaramadı.", tw: "操作失敗。")));
            unsafe { MessageBoxW(ptr::null_mut(), text.as_ptr(), w("WinRust").as_ptr(), MB_ICONWARNING) };
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn button_ids_map_back_to_actions() {
        for (a, id) in ACTIONS.into_iter().zip(FIRST_ID..) {
            assert_eq!(action_of(id), Some(a));
        }
        assert_eq!(action_of(2), None);
        assert_eq!(action_of(0), None);
        assert_eq!(action_of(FIRST_ID + ACTIONS.len() as i32), None);
    }

    #[test]
    fn every_line_has_its_own_key() {
        let keys: std::collections::HashSet<_> = ACTIONS.into_iter().filter_map(|a| label(a).split_once('&')?.1.chars().next()).flat_map(char::to_lowercase).collect();
        assert_eq!(keys.len(), ACTIONS.len());
    }

    #[test]
    fn clean_label_strips_ampersand_and_extracts_key() {
        for a in ACTIONS {
            let (txt, key) = clean_label(a);
            assert!(!txt.contains('&'));
            assert!(key.is_some());
        }
    }
}
