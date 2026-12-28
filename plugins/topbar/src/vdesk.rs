//! Virtual desktop (workspace) listing, switching, creation, and cross-process window moving
//! via `ImmersiveShell` / `IVirtualDesktopManagerInternal` (Windows 11 24H2 / 25H2 / 26H2, Build 26100+).
//! Works even when `explorer.exe` is replaced and only `ShellAppRuntime.exe` is running.
#![allow(unsafe_op_in_unsafe_fn)]

use super::*;
use std::ffi::c_void;
use windows::core::GUID;
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};

const CLSID_IMMERSIVE_SHELL: GUID = GUID::from_u128(0xC2F03A33_21F5_47FA_B4BB_156362A2F239);
const CLSID_VDMI: GUID = GUID::from_u128(0xC5E0CDCA_7B6E_41B2_9FC4_D93975CC467B);
const IID_ISERVICE_PROVIDER: GUID = GUID::from_u128(0x6D5140C1_7436_11CE_8034_00AA006009FA);
const IID_VDMI_24H2: GUID = GUID::from_u128(0x53F5CA0B_158F_4124_900C_057158060B27);
const IID_AVC: GUID = GUID::from_u128(0x1841C6D7_4F9D_42C0_AF41_8747538F10E5);
const IID_VD_24H2: GUID = GUID::from_u128(0x3F07F4BE_B107_441A_AF0F_39D82529072C);

#[derive(Clone, Debug)]
pub(crate) struct DeskInfo {
    pub(crate) idx: usize,
    pub(crate) name: String,
    pub(crate) current: bool,
}

#[repr(C)]
struct ComObj {
    vtbl: *const *const c_void,
}

struct ComPtr(*mut c_void);

impl ComPtr {
    fn from_raw(p: *mut c_void) -> Option<Self> {
        (!p.is_null()).then_some(Self(p))
    }
    fn as_ptr(&self) -> *mut c_void {
        self.0
    }
    unsafe fn vfn(&self, slot: usize) -> *const c_void {
        let obj = self.0 as *const ComObj;
        *((*obj).vtbl.add(slot))
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let release: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(self.vfn(2));
                release(self.0);
            }
        }
    }
}

struct ComInit(bool);
impl ComInit {
    fn enter() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self(hr.0 == 0 || hr.0 == 1)
    }
}
impl Drop for ComInit {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn log_err(msg: &str) {
    if let Some(base) = std::env::var_os("LOCALAPPDATA") {
        let p = std::path::PathBuf::from(base).join("topbar-vdesk.log");
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "[{}] {msg}", unsafe { now_ms() });
        }
    }
}

unsafe fn query_interface(obj: &ComPtr, iid: &GUID) -> Option<ComPtr> {
    let f: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
        std::mem::transmute(obj.vfn(0));
    let mut out: *mut c_void = null_mut();
    let hr = f(obj.as_ptr(), iid, &mut out);
    if hr == 0 {
        ComPtr::from_raw(out)
    } else {
        log_err(&format!("QueryInterface failed hr={hr:#010x}"));
        None
    }
}

unsafe fn query_service(sp: &ComPtr, svc: &GUID, iid: &GUID) -> Option<ComPtr> {
    let f: unsafe extern "system" fn(*mut c_void, *const GUID, *const GUID, *mut *mut c_void) -> i32 =
        std::mem::transmute(sp.vfn(3));
    let mut out: *mut c_void = null_mut();
    let hr = f(sp.as_ptr(), svc, iid, &mut out);
    if hr == 0 {
        ComPtr::from_raw(out)
    } else {
        log_err(&format!("QueryService failed hr={hr:#010x}"));
        None
    }
}

/// Ensures `ShellAppRuntime.exe` is alive when Explorer is replaced so `ImmersiveShell` is registered.
unsafe fn ensure_shell_runtime() -> bool {
    if !GetShellWindow().is_null() {
        return false;
    }
    let Some(root) = std::env::var_os("SystemRoot") else { return false };
    let runtime = std::path::PathBuf::from(root).join(r"System32\ShellAppRuntime.exe");
    if !runtime.is_file() {
        return false;
    }
    if winrust_common::proc::list().iter().any(|(_, n)| n.eq_ignore_ascii_case("ShellAppRuntime.exe")) {
        return false;
    }
    let ok = Command::new(&runtime).creation_flags(0x0800_0000 /* CREATE_NO_WINDOW */).spawn().is_ok();
    if ok {
        log_err("auto-started ShellAppRuntime.exe for ImmersiveShell");
    }
    ok
}

