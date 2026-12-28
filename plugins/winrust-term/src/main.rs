#![windows_subsystem = "windows"]
#![allow(unsafe_op_in_unsafe_fn)]

mod highlight;
mod pty;
mod suggest;
mod vt;

use highlight::{TokenKind, format_tab_title, highlight_command, prompt_cwd, prompt_end_col};
use pty::{Pty, WM_PTY_DATA, WM_PTY_EXIT};
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::sync::mpsc::Receiver;
use suggest::{SugKind, Suggester};
use vt::{DEFAULT_BG, DEFAULT_FG, Screen};
use windows_sys::Win32::Foundation::{COLORREF, HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, BitBlt, CLEARTYPE_QUALITY, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
    CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX,
    DT_SINGLELINE, DT_VCENTER, EndPaint, FillRect, GetDC, GetTextMetricsW, HDC, HFONT,
    InvalidateRect, PAINTSTRUCT, ReleaseDC, SelectObject, SetBkMode, SetTextColor, TEXTMETRICW, TRANSPARENT,
    TextOutW,
};
use windows_sys::Win32::Graphics::GdiPlus::{
    FillModeAlternate, GdipAddPathArc, GdipClosePathFigure, GdipCreateFromHDC, GdipCreatePath,
    GdipCreatePen1, GdipCreateSolidFill, GdipDeleteBrush, GdipDeleteGraphics, GdipDeletePath,
    GdipDeletePen, GdipDrawLine, GdipDrawPath, GdipDrawRectangle, GdipFillEllipse, GdipFillPath,
    GdipFillRectangle, GdipSetPixelOffsetMode, GdipSetSmoothingMode, GdiplusStartup,
    GdiplusStartupInput, GpBrush, GpGraphics, GpPath, GpPen, GpSolidFill, PixelOffsetModeHalf,
    SmoothingModeAntiAlias,
};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END,
    VK_ESCAPE, VK_HOME, VK_INSERT, VK_LEFT, VK_MENU, VK_NEXT, VK_PRIOR, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetClientRect,
    GetMessageW, GetSystemMetrics, GetWindowRect, IDC_IBEAM, IsZoomed, KillTimer, LoadCursorW, MSG,
    PostQuitMessage, RegisterClassW, SC_MAXIMIZE, SC_MINIMIZE, SC_RESTORE, SW_SHOW, SendMessageW,
    SetTimer, SetWindowPos, ShowWindow, TranslateMessage, WM_CHAR, WM_CLOSE, WM_DESTROY,
    WM_DPICHANGED, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_NCHITTEST, WM_PAINT, WM_RBUTTONUP, WM_SIZE, WM_SYSCOMMAND, WM_TIMER,
    WNDCLASSW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_THICKFRAME,
};
use winrust_common::style;

const CLASS_NAME: &str = "WinRustTermWnd";
const ANIM_TIMER: usize = 1;
const BLINK_MS: u64 = 560;
const TITLE_H_DP: i32 = 42;
const STATUS_H_DP: i32 = 26;
const PAD_X_DP: i32 = 16;
const PAD_Y_DP: i32 = 10;
const CF_UNICODETEXT: u32 = 13;

struct Tab {
    id: usize,
    screen: Screen,
    pty: Pty,
    rx: Receiver<Vec<u8>>,
    scroll_target: f32,
    scroll_view: f32,
    scroll_alpha: f32,
    caret_x: f32,
    caret_y: f32,
    caret_trail_x: f32,
    caret_trail_y: f32,
    caret_trail_a: f32,
    enter_sweep_ms: u64,
    enter_sweep_row: usize,
    sel_anchor: Option<(usize, usize)>,
    sel_end: Option<(usize, usize)>,
    selecting: bool,
    exited: bool,
    last_cwd: Option<String>,
    popup_sel: usize,
    popup_dismissed: bool,
    popup_alpha: f32,
}

struct AppState {
    hwnd: HWND,
    dpi: u32,
    font_px_dp: i32,
    cell_w: i32,
    cell_h: i32,
    font: HFONT,
    font_bold: HFONT,
    font_italic: HFONT,
    ui_font: HFONT,
    ui_font_sm: HFONT,
    tabs: Vec<Tab>,
    active: usize,
    next_id: usize,
    tab_anim_x: f32,
    tab_anim_w: f32,
    tab_anim_init: bool,
    tab_switch_ms: u64,
    hover_btn: u8,
    last_anim_ms: u64,
    last_input_ms: u64,
    last_scroll_ms: u64,
    anim_running: bool,
    cols: usize,
    rows: usize,
    suggester: Suggester,
}

impl AppState {
    fn new(hwnd: HWND) -> Self {
        let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
        let mut s = Self {
            hwnd,
            dpi,
            font_px_dp: 14,
            cell_w: 8,
            cell_h: 19,
            font: null_mut(),
            font_bold: null_mut(),
            font_italic: null_mut(),
            ui_font: null_mut(),
            ui_font_sm: null_mut(),
            tabs: Vec::new(),
            active: 0,
            next_id: 1,
            tab_anim_x: 0.0,
            tab_anim_w: 0.0,
            tab_anim_init: false,
            tab_switch_ms: 0,
            hover_btn: 0,
            last_anim_ms: now_ms(),
            last_input_ms: now_ms(),
            last_scroll_ms: 0,
            anim_running: false,
            cols: 100,
            rows: 30,
            suggester: Suggester::new(),
        };
        s.rebuild_fonts();
        s
    }

    #[inline]
    fn sc(&self, dp: i32) -> i32 {
        (dp * self.dpi as i32 + 48) / 96
    }

    fn rebuild_fonts(&mut self) {
        unsafe {
            for f in [self.font, self.font_bold, self.font_italic, self.ui_font, self.ui_font_sm] {
                if !f.is_null() {
                    DeleteObject(f);
                }
            }
            let fh = -self.sc(self.font_px_dp);
            let make = |face: &str, h: i32, weight: i32, italic: u32| -> HFONT {
                CreateFontW(h, 0, 0, 0, weight, italic, 0, 0, 1, 0, 0, CLEARTYPE_QUALITY as u32, 0, wide(face).as_ptr())
            };
            let mono = "Cascadia Mono";
            self.font = make(mono, fh, 400, 0);
            if self.font.is_null() { self.font = make("Consolas", fh, 400, 0); }
            self.font_bold = make(mono, fh, 600, 0);
            if self.font_bold.is_null() { self.font_bold = make("Consolas", fh, 600, 0); }
            self.font_italic = make(mono, fh, 400, 1);
            if self.font_italic.is_null() { self.font_italic = make("Consolas", fh, 400, 1); }

            let ui = style::sans_face();
            self.ui_font = make(ui, -self.sc(12), 500, 0);
            self.ui_font_sm = make(ui, -self.sc(11), 400, 0);

            let hdc = GetDC(self.hwnd);
            let old = SelectObject(hdc, self.font);
            let mut tm: TEXTMETRICW = std::mem::zeroed();
            GetTextMetricsW(hdc, &mut tm);
            SelectObject(hdc, old);
            ReleaseDC(self.hwnd, hdc);
            self.cell_w = tm.tmAveCharWidth.max(6);
            self.cell_h = (tm.tmHeight + tm.tmExternalLeading + self.sc(3)).max(14);
        }
    }

    fn grid_size(&self, w: i32, h: i32) -> (usize, usize) {
        let top = self.sc(TITLE_H_DP);
        let bot = self.sc(STATUS_H_DP);
        let avail_w = (w - self.sc(PAD_X_DP) * 2 - self.sc(6)).max(self.cell_w * 8);
        let avail_h = (h - top - bot - self.sc(PAD_Y_DP) * 2).max(self.cell_h * 3);
        ((avail_w / self.cell_w).max(16) as usize, (avail_h / self.cell_h).max(4) as usize)
    }

