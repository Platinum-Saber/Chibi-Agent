//! Win32 helpers the tools share: window titles, visible windows, process names (psutil's
//! `Process(pid).name()`), wide strings.

use std::collections::HashMap;
use std::mem::{size_of, zeroed};

use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, INVALID_HANDLE_VALUE, LPARAM};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible};

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn from_wide(s: &[u16]) -> String {
    let n = s.iter().position(|&c| c == 0).unwrap_or(s.len());
    String::from_utf16_lossy(&s[..n])
}

/// The window's title, up to `cap` - 1 characters (as `GetWindowTextW` with a fixed buffer).
pub fn title(hwnd: HWND, cap: usize) -> String {
    let mut buf = vec![0u16; cap];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), cap as i32) };
    String::from_utf16_lossy(&buf[..n.max(0) as usize])
}

pub fn pid_of(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

unsafe extern "system" fn collect(hwnd: HWND, lp: LPARAM) -> BOOL {
    let out = &mut *(lp as *mut Vec<(isize, String)>);
    let n = GetWindowTextLengthW(hwnd);
    if n > 0 && IsWindowVisible(hwnd) != 0 {
        out.push((hwnd as isize, title(hwnd, n as usize + 1)));
    }
    1
}

/// (hwnd, title) of every visible, titled top-level window, in EnumWindows order.
pub fn visible_windows() -> Vec<(isize, String)> {
    let mut out: Vec<(isize, String)> = Vec::new();
    unsafe { EnumWindows(Some(collect), &mut out as *mut _ as LPARAM) };
    out
}

/// pid -> exe name for every process (a ToolHelp snapshot: it names elevated processes too).
pub fn process_names() -> HashMap<u32, String> {
    let mut out = HashMap::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut e) != 0;
        while more {
            out.insert(e.th32ProcessID, from_wide(&e.szExeFile));
            more = Process32NextW(snap, &mut e) != 0;
        }
        CloseHandle(snap);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_this_process() {
        let me = std::process::id();
        let names = process_names();
        assert!(names.get(&me).is_some_and(|n| n.to_lowercase().ends_with(".exe")));
    }
}