unsafe fn open_shell_services() -> Option<(ComPtr, ComPtr)> {
    let try_create = || {
        CoCreateInstance::<_, windows::core::IUnknown>(
            &CLSID_IMMERSIVE_SHELL,
            None,
            CLSCTX_LOCAL_SERVER,
        )
    };
    let unk_res = match try_create() {
        Ok(u) => Ok(u),
        Err(e) if e.code().0 == 0x8004_0154u32 as i32 => {
            if ensure_shell_runtime() {
                let mut got = Err(e);
                for _ in 0..10 {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    match try_create() {
                        Ok(u) => { got = Ok(u); break; }
                        Err(err) => got = Err(err),
                    }
                }
                got
            } else {
                Err(e)
            }
        }
        Err(e) => Err(e),
    };
    let unk_raw: *mut c_void = unk_res
        .map_err(|e| log_err(&format!("CoCreateInstance(ImmersiveShell) failed: {e}")))
        .ok()
        .map(|u| {
            let ptr = windows::core::Interface::as_raw(&u);
            std::mem::forget(u);
            ptr
        })?;
    let unk = ComPtr::from_raw(unk_raw)?;
    // Explicitly query IServiceProvider instead of calling slot 3 on raw IUnknown.
    let sp = query_interface(&unk, &IID_ISERVICE_PROVIDER)?;
    let vdmi = query_service(&sp, &CLSID_VDMI, &IID_VDMI_24H2)?;
    let avc = query_service(&sp, &IID_AVC, &IID_AVC)?;
    Some((vdmi, avc))
}

unsafe fn get_desktop_at(vdmi: &ComPtr, target_idx: usize) -> Option<ComPtr> {
    let get_desktops: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
        std::mem::transmute(vdmi.vfn(7));
    let mut arr_raw: *mut c_void = null_mut();
    if get_desktops(vdmi.as_ptr(), &mut arr_raw) != 0 {
        return None;
    }
    let arr = ComPtr::from_raw(arr_raw)?;
    let get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
        std::mem::transmute(arr.vfn(3));
    let mut count = 0u32;
    if get_count(arr.as_ptr(), &mut count) != 0 || target_idx >= count as usize {
        return None;
    }
    let get_at: unsafe extern "system" fn(*mut c_void, u32, *const GUID, *mut *mut c_void) -> i32 =
        std::mem::transmute(arr.vfn(4));
    let mut desk_raw: *mut c_void = null_mut();
    (get_at(arr.as_ptr(), target_idx as u32, &IID_VD_24H2, &mut desk_raw) == 0)
        .then(|| ComPtr::from_raw(desk_raw))
        .flatten()
}