    fn spawn_tab(&mut self) {
        let id = self.next_id;
        self.next_id += 1;
        let cmd = pty::default_shell_cmd();
        let cwd = std::env::var("USERPROFILE").ok();
        let Ok((pty, rx)) = Pty::spawn(id, self.hwnd as isize, self.cols as i16, self.rows as i16, &cmd, cwd.as_deref()) else {
            return;
        };
        self.tabs.push(Tab {
            id,
            screen: Screen::new(self.cols, self.rows),
            pty,
            rx,
            scroll_target: 0.0,
            scroll_view: 0.0,
            scroll_alpha: 0.0,
            caret_x: 0.0,
            caret_y: 0.0,
            caret_trail_x: 0.0,
            caret_trail_y: 0.0,
            caret_trail_a: 0.0,
            enter_sweep_ms: 0,
            enter_sweep_row: 0,
            sel_anchor: None,
            sel_end: None,
            selecting: false,
            exited: false,
            last_cwd: cwd,
            popup_sel: 0,
            popup_dismissed: false,
            popup_alpha: 0.0,
        });
        self.active = self.tabs.len() - 1;
        self.tab_switch_ms = now_ms();
        self.start_anim();
        self.invalidate();
    }

    fn close_tab(&mut self, idx: usize) {
        if idx >= self.tabs.len() {
            return;
        }
        self.tabs.remove(idx);
        if self.tabs.is_empty() {
            unsafe { PostQuitMessage(0) };
            return;
        }
        if self.active >= self.tabs.len() {
            self.active = self.tabs.len() - 1;
        }
        self.tab_switch_ms = now_ms();
        self.start_anim();
        self.invalidate();
    }

    fn resize_all(&mut self, w: i32, h: i32) {
        let (cols, rows) = self.grid_size(w, h);
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        for t in &mut self.tabs {
            t.screen.resize(cols, rows);
            t.pty.resize(cols as i16, rows as i16);
        }
    }

    fn start_anim(&mut self) {
        self.last_anim_ms = now_ms();
        if !self.anim_running {
            self.anim_running = true;
            unsafe { SetTimer(self.hwnd, ANIM_TIMER, 12, None) };
        }
    }

    fn invalidate(&self) {
        unsafe { InvalidateRect(self.hwnd, null(), 0) };
    }

    fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active)
    }

    fn refresh_suggestions(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            self.suggester.clear();
            return;
        };
        if tab.scroll_target > 0.5 || tab.exited {
            self.suggester.clear();
            return;
        }
        let line = tab.screen.row_text(tab.screen.cy);
        if let Some(cwd) = prompt_cwd(&line) {
            tab.last_cwd = Some(cwd);
        }
        if let Some(p_end) = prompt_end_col(&line) {
            let input: String = line.chars().skip(p_end).collect();
            self.suggester.update(&input, tab.last_cwd.as_deref());
            if tab.popup_sel >= self.suggester.items.len() {
                tab.popup_sel = 0;
            }
        } else {
            self.suggester.clear();
        }
    }

    fn accept_suggestion(&mut self, idx: usize) -> bool {
        let Some(sug) = self.suggester.items.get(idx).cloned() else { return false };
        if sug.suffix.is_empty() {
            return false;
        }
        let now_in = now_ms();
        self.last_input_ms = now_in;
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.scroll_target = 0.0;
            tab.popup_dismissed = false;
            tab.pty.write(sug.suffix.as_bytes());
        }
        self.start_anim();
        true
    }
}

thread_local! {
    static APP: RefCell<Option<AppState>> = const { RefCell::new(None) };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |sh: u32| -> u32 {
        let ca = ((a >> sh) & 255) as f32;
        let cb = ((b >> sh) & 255) as f32;
        (ca + (cb - ca) * t).round().clamp(0.0, 255.0) as u32
    };
    ch(0) | (ch(8) << 8) | (ch(16) << 16)
}

fn to_argb(col: u32, alpha: f32) -> u32 {
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
    let r = col & 255;
    let g = (col >> 8) & 255;
    let b = (col >> 16) & 255;
    (a << 24) | (r << 16) | (g << 8) | b
}

fn token_color(kind: TokenKind, accent: u32, text: u32, light: bool) -> u32 {
    match kind {
        TokenKind::Plain => text,
        TokenKind::Command => mix(accent, if light { rgb(20, 110, 70) } else { rgb(138, 224, 178) }, 0.45),
        TokenKind::Flag => if light { rgb(156, 98, 0) } else { rgb(236, 198, 126) },
        TokenKind::String => if light { rgb(34, 126, 58) } else { rgb(164, 210, 138) },
        TokenKind::Path => if light { rgb(22, 92, 176) } else { rgb(132, 188, 238) },
        TokenKind::Operator => accent,
        TokenKind::Variable => if light { rgb(128, 56, 172) } else { rgb(210, 152, 230) },
        TokenKind::Number => if light { rgb(176, 76, 26) } else { rgb(232, 168, 126) },
    }
}

unsafe fn fill_rect(dc: HDC, r: RECT, col: u32) {
    let br = CreateSolidBrush(col);
    FillRect(dc, &r, br);
    DeleteObject(br);
}

unsafe fn round_path(x: f32, y: f32, w: f32, h: f32, rad: f32) -> *mut GpPath {
    let mut path: *mut GpPath = null_mut();
    GdipCreatePath(FillModeAlternate, &mut path);
    let d = (rad * 2.0).min(w).min(h).max(1.0);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    path
}

unsafe fn gp_fill_round(g: *mut GpGraphics, r: RECT, rad: f32, col: u32, alpha: f32) {
    let (w, h) = ((r.right - r.left) as f32, (r.bottom - r.top) as f32);
    if w <= 0.0 || h <= 0.0 || alpha <= 0.004 {
        return;
    }
    let mut br: *mut GpSolidFill = null_mut();
    GdipCreateSolidFill(to_argb(col, alpha), &mut br);
    if rad <= 0.5 {
        GdipFillRectangle(g, br as *mut GpBrush, r.left as f32, r.top as f32, w, h);
    } else {
        let p = round_path(r.left as f32, r.top as f32, w, h, rad);
        GdipFillPath(g, br as *mut GpBrush, p);
        GdipDeletePath(p);
    }
    GdipDeleteBrush(br as *mut GpBrush);
}

unsafe fn gp_stroke_round(g: *mut GpGraphics, r: RECT, rad: f32, col: u32, alpha: f32, width: f32) {
    let (w, h) = ((r.right - r.left) as f32 - width, (r.bottom - r.top) as f32 - width);
    if w <= 0.0 || h <= 0.0 || alpha <= 0.004 {
        return;
    }
    let mut pen: *mut GpPen = null_mut();
    GdipCreatePen1(to_argb(col, alpha), width, 2, &mut pen);
    if rad <= 0.5 {
        GdipDrawRectangle(g, pen, r.left as f32 + width * 0.5, r.top as f32 + width * 0.5, w, h);
    } else {
        let p = round_path(r.left as f32 + width * 0.5, r.top as f32 + width * 0.5, w, h, rad);
        GdipDrawPath(g, pen, p);
        GdipDeletePath(p);
    }
    GdipDeletePen(pen);
}

unsafe fn gp_line(g: *mut GpGraphics, x0: f32, y0: f32, x1: f32, y1: f32, col: u32, alpha: f32, width: f32) {
    let mut pen: *mut GpPen = null_mut();
    GdipCreatePen1(to_argb(col, alpha), width, 2, &mut pen);
    GdipDrawLine(g, pen, x0, y0, x1, y1);
    GdipDeletePen(pen);
}

unsafe fn draw_ellipsized(dc: HDC, text: &str, mut r: RECT, col: u32, align: u32) {
    SetTextColor(dc, col as COLORREF);
    let mut w = wide(text);
    let len = (w.len() - 1) as i32;
    DrawTextW(dc, w.as_mut_ptr(), len, &mut r, align | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX);
}

