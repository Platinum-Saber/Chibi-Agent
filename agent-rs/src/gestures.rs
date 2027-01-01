//! Webcam gestures → actions. raphael-vision (vision-rs/) says what the hands are doing (`vis`:
//! hand states and motion events); this decides what that means. Gestures are Saber's own input,
//! like a hotkey, so they skip the confirmation gate, but thumbs up/down can *answer* it.
//!
//! Guards against stray hands: a sign must be held (and the hand steady) before it fires, each
//! binding has a cooldown, and the camera is off unless Saber turns it on.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::info;

/// What a gesture can do. `[vision.bindings]` maps gesture names to these by name.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    ConfirmYes,
    ConfirmNo,
    Happy,
    WaveBack,
    PttDown,
    PttUp,
    Stop,
    Media(&'static str),
    DesktopLeft,
    DesktopRight,
    WindowNext,
    WindowPrev,
    /// a hotkey string such as "ctrl+alt+m"
    Keys(String),
    /// the hand cursor for the overlay (0..1 of the camera's active area), pinching or not
    Hand { id: u32, x: f32, y: f32, pinch: bool },
    HandGone,
    /// both hands pinching: their midpoint (0..1) and distance (fraction of the frame width)
    WindowGrab { mid: [f32; 2], dist: f32 },
    WindowMove { mid: [f32; 2], dist: f32 },
    WindowRelease,
}

pub fn parse_action(s: &str) -> Option<Action> {
    let s = s.trim();
    Some(match s {
        "confirm_yes" => Action::ConfirmYes,
        "confirm_no" => Action::ConfirmNo,
        "happy" => Action::Happy,
        "wave_back" => Action::WaveBack,
        "ptt" => Action::PttDown,
        "stop" => Action::Stop,
        "play_pause" => Action::Media("toggle"),
        "next_track" => Action::Media("next"),
        "prev_track" => Action::Media("previous"),
        "desktop_left" => Action::DesktopLeft,
        "desktop_right" => Action::DesktopRight,
        "window_next" => Action::WindowNext,
        "window_prev" => Action::WindowPrev,
        "none" | "" => return None,
        k if k.starts_with("keys:") => Action::Keys(k[5..].to_string()),
        _ => return None,
    })
}

/// Gesture names: a held sign (`thumbs_up`, `victory`, a trained label…), `<sign>_hold` for the
/// longer holds, a motion (`wave`, `circle_cw`), or a swipe with the sign it was made with
/// (`swipe_left:open`, `swipe_right:victory`).
pub fn default_bindings() -> HashMap<String, String> {
    [
        ("thumbs_up", "happy"),
        ("thumbs_down", "none"),
        ("open_hold", "ptt"),
        ("fist_hold", "stop"),
        ("victory", "play_pause"),
        ("wave", "wave_back"),
        ("swipe_left:open", "desktop_left"),
        ("swipe_right:open", "desktop_right"),
        ("swipe_left:victory", "window_prev"),
        ("swipe_right:victory", "window_next"),
        ("circle_cw", "next_track"),
        ("circle_ccw", "prev_track"),
    ]
    .into_iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect()
}

#[derive(Clone, Debug)]
pub struct Timing {
    /// a sign fires after this long held
    pub hold: f64,
    /// `<sign>_hold` (push-to-talk, stop) after this long
    pub long_hold: f64,
    /// thumbs up/down answering a confirm card
    pub confirm_hold: f64,
    pub cooldown: f64,
    /// frames both hands must pinch before the window is taken
    pub two_hand_frames: u32,
    /// how long a hand may vanish, or the push-to-talk palm change sign, before it counts:
    /// tracking drops a frame now and then and the sign flickers through "none"
    pub grace: f64,
}

impl Default for Timing {
    fn default() -> Self {
        Timing { hold: 0.35, long_hold: 0.6, confirm_hold: 0.6, cooldown: 1.2, two_hand_frames: 3, grace: 0.4 }
    }
}

