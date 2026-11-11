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

/// A fullscreen app has to stay in front, or stay away, this long before gaming mode follows.
/// Saber working on one monitor with a film fullscreen on the other moved the focus between them
/// every few seconds: gaming mode went on and off four times in 29 s, and each round unloaded and
/// reloaded the chat model, Whisper and F5 (five F5 loads, ready 73 s after start; 2026-11-11).
const SETTLE: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Default)]
pub struct Vram {
    fullscreen: String, // exe of the fullscreen app gaming mode follows, "" if none
    seen: String,       // what the overlay reported last (it becomes `fullscreen` once settled)
    report: u64,        // counts the overlay's reports: a newer one cancels a pending change
    manual: bool,       // the tray's "Gaming mode"
    preloaded: bool,    // gaming mode: models reloaded for the turn under way
}

impl Vram {
    /// The overlay's report. Some(n): gaming mode would change; call `settled(n)` after SETTLE.
    /// None: nothing to wait for (the same state, or a flip back that cancels a pending change).
    fn report(&mut self, exe: String) -> Option<u64> {
        self.report += 1;
        self.seen = exe;
        if self.seen.is_empty() == self.fullscreen.is_empty() {
            self.fullscreen = self.seen.clone(); // one game for another: only the name changes
            return None;
        }
        Some(self.report)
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

fn fits() -> bool {
    free_vram_mb().is_none_or(|f| f >= TURN_NEEDS_MB)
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

/// VramManager._update: gaming = the tray toggle or a fullscreen app.
async fn update(agent: &Arc<Agent>) {
    let (want, manual, exe) = {
        let v = agent.vram.lock().unwrap();
        (v.manual || !v.fullscreen.is_empty(), v.manual, v.fullscreen.clone())
    };
    if want == agent.gaming() {
        return;
    }
    agent.set_gaming(want);
    if want {
        info!("vram", "gaming mode on ({}): freeing VRAM", if exe.is_empty() { "manual" } else { &exe });
        agent.llm.unload().await;
        agent.voice("unload", json!({"what": "all"}));
        if manual { // a fullscreen app already hid her in the overlay
            agent.overlay("visibility", json!({"hidden": true, "reason": "gaming mode"}));
        }
    } else {
        info!("vram", "gaming mode off: loading models again");
        agent.overlay("visibility", json!({"hidden": false}));
        agent.voice("load", json!({"what": "all"}));
        agent.llm.warm().await;
    }
    agent.push_state();
}

/// PTT went down: in gaming mode, reload the models while Saber speaks (if a turn fits).
pub async fn on_ptt(agent: &Arc<Agent>) {
    if !agent.gaming() || agent.vram.lock().unwrap().preloaded || !fits() {
        return; // a turn that doesn't fit is refused in before_turn
    }
    agent.vram.lock().unwrap().preloaded = true;
    agent.voice("load", json!({"what": "tts"}));
    agent.llm.warm().await;
}

/// In gaming mode: true if a turn fits in free VRAM now (TTS reloaded for it).
pub async fn before_turn(agent: &Arc<Agent>) -> bool {
    if !agent.gaming() || agent.vram.lock().unwrap().preloaded {
        return true;
    }
    if !fits() {
        warn!("vram", "gaming mode: only {:?} MB free, need {TURN_NEEDS_MB}; skipping the turn", free_vram_mb());
        return false;
    }
    agent.vram.lock().unwrap().preloaded = true;
    agent.voice("load", json!({"what": "tts"}));
    true
}

/// She's done talking: in gaming mode, hand the VRAM back to the game.
pub async fn after_speech(agent: &Arc<Agent>) {
    agent.vram.lock().unwrap().preloaded = false;
    if agent.gaming() {
        agent.llm.unload().await;
        agent.voice("unload", json!({"what": "tts"}));
    }
}

#[cfg(test)]
mod tests {
    use super::Vram;

    #[test]
    fn gaming_mode_waits_for_the_focus_to_settle() {
        let mut v = Vram::default();
        // a film goes fullscreen and stays: the change holds after the wait
        let n = v.report("msedge.exe".into()).expect("a change to wait for");
        assert!(v.fullscreen.is_empty(), "not before the wait");
        assert!(v.settled(n) && v.fullscreen == "msedge.exe");
        // the focus hops to the other monitor and back within the wait: nothing changes
        let away = v.report(String::new()).expect("a change to wait for");
        assert_eq!(v.report("msedge.exe".into()), None, "back in front: nothing to wait for");
        assert!(!v.settled(away) && v.fullscreen == "msedge.exe");
        // another fullscreen app takes over: gaming mode stays, only the name follows
        assert_eq!(v.report("game.exe".into()), None);
        assert_eq!(v.fullscreen, "game.exe");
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

    /// The real GPU: cargo test --release live_nvml -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_nvml() {
        println!("free VRAM: {:?} MB", super::free_vram_mb());
    }
}
