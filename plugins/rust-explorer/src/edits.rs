//! rust-explorer: the subclassed edit boxes.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

/// F4 / Ctrl+L / Alt+D: the address box, its text selected.
pub(super) fn address_focus() {
    let edit = ST.with_borrow(|st| st.edit);
    unsafe {
        ShowWindow(edit, SW_SHOW);
        SetFocus(edit);
    }
    put(edit, EM_SETSEL, 0, -1);
}

/// Updates the address box's search cue text and width for the active search scope.
pub(super) fn update_search_hint() {
    let (edit, tab) = ST.with_borrow(|st| (st.edit, st.tab));
    let hint = w(&search_hint(ui::search_scope(), &cur_dir()));
    unsafe { SendMessageW(edit, 0x1501, 1, hint.as_ptr() as isize) }; // EM_SETCUEBANNER, shown while focused too
    ui::place_edit(tab);
    unsafe { InvalidateRect(tab, ptr::null(), 0) };
}

/// Address box in search mode: empty, a grey hint says what typing does (a "?" in front still works, for those used to it).
pub(super) fn search_focus() {
    let edit = ST.with_borrow(|st| st.edit);
    ui::set_asking(true);
    unsafe {
        SetWindowTextW(edit, w("").as_ptr());
        SetFocus(edit);
    }
    ui::set_asking(true); // SetFocus ran the focus handlers; the box is still taking a search
    update_search_hint();
}

/// Trace of the icon drags (%TEMP%\rx-drag.log), to find out where one stops working. Cheap: a few lines per drag.
pub(super) fn drag_log(s: &str) {
    use std::io::Write;
    let p = std::env::temp_dir().join("rx-drag.log");
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(p) { let _ = writeln!(f, "{s}"); }
}

/// Ctrl+Backspace in an edit box (it arrives as WM_CHAR 0x7F): deletes back to the start of the previous word.
pub(super) unsafe fn delete_word(h: HWND) {
    unsafe {
        let (mut a, mut b) = (0u32, 0u32);
        SendMessageW(h, EM_GETSEL, &mut a as *mut u32 as usize, &mut b as *mut u32 as isize);
        if a == b {
            let n = GetWindowTextLengthW(h) as usize;
            let mut buf = vec![0u16; n + 1];
            GetWindowTextW(h, buf.as_mut_ptr(), n as i32 + 1);
            let mut i = a as usize;
            while i > 0 && buf[i - 1] == b' ' as u16 { i -= 1; }
            while i > 0 && buf[i - 1] != b' ' as u16 { i -= 1; }
            SendMessageW(h, EM_SETSEL, i, a as isize);
        }
        SendMessageW(h, EM_REPLACESEL, 1, w("").as_ptr() as isize);
    }
}

/// Rename box subclass: Ctrl+Backspace plus layered-desktop refresh while typing.
pub(super) unsafe extern "system" fn label_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_WINDOWPOSCHANGING && !desk() {
            ui::clamp_rename_pos(lp);
        }
        if m == WM_CHAR && wp == 0x7F {
            delete_word(h);
            if desk() { desk_alpha::request_render(ST.with_borrow(|st| st.list)); }
            return 0;
        }
        if m == WM_LABEL_FULL {
            // the thumbnail view shows a shortened label: replace what the list put in the box with the whole name
            let (name, sel) = *Box::from_raw(lp as *mut (Vec<u16>, usize));
            SetWindowTextW(h, name.as_ptr());
            SendMessageW(h, EM_SETSEL, 0, sel as isize);
            return 1;
        }
        let r = CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(LABEL_OLD.load(std::sync::atomic::Ordering::Relaxed)), h, m, wp, lp);
        if desk() && matches!(m, WM_CHAR | WM_KEYDOWN | WM_KEYUP | WM_PASTE | WM_CUT) { desk_alpha::request_render(ST.with_borrow(|st| st.list)); }
        r
    }
}

/// Address bar subclass: Tab completion, ↑↓ folder dropdown navigation, → step-in, Alt+← step-up,
/// fuzzy typo autocorrect on Enter, Esc closes popup first then exits bar.
pub(super) unsafe extern "system" fn edit_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_KEYDOWN || m == WM_SYSKEYDOWN {
            match wp {
                9 /* VK_TAB */ if !ui::asking() => {
                    let shift = GetKeyState(0x10) < 0;
                    crate::addr_complete::handle_tab(h, shift);
                    return 0;
                }
                40 /* VK_DOWN */ if !ui::asking() => {
                    if crate::addr_complete::handle_arrow(h, 1) { return 0; }
                }
                38 /* VK_UP */ if !ui::asking() => {
                    if crate::addr_complete::handle_arrow(h, -1) { return 0; }
                }
                39 /* VK_RIGHT */ if !ui::asking() && crate::addr_complete::is_visible() => {
                    if crate::addr_complete::handle_step_in(h) { return 0; }
                }
                37 /* VK_LEFT */ if !ui::asking() && m == WM_SYSKEYDOWN => {
                    if crate::addr_complete::handle_step_up(h) { return 0; }
                }
                13 /* VK_RETURN */ => {
                    PostMessageW(GetAncestor(h, GA_ROOT), WM_GO, 13, 0);
                    return 0;
                }
                27 /* VK_ESCAPE */ => {
                    if crate::addr_complete::is_visible() {
                        crate::addr_complete::hide();
                    } else {
                        PostMessageW(GetAncestor(h, GA_ROOT), WM_GO, 27, 0);
                    }
                    return 0;
                }
                _ => {}
            }
        }
        if m == WM_CHAR && matches!(wp, 9 | 13 | 27) {
            return 0; // swallowed so there is no system beep
        }
        if m == WM_CHAR && wp == 0x7F {
            delete_word(h);
            crate::addr_complete::refresh(h, false);
            return 0;
        }
        if m == WM_KILLFOCUS {
            crate::addr_complete::hide();
        }
        let r = CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(EDIT_OLD.load(std::sync::atomic::Ordering::Relaxed)), h, m, wp, lp);
        if matches!(m, WM_CHAR | WM_PASTE | WM_CUT | WM_CLEAR) && !ui::asking() {
            crate::addr_complete::refresh(h, false);
        }
        r
    }
}