fn tab_layout(s: &AppState, w: i32) -> (Vec<RECT>, RECT, [RECT; 3]) {
    let th = s.sc(TITLE_H_DP);
    let btn_w = s.sc(44);
    let win_btns = [
        RECT { left: w - btn_w * 3, top: 0, right: w - btn_w * 2, bottom: th },
        RECT { left: w - btn_w * 2, top: 0, right: w - btn_w, bottom: th },
        RECT { left: w - btn_w, top: 0, right: w, bottom: th },
    ];
    let left_pad = s.sc(12);
    let add_w = s.sc(32);
    let avail = (win_btns[0].left - left_pad - add_w - s.sc(20)).max(s.sc(100));
    let n = s.tabs.len().max(1);
    let tw = (avail / n as i32).clamp(s.sc(120), s.sc(240));
    let mut tabs = Vec::with_capacity(s.tabs.len());
    let mut x = left_pad;
    for _ in 0..s.tabs.len() {
        tabs.push(RECT { left: x, top: s.sc(7), right: x + tw - s.sc(6), bottom: th - s.sc(5) });
        x += tw;
    }
    let add_rect = RECT { left: x + s.sc(2), top: s.sc(9), right: x + add_w, bottom: th - s.sc(7) };
    (tabs, add_rect, win_btns)
}

