//! tools/system.py: read-only facts about the PC, from Win32 instead of psutil and pynvml.

use std::collections::BTreeSet;
use std::mem::{size_of, zeroed};
use std::time::Duration;

use windows_sys::Win32::Foundation::{FreeLibrary, FILETIME};
use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::GetSystemTimes;
use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

use super::win::{pid_of, process_names, title, visible_windows, wide};
use super::{data, ok, Outcome};

const GB: f64 = (1u64 << 30) as f64;

/// psutil.sensors_battery: (percent, plugged in, seconds left if known).
fn battery() -> Option<(f64, bool, Option<u32>)> {
    let mut s: SYSTEM_POWER_STATUS = unsafe { zeroed() };
    if unsafe { GetSystemPowerStatus(&mut s) } == 0 || s.BatteryFlag == 128 || s.BatteryLifePercent == 255 {
        return None; // no system battery
    }
    let plugged = s.ACLineStatus == 1;
    let left = (s.BatteryLifeTime != u32::MAX && !plugged).then_some(s.BatteryLifeTime);
    Some((s.BatteryLifePercent as f64, plugged, left))
}

fn ft(t: &FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

fn system_times() -> (u64, u64) {
    let (mut idle, mut kernel, mut user): (FILETIME, FILETIME, FILETIME) = unsafe { (zeroed(), zeroed(), zeroed()) };
    unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
    (ft(&idle), ft(&kernel) + ft(&user)) // kernel time includes idle time
}

/// psutil.cpu_percent(interval=0.3)
fn cpu_percent() -> f64 {
    let (i0, t0) = system_times();
    std::thread::sleep(Duration::from_millis(300));
    let (i1, t1) = system_times();
    let total = t1.saturating_sub(t0);
    if total == 0 { 0.0 } else { 100.0 * (total - i1.saturating_sub(i0).min(total)) as f64 / total as f64 }
}

/// (total, available) physical memory in bytes.
pub fn memory_status() -> (u64, u64) {
    let mut m: MEMORYSTATUSEX = unsafe { zeroed() };
    m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
        return (0, 0);
    }
    (m.ullTotalPhys, m.ullAvailPhys)
}

#[repr(C)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

/// GPU 0's (used, total) bytes through nvml.dll (what pynvml loads), unloaded again afterwards.
pub fn vram() -> Option<(u64, u64)> {
    type Init = unsafe extern "C" fn() -> i32;
    type Handle = unsafe extern "C" fn(u32, *mut *mut std::ffi::c_void) -> i32;
    type MemInfo = unsafe extern "C" fn(*mut std::ffi::c_void, *mut NvmlMemory) -> i32;
    unsafe {
        let lib = LoadLibraryW(wide("nvml.dll").as_ptr());
        if lib.is_null() {
            return None;
        }
        let f = |n: &[u8]| GetProcAddress(lib, n.as_ptr());
        let out = (|| {
            let init: Init = std::mem::transmute(f(b"nvmlInit_v2\0")?);
            let handle: Handle = std::mem::transmute(f(b"nvmlDeviceGetHandleByIndex_v2\0")?);
            let meminfo: MemInfo = std::mem::transmute(f(b"nvmlDeviceGetMemoryInfo\0")?);
            let shutdown: Init = std::mem::transmute(f(b"nvmlShutdown\0")?);
            if init() != 0 {
                return None;
            }
            let mut dev = std::ptr::null_mut();
            let mut m = NvmlMemory { total: 0, free: 0, used: 0 };
            let res = (handle(0, &mut dev) == 0 && meminfo(dev, &mut m) == 0).then_some((m.used, m.total));
            shutdown();
            res
        })();
        FreeLibrary(lib);
        out
    }
}

/// psutil.disk_partitions() + disk_usage: (mountpoint, free, total) of each ready drive.
fn disks() -> Vec<(String, u64, u64)> {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        let w = wide(&root);
        // DRIVE_REMOVABLE 2, FIXED 3, REMOTE 4, CDROM 5, RAMDISK 6
        if !(2..=6).contains(&unsafe { GetDriveTypeW(w.as_ptr()) }) {
            continue;
        }
        let (mut free, mut total) = (0u64, 0u64);
        if unsafe { GetDiskFreeSpaceExW(w.as_ptr(), std::ptr::null_mut(), &mut total, &mut free) } != 0 {
            out.push((root, free, total));
        }
    }
    out
}

pub fn system_info(what: &str) -> Outcome {
    // one part or several: the model also asks for "battery, ram" or "cpu and gpu"
    let lower = what.to_lowercase();
    let mut parts: Vec<&str> = lower.split(|c: char| !c.is_ascii_lowercase()).filter(|w| !w.is_empty()).collect();
    if parts.is_empty() {
        parts.push("all");
    }
    let is = |names: &[&str]| parts.contains(&"all") || names.iter().any(|n| parts.contains(n));
    let mut out: Vec<String> = Vec::new();
    if is(&["battery"]) {
        if let Some((pct, plugged, left)) = battery() {
            let mut s = format!("Battery {pct:.0}%, {}", if plugged { "charging" } else { "on battery" });
            if let Some(secs) = left.filter(|&s| s > 0) {
                s.push_str(&format!(", about {} min left", secs / 60));
            }
            out.push(s);
        }
    }
    if is(&["cpu"]) {
        out.push(format!("CPU {:.0}%", cpu_percent()));
    }
    if is(&["ram"]) {
        let (total, avail) = memory_status();
        out.push(format!("RAM {:.1} of {:.1} GB used", (total - avail) as f64 / GB, total as f64 / GB));
    }
    if is(&["vram", "gpu"]) {
        out.push(match vram() {
            Some((used, total)) => format!("GPU memory {:.1} of {:.1} GB used", used as f64 / GB, total as f64 / GB),
            None => "GPU memory unavailable".into(),
        });
    }
    if is(&["disk"]) {
        for (root, free, total) in disks() {
            out.push(format!("Disk {root} {:.0} GB free of {:.0} GB", free as f64 / GB, total as f64 / GB));
        }
    }
    ok(if out.is_empty() { "Nothing to report.".to_string() } else { out.join("; ") })
}

pub fn focused_window() -> Outcome {
    let hwnd = unsafe { GetForegroundWindow() };
    let t = title(hwnd, 512);
    let exe = process_names().remove(&pid_of(hwnd)).unwrap_or_else(|| "?".into());
    data(if t.is_empty() { exe } else { format!("{exe}: {t}") })
}

pub fn running_apps() -> Outcome {
    let names = process_names();
    let apps: BTreeSet<String> = visible_windows().iter().filter_map(|(h, _)| names.get(&pid_of(*h as _)).cloned()).collect();
    ok(apps.into_iter().collect::<Vec<_>>().join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_ram_and_disk() {
        let s = system_info("ram").text;
        assert!(s.starts_with("RAM ") && s.ends_with(" GB used"), "{s}");
        assert!(system_info("disk").text.contains("Disk C:\\ "));
        assert_eq!(system_info("nonsense").text, "Nothing to report.");
        let two = system_info("battery, RAM").text; // several parts, as the model asks
        assert!(two.contains("RAM ") && !two.contains("CPU") && !two.contains("Disk"), "{two}");
        assert!(system_info("cpu and disk").text.starts_with("CPU "));
        let c = cpu_percent();
        assert!((0.0..=100.0).contains(&c));
    }
}
