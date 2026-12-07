//! vram.py: gaming mode and the VRAM budget. A fullscreen app in front (the overlay reports it)
//! or the tray toggle puts her in gaming mode: the overlay hides, both chat models are unloaded
//! and the voice drops F5 and Whisper. Push-to-talk still works: when it goes down, free VRAM is
//! checked through NVML and, if a turn fits, the models reload while Saber is still speaking.
//! Once she has finished speaking, everything is unloaded again.

use std::sync::{Arc, OnceLock};

use serde_json::json;

use crate::orch::Agent;
use crate::{info, warn};

pub const TURN_NEEDS_MB: u64 = 4800; // qwen3.5:4b at 8k (~3.95 GB) + F5 (~0.95 GB), spike 3
/// A turn whose chat model runs on the home server needs only F5 here.
pub const TTS_NEEDS_MB: u64 = 1000;

/// What a turn needs in free VRAM, given where its chat model runs.
fn turn_needs_mb(chat_remote: bool) -> u64 {
    if chat_remote { TTS_NEEDS_MB } else { TURN_NEEDS_MB }
}

/// A fullscreen app has to stay in front, or stay away, this long before gaming mode follows.
/// Saber working on one monitor with a film fullscreen on the other moved the focus between them
/// every few seconds: gaming mode went on and off four times in 29 s, and each round unloaded and
/// reloaded the chat model, Whisper and F5 (five F5 loads, ready 73 s after start; 2026-11-11).
const SETTLE: std::time::Duration = std::time::Duration::from_secs(5);

/// Fullscreen apps that are a film, not a game: she hides and stays quiet (gaming mode), but her
/// models stay loaded. A video needs no VRAM from her, and coming back from one cost a cold
/// chat-model load (5.4 s) and an F5 load. `[gaming] keep_models_for` replaces the list.
const KEEP_MODELS_FOR: &[&str] = &["msedge.exe", "chrome.exe", "firefox.exe", "brave.exe", "opera.exe", "vivaldi.exe",
    "vlc.exe", "mpv.exe", "mpc-hc64.exe", "mpc-be64.exe", "potplayermini64.exe", "wmplayer.exe", "video.ui.exe",
    "jellyfinmediaplayer.exe"];
static KEEP: std::sync::RwLock<Option<Vec<String>>> = std::sync::RwLock::new(None);

/// config.toml: [gaming] keep_models_for.
pub fn configure(cfg: &serde_json::Value) {
    if let Some(list) = cfg.get("gaming").and_then(|g| g.get("keep_models_for")).and_then(|l| l.as_array()) {
        *KEEP.write().unwrap() = Some(list.iter().filter_map(|v| v.as_str()).map(str::to_lowercase).collect());
    }
}

/// A fullscreen app her models have to make room for: any that isn't on the list.
fn needs_vram(exe: &str) -> bool {
    let exe = exe.to_lowercase();
    !exe.is_empty() && !match KEEP.read().unwrap().as_ref() {
        Some(list) => list.contains(&exe),
        None => KEEP_MODELS_FOR.contains(&exe.as_str()),
    }
}

#[derive(Default)]
pub struct Vram {
    fullscreen: String, // exe of the fullscreen app gaming mode follows, "" if none
    seen: String,       // what the overlay reported last (it becomes `fullscreen` once settled)
    report: u64,        // counts the overlay's reports: a newer one cancels a pending change
    manual: bool,       // the tray's "Gaming mode"
    freed: bool,        // her models are unloaded for a game (not for a film)
    preloaded: bool,    // gaming mode: models reloaded for the turn under way
}

impl Vram {
    /// The overlay's report. Some(n): gaming mode or the unloading would change; call
    /// `settled(n)` after SETTLE. None: nothing to wait for (the same state, or a flip back
    /// that cancels a pending change).
    fn report(&mut self, exe: String) -> Option<u64> {
        self.report += 1;
        self.seen = exe;
        if self.seen.is_empty() == self.fullscreen.is_empty() && needs_vram(&self.seen) == needs_vram(&self.fullscreen) {
            self.fullscreen = self.seen.clone(); // one game for another: only the name changes
            return None;
        }
        Some(self.report)
    }

    /// (gaming mode, models unloaded) as the tray toggle and the fullscreen app want them.
    fn wants(&self) -> (bool, bool) {
        (self.manual || !self.fullscreen.is_empty(), self.manual || needs_vram(&self.fullscreen))
    }

    /// SETTLE after report `n`: true if nothing was reported since, and the change now holds.
    fn settled(&mut self, n: u64) -> bool {
        if self.report != n {
            return false;
        }
        self.fullscreen = self.seen.clone();
        true
    }
}