fn popup_rect(s: &AppState, w: i32, h: i32) -> Option<(RECT, Vec<RECT>)> {
    let tab = s.active_tab()?;
    if tab.popup_dismissed || s.suggester.items.is_empty() || tab.popup_alpha <= 0.02 {
        return None;
    }
    let th = s.sc(TITLE_H_DP);
    let bh = s.sc(STATUS_H_DP);
    let ox = s.sc(PAD_X_DP);
    let oy = th + s.sc(PAD_Y_DP);
    let row_h = s.sc(26);
    let pad = s.sc(6);
    let count = s.suggester.items.len().min(6) as i32;
    let pw = s.sc(380).min((w - ox * 2).max(s.sc(180)));
    let ph = count * row_h + pad * 2;
    let cursor_x = ox + (tab.screen.cx as i32 * s.cell_w).min((w - pw - ox).max(0));
    let cursor_y = oy + tab.screen.cy as i32 * s.cell_h;
    // Place below the cursor line if space allows, otherwise neatly above it.
    let space_below = h - bh - s.sc(6) - (cursor_y + s.cell_h + s.sc(4));
    let py = if space_below >= ph {
        cursor_y + s.cell_h + s.sc(4)
    } else {
        (cursor_y - ph - s.sc(4)).max(th + s.sc(4))
    };
    let card = RECT { left: cursor_x.max(ox), top: py, right: (cursor_x.max(ox) + pw).min(w - ox), bottom: py + ph };
    let rows = (0..count)
        .map(|i| RECT {
            left: card.left + pad,
            top: card.top + pad + i * row_h,
            right: card.right - pad,
            bottom: card.top + pad + (i + 1) * row_h,
        })
        .collect();
    Some((card, rows))
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(hwnd, &mut cr);
    let (w, h) = (cr.right, cr.bottom);
    if w <= 2 || h <= 2 {
        EndPaint(hwnd, &ps);
        return;
    }

    let mdc = CreateCompatibleDC(dc);
    let bmp = CreateCompatibleBitmap(dc, w, h);
    let obmp = SelectObject(mdc, bmp);

    let p = style::pal();
    let light = style::style().light();
    let bg = p.bg;
    let line = p.line;
    let accent = p.accent;
    let text = p.text;
    let dim = p.dim;
    let header_bg = mix(bg, text, if light { 0.055 } else { 0.042 });
    let status_bg = mix(bg, text, if light { 0.04 } else { 0.028 });
    let border_col = mix(line, text, 0.14);

    // Spotless, crisp, distraction-free terminal background (zero monotone screentone over text!).
    fill_rect(mdc, cr, bg);

    APP.with_borrow_mut(|slot| {
        let Some(s) = slot.as_mut() else { return };
        let th = s.sc(TITLE_H_DP);
        let bh = s.sc(STATUS_H_DP);
        let dpr = s.dpi as f32 / 96.0;

        // Clean architectural header & bottom status strip
        fill_rect(mdc, RECT { left: 0, top: 0, right: w, bottom: th }, header_bg);
        fill_rect(mdc, RECT { left: 0, top: th - 1, right: w, bottom: th }, border_col);
        fill_rect(mdc, RECT { left: 0, top: h - bh, right: w, bottom: h }, status_bg);
        fill_rect(mdc, RECT { left: 0, top: h - bh, right: w, bottom: h - bh + 1 }, border_col);

        let (tab_rects, add_rect, win_btns) = tab_layout(s, w);
        if let Some(ar) = tab_rects.get(s.active) {
            if !s.tab_anim_init {
                s.tab_anim_x = ar.left as f32;
                s.tab_anim_w = (ar.right - ar.left) as f32;
                s.tab_anim_init = true;
            }
        }

        // Anti-aliased GDI+ shapes for tabs, window chrome, icons, and hover highlights
        let mut g: *mut GpGraphics = null_mut();
        let has_gp = GdipCreateFromHDC(mdc, &mut g) == 0 && !g.is_null();
        if has_gp {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);

            // Tab pills
            for (i, tr) in tab_rects.iter().enumerate() {
                let is_act = i == s.active;
                let is_hot = s.hover_btn == (100 + i as u8) || s.hover_btn == (200 + i as u8);
                if is_act {
                    gp_fill_round(g, *tr, s.sc(8) as f32, bg, 1.0);
                    gp_stroke_round(g, *tr, s.sc(8) as f32, border_col, 0.9, 1.0);
                    // Subtle accent indicator dot inside active tab
                    let dy = (tr.top + tr.bottom) as f32 * 0.5;
                    let mut br: *mut GpSolidFill = null_mut();
                    GdipCreateSolidFill(to_argb(accent, 0.95), &mut br);
                    let d = s.sc(6) as f32;
                    GdipFillEllipse(g, br as *mut GpBrush, tr.left as f32 + s.sc(10) as f32, dy - d * 0.5, d, d);
                    GdipDeleteBrush(br as *mut GpBrush);
                } else if is_hot {
                    gp_fill_round(g, *tr, s.sc(8) as f32, mix(header_bg, text, 0.08), 1.0);
                }
            }

            // Sliding active tab underline pill
            if !tab_rects.is_empty() {
                let bar = RECT {
                    left: s.tab_anim_x.round() as i32 + s.sc(14),
                    top: th - s.sc(4),
                    right: (s.tab_anim_x + s.tab_anim_w).round() as i32 - s.sc(14),
                    bottom: th - 1,
                };
                if bar.right > bar.left {
                    gp_fill_round(g, bar, s.sc(2) as f32, accent, 1.0);
                }
            }

            // `+` new tab button (crisp vector plus)
            if s.hover_btn == 4 {
                gp_fill_round(g, add_rect, s.sc(7) as f32, mix(header_bg, text, 0.10), 1.0);
            }
            let pcx = (add_rect.left + add_rect.right) as f32 * 0.5;
            let pcy = (add_rect.top + add_rect.bottom) as f32 * 0.5;
            let pa = s.sc(5) as f32;
            let pcol = if s.hover_btn == 4 { accent } else { dim };
            gp_line(g, pcx - pa, pcy, pcx + pa, pcy, pcol, 1.0, 1.5);
            gp_line(g, pcx, pcy - pa, pcx, pcy + pa, pcol, 1.0, 1.5);

            // Crisp vector window buttons (minimize / maximize / close)
            for (i, br) in win_btns.iter().enumerate() {
                let hot = s.hover_btn == (i as u8 + 1);
                if hot {
                    let hc = if i == 2 { rgb(196, 43, 28) } else { mix(header_bg, text, 0.11) };
                    gp_fill_round(g, *br, 0.0, hc, 1.0);
                }
                let ic = if hot && i == 2 { rgb(255, 255, 255) } else { mix(text, dim, 0.25) };
                let cx = (br.left + br.right) as f32 * 0.5;
                let cy = (br.top + br.bottom) as f32 * 0.5;
                let r = s.sc(5) as f32;
                match i {
                    0 => gp_line(g, cx - r, cy + 0.5, cx + r, cy + 0.5, ic, 1.0, 1.25),
                    1 => {
                        let box_r = RECT { left: (cx - r) as i32, top: (cy - r) as i32, right: (cx + r) as i32, bottom: (cy + r) as i32 };
                        gp_stroke_round(g, box_r, 1.5, ic, 1.0, 1.2);
                    }
                    _ => {
                        gp_line(g, cx - r, cy - r, cx + r, cy + r, ic, 1.0, 1.3);
                        gp_line(g, cx + r, cy - r, cx - r, cy + r, ic, 1.0, 1.3);
                    }
                }
            }

            // Tab close `×` vector glyphs
            for (i, tr) in tab_rects.iter().enumerate() {
                if s.tabs.len() > 1 {
                    let cx = tr.right as f32 - s.sc(14) as f32;
                    let cy = (tr.top + tr.bottom) as f32 * 0.5;
                    let r = s.sc(3) as f32;
                    let xc = if s.hover_btn == (200 + i as u8) { accent } else { dim };
                    gp_line(g, cx - r, cy - r, cx + r, cy + r, xc, 0.85, 1.2);
                    gp_line(g, cx + r, cy - r, cx - r, cy + r, xc, 0.85, 1.2);
                }
            }
            GdipDeleteGraphics(g);
        }

        // Subtle screentone RightFade accent ONLY on the active tab pill (not over terminal text!).
        if let Some(tr) = tab_rects.get(s.active) {
            winrust_common::screentone::paint_dc_raw(
                mdc as _,
                [tr.left + 2, tr.top + 2, tr.right - 2, tr.bottom - 2],
                dpr,
                text,
                accent,
                winrust_common::screentone::Shape::RightFade,
                0.40,
            );
        }

        // Crisp ellipsized tab labels
        SetBkMode(mdc, TRANSPARENT as i32);
        SelectObject(mdc, s.ui_font);
        for (i, tr) in tab_rects.iter().enumerate() {
            let is_act = i == s.active;
            let label = format_tab_title(&s.tabs[i].screen.title, s.tabs[i].last_cwd.as_deref());
            let lr = RECT {
                left: tr.left + if is_act { s.sc(22) } else { s.sc(12) },
                top: tr.top,
                right: tr.right - if s.tabs.len() > 1 { s.sc(24) } else { s.sc(10) },
                bottom: tr.bottom,
            };
            draw_ellipsized(mdc, &label, lr, if is_act { text } else { dim }, DT_LEFT);
        }

        // Render terminal grid (batched runs for razor-sharp kerning & high performance!)
        let ox = s.sc(PAD_X_DP);
        let oy = th + s.sc(PAD_Y_DP);
        let cw = s.cell_w;
        let ch = s.cell_h;
        let now = now_ms();

        if let Some(tab) = s.tabs.get(s.active) {
            let scroll_off = tab.scroll_view.round().max(0.0) as usize;
            let sb_len = tab.screen.scrollback.len();
            let sel_norm = match (tab.sel_anchor, tab.sel_end) {
                (Some(a), Some(b)) if a != b => Some(if a <= b { (a, b) } else { (b, a) }),
                _ => None,
            };

            let active_row_str = if scroll_off == 0 { Some(tab.screen.row_text(tab.screen.cy)) } else { None };
            let hl_tokens = active_row_str.as_deref().and_then(|line| {
                let start = prompt_end_col(line)?;
                Some((start, highlight_command(line, start)))
            });

            // Soft left-gutter accent indicator beside the active prompt line
            if scroll_off == 0 && !tab.exited {
                let ay = oy + tab.screen.cy as i32 * ch;
                let breath = 0.65 + 0.35 * ((now as f32 / 900.0) * std::f32::consts::PI).sin().abs();
                fill_rect(mdc, RECT { left: s.sc(5), top: ay + s.sc(3), right: s.sc(8), bottom: ay + ch - s.sc(3) }, mix(bg, accent, breath));
            }

            // Enter-line smooth gradient accent sweep beam
            let sweep_elapsed = now.saturating_sub(tab.enter_sweep_ms);
            if tab.enter_sweep_ms != 0 && sweep_elapsed < 360 && scroll_off == 0 {
                let p_sw = sweep_elapsed as f32 / 360.0;
                let row_y = oy + tab.enter_sweep_row as i32 * ch;
                let beam_w = ((w - ox * 2) as f32 * (0.20 + 0.45 * (1.0 - p_sw))) as i32;
                let beam_x = ox + ((w - ox * 2) as f32 * p_sw) as i32 - beam_w / 2;
                let gl = beam_x.max(ox);
                let gr = (beam_x + beam_w).min(w - ox);
                if gr > gl {
                    fill_rect(mdc, RECT { left: gl, top: row_y, right: gr, bottom: row_y + ch }, mix(bg, accent, 0.28 * (1.0 - p_sw)));
                }
            }

            // Draw cells with run-length batching of identical (fg, bg, bold)
            let mut run_buf = String::with_capacity(tab.screen.cols);
            let mut u16_buf = Vec::<u16>::with_capacity(tab.screen.cols);

            for r in 0..tab.screen.rows {
                let cells = tab.screen.visible_row(r, scroll_off);
                let abs_r = sb_len.saturating_sub(scroll_off) + r;
                let ry = oy + r as i32 * ch;
                let is_cur_row = scroll_off == 0 && r == tab.screen.cy;

                let mut c = 0usize;
                while c < cells.len() {
                    let cell = &cells[c];
                    let resolve = |col_idx: usize, ce: &vt::Cell| -> (u32, u32, bool) {
                        let selected = sel_norm.is_some_and(|(s0, e0)| (abs_r, col_idx) >= s0 && (abs_r, col_idx) <= e0);
                        let mut fg = if ce.attr.fg == DEFAULT_FG { text } else { ce.attr.fg };
                        let mut cbg = ce.attr.bg;
                        if ce.attr.inverse {
                            let tmp = fg;
                            fg = if cbg == DEFAULT_BG { bg } else { cbg };
                            cbg = tmp;
                        }
                        if selected {
                            cbg = mix(bg, accent, 0.55);
                            fg = rgb(255, 255, 255);
                        } else if is_cur_row && ce.attr.fg == DEFAULT_FG {
                            if let Some((start, ref kinds)) = hl_tokens {
                                if col_idx < start.saturating_sub(1) {
                                    fg = mix(accent, text, 0.22); // crisp accented prompt badge!
                                } else if col_idx >= start && col_idx < kinds.len() && kinds[col_idx] != TokenKind::Plain {
                                    fg = token_color(kinds[col_idx], accent, text, light);
                                }
                            }
                        }
                        if ce.attr.dim {
                            fg = mix(fg, bg, 0.45);
                        }
                        (fg, cbg, ce.attr.bold)
                    };

                    let (fg, cbg, bold) = resolve(c, cell);
                    let start_c = c;
                    run_buf.clear();
                    run_buf.push(if cell.ch == '\0' { ' ' } else { cell.ch });
                    c += 1;
                    while c < cells.len() {
                        let (nf, nb, nbold) = resolve(c, &cells[c]);
                        if nf == fg && nb == cbg && nbold == bold {
                            run_buf.push(if cells[c].ch == '\0' { ' ' } else { cells[c].ch });
                            c += 1;
                        } else {
                            break;
                        }
                    }

                    let x0 = ox + start_c as i32 * cw;
                    let rw = (c - start_c) as i32 * cw;
                    if cbg != DEFAULT_BG {
                        fill_rect(mdc, RECT { left: x0, top: ry, right: x0 + rw, bottom: ry + ch }, cbg);
                    }
                    if run_buf.bytes().any(|b| b != b' ') {
                        SelectObject(mdc, if bold { s.font_bold } else { s.font });
                        SetTextColor(mdc, fg as COLORREF);
                        u16_buf.clear();
                        u16_buf.extend(run_buf.encode_utf16());
                        TextOutW(mdc, x0, ry, u16_buf.as_ptr(), u16_buf.len() as i32);
                    }
                }
            }

            // Inline predictive ghost suggestion text right after the cursor!
            if scroll_off == 0 && !tab.exited {
                if let Some(ghost) = s.suggester.inline_ghost() {
                    let gx = ox + tab.screen.cx as i32 * cw;
                    let gy = oy + tab.screen.cy as i32 * ch;
                    let max_chars = ((w - gx - ox).max(0) / cw) as usize;
                    if max_chars > 0 {
                        let clipped: String = ghost.chars().take(max_chars).collect();
                        let gcol = mix(bg, dim, 0.72);
                        SelectObject(mdc, s.font_italic);
                        SetTextColor(mdc, gcol as COLORREF);
                        let gw = wide(&clipped);
                        TextOutW(mdc, gx, gy, gw.as_ptr(), (gw.len() - 1) as i32);
                    }
                }
            }

            // Smooth gliding breathing caret + subtle motion trail on navigation
            if scroll_off == 0 && tab.screen.cursor_visible && !tab.exited {
                let blink_t = now.saturating_sub(s.last_input_ms);
                let pulse = if blink_t < 550 {
                    1.0
                } else {
                    0.45 + 0.55 * ((blink_t as f32 / BLINK_MS as f32) * std::f32::consts::PI).cos().abs()
                };
                if tab.caret_trail_a > 0.04 {
                    let lx = ox + tab.caret_x.min(tab.caret_trail_x).round() as i32;
                    let rx = ox + tab.caret_x.max(tab.caret_trail_x).round() as i32 + s.sc(2);
                    let ty = oy + tab.caret_y.round() as i32;
                    fill_rect(mdc, RECT { left: lx, top: ty + s.sc(3), right: rx, bottom: ty + ch - s.sc(3) }, mix(bg, accent, tab.caret_trail_a * 0.38));
                }
                let cx_px = ox + tab.caret_x.round() as i32;
                let cy_px = oy + tab.caret_y.round() as i32;
                let caret_c = mix(bg, accent, 0.30 + 0.70 * pulse);
                let cw_bar = (cw / 4).max(s.sc(2));
                fill_rect(mdc, RECT { left: cx_px, top: cy_px + s.sc(2), right: cx_px + cw_bar, bottom: cy_px + ch - s.sc(2) }, caret_c);
            }

            // Smooth fading vertical scrollbar thumb
            if sb_len > 0 && tab.scroll_alpha > 0.02 {
                let track_h = (h - th - bh - s.sc(12)).max(24) as f32;
                let vis = tab.screen.rows as f32;
                let tot = sb_len as f32 + vis;
                let thumb_h = (track_h * (vis / tot)).max(s.sc(24) as f32);
                let frac = 1.0 - (tab.scroll_view / sb_len as f32).clamp(0.0, 1.0);
                let ty = th as f32 + s.sc(6) as f32 + (track_h - thumb_h) * frac;
                let sr = RECT { left: w - s.sc(8), top: ty.round() as i32, right: w - s.sc(3), bottom: (ty + thumb_h).round() as i32 };
                let mut sg: *mut GpGraphics = null_mut();
                if GdipCreateFromHDC(mdc, &mut sg) == 0 && !sg.is_null() {
                    GdipSetSmoothingMode(sg, SmoothingModeAntiAlias);
                    gp_fill_round(sg, sr, 2.5, accent, tab.scroll_alpha * 0.65);
                    GdipDeleteGraphics(sg);
                }
            }
        }

        // Floating suggestion popup card (real-time history + cmdlets + paths!)
        if let Some((card, rows)) = popup_rect(s, w, h) {
            let tab_sel = s.active_tab().map_or(0, |t| t.popup_sel);
            let p_a = s.active_tab().map_or(0.0, |t| t.popup_alpha);
            let mut pg: *mut GpGraphics = null_mut();
            if GdipCreateFromHDC(mdc, &mut pg) == 0 && !pg.is_null() {
                GdipSetSmoothingMode(pg, SmoothingModeAntiAlias);
                GdipSetPixelOffsetMode(pg, PixelOffsetModeHalf);
                gp_fill_round(pg, card, s.sc(10) as f32, mix(bg, text, if light { 0.03 } else { 0.06 }), 0.96 * p_a);
                gp_stroke_round(pg, card, s.sc(10) as f32, border_col, 0.92 * p_a, 1.0);
                if let Some(sr) = rows.get(tab_sel) {
                    gp_fill_round(pg, *sr, s.sc(6) as f32, accent, 0.22 * p_a);
                }
                GdipDeleteGraphics(pg);
            }
            if let Some(sr) = rows.get(tab_sel) {
                winrust_common::screentone::paint_dc_raw(
                    mdc as _,
                    [sr.left + 1, sr.top + 1, sr.right - 1, sr.bottom - 1],
                    dpr,
                    text,
                    accent,
                    winrust_common::screentone::Shape::RightFade,
                    0.32 * p_a,
                );
            }
            SelectObject(mdc, s.ui_font_sm);
            for (i, (sug, rr)) in s.suggester.items.iter().zip(rows.iter()).enumerate() {
                let on = i == tab_sel;
                let badge_col = match sug.kind {
                    SugKind::History => mix(accent, text, 0.2),
                    SugKind::Command => if light { rgb(22, 118, 72) } else { rgb(142, 222, 178) },
                    SugKind::Dir => if light { rgb(22, 92, 176) } else { rgb(132, 188, 238) },
                    SugKind::File => dim,
                };
                draw_ellipsized(mdc, sug.kind.badge(), RECT { left: rr.left + s.sc(8), top: rr.top, right: rr.left + s.sc(48), bottom: rr.bottom }, badge_col, DT_LEFT);
                draw_ellipsized(mdc, &sug.label, RECT { left: rr.left + s.sc(52), top: rr.top, right: rr.right - s.sc(8), bottom: rr.bottom }, if on { text } else { mix(text, dim, 0.35) }, DT_LEFT);
            }
        }

        // Bottom status strip
        SelectObject(mdc, s.ui_font_sm);
        let cwd_txt = s.active_tab().and_then(|t| t.last_cwd.as_deref()).unwrap_or("~");
        draw_ellipsized(mdc, cwd_txt, RECT { left: s.sc(14), top: h - bh, right: w / 2, bottom: h }, mix(dim, text, 0.18), DT_LEFT);
        let right_txt = if s.suggester.inline_ghost().is_some() {
            format!("→ / Tab accept   ·   {}×{}   ·   UTF-8", s.cols, s.rows)
        } else {
            format!("PowerShell   ·   {}×{}   ·   UTF-8", s.cols, s.rows)
        };
        draw_ellipsized(mdc, &right_txt, RECT { left: w / 2, top: h - bh, right: w - s.sc(14), bottom: h }, dim, 0x0000_0002 /* DT_RIGHT */);
    });

    BitBlt(dc, 0, 0, w, h, mdc, 0, 0, 0x00CC_0020);
    SelectObject(mdc, obmp);
    DeleteObject(bmp);
    DeleteDC(mdc);
    EndPaint(hwnd, &ps);
}

