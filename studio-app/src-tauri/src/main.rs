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
use studio_core::agent::AgentTab;
use studio_core::character::CharacterTab;
use studio_core::link::{self, Event};
use studio_core::voice::VoiceTab;
use tauri::{Emitter, Manager};

struct Hub {
    send: Mutex<Sender<Value>>,
    snap: Mutex<Snapshot>,
    tabs: Mutex<Tabs>, // the tabs' state (studio-core), kept from the agent's messages
}

/// The tabs whose logic lives in Rust (studio-core); the page renders their `view()` JSON.
struct Tabs {
    voice: VoiceTab,
    agent: AgentTab,
    character: CharacterTab,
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

fn send_all(hub: &Hub, msgs: Vec<Value>) -> Result<(), String> {
    if !hub.snap.lock().unwrap().up {
        return Err("not connected to Raphael".into());
    }
    let tx = hub.send.lock().unwrap();
    for m in msgs {
        tx.send(m).map_err(|e| e.to_string())?;
    }
    Ok(())
}

// --- the Voice tab (studio-core::voice) ------------------------------------------------------------
#[tauri::command]
fn voice_view(hub: tauri::State<Hub>) -> Value {
    hub.tabs.lock().unwrap().voice.view()
}

#[tauri::command]
fn voice_edit(hub: tauri::State<Hub>, edit: Value) -> Value {
    let mut t = hub.tabs.lock().unwrap();
    t.voice.set_edit(&edit);
    t.voice.view()
}

#[tauri::command]
fn voice_reset(hub: tauri::State<Hub>) -> Value {
    let mut t = hub.tabs.lock().unwrap();
    t.voice.reset();
    t.voice.view()
}

#[tauri::command]
fn voice_apply(hub: tauri::State<Hub>) -> Result<Value, String> {
    let m = hub.tabs.lock().unwrap().voice.apply();
    send_all(&hub, m.into_iter().collect())?;
    Ok(hub.tabs.lock().unwrap().voice.view())
}

/// Say a test line (the voice first when it was changed).
#[tauri::command]
fn voice_say(hub: tauri::State<Hub>, line: String) -> Result<Value, String> {
    let msgs = {
        let mut t = hub.tabs.lock().unwrap();
        t.voice.line = line;
        t.voice.say()
    };
    send_all(&hub, msgs)?;
    Ok(hub.tabs.lock().unwrap().voice.view())
}

#[tauri::command]
fn voice_clear(hub: tauri::State<Hub>) -> Value {
    let mut t = hub.tabs.lock().unwrap();
    t.voice.history.clear();
    t.voice.view()
}

// --- the Agent tab (studio-core::agent) ------------------------------------------------------------
#[tauri::command]
fn agent_view(hub: tauri::State<Hub>) -> Value {
    hub.tabs.lock().unwrap().agent.view()
}

/// Change settings: each difference goes to the agent as config_set (it writes config.toml and
/// applies what it can; its studio_agent reply confirms).
#[tauri::command]
fn agent_edit(hub: tauri::State<Hub>, edit: Value) -> Result<Value, String> {
    let msgs = {
        let mut t = hub.tabs.lock().unwrap();
        t.agent.set_edit(&edit);
        let c = t.agent.changes();
        if !c.is_empty() {
            t.agent.got = t.agent.edit.clone(); // shown as sent until the agent's reply
        }
        c
    };
    send_all(&hub, msgs)?;
    Ok(hub.tabs.lock().unwrap().agent.view())
}

#[tauri::command]
fn agent_turn(hub: tauri::State<Hub>, line: String) -> Result<Value, String> {
    if !hub.snap.lock().unwrap().up {
        return Err("not connected to Raphael".into());
    }
    let m = {
        let mut t = hub.tabs.lock().unwrap();
        t.agent.line = line;
        t.agent.send_turn()
    };
    send_all(&hub, m.into_iter().collect())?;
    Ok(hub.tabs.lock().unwrap().agent.view())
}

// --- the Character tab (studio-core::character) ----------------------------------------------------
#[tauri::command]
fn character_view(hub: tauri::State<Hub>) -> Value {
    hub.tabs.lock().unwrap().character.view()
}

/// Pick what the tab shows: the outfit (selected), the previewed form, the mood.
#[tauri::command]
fn character_pick(hub: tauri::State<Hub>, pick: Value) -> Value {
    let mut t = hub.tabs.lock().unwrap();
    let c = &mut t.character;
    if let Some(s) = pick.get("selected").and_then(|x| x.as_str()) { c.selected = s.into(); }
    if let Some(f) = pick.get("form").and_then(|x| x.as_str()).filter(|f| *f == "chibi" || *f == "serious") { c.form = f.into(); }
    if let Some(m) = pick.get("mood").and_then(|x| x.as_str()) { c.mood = m.into(); }
    c.view()
}

/// Change her look (height, walk pace, sword, panel font size): sent as character_patch, which the
/// overlay checks, applies and saves in character.toml.
#[tauri::command]
fn character_look(hub: tauri::State<Hub>, look: Value) -> Result<Value, String> {
    let msgs = {
        let mut t = hub.tabs.lock().unwrap();
        t.character.set_look(&look);
        t.character.changes()
    };
    send_all(&hub, msgs)?;
    Ok(hub.tabs.lock().unwrap().character.view())
}

/// A 3D rig's overlay3d project: godot rigs are <project>/models/<file>.vrm.
fn project_of(vrm: &str) -> Option<std::path::PathBuf> {
    std::path::Path::new(vrm).parent()?.parent().map(|p| p.to_path_buf())
}

/// The takes that play a clip slot on the selected 3D rig (for the page's three.js preview).
#[tauri::command]
fn character_takes(hub: tauri::State<Hub>, slot: String) -> Value {
    let rig = hub.tabs.lock().unwrap().character.rig().unwrap_or_default();
    let Some(project) = project_of(&rig.path) else { return json!({"takes": []}) };
    let loops = std::fs::read_to_string(project.join("clips.gd")).ok()
        .and_then(|t| studio_core::clipcfg::looping_slots(&t).into_iter().find(|s| s.0 == slot).map(|s| s.1)).unwrap_or(true);
    studio_core::anims::slot_takes(&project, &slot, loops)
}

/// Let the page load what Raphael's outfits use (sprite packs, VRMs, Mixamo takes) through the asset protocol.
fn allow_rigs(app: &tauri::AppHandle, m: &Value) {
    let scope = app.asset_protocol_scope();
    for r in m["outfits"].as_object().into_iter().flat_map(|o| o.values()) {
        for form in ["chibi", "serious"] {
            let (kind, path) = (r[form]["kind"].as_str().unwrap_or(""), r[form]["path"].as_str().unwrap_or(""));
            match kind {
                "sprites" => { let _ = scope.allow_directory(path, true); }
                "godot" => {
                    if let Some(project) = project_of(path) {
                        let _ = scope.allow_directory(project.join("models"), true);
                        let _ = scope.allow_directory(project.join("anims"), true);
                    }
                }
                _ => {}
            }
        }
    }
}

/// The Windows wallpaper as a path the page may load through the asset protocol.
#[tauri::command]
fn windows_wallpaper(app: tauri::AppHandle) -> Option<String> {
    let p = wallpaper_path()?;
    let _ = app.asset_protocol_scope().allow_file(&p);
    Some(p.display().to_string())
}

/// The command line, for the page's testing flags (--tab <name>, --demo-say, --demo-agent).
#[tauri::command]
fn start_args() -> Vec<String> {
    std::env::args().skip(1).collect()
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
    let hub = Hub { send: Mutex::new(link.send.clone()), snap: Mutex::new(Snapshot { why: "connecting…".into(), ..Default::default() }),
        tabs: Mutex::new(Tabs { voice: VoiceTab::new(), agent: AgentTab::default(), character: CharacterTab::default() }) };
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(hub)
        .invoke_handler(tauri::generate_handler![hub_snapshot, send, windows_wallpaper, log, start_args, voice_view, voice_edit, voice_reset, voice_apply,
            voice_say, voice_clear, agent_view, agent_edit, agent_turn, character_view, character_pick, character_look, character_takes])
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
                                {
                                    let mut t = hub.tabs.lock().unwrap();
                                    t.voice.on_message(&m);
                                    t.agent.on_message(&m);
                                    t.character.on_message(&m);
                                }
                                if m.get("t").and_then(|t| t.as_str()) == Some("studio_character") {
                                    allow_rigs(&handle, &m);
                                }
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
