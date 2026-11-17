// No console window, like the other Raphael processes.
#![windows_subsystem = "windows"]

//! Raphael Studio on Tauri (WebView2): the page (studio-app/src) reuses Splat to Model's glass panels,
//! ribbon and icons, and draws 3D with three.js; this backend is the studio's Rust side. It holds the
//! hub link to Raphael's agent (studio-core::link) and hands every message to the page as a `hub`
//! event, keeping the latest of each kind so a page that loads later can catch up (`hub_snapshot`).

use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::sync::Mutex;
use std::time::Instant;

use serde_json::{json, Value};
use studio_core::link::{self, Event};
use tauri::{Emitter, Manager};

struct Hub {
    send: Mutex<Sender<Value>>,
    snap: Mutex<Snapshot>,
}

#[derive(Default)]
struct Snapshot {
    up: bool,
    why: String,
    last: HashMap<String, Value>, // the latest message of each kind
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// One studio at a time (the cat finds it by its title): a second start shows the first.
fn single_instance() -> bool {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, SetForegroundWindow, ShowWindow, SW_RESTORE};
    unsafe {
        let _m = CreateMutexW(std::ptr::null(), 0, wide("Local\\RaphaelStudio").as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let h = FindWindowW(std::ptr::null(), wide("Raphael Studio").as_ptr());
            if !h.is_null() {
                ShowWindow(h, SW_RESTORE);
                SetForegroundWindow(h);
            }
            return false;
        }
    }
    true
}

/// Windows' wallpaper (the default backdrop), if it is a file.
fn wallpaper_path() -> Option<std::path::PathBuf> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETDESKWALLPAPER};
    let mut buf = [0u16; 1024];
    let ok = unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, buf.len() as u32, buf.as_mut_ptr() as *mut _, 0) };
    let n = buf.iter().position(|&c| c == 0).unwrap_or(0);
    let p = std::path::PathBuf::from(String::from_utf16_lossy(&buf[..n]));
    (ok != 0 && n > 0 && p.is_file()).then_some(p)
}

#[tauri::command]
fn hub_snapshot(hub: tauri::State<Hub>) -> Value {
    let s = hub.snap.lock().unwrap();
    json!({"up": s.up, "why": s.why, "last": s.last})
}

/// A message for the agent (it accepts only the kinds the studio's steps wired; see orch.rs).
#[tauri::command]
fn send(hub: tauri::State<Hub>, msg: Value) -> Result<(), String> {
    if !hub.snap.lock().unwrap().up {
        return Err("not connected to Raphael".into());
    }
    hub.send.lock().unwrap().send(msg).map_err(|e| e.to_string())
}

/// The Windows wallpaper as a path the page may load through the asset protocol.
#[tauri::command]
fn windows_wallpaper(app: tauri::AppHandle) -> Option<String> {
    let p = wallpaper_path()?;
    let _ = app.asset_protocol_scope().allow_file(&p);
    Some(p.display().to_string())
}

/// A line from the page into studio.log (timings, errors).
#[tauri::command]
fn log(msg: String) {
    studio_core::log(&format!("page: {msg}"));
}

fn main() {
    let t0 = Instant::now();
    if !single_instance() {
        return;
    }
    studio_core::log("start: Tauri studio");
    let link = link::start(|| {});
    let hub = Hub { send: Mutex::new(link.send.clone()), snap: Mutex::new(Snapshot { why: "connecting…".into(), ..Default::default() }) };
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(hub)
        .invoke_handler(tauri::generate_handler![hub_snapshot, send, windows_wallpaper, log])
        .setup(move |app| {
            studio_core::log(&format!("window set up {} ms after start", t0.elapsed().as_millis()));
            let handle = app.handle().clone();
            let events = link.events;
            std::thread::Builder::new().name("hub-events".into()).spawn(move || {
                for ev in events {
                    let hub = handle.state::<Hub>();
                    let payload = {
                        let mut s = hub.snap.lock().unwrap();
                        match ev {
                            Event::Up => {
                                s.up = true;
                                s.why.clear();
                                json!({"kind": "up"})
                            }
                            Event::Down(why) => {
                                *s = Snapshot { why: why.clone(), ..Default::default() };
                                json!({"kind": "down", "why": why})
                            }
                            Event::Message(m) => {
                                if let Some(t) = m.get("t").and_then(|t| t.as_str()) {
                                    s.last.insert(t.to_string(), m.clone());
                                }
                                json!({"kind": "msg", "m": m})
                            }
                        }
                    };
                    let _ = handle.emit("hub", payload);
                }
            })?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Raphael Studio");
}