unsafe fn step_anim(hwnd: HWND) {
    let mut keep_going = false;
    APP.with_borrow_mut(|slot| {
        let Some(s) = slot.as_mut() else { return };
        let now = now_ms();
        let dt = (now.saturating_sub(s.last_anim_ms) as f32 / 1000.0).clamp(0.004, 0.05);
        s.last_anim_ms = now;

        let mut cr: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut cr);
        let (tab_rects, _, _) = tab_layout(s, cr.right);
        if let Some(ar) = tab_rects.get(s.active) {
            let tx = ar.left as f32;
            let tw = (ar.right - ar.left) as f32;
            let k = 1.0 - (-dt * 20.0).exp();
            s.tab_anim_x += (tx - s.tab_anim_x) * k;
            s.tab_anim_w += (tw - s.tab_anim_w) * k;
            if (tx - s.tab_anim_x).abs() > 0.35 || (tw - s.tab_anim_w).abs() > 0.35 {
                keep_going = true;
            } else {
                s.tab_anim_x = tx;
                s.tab_anim_w = tw;
            }
        }

        let cw = s.cell_w as f32;
        let ch = s.cell_h as f32;
        let has_sugs = !s.suggester.items.is_empty();
        let scroll_recent = now.saturating_sub(s.last_scroll_ms) < 1200;

        if let Some(tab) = s.tabs.get_mut(s.active) {
            let tcx = tab.screen.cx as f32 * cw;
            let tcy = tab.screen.cy as f32 * ch;
            let move_d = (tcx - tab.caret_x).abs();
            if move_d > cw * 0.6 && (tcy - tab.caret_y).abs() < ch * 0.5 {
                tab.caret_trail_x = tab.caret_x;
                tab.caret_trail_y = tab.caret_y;
                tab.caret_trail_a = 1.0;
            }
            let kc = 1.0 - (-dt * 28.0).exp();
            tab.caret_x += (tcx - tab.caret_x) * kc;
            tab.caret_y += (tcy - tab.caret_y) * kc;
            tab.caret_trail_a *= (-dt * 11.0).exp();
            if tab.caret_trail_a < 0.02 {
                tab.caret_trail_a = 0.0;
            } else {
                keep_going = true;
            }
            if (tcx - tab.caret_x).abs() > 0.3 || (tcy - tab.caret_y).abs() > 0.3 {
                keep_going = true;
            } else {
                tab.caret_x = tcx;
                tab.caret_y = tcy;
            }

            let ks = 1.0 - (-dt * 18.0).exp();
            tab.scroll_view += (tab.scroll_target - tab.scroll_view) * ks;
            if (tab.scroll_target - tab.scroll_view).abs() > 0.06 {
                keep_going = true;
            } else {
                tab.scroll_view = tab.scroll_target;
            }

            let sa_tgt = if scroll_recent && !tab.screen.scrollback.is_empty() { 1.0 } else { 0.0 };
            tab.scroll_alpha += (sa_tgt - tab.scroll_alpha) * (1.0 - (-dt * 8.0).exp());
            if (sa_tgt - tab.scroll_alpha).abs() > 0.02 {
                keep_going = true;
            } else {
                tab.scroll_alpha = sa_tgt;
            }

            let pa_tgt = if has_sugs && !tab.popup_dismissed { 1.0 } else { 0.0 };
            tab.popup_alpha += (pa_tgt - tab.popup_alpha) * (1.0 - (-dt * 16.0).exp());
            if (pa_tgt - tab.popup_alpha).abs() > 0.02 {
                keep_going = true;
            } else {
                tab.popup_alpha = pa_tgt;
            }

            if tab.enter_sweep_ms != 0 && now.saturating_sub(tab.enter_sweep_ms) < 380 {
                keep_going = true;
            }
            if !tab.exited && now.saturating_sub(s.last_input_ms) < 12_000 {
                keep_going = true;
            }
        }

        if !keep_going {
            s.anim_running = false;
            KillTimer(hwnd, ANIM_TIMER);
        }
        s.invalidate();
    });
}

