//! Windows ConPTY (`CreatePseudoConsole`) wrapper for running real interactive shells inside WinRust Term.

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows_sys::Win32::System::Console::{
    COORD, ClosePseudoConsole, CreatePseudoConsole, HPCON, ResizePseudoConsole,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
    InitializeProcThreadAttributeList, PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE, PROCESS_INFORMATION,
    STARTUPINFOEXW, STARTUPINFOW, TerminateProcess, UpdateProcThreadAttribute,
};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

pub const WM_PTY_DATA: u32 = 0x8000 + 71;
pub const WM_PTY_EXIT: u32 = 0x8000 + 72;

pub struct Pty {
    hpc: HPCON,
    in_write: HANDLE,
    process: HANDLE,
    thread: HANDLE,
}

unsafe impl Send for Pty {}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn default_shell_cmd() -> String {
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let ps = format!(r"{sys}\System32\WindowsPowerShell\v1.0\powershell.exe");
    if std::path::Path::new(&ps).exists() {
        format!("\"{ps}\" -NoLogo")
    } else {
        format!("\"{sys}\\System32\\cmd.exe\"")
    }
}

impl Pty {
    pub fn spawn(
        tab_id: usize,
        hwnd: isize,
        cols: i16,
        rows: i16,
        cmd_line: &str,
        cwd: Option<&str>,
    ) -> Result<(Self, std::sync::mpsc::Receiver<Vec<u8>>), String> {
        unsafe {
            let mut in_read: HANDLE = null_mut();
            let mut in_write: HANDLE = null_mut();
            let mut out_read: HANDLE = null_mut();
            let mut out_write: HANDLE = null_mut();

            if CreatePipe(&mut in_read, &mut in_write, null(), 0) == 0 {
                return Err("CreatePipe(in) failed".into());
            }
            if CreatePipe(&mut out_read, &mut out_write, null(), 0) == 0 {
                CloseHandle(in_read);
                CloseHandle(in_write);
                return Err("CreatePipe(out) failed".into());
            }

            let size = COORD { X: cols.max(2), Y: rows.max(2) };
            let mut hpc: HPCON = 0;
            let hr = CreatePseudoConsole(size, in_read, out_write, 0, &mut hpc);
            // Child inherits the ConPTY ends via `hpc`; close our duplicates right away.
            CloseHandle(in_read);
            CloseHandle(out_write);
            if hr < 0 {
                CloseHandle(in_write);
                CloseHandle(out_read);
                return Err(format!("CreatePseudoConsole failed: {hr:#010x}"));
            }

            let mut attr_size: usize = 0;
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut attr_size);
            let mut attr_buf = vec![0u8; attr_size.max(64)];
            let attr_list = attr_buf.as_mut_ptr() as *mut c_void;
            if InitializeProcThreadAttributeList(attr_list, 1, 0, &mut attr_size) == 0 {
                ClosePseudoConsole(hpc);
                CloseHandle(in_write);
                CloseHandle(out_read);
                return Err("InitializeProcThreadAttributeList failed".into());
            }

            if UpdateProcThreadAttribute(
                attr_list,
                0,
                PROC_THREAD_ATTRIBUTE_PSEUDOCONSOLE as usize,
                hpc as *const c_void,
                std::mem::size_of::<HPCON>(),
                null_mut(),
                null(),
            ) == 0
            {
                DeleteProcThreadAttributeList(attr_list);
                ClosePseudoConsole(hpc);
                CloseHandle(in_write);
                CloseHandle(out_read);
                return Err("UpdateProcThreadAttribute failed".into());
            }

            let mut si: STARTUPINFOEXW = std::mem::zeroed();
            si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
            si.lpAttributeList = attr_list;

            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let mut cmd_w = wide(cmd_line);
            let cwd_w = cwd.map(wide);
            let ok = CreateProcessW(
                null(),
                cmd_w.as_mut_ptr(),
                null(),
                null(),
                0,
                EXTENDED_STARTUPINFO_PRESENT,
                null(),
                cwd_w.as_ref().map_or(null(), |v| v.as_ptr()),
                &si.StartupInfo as *const STARTUPINFOW,
                &mut pi,
            );
            DeleteProcThreadAttributeList(attr_list);

            if ok == 0 {
                ClosePseudoConsole(hpc);
                CloseHandle(in_write);
                CloseHandle(out_read);
                return Err("CreateProcessW failed".into());
            }

            let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
            let out_r = out_read as isize;
            std::thread::spawn(move || {
                let mut buf = [0u8; 8192];
                loop {
                    let mut got: u32 = 0;
                    let ok = ReadFile(out_r as HANDLE, buf.as_mut_ptr(), buf.len() as u32, &mut got, null_mut());
                    if ok == 0 || got == 0 {
                        break;
                    }
                    if tx.send(buf[..got as usize].to_vec()).is_err() {
                        break;
                    }
                    PostMessageW(hwnd as _, WM_PTY_DATA, tab_id, 0);
                }
                CloseHandle(out_r as HANDLE);
                PostMessageW(hwnd as _, WM_PTY_EXIT, tab_id, 0);
            });

            Ok((Self { hpc, in_write, process: pi.hProcess, thread: pi.hThread }, rx))
        }
    }

    pub fn write(&self, data: &[u8]) {
        if data.is_empty() || self.in_write.is_null() || self.in_write == INVALID_HANDLE_VALUE {
            return;
        }
        unsafe {
            let mut written: u32 = 0;
            WriteFile(self.in_write, data.as_ptr(), data.len() as u32, &mut written, null_mut());
        }
    }

    pub fn resize(&self, cols: i16, rows: i16) {
        if self.hpc != 0 {
            unsafe {
                let _ = ResizePseudoConsole(self.hpc, COORD { X: cols.max(2), Y: rows.max(2) });
            }
        }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        unsafe {
            if !self.in_write.is_null() && self.in_write != INVALID_HANDLE_VALUE {
                CloseHandle(self.in_write);
            }
            if self.hpc != 0 {
                ClosePseudoConsole(self.hpc);
            }
            if !self.process.is_null() {
                TerminateProcess(self.process, 0);
                CloseHandle(self.process);
            }
            if !self.thread.is_null() {
                CloseHandle(self.thread);
            }
        }
    }
}
