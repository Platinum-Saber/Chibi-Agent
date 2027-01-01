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
use studio_core::anims::AnimTab;
use studio_core::wheel::WheelTab;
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
    anims: AnimTab,
    wheel: WheelTab,
    avatars: studio_core::avatars::AvatarTab,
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
    character_json(&mut hub.tabs.lock().unwrap())
}

/// The tab's view; an avatar she wears gets its persona's name and icon from the avatar list.
fn character_json(t: &mut Tabs) -> Value {
    let mut v = t.character.view();
    let worn = v["worn"]["outfit"].as_str().unwrap_or("").to_string();
    if worn.starts_with(studio_core::avatars::OUTFIT_PREFIX) {
        avatars_json(t);
        if let Some(a) = t.avatars.all().find(|a| a.outfit() == worn) {
            let (name, icon) = (json!(a.persona), json!(a.icon.as_ref().or(a.portrait.as_ref()).map(|p| p.display().to_string())));
            let named = |c: &mut Value| { c["character_name"] = name.clone(); c["picture"] = icon.clone(); };
            named(&mut v["worn"]["card"]);
            v["outfits"].as_array_mut().into_iter().flatten().filter(|o| o["name"] == worn.as_str()).for_each(named);
        }
    }
    v
}

/// Pick what the tab shows: the outfit (selected), the previewed form, the mood.
#[tauri::command]
fn character_pick(hub: tauri::State<Hub>, pick: Value) -> Value {
    let mut t = hub.tabs.lock().unwrap();
    let c = &mut t.character;
    if let Some(s) = pick.get("selected").and_then(|x| x.as_str()) { c.selected = s.into(); }
    if let Some(f) = pick.get("form").and_then(|x| x.as_str()).filter(|f| *f == "chibi" || *f == "serious") { c.form = f.into(); }
    if let Some(m) = pick.get("mood").and_then(|x| x.as_str()) { c.mood = m.into(); }
    character_json(&mut t)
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
    Ok(character_json(&mut hub.tabs.lock().unwrap()))
}

