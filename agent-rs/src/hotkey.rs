//! Hold-to-talk through a low-level keyboard hook (agent/chibi_agent/hotkey.py, which uses
//! pynput): its own thread with a message loop; only hotkey down/up reach the agent. Keys pass
//! through (nothing is swallowed), as with pynput.

use std::sync::{Mutex, OnceLock};

use tokio::sync::mpsc::UnboundedSender;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, SetWindowsHookExW, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP,
};

use crate::{info, warn};

struct State {
    key: u32,
    mods: Vec<&'static [u32]>, // each modifier: the VKs that count for it
    down: Vec<bool>,           // per modifier
    active: bool,
    tx: UnboundedSender<bool>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
const ALT: &[u32] = &[0x12, 0xA4, 0xA5];
const CTRL: &[u32] = &[0x11, 0xA2, 0xA3];
const SHIFT: &[u32] = &[0x10, 0xA0, 0xA1];

/// "alt+1" -> (modifier VK sets, key VK)
fn parse(combo: &str) -> Option<(Vec<&'static [u32]>, u32)> {
    let mut mods = Vec::new();
    let mut key = None;
    for part in combo.split('+').map(|p| p.trim().to_lowercase()) {
        match part.as_str() {
            "alt" => mods.push(ALT),
            "ctrl" | "control" => mods.push(CTRL),
            "shift" => mods.push(SHIFT),
            p if p.len() == 1 && p.chars().next()?.is_ascii_alphanumeric() => key = Some(p.to_ascii_uppercase().as_bytes()[0] as u32),
            p if p.starts_with('f') && p[1..].parse::<u32>().map(|n| (1..=24).contains(&n)).unwrap_or(false) =>
                key = Some(0x6F + p[1..].parse::<u32>().ok()?),
            _ => return None,
        }
    }
    Some((mods, key?))
}

unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
        let down = matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        let up = matches!(wparam as u32, WM_KEYUP | WM_SYSKEYUP);
        if let Some(st) = STATE.get() {
            if let Ok(mut s) = st.try_lock() {
                let vk = kb.vkCode;
                for i in 0..s.mods.len() {
                    if s.mods[i].contains(&vk) {
                        if down { s.down[i] = true; }
                        if up { s.down[i] = false; }
                    }
                }
                let all = s.down.iter().all(|d| *d);
                if vk == s.key && down && all && !s.active {
                    s.active = true;
                    let _ = s.tx.send(true);
                } else if s.active && (up && (vk == s.key || !all)) {
                    s.active = false;
                    let _ = s.tx.send(false);
                }
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

/// Start the hook thread; `tx` gets true on hotkey down, false on up.
pub fn start(combo: &str, tx: UnboundedSender<bool>) {
    let Some((mods, key)) = parse(combo) else {
        warn!("hotkey", "can't read the push-to-talk hotkey {combo:?}");
        return;
    };
    let n = mods.len();
    let _ = STATE.set(Mutex::new(State { key, mods, down: vec![false; n], active: false, tx }));
    let combo = combo.to_string();
    std::thread::Builder::new().name("ptt-hook".into()).spawn(move || unsafe {
        let h = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), GetModuleHandleW(std::ptr::null()), 0);
        if h.is_null() {
            warn!("hotkey", "the keyboard hook didn't install");
            return;
        }
        info!("hotkey", "push-to-talk: {combo} (hold)");
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {}
    }).ok();
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses_combos() {
        let (m, k) = super::parse("alt+1").unwrap();
        assert_eq!((m.len(), k), (1, 0x31));
        assert_eq!(super::parse("ctrl+alt+s").unwrap().1, 0x53);
        assert_eq!(super::parse("ctrl+f5").unwrap().1, 0x74);
        assert!(super::parse("alt+?").is_none());
    }
}