unsafe fn set_clipboard_text(hwnd: HWND, text: &str) {
    if text.is_empty() || OpenClipboard(hwnd) == 0 {
        return;
    }
    EmptyClipboard();
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let hmem = GlobalAlloc(GMEM_MOVEABLE, utf16.len() * 2);
    if !hmem.is_null() {
        let ptr = GlobalLock(hmem) as *mut u16;
        if !ptr.is_null() {
            std::ptr::copy_nonoverlapping(utf16.as_ptr(), ptr, utf16.len());
            GlobalUnlock(hmem);
            SetClipboardData(CF_UNICODETEXT, hmem as HANDLE);
        }
    }
    CloseClipboard();
}

unsafe fn get_clipboard_text(hwnd: HWND) -> Option<String> {
    if OpenClipboard(hwnd) == 0 {
        return None;
    }
    let h = GetClipboardData(CF_UNICODETEXT);
    let out = if !h.is_null() {
        let ptr = GlobalLock(h as _) as *const u16;
        if !ptr.is_null() {
            let mut len = 0usize;
            while *ptr.add(len) != 0 {
                len += 1;
            }
            let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
            GlobalUnlock(h as _);
            Some(s)
        } else {
            None
        }
    } else {
        None
    };
    CloseClipboard();
    out
}