/// A 3D rig's overlay3d project: godot rigs are <project>/models/<file>.vrm, avatars
/// <project>/models/avatars/<id>.vrm (the nearest folder up with a project.godot).
fn project_of(vrm: &str) -> Option<std::path::PathBuf> {
    let p = std::path::Path::new(vrm);
    p.ancestors().skip(1).find(|d| d.join("project.godot").is_file()).map(|d| d.to_path_buf())
        .or_else(|| p.parent()?.parent().map(|d| d.to_path_buf()))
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

// --- the Avatars tab (studio-core::avatars) ----------------------------------------------------------
fn avatars_json(t: &mut Tabs) -> Value {
    let Some((_, project)) = anim_rig(t) else {
        return json!({"families": [], "count": 0, "note": "No 3D outfit: the avatars live in the 3D project (overlay3d)"});
    };
    if t.anims.project.as_ref() != Some(&project) { t.anims.load(&project); }
    if t.avatars.project.as_ref() != Some(&project) || t.avatars.avatars.is_empty() {
        t.avatars.load(&project);
        studio_core::log(&format!("avatars: {} in {}", t.avatars.avatars.len(), project.display()));
    }
    // her own 3D bodies and the characters that ship with her head the list
    let c = &t.character;
    let own: Vec<(String, std::path::PathBuf)> = c.order.iter()
        .filter(|n| !n.starts_with(studio_core::avatars::OUTFIT_PREFIX))
        .filter_map(|n| c.rigs.get(n).map(|(a, _)| a).filter(|r| r.kind == "godot").map(|r| (n.clone(), r.path.clone().into())))
        .collect();
    t.avatars.set_own(studio_core::avatars::own_bodies(&own));
    let slots: Vec<String> = t.anims.slots.iter().map(|s| s.0.clone()).collect();
    let worn = t.character.worn.as_ref().map(|w| w.outfit.clone()).unwrap_or_default();
    t.avatars.view(&worn, &slots)
}

#[tauri::command]
fn avatars_view(hub: tauri::State<Hub>) -> Value {
    avatars_json(&mut hub.tabs.lock().unwrap())
}

/// Pick the avatar the tab previews (id) and the clip slot it plays.
#[tauri::command]
fn avatars_pick(hub: tauri::State<Hub>, pick: Value) -> Value {
    let mut t = hub.tabs.lock().unwrap();
    if let Some(id) = pick.get("id").and_then(|x| x.as_str()) { t.avatars.selected = id.into(); }
    if let Some(s) = pick.get("slot").and_then(|x| x.as_str()) { t.avatars.slot = s.into(); }
    if pick.get("reload").and_then(|x| x.as_bool()).unwrap_or(false) { t.avatars.avatars.clear(); }
    avatars_json(&mut t)
}

/// The takes the selected avatar plays in its slot: its own idles for Idle, else Raphael's takes.
#[tauri::command]
fn avatars_takes(hub: tauri::State<Hub>) -> Value {
    let t = hub.tabs.lock().unwrap();
    let Some(project) = t.avatars.project.clone() else { return json!({"takes": []}) };
    let loops = t.anims.slots.iter().find(|s| s.0 == t.avatars.slot).map(|s| s.1).unwrap_or(true);
    studio_core::avatars::takes(&project, &t.avatars.selected, &t.avatars.slot, loops)
}

// --- the Animations tab (studio-core::anims) -------------------------------------------------------
/// The 3D outfit the tab previews on (the one she wears if it's 3D, else the first 3D one) and its
/// overlay3d project (--overlay3d <dir> overrides it, for tests).
fn anim_rig(t: &Tabs) -> Option<(String, std::path::PathBuf)> {
    let c = &t.character;
    let pick = |n: &String| c.rigs.get(n).map(|(a, _)| a.clone()).filter(|r| r.kind == "godot");
    let worn = c.worn.as_ref().map(|w| w.outfit.clone()).unwrap_or_default();
    let rig = pick(&worn).or_else(|| c.order.iter().find_map(pick))?;
    let args: Vec<String> = std::env::args().collect();
    let project = args.iter().position(|a| a == "--overlay3d").and_then(|i| args.get(i + 1)).map(std::path::PathBuf::from).or_else(|| project_of(&rig.path))?;
    Some((rig.path, project))
}

fn anims_json(t: &mut Tabs) -> Value {
    let rig = anim_rig(t);
    if let Some((_, p)) = &rig {
        if t.anims.project.as_ref() != Some(p) {
            t.anims.load(p);
            studio_core::log(&format!("animations: {} ({} slots, {} takes)", p.display(), t.anims.slots.len(), t.anims.library.len()));
        }
    }
    let mut v = t.anims.view();
    v["vrm"] = json!(rig.map(|r| r.0));
    v["godot"] = json!(!t.character.godot_exe.is_empty());
    v
}

#[tauri::command]
fn anims_view(app: tauri::AppHandle, hub: tauri::State<Hub>) -> Value {
    let mut t = hub.tabs.lock().unwrap();
    if let Some((_, p)) = anim_rig(&t) {
        // the takes the preview loads (the --overlay3d test folder isn't a rig's)
        let _ = app.asset_protocol_scope().allow_directory(p.join("anims"), true);
    }
    anims_json(&mut t)
}

/// Show anims/mixamo in Explorer.
#[tauri::command]
fn anims_folder(hub: tauri::State<Hub>) {
    let t = hub.tabs.lock().unwrap();
    if let Some(p) = &t.anims.project {
        let _ = std::process::Command::new("explorer").arg(p.join("anims").join("mixamo")).spawn();
    }
}

/// Pick the slot shown, and the take previewed ("" = the slot's own random pick).
#[tauri::command]
fn anims_pick(hub: tauri::State<Hub>, pick: Value) -> Value {
    let mut t = hub.tabs.lock().unwrap();
    if let Some(s) = pick.get("selected").and_then(|x| x.as_str()) {
        if t.anims.selected != s { t.anims.selected = s.into(); t.anims.take.clear(); }
    }
    if let Some(k) = pick.get("take").and_then(|x| x.as_str()) { t.anims.take = k.into(); }
    if let Some(g) = pick.get("group").and_then(|x| x.as_str()) { t.anims.group = g.into(); }
    anims_json(&mut t)
}

/// Set one of the selected slot's settings (loop, vary, keep_height, start, end, lift); a value equal
/// to raphael.gd's default removes the line, so the file stays as short as it was.
#[tauri::command]
fn anims_set(hub: tauri::State<Hub>, key: String, value: Value) -> Value {
    let mut t = hub.tabs.lock().unwrap();
    let slot = t.anims.selected.clone();
    let loops_default = t.anims.slots.iter().find(|s| s.0 == slot).map(|s| s.1).unwrap_or(true);
    let r3 = |v: &Value| json!((v.as_f64().unwrap_or(0.0) * 1000.0).round() / 1000.0);
    let (now, default, v) = match key.as_str() {
        "loop" => (json!(t.anims.loops(&slot)), json!(loops_default), json!(value.as_bool().unwrap_or(true))),
        "vary" => (json!(t.anims.flag(&slot, "vary", true)), json!(true), json!(value.as_bool().unwrap_or(true))),
        "keep_height" => (json!(t.anims.flag(&slot, "keep_height", false)), json!(false), json!(value.as_bool().unwrap_or(false))),
        "start" | "end" | "lift" => (r3(&json!(t.anims.number(&slot, &key))), json!(0.0), r3(&value)),
        _ => return anims_json(&mut t),
    };
    if v != now {
        t.anims.set(&slot, &key, v, default);
    }
    anims_json(&mut t)
}

#[tauri::command]
fn anims_files(hub: tauri::State<Hub>, files: Vec<String>) -> Value {
    let mut t = hub.tabs.lock().unwrap();
    let slot = t.anims.selected.clone();
    t.anims.set_files(&slot, &files);
    if !files.contains(&t.anims.take) { t.anims.take.clear(); }
    anims_json(&mut t)
}

/// Save the studio's copy of clip_sources.cfg and tell her renderers to bake the takes again.
#[tauri::command]
fn anims_save(hub: tauri::State<Hub>) -> Value {
    let saved = hub.tabs.lock().unwrap().anims.save();
    if saved {
        studio_core::log("animations: clip_sources.cfg saved; clips_reload sent");
        let _ = send_all(&hub, vec![AnimTab::reload_msg()]); // not connected: she reads the copy when she starts
    }
    anims_json(&mut hub.tabs.lock().unwrap())
}

#[tauri::command]
fn anims_revert(hub: tauri::State<Hub>) -> Value {
    let mut t = hub.tabs.lock().unwrap();
    t.anims.revert();
    anims_json(&mut t)
}

/// Copy an FBX into anims/mixamo/<group>/ and import the project headless; an `anims` event says
/// when it's done.
#[tauri::command]
fn anims_add_fbx(app: tauri::AppHandle, hub: tauri::State<Hub>, path: String, group: String) -> Value {
    {
        let mut t = hub.tabs.lock().unwrap();
        let exe = t.character.godot_exe.clone();
        t.anims.group = group;
        t.anims.add_fbx(std::path::Path::new(&path), &exe);
    }
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let hub = app.state::<Hub>();
        let mut t = hub.tabs.lock().unwrap();
        if t.anims.import.is_none() {
            break;
        }
        if let Some(rel) = t.anims.poll_import() {
            studio_core::log(&format!("animations: imported {rel} in {} ms", t.anims.import_ms.unwrap_or(0)));
        }
        if t.anims.import.is_none() {
            drop(t);
            let _ = app.emit("anims", json!({"imported": true}));
            break;
        }
    });
    anims_json(&mut hub.tabs.lock().unwrap())
}