fn format_guid(b: &[u8]) -> Option<String> {
    if b.len() != 16 {
        return None;
    }
    Some(format!(
        "{{{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    ))
}

/// Lists all virtual desktops in order with custom names from the registry (fast, no COM lag).
pub(crate) fn list_desktops() -> Vec<DeskInfo> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegGetValueW};
    unsafe {
        let root = wide(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops");
        let get_bin = |val: &str| -> Option<Vec<u8>> {
            let name = wide(val);
            let mut buf = vec![0u8; 1024];
            let mut len = buf.len() as u32;
            let rc = RegGetValueW(
                HKEY_CURRENT_USER,
                root.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_BINARY,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut len,
            );
            (rc == 0).then(|| {
                buf.truncate(len as usize);
                buf
            })
        };
        let Some(ids) = get_bin("VirtualDesktopIDs") else {
            return vec![DeskInfo { idx: 0, name: tf!("Рабочий стол {}", "Desktop {}", 1), current: true }];
        };
        let cur = get_bin("CurrentVirtualDesktop").unwrap_or_default();
        let mut out = Vec::new();
        for (idx, chunk) in ids.as_chunks::<16>().0.iter().enumerate() {
            let mut label = String::new();
            if let Some(guid) = format_guid(chunk) {
                let dkey = wide(&format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\Explorer\VirtualDesktops\Desktops\{guid}"));
                let nval = wide("Name");
                let mut sbuf = [0u16; 128];
                let mut slen = (sbuf.len() * 2) as u32;
                let src = RegGetValueW(
                    HKEY_CURRENT_USER,
                    dkey.as_ptr(),
                    nval.as_ptr(),
                    RRF_RT_REG_SZ,
                    null_mut(),
                    sbuf.as_mut_ptr().cast(),
                    &mut slen,
                );
                if src == 0 && slen >= 2 {
                    let n = (slen as usize / 2).saturating_sub(1);
                    label = String::from_utf16_lossy(&sbuf[..n]).trim().to_string();
                }
            }
            if label.is_empty() {
                label = tf!("Стол {}", "Desk {}", idx + 1);
            }
            out.push(DeskInfo {
                idx,
                name: label,
                current: chunk.as_slice() == cur.as_slice(),
            });
        }
        if out.is_empty() {
            out.push(DeskInfo { idx: 0, name: tf!("Стол {}", "Desk {}", 1), current: true });
        }
        out
    }
}

/// Moves `hwnd` to virtual desktop `target_idx` (0-based). Returns `true` on success.
/// Always call from a background worker thread so the UI thread's COM apartment is never disturbed.
pub(crate) fn move_window_to_desktop(hwnd: HWND, target_idx: usize) -> bool {
    if hwnd.is_null() || unsafe { IsWindow(hwnd) } == 0 {
        log_err("move_window_to_desktop: invalid HWND");
        return false;
    }
    let _com = ComInit::enter();
    unsafe {
        let Some((vdmi, avc)) = open_shell_services() else { return false };
        let Some(desk) = get_desktop_at(&vdmi, target_idx) else {
            log_err(&format!("get_desktop_at({target_idx}) returned None"));
            return false;
        };
        let get_view: unsafe extern "system" fn(*mut c_void, HWND, *mut *mut c_void) -> i32 =
            std::mem::transmute(avc.vfn(6));
        let mut view_raw: *mut c_void = null_mut();
        let hr_v = get_view(avc.as_ptr(), hwnd, &mut view_raw);
        if hr_v != 0 {
            log_err(&format!("GetViewForHwnd({hwnd:?}) failed hr={hr_v:#010x}"));
            return false;
        }
        let Some(view) = ComPtr::from_raw(view_raw) else { return false };
        let can_move_fn: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i32) -> i32 =
            std::mem::transmute(vdmi.vfn(5));
        let mut can_move = 0i32;
        let hr_c = can_move_fn(vdmi.as_ptr(), view.as_ptr(), &mut can_move);
        if hr_c == 0 && can_move == 0 {
            log_err(&format!("CanViewMoveDesktops({hwnd:?}) = 0"));
            return false;
        }
        let move_fn: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> i32 =
            std::mem::transmute(vdmi.vfn(4));
        let hr_m = move_fn(vdmi.as_ptr(), view.as_ptr(), desk.as_ptr());
        if hr_m != 0 {
            log_err(&format!("MoveViewToDesktop({hwnd:?}, {target_idx}) failed hr={hr_m:#010x}"));
        }
        hr_m == 0
    }
}

/// Switches to virtual desktop `target_idx` (0-based) via `IVirtualDesktopManagerInternal::SwitchDesktop`.
pub(crate) fn switch_to_desktop(target_idx: usize) -> bool {
    let cur_idx = list_desktops().iter().position(|d| d.current);
    let _com = ComInit::enter();
    unsafe {
        let Some((vdmi, _)) = open_shell_services() else { return false };
        let Some(desk) = get_desktop_at(&vdmi, target_idx) else { return false };
        let sw_fn: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32 =
            std::mem::transmute(vdmi.vfn(9));
        let hr = sw_fn(vdmi.as_ptr(), desk.as_ptr());
        if hr == 0 {
            if let Some(cur) = cur_idx && target_idx != cur {
                crate::island::desk_switched_dir(target_idx as isize - cur as isize);
            }
        } else {
            log_err(&format!("SwitchDesktop({target_idx}) failed hr={hr:#010x}"));
        }
        hr == 0
    }
}

/// Switches `delta` virtual desktops forward (positive) or backward (negative), clamping to `[0, count - 1]`.
pub(crate) fn switch_step(delta: isize) -> bool {
    let desks = list_desktops();
    if desks.len() < 2 {
        return false;
    }
    let cur = desks.iter().position(|d| d.current).unwrap_or(0) as isize;
    let target = (cur + delta).clamp(0, desks.len() as isize - 1) as usize;
    if target == cur as usize {
        return false;
    }
    switch_to_desktop(target)
}

/// Creates a new virtual desktop via `IVirtualDesktopManagerInternal::CreateDesktop` (slot 10).
/// (Slot 11 is `MoveDesktop(desktop, index)` — calling slot 11 with a null pointer crashed the shell!)
pub(crate) fn create_desktop() -> bool {
    let _com = ComInit::enter();
    unsafe {
        let Some((vdmi, _)) = open_shell_services() else { return false };
        let create_fn: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32 =
            std::mem::transmute(vdmi.vfn(10));
        let mut desk_raw: *mut c_void = null_mut();
        let hr = create_fn(vdmi.as_ptr(), &mut desk_raw);
        if hr == 0 {
            let _ = ComPtr::from_raw(desk_raw);
            true
        } else {
            log_err(&format!("CreateDesktop failed hr={hr:#010x}"));
            false
        }
    }
}

/// Computes wrapped target desktop index when stepping from `cur` by `delta`.
pub(crate) fn wrapped_target(cur: usize, count: usize, delta: isize) -> Option<usize> {
    if count < 2 {
        return None;
    }
    let next = (cur as isize + delta).rem_euclid(count as isize) as usize;
    (next != cur).then_some(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_target_cycles_cleanly() {
        assert_eq!(wrapped_target(0, 1, 1), None);
        assert_eq!(wrapped_target(0, 3, -1), Some(2));
        assert_eq!(wrapped_target(2, 3, 1), Some(0));
        assert_eq!(wrapped_target(1, 3, 1), Some(2));
        assert_eq!(wrapped_target(1, 3, -1), Some(0));
    }

    #[test]
    fn format_guid_matches_windows_registry_order() {
        let bytes: [u8; 16] = [
            0xCF, 0x0D, 0x08, 0xAD, 0x43, 0xC6, 0x95, 0x4D,
            0xAA, 0x1D, 0x92, 0xF7, 0xA4, 0x7A, 0x35, 0xD2,
        ];
        assert_eq!(format_guid(&bytes).as_deref(), Some("{AD080DCF-C643-4D95-AA1D-92F7A47A35D2}"));
    }
}