unsafe fn apply_window_theme(hwnd: HWND) {
    let p = style::pal();
    let dark: i32 = if style::style().light() { 0 } else { 1 };
    let _ = DwmSetWindowAttribute(hwnd, 20, &dark as *const i32 as _, 4);
    let corner: i32 = 2; // DWMWCP_ROUND
    let _ = DwmSetWindowAttribute(hwnd, 33, &corner as *const i32 as _, 4);
    let border_c: u32 = mix(p.line, p.text, 0.16);
    let _ = DwmSetWindowAttribute(hwnd, 34, &border_c as *const u32 as _, 4);
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == style::msg() {
        style::reload();
        apply_window_theme(hwnd);
        InvalidateRect(hwnd, null(), 0);
        return 0;
    }
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            paint(hwnd);
            return 0;
        }
        WM_DPICHANGED => {
            let new_dpi = (wp & 0xffff) as u32;
            let nr = &*(lp as *const RECT);
            SetWindowPos(hwnd, null_mut(), nr.left, nr.top, nr.right - nr.left, nr.bottom - nr.top, 0x0004 | 0x0010);
            APP.with_borrow_mut(|slot| {
                if let Some(s) = slot.as_mut() {
                    s.dpi = new_dpi.max(96);
                    s.rebuild_fonts();
                    s.resize_all(nr.right - nr.left, nr.bottom - nr.top);
                    s.invalidate();
                }
            });
            return 0;
        }
        WM_SIZE => {
            let w = (lp & 0xffff) as i16 as i32;
            let h = ((lp >> 16) & 0xffff) as i16 as i32;
            APP.with_borrow_mut(|slot| {
                if let Some(s) = slot.as_mut() {
                    s.resize_all(w, h);
                    s.invalidate();
                }
            });
            return 0;
        }
        WM_NCHITTEST => {
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut cr);
            let mut wr: RECT = std::mem::zeroed();
            GetWindowRect(hwnd, &mut wr);
            let sx = (lp & 0xffff) as i16 as i32;
            let sy = ((lp >> 16) & 0xffff) as i16 as i32;
            let lx = sx - wr.left;
            let ly = sy - wr.top;
            let border = 7;
            if IsZoomed(hwnd) == 0 {
                let left = lx < border;
                let right = lx >= cr.right - border;
                let top = ly < border;
                let bot = ly >= cr.bottom - border;
                if top && left { return 13; }
                if top && right { return 14; }
                if bot && left { return 16; }
                if bot && right { return 17; }
                if left { return 10; }
                if right { return 11; }
                if top { return 12; }
                if bot { return 15; }
            }
            let hit_caption = APP.with_borrow(|slot| {
                let Some(s) = slot.as_ref() else { return false };
                let th = s.sc(TITLE_H_DP);
                if ly >= th {
                    return false;
                }
                let (tabs, add_r, wins) = tab_layout(s, cr.right);
                let inside = |r: &RECT| lx >= r.left && lx < r.right && ly >= r.top && ly < r.bottom;
                !tabs.iter().any(inside) && !inside(&add_r) && !wins.iter().any(inside)
            });
            if hit_caption {
                return 2;
            }
            return 1;
        }
        WM_PTY_DATA => {
            let id = wp;
            let (accent, light) = (style::pal().accent, style::style().light());
            APP.with_borrow_mut(|slot| {
                if let Some(s) = slot.as_mut() {
                    if let Some(tab) = s.tabs.iter_mut().find(|t| t.id == id) {
                        while let Ok(chunk) = tab.rx.try_recv() {
                            tab.screen.feed(&chunk, accent, light);
                        }
                        if tab.scroll_target > tab.screen.scrollback.len() as f32 {
                            tab.scroll_target = tab.screen.scrollback.len() as f32;
                        }
                    }
                    s.refresh_suggestions();
                    s.start_anim();
                    s.invalidate();
                }
            });
            return 0;
        }
        WM_PTY_EXIT => {
            let id = wp;
            APP.with_borrow_mut(|slot| {
                if let Some(s) = slot.as_mut() {
                    if let Some(tab) = s.tabs.iter_mut().find(|t| t.id == id) {
                        tab.exited = true;
                        tab.screen.feed(b"\r\n\x1b[90m[process exited]\x1b[0m", style::pal().accent, style::style().light());
                    }
                    s.invalidate();
                }
            });
            return 0;
        }
        WM_TIMER if wp == ANIM_TIMER => {
            step_anim(hwnd);
            return 0;
        }
        WM_MOUSEWHEEL => {
            let delta = (wp >> 16) as i16 as f32 / 120.0;
            APP.with_borrow_mut(|slot| {
                if let Some(s) = slot.as_mut() {
                    s.last_scroll_ms = now_ms();
                    if let Some(tab) = s.active_tab_mut() {
                        let max_sb = tab.screen.scrollback.len() as f32;
                        tab.scroll_target = (tab.scroll_target + delta * 3.0).clamp(0.0, max_sb);
                    }
                    s.start_anim();
                }
            });
            return 0;
        }
        WM_MOUSEMOVE => {
            let x = (lp & 0xffff) as i16 as i32;
            let y = ((lp >> 16) & 0xffff) as i16 as i32;
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut cr);
            APP.with_borrow_mut(|slot| {
                let Some(s) = slot.as_mut() else { return };
                let (tabs, add_r, wins) = tab_layout(s, cr.right);
                let inside = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
                let mut hbtn = 0u8;
                for (i, r) in wins.iter().enumerate() {
                    if inside(r) { hbtn = i as u8 + 1; }
                }
                if inside(&add_r) { hbtn = 4; }
                for (i, tr) in tabs.iter().enumerate() {
                    if inside(tr) {
                        if s.tabs.len() > 1 && x >= tr.right - s.sc(24) {
                            hbtn = 200 + i as u8;
                        } else {
                            hbtn = 100 + i as u8;
                        }
                    }
                }
                if hbtn != s.hover_btn {
                    s.hover_btn = hbtn;
                    s.invalidate();
                }
                let (th, pad_x, pad_y, cw, ch) = (s.sc(TITLE_H_DP), s.sc(PAD_X_DP), s.sc(PAD_Y_DP), s.cell_w, s.cell_h);
                if let Some(tab) = s.tabs.get_mut(s.active) {
                    if tab.selecting {
                        let col = ((x - pad_x).max(0) / cw) as usize;
                        let row = ((y - th - pad_y).max(0) / ch) as usize;
                        let abs_r = tab.screen.scrollback.len().saturating_sub(tab.scroll_view.round() as usize) + row.min(tab.screen.rows - 1);
                        tab.sel_end = Some((abs_r, col.min(tab.screen.cols - 1)));
                        s.invalidate();
                    }
                }
            });
            return 0;
        }
        WM_LBUTTONDOWN => {
            let x = (lp & 0xffff) as i16 as i32;
            let y = ((lp >> 16) & 0xffff) as i16 as i32;
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut cr);
            APP.with_borrow_mut(|slot| {
                let Some(s) = slot.as_mut() else { return };
                let (tabs, add_r, wins) = tab_layout(s, cr.right);
                let inside = |r: &RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
                if inside(&wins[0]) { SendMessageW(hwnd, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0); return; }
                if inside(&wins[1]) {
                    let cmd = if IsZoomed(hwnd) != 0 { SC_RESTORE } else { SC_MAXIMIZE };
                    SendMessageW(hwnd, WM_SYSCOMMAND, cmd as usize, 0);
                    return;
                }
                if inside(&wins[2]) { SendMessageW(hwnd, WM_CLOSE, 0, 0); return; }
                if inside(&add_r) { s.spawn_tab(); return; }
                for (i, tr) in tabs.iter().enumerate() {
                    if inside(tr) {
                        if s.tabs.len() > 1 && x >= tr.right - s.sc(24) {
                            s.close_tab(i);
                        } else {
                            s.active = i;
                            s.refresh_suggestions();
                            s.start_anim();
                            s.invalidate();
                        }
                        return;
                    }
                }
                // Check floating suggestion popup clicks
                if let Some((_card, rows)) = popup_rect(s, cr.right, cr.bottom) {
                    for (i, rr) in rows.iter().enumerate() {
                        if inside(rr) {
                            s.accept_suggestion(i);
                            return;
                        }
                    }
                }
                let (th, bh, pad_x, pad_y, cw, ch) = (s.sc(TITLE_H_DP), s.sc(STATUS_H_DP), s.sc(PAD_X_DP), s.sc(PAD_Y_DP), s.cell_w, s.cell_h);
                if y >= th && y < cr.bottom - bh {
                    let col = ((x - pad_x).max(0) / cw) as usize;
                    let row = ((y - th - pad_y).max(0) / ch) as usize;
                    if let Some(tab) = s.tabs.get_mut(s.active) {
                        let abs_r = tab.screen.scrollback.len().saturating_sub(tab.scroll_view.round() as usize) + row.min(tab.screen.rows - 1);
                        let pt = (abs_r, col.min(tab.screen.cols - 1));
                        tab.sel_anchor = Some(pt);
                        tab.sel_end = Some(pt);
                        tab.selecting = true;
                        SetCapture(hwnd);
                        s.invalidate();
                    }
                }
            });
            return 0;
        }
        WM_LBUTTONUP => {
            APP.with_borrow_mut(|slot| {
                if let Some(s) = slot.as_mut() {
                    if let Some(tab) = s.active_tab_mut() {
                        if tab.selecting {
                            tab.selecting = false;
                            ReleaseCapture();
                        }
                    }
                }
            });
            return 0;
        }
        WM_RBUTTONUP => {
            if let Some(txt) = get_clipboard_text(hwnd) {
                APP.with_borrow_mut(|slot| {
                    if let Some(s) = slot.as_mut() {
                        if let Some(tab) = s.active_tab_mut() {
                            tab.scroll_target = 0.0;
                            tab.pty.write(txt.as_bytes());
                        }
                        s.start_anim();
                    }
                });
            }
            return 0;
        }
        WM_KEYDOWN => {
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
            let shift = GetKeyState(VK_SHIFT as i32) < 0;
            let alt = GetKeyState(VK_MENU as i32) < 0;
            let vk = wp as u16;
            if ctrl && shift {
                match vk {
                    0x54 => { APP.with_borrow_mut(|s| if let Some(a) = s.as_mut() { a.spawn_tab(); }); return 0; }
                    0x57 => { APP.with_borrow_mut(|s| if let Some(a) = s.as_mut() { let i = a.active; a.close_tab(i); }); return 0; }
                    0x43 => {
                        let copied = APP.with_borrow(|s| {
                            let tab = s.as_ref()?.active_tab()?;
                            let (a, b) = (tab.sel_anchor?, tab.sel_end?);
                            if a == b { return None; }
                            Some(tab.screen.extract_text(a, b))
                        });
                        if let Some(txt) = copied {
                            set_clipboard_text(hwnd, &txt);
                        }
                        return 0;
                    }
                    0x56 => {
                        if let Some(txt) = get_clipboard_text(hwnd) {
                            APP.with_borrow_mut(|slot| if let Some(s) = slot.as_mut() {
                                if let Some(tab) = s.active_tab_mut() {
                                    tab.scroll_target = 0.0;
                                    tab.pty.write(txt.as_bytes());
                                }
                                s.start_anim();
                            });
                        }
                        return 0;
                    }
                    _ => {}
                }
            }
            if ctrl && vk == VK_TAB {
                APP.with_borrow_mut(|slot| {
                    if let Some(s) = slot.as_mut() && s.tabs.len() > 1 {
                        s.active = (s.active + if shift { s.tabs.len() - 1 } else { 1 }) % s.tabs.len();
                        s.refresh_suggestions();
                        s.start_anim();
                        s.invalidate();
                    }
                });
                return 0;
            }
            // Ctrl+Space opens/cycles suggestions popup
            if ctrl && vk == VK_SPACE {
                APP.with_borrow_mut(|slot| {
                    if let Some(s) = slot.as_mut() {
                        if let Some(tab) = s.active_tab_mut() {
                            tab.popup_dismissed = false;
                        }
                        s.refresh_suggestions();
                        s.start_anim();
                    }
                });
                return 0;
            }
            // Alt+Up/Down or Ctrl+P/N cycles floating popup without stealing PowerShell Up/Down history
            if (alt && matches!(vk, VK_UP | VK_DOWN)) || (ctrl && matches!(vk, 0x4E | 0x50)) {
                let down = vk == VK_DOWN || vk == 0x4E;
                let handled = APP.with_borrow_mut(|slot| {
                    let Some(s) = slot.as_mut() else { return false };
                    let n = s.suggester.items.len();
                    if n == 0 { return false; }
                    if let Some(tab) = s.active_tab_mut() {
                        tab.popup_dismissed = false;
                        tab.popup_sel = if down { (tab.popup_sel + 1) % n } else { (tab.popup_sel + n - 1) % n };
                    }
                    s.start_anim();
                    true
                });
                if handled { return 0; }
            }
            // Esc dismisses popup if visible before forwarding Escape to shell
            if vk == VK_ESCAPE {
                let dismissed = APP.with_borrow_mut(|slot| {
                    let Some(s) = slot.as_mut() else { return false };
                    if s.suggester.items.is_empty() { return false; }
                    if let Some(tab) = s.active_tab_mut() {
                        if !tab.popup_dismissed {
                            tab.popup_dismissed = true;
                            s.start_anim();
                            return true;
                        }
                    }
                    false
                });
                if dismissed { return 0; }
            }
            // Right arrow accepts inline ghost suggestion when cursor is at the end of typed input
            if vk == VK_RIGHT && !ctrl && !alt {
                let accepted = APP.with_borrow_mut(|slot| {
                    let Some(s) = slot.as_mut() else { return false };
                    if s.suggester.inline_ghost().is_none() { return false; }
                    let at_eol = s.active_tab().is_some_and(|tab| {
                        let line = tab.screen.row_text(tab.screen.cy);
                        tab.screen.cx >= line.chars().count()
                    });
                    if at_eol { s.accept_suggestion(0) } else { false }
                });
                if accepted { return 0; }
            }
            // Tab accepts active popup suggestion (otherwise passes straight to PowerShell tab-complete)
            if vk == VK_TAB && !ctrl && !shift && !alt {
                let accepted = APP.with_borrow_mut(|slot| {
                    let Some(s) = slot.as_mut() else { return false };
                    let (dismissed, sel) = s.active_tab().map_or((true, 0), |t| (t.popup_dismissed, t.popup_sel));
                    if !dismissed && !s.suggester.items.is_empty() {
                        s.accept_suggestion(sel)
                    } else {
                        false
                    }
                });
                if accepted { return 0; }
            }
            // Ctrl+Plus / Ctrl+Minus / Ctrl+0 font zoom
            if ctrl && matches!(vk, 0xBB | 0xBD | 0x30) {
                APP.with_borrow_mut(|slot| {
                    if let Some(s) = slot.as_mut() {
                        match vk {
                            0xBB => s.font_px_dp = (s.font_px_dp + 1).min(28),
                            0xBD => s.font_px_dp = (s.font_px_dp - 1).max(10),
                            _ => s.font_px_dp = 14,
                        }
                        s.rebuild_fonts();
                        let mut cr: RECT = std::mem::zeroed();
                        GetClientRect(hwnd, &mut cr);
                        s.resize_all(cr.right, cr.bottom);
                        s.invalidate();
                    }
                });
                return 0;
            }
            let seq: Option<&[u8]> = match vk {
                VK_UP => Some(b"\x1b[A"),
                VK_DOWN => Some(b"\x1b[B"),
                VK_RIGHT => Some(b"\x1b[C"),
                VK_LEFT => Some(b"\x1b[D"),
                VK_HOME => Some(b"\x1b[H"),
                VK_END => Some(b"\x1b[F"),
                VK_INSERT => Some(b"\x1b[2~"),
                VK_DELETE => Some(b"\x1b[3~"),
                VK_PRIOR => Some(b"\x1b[5~"),
                VK_NEXT => Some(b"\x1b[6~"),
                VK_BACK => Some(b"\x7f"),
                VK_ESCAPE => Some(b"\x1b"),
                VK_TAB => Some(b"\t"),
                VK_RETURN => Some(b"\r"),
                _ => None,
            };
            if let Some(bytes) = seq {
                APP.with_borrow_mut(|slot| {
                    if let Some(s) = slot.as_mut() {
                        let now_in = now_ms();
                        s.last_input_ms = now_in;
                        // Record executed command into persistent suggestion history
                        if vk == VK_RETURN {
                            let cmd_to_save = s.active_tab().and_then(|tab| {
                                let line = tab.screen.row_text(tab.screen.cy);
                                let start = prompt_end_col(&line)?;
                                let cmd: String = line.chars().skip(start).collect();
                                let t = cmd.trim();
                                (!t.is_empty()).then(|| t.to_string())
                            });
                            if let Some(cmd) = cmd_to_save {
                                s.suggester.record(&cmd);
                            }
                        }
                        if let Some(tab) = s.active_tab_mut() {
                            tab.scroll_target = 0.0;
                            tab.sel_anchor = None;
                            tab.sel_end = None;
                            if vk == VK_RETURN {
                                tab.enter_sweep_ms = now_in;
                                tab.enter_sweep_row = tab.screen.cy;
                                tab.popup_dismissed = true;
                            }
                            tab.pty.write(bytes);
                        }
                        s.start_anim();
                    }
                });
                return 0;
            }
        }
        WM_CHAR => {
            let code = wp as u32;
            if matches!(code, 8 | 9 | 13 | 27) {
                return 0;
            }
            if let Some(ch) = char::from_u32(code) {
                let mut buf = [0u8; 4];
                let s_utf8 = ch.encode_utf8(&mut buf);
                APP.with_borrow_mut(|slot| {
                    if let Some(s) = slot.as_mut() {
                        s.last_input_ms = now_ms();
                        if let Some(tab) = s.active_tab_mut() {
                            tab.scroll_target = 0.0;
                            tab.sel_anchor = None;
                            tab.sel_end = None;
                            tab.popup_dismissed = false;
                            tab.pty.write(s_utf8.as_bytes());
                        }
                        s.start_anim();
                    }
                });
            }
            return 0;
        }
        WM_DESTROY => {
            APP.with_borrow_mut(|slot| *slot = None);
            PostQuitMessage(0);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn main() {
    unsafe {
        // CRITICAL: enable Per-Monitor V2 DPI awareness so text & UI render razor-sharp on HiDPI displays!
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let (mut tok, mut inp): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
        inp.GdiplusVersion = 1;
        GdiplusStartup(&mut tok, &inp, null_mut());

        let hi = GetModuleHandleW(null());
        let cls_w = wide(CLASS_NAME);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hi,
            hCursor: LoadCursorW(null_mut(), IDC_IBEAM),
            lpszClassName: cls_w.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);

        let w = 1040;
        let h = 660;
        let sw = GetSystemMetrics(0);
        let sh = GetSystemMetrics(1);
        let title_w = wide("WinRust Term");
        let hwnd = CreateWindowExW(
            0,
            cls_w.as_ptr(),
            title_w.as_ptr(),
            WS_POPUP | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX,
            (sw - w) / 2,
            (sh - h) / 2,
            w,
            h,
            null_mut(),
            null_mut(),
            hi,
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        apply_window_theme(hwnd);

        let mut app = AppState::new(hwnd);
        let mut cr: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut cr);
        app.resize_all(cr.right.max(w), cr.bottom.max(h));
        app.spawn_tab();
        APP.set(Some(app));

        ShowWindow(hwnd, SW_SHOW);
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