// --- the Wheel tab (studio-core::wheel) ------------------------------------------------------------
/// overlay/icons/wheel (the built-in poses' silhouettes), beside the rig maps (overlay/rigs/*.toml).
fn builtin_icons(t: &Tabs) -> Option<std::path::PathBuf> {
    let (r, _) = t.character.rigs.values().find(|(r, _)| !r.map.is_empty())?;
    Some(std::path::Path::new(&r.map).parent()?.parent()?.join("icons").join("wheel"))
}

fn wheel_json(t: &mut Tabs) -> Value {
    let character = t.character.character.clone();
    t.wheel.sync(character.as_ref());
    let anims = anims_json(t); // the clip slots and takes the slots can play
    let moods: Vec<String> = t.character.rigs.values().find(|(r, _)| r.kind == "sprites")
        .map(|(r, _)| studio_core::character::read_moods(std::path::Path::new(&r.map)).into_iter().map(|m| m.0).collect()).unwrap_or_default();
    let mut v = t.wheel.view(builtin_icons(t).as_deref());
    v["clip_slots"] = json!(anims["slots"].as_array().map(|a| a.iter().filter_map(|s| s["name"].as_str().map(String::from)).collect::<Vec<_>>()).unwrap_or_default());
    v["takes"] = anims["library"].clone();
    v["moods"] = json!(moods);
    v["can_render"] = json!(anims["vrm"].is_string() && !t.character.godot_exe.is_empty());
    v
}