type Init = unsafe extern "C" fn() -> i32;
type Handle = unsafe extern "C" fn(u32, *mut *mut std::ffi::c_void) -> i32;
#[repr(C)]
struct MemInfo { total: u64, free: u64, used: u64 }
type Mem = unsafe extern "C" fn(*mut std::ffi::c_void, *mut MemInfo) -> i32;

/// Free memory on GPU 0 in MiB through nvml.dll (the NVIDIA driver installs it); None without it.
pub fn free_vram_mb() -> Option<u64> {
    static NVML: OnceLock<Option<(Handle, Mem)>> = OnceLock::new();
    let (handle, mem) = (*NVML.get_or_init(|| unsafe {
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
        let name: Vec<u16> = "nvml.dll".encode_utf16().chain(std::iter::once(0)).collect();
        let lib = LoadLibraryW(name.as_ptr());
        if lib.is_null() {
            return None;
        }
        let init: Init = std::mem::transmute(GetProcAddress(lib, c"nvmlInit_v2".as_ptr() as *const u8)?);
        let handle: Handle = std::mem::transmute(GetProcAddress(lib, c"nvmlDeviceGetHandleByIndex_v2".as_ptr() as *const u8)?);
        let mem: Mem = std::mem::transmute(GetProcAddress(lib, c"nvmlDeviceGetMemoryInfo".as_ptr() as *const u8)?);
        (init() == 0).then_some((handle, mem))
    }))?;
    unsafe {
        let mut dev = std::ptr::null_mut();
        if handle(0, &mut dev) != 0 {
            return None;
        }
        let mut m = MemInfo { total: 0, free: 0, used: 0 };
        (mem(dev, &mut m) == 0).then_some(m.free / (1 << 20))
    }
}

fn needs(agent: &Agent) -> u64 {
    turn_needs_mb(agent.llm.host(crate::llm::Kind::Text) == crate::llm::Host::Remote)
}

fn fits(agent: &Agent) -> bool {
    free_vram_mb().is_none_or(|f| f >= needs(agent))
}

pub async fn set_fullscreen(agent: &Arc<Agent>, exe: String) {
    let Some(n) = agent.vram.lock().unwrap().report(exe) else { return };
    tokio::time::sleep(SETTLE).await;
    if agent.vram.lock().unwrap().settled(n) {
        update(agent).await;
    }
}

pub async fn set_manual(agent: &Arc<Agent>, on: bool) {
    agent.vram.lock().unwrap().manual = on;
    update(agent).await;
}

/// Her models are unloaded for a game: push-to-talk preloads them and they go again after she
/// has spoken. False in gaming mode for a film, where they simply stay.
pub fn freed(agent: &Agent) -> bool {
    agent.vram.lock().unwrap().freed
}

/// VramManager._update: gaming = the tray toggle or a fullscreen app (hidden, quiet); her models
/// are unloaded for the toggle and for any fullscreen app that isn't a browser or a player.
async fn update(agent: &Arc<Agent>) {
    let (gaming, free, was_freed, manual, exe) = {
        let mut v = agent.vram.lock().unwrap();
        let (gaming, free) = v.wants();
        let was = std::mem::replace(&mut v.freed, free);
        (gaming, free, was, v.manual, v.fullscreen.clone())
    };
    let name = if exe.is_empty() { "manual" } else { &exe };
    let changed = gaming != agent.gaming();
    if changed {
        agent.set_gaming(gaming);
        if gaming {
            info!("vram", "gaming mode on ({name}): {}", if free { "freeing VRAM" } else { "a film, her models stay" });
            if manual { // a fullscreen app already hid her in the overlay
                agent.overlay("visibility", json!({"hidden": true, "reason": "gaming mode"}));
            }
        } else {
            info!("vram", "gaming mode off{}", if was_freed { ": loading models again" } else { "" });
            agent.overlay("visibility", json!({"hidden": false}));
        }
    }
    if free != was_freed {
        if free {
            if !changed { info!("vram", "gaming mode ({name}): freeing VRAM"); }
            agent.llm.unload().await;
            agent.voice("unload", json!({"what": "all"}));
        } else {
            if !changed { info!("vram", "gaming mode ({name}): a film, loading models again"); }
            agent.voice("load", json!({"what": "all"}));
            agent.llm.warm().await;
        }
    }
    if changed {
        agent.push_state();
    }
}

