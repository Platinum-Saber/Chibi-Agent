//! Memory relief's Win32 helpers and decision logic in Rust (branch rust/everything), mirroring
//! agent/chibi_agent/memrelief.py: RAM status, visible windows by pid, the foreground pid,
//! working-set trims and sizes, WM_CLOSE, and which processes are hers or protected.

use std::mem::{size_of, zeroed};

use pyo3::prelude::*;
use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
use windows_sys::Win32::System::ProcessStatus::{K32EmptyWorkingSet, K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};

/// (total, available) physical memory in bytes (psutil.virtual_memory's total and available).
#[pyfunction]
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
#[pyfunction]
pub fn visible_windows(py: Python<'_>) -> Vec<(u32, isize)> {
    py.allow_threads(|| {
        let mut out: Vec<(u32, isize)> = Vec::new();
        unsafe { EnumWindows(Some(collect), &mut out as *mut _ as LPARAM) };
        out
    })
}

#[pyfunction]
pub fn foreground_pid() -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
    pid
}

/// EmptyWorkingSet on a process of Saber's (access denied otherwise: False).
#[pyfunction]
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
#[pyfunction]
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
#[pyfunction]
pub fn close_windows(hwnds: Vec<isize>) {
    for h in hwnds {
        unsafe { PostMessageW(h as HWND, WM_CLOSE, 0, 0) };
    }
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(memory_status, m)?)?;
    m.add_function(wrap_pyfunction!(visible_windows, m)?)?;
    m.add_function(wrap_pyfunction!(foreground_pid, m)?)?;
    m.add_function(wrap_pyfunction!(trim, m)?)?;
    m.add_function(wrap_pyfunction!(working_set, m)?)?;
    m.add_function(wrap_pyfunction!(close_windows, m)?)?;
    Ok(())
}