#[derive(Default)]
struct Held {
    sign: String,
    since: f64,
    /// palm cursor where the hold started: a moving hand isn't holding a sign
    at: [f32; 2],
    fired: bool,
    fired_long: bool,
    /// last time the hand was in a frame
    seen: f64,
}

pub struct Engine {
    pub bindings: HashMap<String, String>,
    pub timing: Timing,
    held: HashMap<u32, Held>,
    last_fired: HashMap<String, f64>,
    ptt_by: Option<u32>,
    /// the push-to-talk palm stopped being open at this time
    ptt_off: Option<f64>,
    /// no hand in frame since this time (None: a hand is in frame, or HandGone was sent)
    absent: Option<f64>,
    two_hand: u32,
    window: bool,
    /// the camera's active area: hands rarely reach the frame's edges
    pub area: [f32; 4],
}

impl Engine {
    pub fn new(bindings: HashMap<String, String>) -> Engine {
        Engine {
            bindings,
            timing: Timing::default(),
            held: HashMap::new(),
            last_fired: HashMap::new(),
            ptt_by: None,
            ptt_off: None,
            absent: None,
            two_hand: 0,
            window: false,
            area: [0.12, 0.10, 0.88, 0.80],
        }
    }

    fn bound(&mut self, now: f64, gesture: &str, out: &mut Vec<Action>) {
        let Some(a) = self.bindings.get(gesture).and_then(|s| parse_action(s)) else { return };
        if self.last_fired.get(gesture).is_some_and(|t| now - t < self.timing.cooldown) {
            return;
        }
        self.last_fired.insert(gesture.to_string(), now);
        out.push(a);
    }

    fn to_area(&self, p: [f32; 2]) -> (f32, f32) {
        let a = self.area;
        (((p[0] - a[0]) / (a[2] - a[0])).clamp(0.0, 1.0), ((p[1] - a[1]) / (a[3] - a[1])).clamp(0.0, 1.0))
    }