/// PTT went down: in gaming mode, reload the models while Saber speaks (if a turn fits).
pub async fn on_ptt(agent: &Arc<Agent>) {
    if !freed(agent) || agent.vram.lock().unwrap().preloaded || !fits(agent) {
        return; // a turn that doesn't fit is refused in before_turn
    }
    agent.vram.lock().unwrap().preloaded = true;
    agent.voice("load", json!({"what": "tts"}));
    agent.llm.warm().await;
}

/// In gaming mode: true if a turn fits in free VRAM now (TTS reloaded for it).
pub async fn before_turn(agent: &Arc<Agent>) -> bool {
    if !freed(agent) || agent.vram.lock().unwrap().preloaded {
        return true;
    }
    if !fits(agent) {
        warn!("vram", "gaming mode: only {:?} MB free, need {}; skipping the turn", free_vram_mb(), needs(agent));
        return false;
    }
    agent.vram.lock().unwrap().preloaded = true;
    agent.voice("load", json!({"what": "tts"}));
    true
}

/// She's done talking: in gaming mode, hand the VRAM back to the game.
pub async fn after_speech(agent: &Arc<Agent>) {
    agent.vram.lock().unwrap().preloaded = false;
    if freed(agent) {
        agent.llm.unload().await;
        agent.voice("unload", json!({"what": "tts"}));
    }
}

#[cfg(test)]
mod tests {
    use super::{turn_needs_mb, Vram, TTS_NEEDS_MB, TURN_NEEDS_MB};

    #[test]
    fn a_turn_on_the_home_server_needs_only_the_voice_here() {
        assert_eq!(turn_needs_mb(false), TURN_NEEDS_MB);
        assert_eq!(turn_needs_mb(true), TTS_NEEDS_MB);
    }

    #[test]
    fn gaming_mode_waits_for_the_focus_to_settle() {
        let mut v = Vram::default();
        // a game goes fullscreen and stays: the change holds after the wait
        let n = v.report("game.exe".into()).expect("a change to wait for");
        assert!(v.fullscreen.is_empty(), "not before the wait");
        assert!(v.settled(n) && v.fullscreen == "game.exe");
        // the focus hops to the other monitor and back within the wait: nothing changes
        let away = v.report(String::new()).expect("a change to wait for");
        assert_eq!(v.report("game.exe".into()), None, "back in front: nothing to wait for");
        assert!(!v.settled(away) && v.fullscreen == "game.exe");
        // another game takes over: gaming mode stays, only the name follows
        assert_eq!(v.report("other.exe".into()), None);
        assert_eq!(v.fullscreen, "other.exe");
        // it closes and stays closed
        let n = v.report(String::new()).unwrap();
        assert!(v.settled(n) && v.fullscreen.is_empty());
        // 2026-11-11's start: on 7.5 s, off 1.5, on 6.5, off 3.5, on 6.5, off 1.5, on 2, off for good.
        // Only reports that stand for 5 s count: one round instead of four.
        let mut v = Vram::default();
        let mut changes = 0;
        for (exe, stands_s) in [("e", 7.5), ("", 1.5), ("e", 6.5), ("", 3.5), ("e", 6.5), ("", 1.5), ("e", 2.0), ("", 60.0)] {
            if let Some(n) = v.report(exe.into()) {
                if stands_s >= 5.0 && v.settled(n) { changes += 1; }
            }
        }
        assert_eq!(changes, 2, "on once, off once");
    }

    #[test]
    fn a_film_hides_her_but_keeps_her_models() {
        let mut v = Vram::default();
        assert_eq!(v.wants(), (false, false));
        let n = v.report("MSEdge.exe".into()).unwrap();
        assert!(v.settled(n));
        assert_eq!(v.wants(), (true, false), "gaming mode (hidden, quiet), models kept");
        // a game takes the screen from the film: still gaming, and now the models go (after the wait)
        let n = v.report("VALORANT-Win64-Shipping.exe".into()).expect("the unloading changes");
        assert_eq!(v.wants(), (true, false), "not before the wait");
        assert!(v.settled(n));
        assert_eq!(v.wants(), (true, true));
        // back to the film, then nothing
        let n = v.report("vlc.exe".into()).unwrap();
        assert!(v.settled(n));
        assert_eq!(v.wants(), (true, false));
        let n = v.report(String::new()).unwrap();
        assert!(v.settled(n));
        assert_eq!(v.wants(), (false, false));
        // the tray's toggle always frees, whatever is in front
        v.manual = true;
        assert_eq!(v.wants(), (true, true));
    }

    /// The real GPU: cargo test --release live_nvml -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_nvml() {
        println!("free VRAM: {:?} MB", super::free_vram_mb());
    }
}
