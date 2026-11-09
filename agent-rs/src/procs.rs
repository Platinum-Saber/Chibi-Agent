//! The process snapshot and memory relief's Win32 helpers, from native/src/lib.rs (procs) and
//! native/src/win.rs: RAM status, visible windows by pid, the foreground pid, working-set
//! trims and sizes, WM_CLOSE.

use std::ffi::c_void;
use std::mem::{size_of, zeroed};
use std::ptr::null_mut;

use windows_sys::Wdk::System::Threading::NtQueryInformationProcess;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE, UNICODE_STRING};
use windows_sys::Win32::Security::{EqualSid, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
    PROCESS_QUERY_LIMITED_INFORMATION,
};

const PROCESS_COMMAND_LINE_INFORMATION: i32 = 60;

/// pid, name, exe, cmd, ppid, private bytes, working set bytes, CPU seconds, mine
pub type Row = (u32, String, String, String, u32, u64, u64, f64, bool);

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn wide(s: &[u16]) -> String {
    let end = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..end])
}

/// The token user's SID of a process, as bytes (empty when the token can't be read).
fn user_sid(process: HANDLE) -> Vec<u8> {
    unsafe {
        let mut tok: HANDLE = null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut tok) == 0 {
            return Vec::new();
        }
        let tok = Handle(tok);
        let mut buf = vec![0u8; 256];
        let mut len = 0u32;
        if GetTokenInformation(tok.0, TokenUser, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut len) == 0 {
            return Vec::new();
        }
        buf.truncate(len as usize);
        buf
    }
}

fn same_user(a: &[u8], b: &[u8]) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    unsafe {
        let sa = (*(a.as_ptr() as *const TOKEN_USER)).User.Sid;
        let sb = (*(b.as_ptr() as *const TOKEN_USER)).User.Sid;
        EqualSid(sa, sb) != 0
    }
}

fn exe_path(h: HANDLE) -> String {
    let mut buf = [0u16; 1024];
    let mut size = buf.len() as u32;
    if unsafe { QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut size) } == 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..size as usize])
}

/// The raw command line (Windows 8.1+, needs only QUERY_LIMITED_INFORMATION), up to 300 chars.
fn command_line(h: HANDLE) -> String {
    let mut buf = vec![0u8; 8192];
    let mut ret = 0u32;
    let status = unsafe {
        NtQueryInformationProcess(h, PROCESS_COMMAND_LINE_INFORMATION, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut ret)
    };
    if status < 0 {
        return String::new();
    }
    let us = unsafe { &*(buf.as_ptr() as *const UNICODE_STRING) };
    if us.Buffer.is_null() || us.Length == 0 {
        return String::new();
    }
    let chars = unsafe { std::slice::from_raw_parts(us.Buffer, us.Length as usize / 2) };
    String::from_utf16_lossy(chars).chars().take(300).collect()
}

fn filetime_s(t: &FILETIME) -> f64 {
    (((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64) as f64 / 1e7
}

pub fn snapshot() -> Vec<Row> {
    let me = user_sid(unsafe { GetCurrentProcess() });
    let mut out = Vec::with_capacity(400);
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let snap = Handle(snap);
        let mut e: PROCESSENTRY32W = zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap.0, &mut e);
        while ok != 0 {
            let pid = e.th32ProcessID;
            let mut row: Row = (pid, wide(&e.szExeFile), String::new(), String::new(), e.th32ParentProcessID, 0, 0, 0.0, false);
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !h.is_null() {
                let h = Handle(h);
                row.2 = exe_path(h.0);
                row.3 = command_line(h.0);
                let mut mc: PROCESS_MEMORY_COUNTERS_EX = zeroed();
                mc.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
                if K32GetProcessMemoryInfo(h.0, &mut mc as *mut _ as *mut PROCESS_MEMORY_COUNTERS, mc.cb) != 0 {
                    row.5 = mc.PrivateUsage as u64;
                    row.6 = mc.WorkingSetSize as u64;
                }
                let (mut c, mut x, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) = (zeroed(), zeroed(), zeroed(), zeroed());
                if GetProcessTimes(h.0, &mut c, &mut x, &mut k, &mut u) != 0 {
                    row.7 = filetime_s(&k) + filetime_s(&u);
                }
                row.8 = same_user(&me, &user_sid(h.0));
            }
            out.push(row);
            ok = Process32NextW(snap.0, &mut e);
        }
    }
    out
}

// --- native/src/win.rs ---------------------------------------------------------------------
pub use win32::*;

mod win32 {
    use std::mem::{size_of, zeroed};

    use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::ProcessStatus::{K32EmptyWorkingSet, K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetForegroundWindow, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
    };

    /// (total, available) physical memory in bytes (psutil.virtual_memory's total and available).
    pub fn memory_status() -> (u64, u64) {
        unsafe {
            let mut m: MEMORYSTATUSEX = zeroed();
            m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            if GlobalMemoryStatusEx(&mut m) == 0 {
                return (0, 0);
            }
            (m.ullTotalPhys, m.ullAvailPhys)
        }
    }

    unsafe extern "system" fn collect(hwnd: HWND, lp: LPARAM) -> BOOL {
        let out = &mut *(lp as *mut Vec<(u32, isize)>);
        if IsWindowVisible(hwnd) != 0 && GetWindowTextLengthW(hwnd) > 0 {
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            out.push((pid, hwnd as isize));
        }
        1
    }

    /// (pid, hwnd) for every visible, titled top-level window, in EnumWindows order.
    pub fn visible_windows() -> Vec<(u32, isize)> {
        let mut out: Vec<(u32, isize)> = Vec::new();
        unsafe { EnumWindows(Some(collect), &mut out as *mut _ as LPARAM) };
        out
    }

    pub fn foreground_pid() -> u32 {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
        pid
    }

    /// EmptyWorkingSet on a process of Saber's (access denied otherwise: False).
    pub fn trim(pid: u32) -> bool {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA, 0, pid);
            if h.is_null() {
                return false;
            }
            let ok = K32EmptyWorkingSet(h) != 0;
            CloseHandle(h);
            ok
        }
    }

    /// A process's working set in bytes (psutil's rss), or None.
    pub fn working_set(pid: u32) -> Option<u64> {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return None;
            }
            let mut c: PROCESS_MEMORY_COUNTERS = zeroed();
            c.cb = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            let ok = K32GetProcessMemoryInfo(h, &mut c, c.cb) != 0;
            CloseHandle(h);
            if ok { Some(c.WorkingSetSize as u64) } else { None }
        }
    }

    /// WM_CLOSE to each window: the app handles unsaved work itself.
    pub fn close_windows(hwnds: Vec<isize>) {
        for h in hwnds {
            unsafe { PostMessageW(h as HWND, WM_CLOSE, 0, 0) };
        }
    }
}