    /// One `vis` message at time `now` (s); `confirming`: a confirm card is open.
    pub fn on_vis(&mut self, now: f64, vis: &Value, confirming: bool) -> Vec<Action> {
        let mut out = Vec::new();
        let hands: Vec<&Value> = vis["hands"].as_array().map(|v| v.iter().collect()).unwrap_or_default();
        let id = |h: &Value| h["id"].as_u64().unwrap_or(0) as u32;
        let f2 = |h: &Value, k: &str| [h[k][0].as_f64().unwrap_or(0.0) as f32, h[k][1].as_f64().unwrap_or(0.0) as f32];
        // hands that left: their holds end (and push-to-talk with them)
        let ids: Vec<u32> = hands.iter().map(|h| id(h)).collect();
        for (k, st) in self.held.iter_mut() {
            if ids.contains(k) {
                st.seen = now;
            }
        }
        let grace = self.timing.grace;
        self.held.retain(|_, st| now - st.seen <= grace);
        if let Some(p) = self.ptt_by {
            if !self.held.contains_key(&p) {
                self.ptt_by = None;
                self.ptt_off = None;
                out.push(Action::PttUp);
            }
        }
        // two hands pinching: the foreground window follows them
        let pinching: Vec<&&Value> = hands.iter().filter(|h| h["pinch"].as_bool().unwrap_or(false)).collect();
        if pinching.len() >= 2 {
            let (a, b) = (f2(pinching[0], "cursor"), f2(pinching[1], "cursor"));
            let mid = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
            let dist = (a[0] - b[0]).hypot(a[1] - b[1]);
            self.two_hand += 1;
            if self.window {
                out.push(Action::WindowMove { mid, dist });
            } else if self.two_hand >= self.timing.two_hand_frames {
                self.window = true;
                out.push(Action::HandGone); // the overlay mustn't grab her meanwhile
                out.push(Action::WindowGrab { mid, dist });
            }
        } else {
            self.two_hand = 0;
            if self.window {
                self.window = false;
                out.push(Action::WindowRelease);
            }
        }
        // the hand cursor (one hand; the first one seen) for picking her up
        if !self.window {
            match hands.first() {
                Some(h) => {
                    let (x, y) = self.to_area(f2(h, "cursor"));
                    out.push(Action::Hand { id: id(h), x, y, pinch: h["pinch"].as_bool().unwrap_or(false) });
                }
                None => {
                    // one HandGone, once the hand has been gone for the grace time
                    let since = *self.absent.get_or_insert(now);
                    if now - since >= grace && since >= 0.0 {
                        out.push(Action::HandGone);
                        self.absent = Some(f64::NEG_INFINITY);
                    }
                }
            }
            if !hands.is_empty() {
                self.absent = None;
            }
        }
        // held signs
        for h in &hands {
            let hid = id(h);
            let sign = h["sign"].as_str().unwrap_or("none").to_string();
            let cur = f2(h, "cursor");
            let palm = h["palm_len"].as_f64().unwrap_or(0.1) as f32;
            let pinch = h["pinch"].as_bool().unwrap_or(false);
            let st = self.held.entry(hid).or_insert_with(|| Held { seen: now, ..Default::default() });
            // the push-to-talk palm: moving is fine, and it lets go only after `grace` without "open"
            if self.ptt_by == Some(hid) {
                if sign == "open" {
                    self.ptt_off = None;
                    continue;
                }
                let off = *self.ptt_off.get_or_insert(now);
                if now - off < grace {
                    continue;
                }
                self.ptt_by = None;
                self.ptt_off = None;
                out.push(Action::PttUp);
            }
            let moved = (cur[0] - st.at[0]).hypot(cur[1] - st.at[1]) > palm * 0.6;
            if st.sign != sign || moved {
                *st = Held { sign: sign.clone(), since: now, at: cur, fired: false, fired_long: false, seen: now };
                continue;
            }
            if sign == "none" || pinch || self.window {
                continue;
            }
            let held_for = now - st.since;
            let (fire, fire_long) = (!st.fired, !st.fired_long);
            if confirming && (sign == "thumbs_up" || sign == "thumbs_down") {
                if fire && held_for >= self.timing.confirm_hold {
                    self.held.get_mut(&hid).unwrap().fired = true;
                    out.push(if sign == "thumbs_up" { Action::ConfirmYes } else { Action::ConfirmNo });
                }
                continue;
            }
            if fire && held_for >= self.timing.hold {
                self.held.get_mut(&hid).unwrap().fired = true;
                self.bound(now, &sign, &mut out);
            }
            if fire_long && held_for >= self.timing.long_hold {
                self.held.get_mut(&hid).unwrap().fired_long = true;
                let g = format!("{sign}_hold");
                let n = out.len();
                self.bound(now, &g, &mut out);
                if out.len() > n && out[n] == Action::PttDown {
                    self.ptt_by = Some(hid);
                }
            }
        }
        // motion events
        for e in vis["events"].as_array().into_iter().flatten() {
            let kind = e["kind"].as_str().unwrap_or("");
            let sign = e["sign"].as_str().unwrap_or("none");
            if kind.is_empty() || self.window {
                continue;
            }
            // a swipe ends any hold it started from
            if let Some(st) = self.held.get_mut(&(e["hand"].as_u64().unwrap_or(0) as u32)) {
                st.fired = true;
                st.fired_long = true;
            }
            if kind.starts_with("swipe_") {
                self.bound(now, &format!("{kind}:{sign}"), &mut out);
            } else {
                self.bound(now, kind, &mut out);
            }
        }
        out
    }
}

// --- doing it -----------------------------------------------------------------------------------