#[tauri::command]
fn wheel_view(app: tauri::AppHandle, hub: tauri::State<Hub>) -> Value {
    let mut t = hub.tabs.lock().unwrap();
    let scope = app.asset_protocol_scope();
    if let Some(b) = builtin_icons(&t) { let _ = scope.allow_directory(b, false); }
    if let Some(d) = studio_core::wheel::icon_dir() { let _ = std::fs::create_dir_all(&d); let _ = scope.allow_directory(d, false); }
    wheel_json(&mut t)
}

#[tauri::command]
fn wheel_pick(hub: tauri::State<Hub>, slot: usize) -> Value {
    let mut t = hub.tabs.lock().unwrap();
    t.wheel.selected = slot.min(studio_core::wheel::SLOTS - 1);
    wheel_json(&mut t)
}

#[tauri::command]
fn wheel_set(hub: tauri::State<Hub>, slot: usize, edit: Value) -> Value {
    let mut t = hub.tabs.lock().unwrap();
    t.wheel.set_slot(slot, &edit);
    wheel_json(&mut t)
}

/// "reset": the built-in eight; "revert": as Raphael has them.
#[tauri::command]
fn wheel_reset(hub: tauri::State<Hub>, to: String) -> Value {
    let mut t = hub.tabs.lock().unwrap();
    t.wheel.edit = if to == "reset" { Some(studio_core::wheel::defaults()) } else { t.wheel.saved.clone() };
    wheel_json(&mut t)
}

/// Write each take slot's [Wheel<n>] section (that one file) into the clip_sources edit; saved (with
/// clips_reload) when it changed. False when there's no overlay3d to write to.
fn wheel_sections(hub: &Hub, t: &mut Tabs) -> bool {
    let slots = t.wheel.slots();
    if !slots.iter().any(|s| studio_core::wheel::kind(&s.plays).0 == "take") {
        return true;
    }
    anims_json(t);
    if t.anims.cfg.is_none() {
        return false;
    }
    for (i, s) in slots.iter().enumerate() {
        if let ("take", file) = studio_core::wheel::kind(&s.plays) {
            let sec = format!("Wheel{}", i + 1);
            if t.anims.files(&sec) != [file.to_string()] {
                t.anims.set_files(&sec, &[file.to_string()]);
            }
        }
    }
    if t.anims.dirty() && t.anims.save() {
        let _ = send_all(hub, vec![AnimTab::reload_msg()]);
    }
    true
}

