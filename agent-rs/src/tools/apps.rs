//! tools/apps.py: open applications (Start menu entries) and manage their windows.

use std::os::windows::process::CommandExt;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use std::mem::{size_of, zeroed};

use serde_json::{json, Value};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::keybd_event;
use windows_sys::Win32::UI::WindowsAndMessaging::{MoveWindow, PostMessageW, SetForegroundWindow, ShowWindow, WM_CLOSE};

use super::win::{title, visible_windows};
use super::{ok, Outcome, NO_WINDOW};

static APPS: Mutex<Option<(Instant, Vec<(String, String)>)>> = Mutex::new(None);

/// Start-menu name -> AppID (Win32 and Store apps), cached for 10 minutes.
fn start_apps() -> Vec<(String, String)> {
    let mut g = APPS.lock().unwrap();
    if let Some((t, a)) = g.as_ref() {
        if t.elapsed() < Duration::from_secs(600) && !a.is_empty() {
            return a.clone();
        }
    }
    let out = std::process::Command::new(crate::util::sys_exe("powershell"))
        .args(["-NoProfile", "-Command", "Get-StartApps | Select-Object Name, AppID | ConvertTo-Json -Compress"])
        .creation_flags(NO_WINDOW).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let v: Value = serde_json::from_str(&out).unwrap_or(json!([]));
    let rows = if v.is_array() { v.as_array().cloned().unwrap_or_default() } else { vec![v] };
    let apps: Vec<(String, String)> = rows.iter().filter_map(|r| Some((r["Name"].as_str()?.to_string(), r["AppID"].as_str()?.to_string()))).collect();
    *g = Some((Instant::now(), apps.clone()));
    apps
}

pub fn best_app(apps: &[(String, String)], name: &str) -> Option<usize> {
    let q = name.to_lowercase();
    let q = q.trim();
    let lower: Vec<String> = apps.iter().map(|(n, _)| n.to_lowercase()).collect();
    if let Some(i) = lower.iter().position(|l| l == q) {
        return Some(i);
    }
    let shortest = |f: &dyn Fn(&String) -> bool| lower.iter().enumerate().filter(|(_, l)| f(l)).min_by_key(|(_, l)| l.len()).map(|(i, _)| i);
    if let Some(i) = shortest(&|l: &String| l.starts_with(q) || l.split_whitespace().any(|w| w == q)) {
        return Some(i);
    }
    if let Some(i) = shortest(&|l: &String| l.contains(q)) {
        return Some(i);
    }
    // "vs code" -> Visual Studio Code: the query's letters as initials of the name's words
    let initials: String = q.chars().filter(|c| !c.is_whitespace()).collect();
    if initials.chars().count() >= 2 {
        let two: String = initials.chars().take(2).collect();
        if let Some(i) = shortest(&|l: &String| {
            let acro: String = l.split_whitespace().filter_map(|w| w.chars().next()).collect();
            acro.starts_with(&two) && q.split_whitespace().all(|p| l.contains(p) || p.chars().count() <= 2)
        }) {
            return Some(i);
        }
    }
    // difflib's close matches; `lower` is a dict in Python, so the last of equal names wins
    let m = super::difflib::close_match(q, &lower, 0.6)?;
    lower.iter().rposition(|l| l == m)
}

// --- windows -------------------------------------------------------------------------------
fn find_window(q: &str) -> Option<HWND> {
    let q = q.to_lowercase();
    visible_windows().into_iter().find(|(_, t)| t.to_lowercase().contains(&q)).map(|(h, _)| h as HWND)
}

const SW_MINIMIZE: i32 = 6;
const SW_MAXIMIZE: i32 = 3;
const SW_RESTORE: i32 = 9;

pub fn focus_window(t: &str) -> Outcome {
    let Some(hwnd) = find_window(t) else { return ok(format!("No open window matches '{t}'.")) };
    unsafe {
        ShowWindow(hwnd, SW_RESTORE);
        keybd_event(0x12, 0, 0, 0); // a tap of Alt lets SetForegroundWindow through
        keybd_event(0x12, 0, 2, 0);
        SetForegroundWindow(hwnd);
    }
    ok(format!("Focused '{}'.", title(hwnd, 256)))
}

pub fn arrange_window(t: &str, action: &str) -> Outcome {
    let Some(hwnd) = find_window(t) else { return ok(format!("No open window matches '{t}'.")) };
    let a = action.to_lowercase();
    unsafe {
        if a.starts_with("min") {
            ShowWindow(hwnd, SW_MINIMIZE);
        } else if a.starts_with("max") {
            ShowWindow(hwnd, SW_MAXIMIZE);
        } else if a.starts_with("rest") {
            ShowWindow(hwnd, SW_RESTORE);
        } else if a == "left" || a == "right" {
            let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(mon, &mut mi);
            let w = mi.rcWork;
            let half = (w.right - w.left).div_euclid(2);
            ShowWindow(hwnd, SW_RESTORE);
            let x = if a == "left" { w.left } else { w.left + half };
            MoveWindow(hwnd, x, w.top, half, w.bottom - w.top, 1);
        } else {
            return ok(format!("Unknown action '{action}'."));
        }
    }
    ok(format!("{action} '{}'.", title(hwnd, 256)))
}

pub fn close_window(t: &str) -> Outcome {
    let Some(hwnd) = find_window(t) else { return ok(format!("No open window matches '{t}'.")) };
    let name = title(hwnd, 256);
    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) }; // the app handles unsaved work itself
    ok(format!("Asked '{name}' to close."))
}

pub fn open_app(name: &str) -> Outcome {
    let apps = start_apps();
    match best_app(&apps, name) {
        None => ok(format!("No installed application matches '{name}'.")),
        Some(i) => {
            let _ = std::process::Command::new(crate::util::sys_exe("explorer")).arg(format!("shell:AppsFolder\\{}", apps[i].1))
                .creation_flags(NO_WINDOW).spawn();
            ok(format!("Opened {}.", apps[i].0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_matching_like_python() {
        let apps: Vec<(String, String)> = ["Spotify", "Visual Studio Code", "Microsoft Edge", "Notepad", "Notepad++"]
            .iter().map(|n| (n.to_string(), format!("id:{n}"))).collect();
        let name = |q: &str| best_app(&apps, q).map(|i| apps[i].0.clone());
        assert_eq!(name("spotify").as_deref(), Some("Spotify"));
        assert_eq!(name("notepad").as_deref(), Some("Notepad"));
        assert_eq!(name("edge").as_deref(), Some("Microsoft Edge"));
        assert_eq!(name("vs code").as_deref(), Some("Visual Studio Code"));
        assert_eq!(name("photoshop"), None);
        assert_eq!(name("spotfy").as_deref(), Some("Spotify")); // difflib
        assert_eq!(name("notpad").as_deref(), Some("Notepad"));
    }
}