mod input {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP};

    pub fn vk(name: &str) -> Option<u8> {
        let n = name.trim().to_lowercase();
        Some(match n.as_str() {
            "ctrl" | "control" => 0x11,
            "alt" => 0x12,
            "shift" => 0x10,
            "win" => 0x5B,
            "left" => 0x25,
            "up" => 0x26,
            "right" => 0x27,
            "down" => 0x28,
            "esc" | "escape" => 0x1B,
            "tab" => 0x09,
            "enter" => 0x0D,
            "space" => 0x20,
            s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() => s.as_bytes()[0].to_ascii_uppercase(),
            s if s.starts_with('f') && s[1..].parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)) => 0x6F + s[1..].parse::<u8>().unwrap(),
            _ => return None,
        })
    }

    /// Press the keys of "ctrl+alt+x" in order, release them in reverse.
    pub fn chord(keys: &str) -> bool {
        let Some(vks) = keys.split('+').map(vk).collect::<Option<Vec<u8>>>() else { return false };
        let ext = |v: u8| if (0x25..=0x28).contains(&v) || v == 0x5B { KEYEVENTF_EXTENDEDKEY } else { 0 };
        unsafe {
            for &v in &vks {
                keybd_event(v, 0, ext(v), 0);
            }
            for &v in vks.iter().rev() {
                keybd_event(v, 0, ext(v) | KEYEVENTF_KEYUP, 0);
            }
        }
        true
    }
}

