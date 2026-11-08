//! Memory relief's Win32 helpers and decision logic in Rust (branch rust/everything), mirroring
//! agent/chibi_agent/memrelief.py: RAM status, visible windows by pid, the foreground pid,
//! working-set trims and sizes, WM_CLOSE, and which processes are hers or protected.

use std::collections::{HashMap, HashSet};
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

/// Every pid under `roots` (roots included), following parent links.
fn descendants(kids: &HashMap<u32, Vec<u32>>, roots: impl IntoIterator<Item = u32>) -> HashSet<u32> {
    let mut out: HashSet<u32> = HashSet::new();
    let mut todo: Vec<u32> = Vec::new();
    for r in roots {
        if out.insert(r) {
            todo.push(r);
        }
    }
    while let Some(p) = todo.pop() {
        if let Some(ks) = kids.get(&p) {
            for &k in ks {
                if out.insert(k) {
                    todo.push(k);
                }
            }
        }
    }
    out
}

/// (pid, ppid, name, exe, cmd, mine)
type Row = (u32, u32, String, String, String, bool);

fn kids_of(rows: &[Row]) -> HashMap<u32, Vec<u32>> {
    let mut kids: HashMap<u32, Vec<u32>> = HashMap::new();
    for r in rows {
        if r.1 != r.0 {
            kids.entry(r.1).or_default().push(r.0);
        }
    }
    kids
}

/// memrelief.own_stack: her processes (this agent, its children, the chibi_* pythons, Ollama,
/// Godot, the python launchers above her).
#[pyfunction]
pub fn own_stack(rows: Vec<Row>, me: u32) -> HashSet<u32> {
    let by: HashMap<u32, &Row> = rows.iter().map(|r| (r.0, r)).collect();
    let mut roots: Vec<u32> = vec![me];
    for r in &rows {
        let (n, c) = (r.2.to_lowercase(), r.4.to_lowercase());
        if c.contains("chibi_") || c.contains("chibi.py") || n.starts_with("ollama") || n.starts_with("godot") {
            roots.push(r.0);
        }
    }
    let mut pid = by.get(&me).map_or(0, |r| r.1);
    while let Some(r) = by.get(&pid) {
        if !r.2.to_lowercase().contains("python") {
            break;
        }
        roots.push(pid);
        pid = r.1;
    }
    descendants(&kids_of(&rows), roots)
}

fn is_claude(r: &Row) -> bool {
    let e = r.3.to_lowercase();
    r.2.to_lowercase() == "claude.exe" || e.contains("\\windowsapps\\claude_") || e.contains("anthropicclaude")
}

/// memrelief.protected: pid -> why it's never trimmed or offered.
#[pyfunction]
pub fn protected(rows: Vec<Row>, fg: u32, system: HashSet<String>) -> HashMap<u32, &'static str> {
    let kids = kids_of(&rows);
    let mut why: HashMap<u32, &'static str> = HashMap::new();
    for pid in descendants(&kids, rows.iter().filter(|r| is_claude(r)).map(|r| r.0)) {
        why.insert(pid, "Claude app");
    }
    let fg_name = rows.iter().find(|r| r.0 == fg).map(|r| r.2.to_lowercase());
    if let Some(name) = fg_name {
        for pid in descendants(&kids, rows.iter().filter(|r| r.2.to_lowercase() == name).map(|r| r.0)) {
            why.entry(pid).or_insert("foreground");
        }
    }
    for r in &rows {
        if system.contains(&r.2.to_lowercase()) || r.0 <= 4 {
            why.entry(r.0).or_insert("system");
        } else if !r.5 {
            why.entry(r.0).or_insert("not Saber's");
        }
    }
    why
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(memory_status, m)?)?;
    m.add_function(wrap_pyfunction!(visible_windows, m)?)?;
    m.add_function(wrap_pyfunction!(foreground_pid, m)?)?;
    m.add_function(wrap_pyfunction!(trim, m)?)?;
    m.add_function(wrap_pyfunction!(working_set, m)?)?;
    m.add_function(wrap_pyfunction!(close_windows, m)?)?;
    m.add_function(wrap_pyfunction!(own_stack, m)?)?;
    m.add_function(wrap_pyfunction!(protected, m)?)?;
    Ok(())
}
