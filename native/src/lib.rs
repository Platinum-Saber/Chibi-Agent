//! Rust experiment (2026-11-08): native versions of two hot paths in Raphael's Python
//! processes, each with a Python fallback on the calling side.
//! - `levels`: lip-sync mouth openness per 1/60 s block (voice/chibi_voice/lipsync.py).
//! - `snapshot`: every process with its memory, CPU time and owner
//!   (agent/chibi_agent/memrelief.py, psutil's process_iter there).

use pyo3::buffer::PyBuffer;
use pyo3::prelude::*;

mod agent;
mod when;
mod sprites;
mod toasts;
mod win;

/// Mouth openness in [0, 1] per `block` samples of mono float audio: RMS per block (in f64,
/// zero-padded at the end), divided by the loudest block but never by less than `floor`.
/// Mirrors chibi_voice.lipsync.levels; `block` comes from its block_size().
#[pyfunction]
fn levels(py: Python<'_>, audio: PyBuffer<f32>, block: usize, floor: f64) -> PyResult<Vec<f32>> {
    let samples = audio.to_vec(py)?;
    Ok(py.allow_threads(|| levels_of(&samples, block.max(1), floor)))
}

fn levels_of(a: &[f32], n: usize, floor: f64) -> Vec<f32> {
    if a.is_empty() {
        return Vec::new();
    }
    let rms: Vec<f64> = a
        .chunks(n)
        .map(|c| (c.iter().map(|&x| (x as f64) * (x as f64)).sum::<f64>() / n as f64).sqrt())
        .collect();
    let top = rms.iter().cloned().fold(floor, f64::max);
    rms.iter().map(|r| (r / top).clamp(0.0, 1.0) as f32).collect()
}

mod procs {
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
}

/// Every process: (pid, name, exe, cmd, ppid, private bytes, working set bytes, CPU seconds,
/// mine). `mine` = same token user as this process. The GIL is released while it runs.
#[pyfunction]
fn snapshot(py: Python<'_>) -> Vec<procs::Row> {
    py.allow_threads(procs::snapshot)
}

/// Unit vectors kept on the Rust side (agent/chibi_agent/tools/select.py: the tool families),
/// so each turn passes only its query: cosine similarity to every vector, in order.
#[pyclass(frozen)]
struct CosineIndex {
    units: Vec<Vec<f32>>,
}

fn unit(v: &[f32]) -> Vec<f32> {
    let n = v.iter().map(|x| (*x as f64) * (*x as f64)).sum::<f64>().sqrt();
    if n == 0.0 { vec![0.0; v.len()] } else { v.iter().map(|x| (*x as f64 / n) as f32).collect() }
}

#[pymethods]
impl CosineIndex {
    #[new]
    fn new(vectors: Vec<Vec<f32>>) -> Self {
        CosineIndex { units: vectors.iter().map(|v| unit(v)).collect() }
    }

    fn scores(&self, query: Vec<f32>) -> Vec<f32> {
        let q = unit(&query);
        self.units
            .iter()
            .map(|u| u.iter().zip(&q).map(|(a, b)| (*a as f64) * (*b as f64)).sum::<f64>() as f32)
            .collect()
    }

    fn __len__(&self) -> usize {
        self.units.len()
    }
}

#[pymodule]
fn chibi_native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(levels, m)?)?;
    m.add_function(wrap_pyfunction!(snapshot, m)?)?;
    m.add_class::<CosineIndex>()?;
    agent::register(m)?;
    win::register(m)?;
    toasts::register(m)?;
    sprites::register(m)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::levels_of;

    #[test]
    fn silence_stays_shut() {
        assert!(levels_of(&[0.0; 800], 400, 0.02).iter().all(|&v| v == 0.0));
    }

    #[test]
    fn loudest_block_is_one() {
        let mut a = vec![0.1f32; 400];
        a.extend(vec![0.5f32; 400]);
        let l = levels_of(&a, 400, 0.02);
        assert_eq!(l.len(), 2);
        assert!((l[1] - 1.0).abs() < 1e-6 && (l[0] - 0.2).abs() < 1e-6);
    }
}