mod window {
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetShellWindow, GetSystemMetrics, GetWindowRect, IsZoomed, SetWindowPos, ShowWindow, SM_CXVIRTUALSCREEN,
        SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOZORDER, SW_RESTORE,
    };

    /// The virtual desktop: x, y, w, h in pixels.
    pub fn screen() -> (f32, f32, f32, f32) {
        unsafe {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN) as f32,
                GetSystemMetrics(SM_YVIRTUALSCREEN) as f32,
                GetSystemMetrics(SM_CXVIRTUALSCREEN) as f32,
                GetSystemMetrics(SM_CYVIRTUALSCREEN) as f32,
            )
        }
    }

    pub struct Grab {
        pub hwnd: isize,
        pub rect: [f32; 4],
        pub mid: [f32; 2],
        pub dist: f32,
    }

    /// The foreground window, restored if maximized; None for the desktop or our own overlay.
    pub fn grab(mid: [f32; 2], dist: f32, own_pids: &[u32]) -> Option<Grab> {
        unsafe {
            let h: HWND = GetForegroundWindow();
            if h.is_null() || h == GetShellWindow() {
                return None;
            }
            if own_pids.contains(&crate::tools::win::pid_of(h)) {
                return None;
            }
            if IsZoomed(h) != 0 {
                ShowWindow(h, SW_RESTORE);
            }
            let mut r: RECT = std::mem::zeroed();
            GetWindowRect(h, &mut r);
            Some(Grab { hwnd: h as isize, rect: [r.left as f32, r.top as f32, r.right as f32, r.bottom as f32], mid, dist: dist.max(0.02) })
        }
    }

    /// Move by the midpoint's travel (camera fraction → screen), scale by the hands' spread.
    pub fn follow(g: &Grab, mid: [f32; 2], dist: f32) {
        let (_, _, sw, sh) = screen();
        let s = (dist / g.dist).clamp(0.3, 3.0);
        let (w0, h0) = (g.rect[2] - g.rect[0], g.rect[3] - g.rect[1]);
        let (w, h) = ((w0 * s).clamp(320.0, sw), (h0 * s).clamp(200.0, sh));
        let cx = (g.rect[0] + g.rect[2]) / 2.0 + (mid[0] - g.mid[0]) * sw * 1.5;
        let cy = (g.rect[1] + g.rect[3]) / 2.0 + (mid[1] - g.mid[1]) * sh * 1.5;
        unsafe {
            SetWindowPos(g.hwnd as HWND, std::ptr::null_mut(), (cx - w / 2.0) as i32, (cy - h / 2.0) as i32, w as i32, h as i32,
                         SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
}

/// Runs the engine on `vis` messages and does the actions.
pub struct Gestures {
    engine: std::sync::Mutex<Engine>,
    grab: std::sync::Mutex<Option<window::Grab>>,
    started: std::time::Instant,
    hand_shown: std::sync::atomic::AtomicBool,
}

impl Gestures {
    pub fn new(cfg: &Value) -> Gestures {
        let mut b = default_bindings();
        if let Some(t) = cfg.get("vision").and_then(|v| v.get("bindings")).and_then(|v| v.as_object()) {
            for (k, v) in t {
                if let Some(s) = v.as_str() {
                    b.insert(k.clone(), s.to_string());
                }
            }
        }
        let mut e = Engine::new(b);
        if let Some(h) = cfg.get("vision").and_then(|v| v.get("hold_s")).and_then(|v| v.as_f64()) {
            e.timing.hold = h;
        }
        Gestures {
            engine: std::sync::Mutex::new(e),
            grab: std::sync::Mutex::new(None),
            started: std::time::Instant::now(),
            hand_shown: std::sync::atomic::AtomicBool::new(false),
        }
    }

    pub fn bindings(&self) -> HashMap<String, String> {
        self.engine.lock().unwrap().bindings.clone()
    }

    /// The camera went off: let go of everything.
    pub fn reset(&self, agent: &Arc<crate::orch::Agent>) {
        let mut e = self.engine.lock().unwrap();
        e.ptt_off = None;
        if e.ptt_by.take().is_some() {
            agent.ptt(false);
        }
        e.held.clear();
        e.window = false;
        *self.grab.lock().unwrap() = None;
        drop(e);
        self.perform(agent, Action::HandGone);
    }

    pub fn on_vis(&self, agent: &Arc<crate::orch::Agent>, vis: &Value) {
        let now = self.started.elapsed().as_secs_f64();
        let actions = self.engine.lock().unwrap().on_vis(now, vis, agent.is_confirming());
        for a in actions {
            self.perform(agent, a);
        }
    }

    fn perform(&self, agent: &Arc<crate::orch::Agent>, a: Action) {
        use std::sync::atomic::Ordering::Relaxed;
        match &a {
            Action::Hand { .. } | Action::WindowMove { .. } => {}
            Action::HandGone if !self.hand_shown.load(Relaxed) => return,
            _ => info!("gestures", "{a:?}"),
        }
        match a {
            Action::ConfirmYes => agent.gesture_answer(true),
            Action::ConfirmNo => agent.gesture_answer(false),
            Action::Happy => agent.mood("happy"),
            Action::WaveBack => agent.wave_back(),
            Action::PttDown => agent.ptt(true),
            Action::PttUp => agent.ptt(false),
            Action::Stop => agent.voice("stop", json!({})),
            Action::Media(m) => {
                crate::tools::media::media(m);
            }
            Action::DesktopLeft => {
                input::chord("ctrl+win+left");
            }
            Action::DesktopRight => {
                input::chord("ctrl+win+right");
            }
            // Alt+Esc sends the active window to the back and activates the next one
            Action::WindowNext => {
                input::chord("alt+esc");
            }
            Action::WindowPrev => {
                input::chord("alt+shift+esc");
            }
            Action::Keys(k) => {
                if !input::chord(&k) {
                    crate::warn!("gestures", "unknown keys in a binding: {k}");
                }
            }
            Action::Hand { id, x, y, pinch } => {
                self.hand_shown.store(true, Relaxed);
                let (sx, sy, sw, sh) = window::screen();
                agent.overlay("hand", json!({"hand": id, "x": sx + x * sw, "y": sy + y * sh, "pinch": pinch, "visible": true}));
            }
            Action::HandGone => {
                self.hand_shown.store(false, Relaxed);
                agent.overlay("hand", json!({"visible": false}));
            }
            Action::WindowGrab { mid, dist } => {
                let own: Vec<u32> = agent.procs.get().map(|p| p.lock().unwrap().iter().map(|(_, pid)| *pid).collect()).unwrap_or_default();
                let mut own = own;
                own.push(std::process::id());
                *self.grab.lock().unwrap() = window::grab(mid, dist, &own);
            }
            Action::WindowMove { mid, dist } => {
                if let Some(g) = self.grab.lock().unwrap().as_ref() {
                    window::follow(g, mid, dist);
                }
            }
            Action::WindowRelease => *self.grab.lock().unwrap() = None,
        }
    }
}

/// How long the vision process may stay quiet before it's restarted.
pub const VIS_TIMEOUT: Duration = Duration::from_secs(20);

#[cfg(test)]
mod tests {
    use super::*;

    fn hand(id: u32, sign: &str, pinch: bool, x: f32) -> Value {
        json!({"id": id, "sign": sign, "pinch": pinch, "cursor": [x, 0.5], "palm_len": 0.1})
    }

    fn vis(hands: Vec<Value>, events: Vec<Value>) -> Value {
        json!({"hands": hands, "events": events})
    }

    fn only(v: Vec<Action>) -> Vec<Action> {
        v.into_iter().filter(|a| !matches!(a, Action::Hand { .. } | Action::HandGone)).collect()
    }

    #[test]
    fn a_sign_fires_once_after_its_hold() {
        let mut e = Engine::new(default_bindings());
        assert!(only(e.on_vis(0.0, &vis(vec![hand(1, "victory", false, 0.5)], vec![]), false)).is_empty());
        assert!(only(e.on_vis(0.2, &vis(vec![hand(1, "victory", false, 0.5)], vec![]), false)).is_empty());
        assert_eq!(only(e.on_vis(0.4, &vis(vec![hand(1, "victory", false, 0.5)], vec![]), false)), vec![Action::Media("toggle")]);
        assert!(only(e.on_vis(0.9, &vis(vec![hand(1, "victory", false, 0.5)], vec![]), false)).is_empty());
    }

    #[test]
    fn a_moving_hand_holds_nothing() {
        let mut e = Engine::new(default_bindings());
        for i in 0..20 {
            let a = only(e.on_vis(i as f64 * 0.05, &vis(vec![hand(1, "victory", false, i as f32 * 0.08)], vec![]), false));
            assert!(a.is_empty(), "{a:?}");
        }
    }

    #[test]
    fn thumbs_answer_a_confirm_card() {
        let mut e = Engine::new(default_bindings());
        e.on_vis(0.0, &vis(vec![hand(1, "thumbs_up", false, 0.5)], vec![]), true);
        assert!(only(e.on_vis(0.4, &vis(vec![hand(1, "thumbs_up", false, 0.5)], vec![]), true)).is_empty());
        assert_eq!(only(e.on_vis(0.7, &vis(vec![hand(1, "thumbs_up", false, 0.5)], vec![]), true)), vec![Action::ConfirmYes]);
    }

    #[test]
    fn open_palm_holds_push_to_talk_until_it_drops() {
        let mut e = Engine::new(default_bindings());
        e.on_vis(0.0, &vis(vec![hand(1, "open", false, 0.5)], vec![]), false);
        assert_eq!(only(e.on_vis(0.7, &vis(vec![hand(1, "open", false, 0.5)], vec![]), false)), vec![Action::PttDown]);
        // a flicker or a moving palm keeps talking
        assert!(only(e.on_vis(0.8, &vis(vec![hand(1, "none", false, 0.5)], vec![]), false)).is_empty());
        assert!(only(e.on_vis(0.9, &vis(vec![hand(1, "open", false, 0.9)], vec![]), false)).is_empty());
        assert!(only(e.on_vis(1.0, &vis(vec![], vec![]), false)).is_empty());
        assert!(only(e.on_vis(1.1, &vis(vec![hand(1, "open", false, 0.9)], vec![]), false)).is_empty());
        // a fist held past the grace lets go
        assert!(only(e.on_vis(1.2, &vis(vec![hand(1, "fist", false, 0.9)], vec![]), false)).is_empty());
        assert_eq!(only(e.on_vis(1.65, &vis(vec![hand(1, "fist", false, 0.9)], vec![]), false)), vec![Action::PttUp]);
        // and so does the hand leaving the frame
        e.on_vis(2.0, &vis(vec![hand(2, "open", false, 0.5)], vec![]), false);
        assert_eq!(only(e.on_vis(2.7, &vis(vec![hand(2, "open", false, 0.5)], vec![]), false)), vec![Action::PttDown]);
        assert!(only(e.on_vis(2.8, &vis(vec![], vec![]), false)).is_empty());
        assert_eq!(only(e.on_vis(3.25, &vis(vec![], vec![]), false)), vec![Action::PttUp]);
    }

    #[test]
    fn hand_gone_is_sent_once_after_the_grace() {
        let mut e = Engine::new(default_bindings());
        let gone = |a: Vec<Action>| a.iter().filter(|a| **a == Action::HandGone).count();
        e.on_vis(0.0, &vis(vec![hand(1, "none", false, 0.5)], vec![]), false);
        assert_eq!(gone(e.on_vis(0.1, &vis(vec![], vec![]), false)), 0);
        assert_eq!(gone(e.on_vis(0.6, &vis(vec![], vec![]), false)), 1);
        assert_eq!(gone(e.on_vis(0.7, &vis(vec![], vec![]), false)), 0);
        e.on_vis(1.0, &vis(vec![hand(1, "none", false, 0.5)], vec![]), false);
        assert_eq!(gone(e.on_vis(1.1, &vis(vec![], vec![]), false)), 0);
    }

    #[test]
    fn swipes_bind_by_their_sign() {
        let mut e = Engine::new(default_bindings());
        let ev = |sign: &str| json!({"hand": 1, "kind": "swipe_left", "sign": sign});
        assert_eq!(only(e.on_vis(0.0, &vis(vec![], vec![ev("open")]), false)), vec![Action::DesktopLeft]);
        assert_eq!(only(e.on_vis(0.1, &vis(vec![], vec![ev("victory")]), false)), vec![Action::WindowPrev]);
        // cooldown
        assert!(only(e.on_vis(0.2, &vis(vec![], vec![ev("open")]), false)).is_empty());
    }

    #[test]
    fn two_pinching_hands_take_the_window() {
        let mut e = Engine::new(default_bindings());
        let both = |a: f32, b: f32| vis(vec![hand(1, "none", true, a), hand(2, "none", true, b)], vec![]);
        e.on_vis(0.0, &both(0.3, 0.7), false);
        e.on_vis(0.03, &both(0.3, 0.7), false);
        let a = e.on_vis(0.06, &both(0.3, 0.7), false);
        assert!(a.iter().any(|a| matches!(a, Action::WindowGrab { .. })), "{a:?}");
        let a = e.on_vis(0.09, &both(0.25, 0.75), false);
        assert!(matches!(a[..], [Action::WindowMove { dist, .. }] if (dist - 0.5).abs() < 1e-5), "{a:?}");
        let a = e.on_vis(0.12, &vis(vec![hand(1, "none", true, 0.3)], vec![]), false);
        assert!(a.contains(&Action::WindowRelease));
    }

    #[test]
    fn bindings_parse() {
        assert_eq!(parse_action("keys:ctrl+alt+m"), Some(Action::Keys("ctrl+alt+m".into())));
        assert_eq!(parse_action("none"), None);
        assert_eq!(input::vk("f5"), Some(0x74));
        assert_eq!(input::vk("q"), Some(b'Q'));
    }
}