/// Apply: the slots go to the overlay (character_patch, saved in character.toml); take slots also get
/// their [Wheel<n>] sections in the studio's clip_sources.cfg.
#[tauri::command]
fn wheel_apply(hub: tauri::State<Hub>) -> Result<Value, String> {
    let mut t = hub.tabs.lock().unwrap();
    if !wheel_sections(&hub, &mut t) {
        return Err("no overlay3d project for the take slots (needs a 3D outfit)".into());
    }
    let msg = studio_core::wheel::patch(&t.wheel.slots());
    drop(t);
    send_all(&hub, vec![msg])?;
    studio_core::log("wheel: slots applied");
    let mut t = hub.tabs.lock().unwrap();
    t.wheel.note = "Sent to Raphael: right-click her to try it".into();
    Ok(wheel_json(&mut t))
}

/// Render slot i's icon from her 3D body (Godot's preview mode, off-screen); a `wheel` event says when.
#[tauri::command]
fn wheel_render(app: tauri::AppHandle, hub: tauri::State<Hub>, slot: usize) -> Result<Value, String> {
    let mut t = hub.tabs.lock().unwrap();
    let s = t.wheel.slots().get(slot).cloned().ok_or("no such slot")?;
    let (rig, project) = anim_rig(&t).ok_or("rendering an icon needs a 3D outfit")?;
    if t.character.godot_exe.is_empty() {
        return Err("no [overlay] godot_exe in config.toml".into());
    }
    let clip = match studio_core::wheel::kind(&s.plays) {
        ("clip", a) => a.to_string(),
        ("take", _) => {
            // the take plays through its [Wheel<n>] section: written and saved first
            if !wheel_sections(&hub, &mut t) { return Err("no overlay3d project for the take".into()); }
            format!("Wheel{}", slot + 1)
        }
        _ => return Err("built-in poses keep their own icons".into()),
    };
    let model = std::path::Path::new(&rig).file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    let at = s.hold_s.unwrap_or(8.0).min(1.5);
    t.wheel.render = Some((slot, studio_core::wheel::render_icon(std::path::Path::new(&t.character.godot_exe), &project, &model, &clip, "", at, slot + 1)));
    t.wheel.note = format!("Rendering slot {}'s icon from her 3D body (a few seconds)…", slot + 1);
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let hub = app.state::<Hub>();
        let mut t = hub.tabs.lock().unwrap();
        if t.wheel.render.is_none() { break; }
        if let Some(ok) = t.wheel.poll_render() {
            studio_core::log(&format!("wheel: icon render {} ({} ms)", if ok { "done" } else { "failed" }, t.wheel.render_ms.unwrap_or(0)));
            drop(t);
            let _ = app.emit("wheel", json!({"rendered": ok}));
            break;
        }
    });
    Ok(wheel_json(&mut t))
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
        tabs: Mutex::new(Tabs { voice: VoiceTab::new(), agent: AgentTab::default(), character: CharacterTab::default(), anims: AnimTab::default(), wheel: WheelTab::default(), avatars: Default::default() }) };
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(hub)
        .invoke_handler(tauri::generate_handler![hub_snapshot, send, windows_wallpaper, log, start_args, voice_view, voice_edit, voice_reset, voice_apply,
            voice_say, voice_clear, agent_view, agent_edit, agent_turn, character_view, character_pick, character_look, character_takes, avatars_view, avatars_pick, avatars_takes, anims_view, anims_pick, anims_set, anims_files, anims_save, anims_revert, anims_add_fbx, anims_folder, wheel_view, wheel_pick, wheel_set, wheel_reset, wheel_apply, wheel_render])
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
