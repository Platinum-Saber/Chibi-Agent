//! The 3D preview (plan B step 6, candidate (a)): a second Godot instance of `overlay3d`, started only
//! while a 3D outfit is shown in the Character tab. It's the overlay's renderer protocol (main.gd:
//! one JSON line a frame in, hello and hull out) with `--studio-preview=RRGGBB`, render scale 1 and
//! the studio's MSAA; its window is made a child of the studio's window over the viewport rect, where
//! it has its own viewport (overlay3d/studio_view.gd): the mouse orbits, pans and zooms its camera. It sits in a kill-on-close job and quits by itself when the link drops, so it never
//! outlives the studio.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use windows_sys::Win32::Foundation::{BOOL, HANDLE, HWND, LPARAM};
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_QUOTA, PROCESS_TERMINATE};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

enum Ev {
    Hello { hwnd: isize, height_m: f64 },
    Closed,
}

pub struct Preview3d {
    pub key: (PathBuf, PathBuf), // (project, model): another model restarts it
    child: Option<Child>,
    rx: Receiver<Ev>,
    out: Arc<Mutex<Option<TcpStream>>>,
    pub hwnd: isize,
    pub height_m: f64,
    started: Instant,
    pub open_ms: Option<u128>,
    pub failed: String,
    rect: (i32, i32, i32, i32),
    shown: bool,
    last: String,
}

/// The studio's own top-level window (eframe doesn't hand it out): this process's visible "Raphael Studio".
pub fn own_window() -> isize {
    unsafe extern "system" fn each(h: HWND, lp: LPARAM) -> BOOL {
        let mut pid = 0u32;
        GetWindowThreadProcessId(h, &mut pid);
        if pid == GetCurrentProcessId() && IsWindowVisible(h) != 0 && GetParent(h).is_null() {
            let mut buf = [0u16; 64];
            let n = GetWindowTextW(h, buf.as_mut_ptr(), 64) as usize;
            if String::from_utf16_lossy(&buf[..n]) == "Raphael Studio" {
                *(lp as *mut isize) = h as isize;
                return 0;
            }
        }
        1
    }
    let mut found: isize = 0;
    unsafe { EnumWindows(Some(each), &mut found as *mut isize as LPARAM) };
    found
}

fn job() -> HANDLE {
    static JOB: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *JOB.get_or_init(|| unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const _, std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32);
        job as usize
    }) as HANDLE
}

fn log_file() -> Option<std::fs::File> {
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("ChibiAgent").join("logs");
    std::fs::create_dir_all(&dir).ok()?;
    std::fs::File::create(dir.join("godot-studio.log")).ok()
}

impl Preview3d {
    /// Start Godot on `project` (the overlay3d folder) showing `model` (a file in its models/).
    pub fn start(exe: &Path, project: &Path, model: &str, bg: [u8; 3], msaa: u32) -> Result<Preview3d, String> {
        if !exe.is_file() {
            return Err(format!("no Godot at {}", exe.display()));
        }
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let token = format!("{:016x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0) as u64 ^ (port as u64) << 48);
        let (tx, rx) = channel();
        let out: Arc<Mutex<Option<TcpStream>>> = Arc::new(Mutex::new(None));
        {
            let (out, token) = (out.clone(), token.clone());
            std::thread::spawn(move || {
                let Ok((s, _)) = listener.accept() else { return };
                let _ = s.set_nodelay(true);
                let mut hello = false;
                for line in BufReader::new(s.try_clone().unwrap()).lines() {
                    let Ok(line) = line else { break };
                    if hello {
                        continue;
                    }
                    let Ok(m) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
                    if m["t"] == "hello" {
                        if m["token"].as_str() != Some(token.as_str()) {
                            break;
                        }
                        hello = true;
                        *out.lock().unwrap() = s.try_clone().ok();
                        let _ = tx.send(Ev::Hello { hwnd: m["hwnd"].as_i64().unwrap_or(0) as isize, height_m: m["height_m"].as_f64().unwrap_or(0.0) });
                    }
                }
                *out.lock().unwrap() = None;
                let _ = tx.send(Ev::Closed);
            });
        }
        let mut cmd = Command::new(exe);
        cmd.arg("--path").arg(project).arg("--")
            .arg(format!("--model=res://models/{model}"))
            .arg("--render-scale=1.0")
            .arg(format!("--msaa={msaa}"))
            .arg(format!("--renderer={port}"))
            .arg(format!("--token={token}"))
            .arg(format!("--studio-preview={:02x}{:02x}{:02x}", bg[0], bg[1], bg[2]))
            .stdin(Stdio::null());
        match log_file() {
            Some(f) => {
                let f2 = f.try_clone().map(Stdio::from).unwrap_or(Stdio::null());
                cmd.stdout(Stdio::from(f)).stderr(f2);
            }
            None => {
                cmd.stdout(Stdio::null()).stderr(Stdio::null());
            }
        }
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console for Godot's prints
        let started = Instant::now();
        let child = cmd.spawn().map_err(|e| format!("can't start Godot: {e}"))?;
        unsafe {
            let h = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, 0, child.id());
            if !h.is_null() {
                AssignProcessToJobObject(job(), h);
                windows_sys::Win32::Foundation::CloseHandle(h);
            }
        }
        Ok(Preview3d {
            key: (project.to_path_buf(), PathBuf::from(model)),
            child: Some(child),
            rx,
            out,
            hwnd: 0,
            height_m: 0.0,
            started,
            open_ms: None,
            failed: String::new(),
            rect: (0, 0, 0, 0),
            shown: false,
            last: String::new(),
        })
    }

    pub fn pid(&self) -> u32 {
        self.child.as_ref().map(|c| c.id()).unwrap_or(0)
    }

    /// Godot's private memory in MB (what Task Manager calls Memory), for the stat card.
    pub fn private_mb(&self) -> Option<f64> {
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, self.pid());
            if h.is_null() {
                return None;
            }
            let mut c: PROCESS_MEMORY_COUNTERS_EX = std::mem::zeroed();
            c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
            let ok = GetProcessMemoryInfo(h, &mut c as *mut _ as *mut _, c.cb);
            windows_sys::Win32::Foundation::CloseHandle(h);
            (ok != 0).then(|| c.PrivateUsage as f64 / 1048576.0)
        }
    }

    /// Take Godot's news: on hello, make its window a child of `parent`. True if anything changed.
    pub fn poll(&mut self, parent: isize) -> bool {
        let mut changed = false;
        while let Ok(ev) = self.rx.try_recv() {
            changed = true;
            match ev {
                Ev::Hello { hwnd, height_m } => {
                    self.hwnd = hwnd;
                    self.height_m = height_m;
                    self.open_ms = Some(self.started.elapsed().as_millis());
                    self.last.clear(); // send the frame again
                    unsafe {
                        let h = hwnd as HWND;
                        // enabled: its viewport takes the mouse (orbit, pan, zoom)
                        SetWindowLongPtrW(h, GWL_STYLE, (WS_CHILD | WS_CLIPSIBLINGS) as isize);
                        SetWindowLongPtrW(h, GWL_EXSTYLE, 0);
                        SetParent(h, parent as HWND);
                        // the studio's GL frames would paint over the child without WS_CLIPCHILDREN
                        let ps = GetWindowLongPtrW(parent as HWND, GWL_STYLE);
                        SetWindowLongPtrW(parent as HWND, GWL_STYLE, ps | WS_CLIPCHILDREN as isize);
                    }
                    self.rect = (0, 0, 0, 0);
                    self.shown = false;
                }
                Ev::Closed => {
                    if self.hwnd == 0 {
                        self.failed = "Godot closed before it said hello (see logs\\godot-studio.log)".into();
                    }
                    self.hwnd = 0;
                }
            }
        }
        if self.hwnd == 0 && self.failed.is_empty() {
            if let Some(Ok(Some(st))) = self.child.as_mut().map(|c| c.try_wait()) {
                self.failed = format!("Godot exited ({st}) before it said hello (see logs\\godot-studio.log)");
                changed = true;
            } else if self.started.elapsed().as_secs() > 30 {
                self.failed = "Godot didn't say hello within 30 s".into();
                changed = true;
            }
        }
        changed
    }

    /// Put the window over the viewport: `r` is (x, y, w, h) in the studio's client pixels.
    pub fn place(&mut self, r: (i32, i32, i32, i32)) {
        if self.hwnd == 0 || (r == self.rect && self.shown) {
            return;
        }
        self.rect = r;
        self.shown = true;
        unsafe {
            SetWindowPos(self.hwnd as HWND, std::ptr::null_mut(), r.0, r.1, r.2.max(1), r.3.max(1), SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW);
        }
    }

    pub fn hide(&mut self) {
        if self.hwnd != 0 && self.shown {
            unsafe { ShowWindow(self.hwnd as HWND, SW_HIDE) };
            self.shown = false;
        }
    }

    /// Send a message line (a frame only when it changed: Godot keeps animating the last one).
    pub fn send(&mut self, m: &serde_json::Value) {
        let line = m.to_string();
        if m["t"] == "frame" {
            if line == self.last || self.hwnd == 0 {
                return;
            }
            self.last = line.clone();
        }
        if let Some(s) = self.out.lock().unwrap().as_mut() {
            let _ = s.write_all(format!("{line}\n").as_bytes());
        }
    }

    pub fn ready(&self) -> bool {
        self.hwnd != 0
    }
}

impl Drop for Preview3d {
    /// Hide at once, ask Godot to quit, and end it after 0.5 s (it is slow to quit by itself).
    fn drop(&mut self) {
        self.hide();
        if let Some(s) = self.out.lock().unwrap().as_mut() {
            let _ = s.write_all(b"{\"t\":\"quit\"}\n");
        }
        if let Some(mut c) = self.child.take() {
            std::thread::spawn(move || {
                for _ in 0..10 {
                    if matches!(c.try_wait(), Ok(Some(_))) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                let _ = c.kill();
                let _ = c.wait();
            });
        }
    }
}

/// One frame for main.gd `_apply`: her feet near the bottom middle of a `w` x `h` px window, `frac` of
/// its height tall, playing `motion` (one `take` of it, "" = any) with `expression`, turned `yaw`
/// degrees, drawn at `fps`.
pub fn frame(w: f32, h: f32, frac: f32, motion: &str, expression: &str, take: &str, yaw: f32, fps: u32) -> serde_json::Value {
    serde_json::json!({
        "t": "frame", "feet": [(w / 2.0).round(), (h * 0.93).round()], "vel": [0, 0], "h": (h * frac).round(),
        "motion": motion, "expression": expression, "take": take, "walking": false, "facing_left": false,
        "params": {}, "gaze": null, "headset": "", "yaw": (yaw * 10.0).round() / 10.0, "fps": fps, "visible": true,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn frame_shape() {
        let f = super::frame(800.0, 600.0, 0.8, "Wave", "happy", "", 30.04, 30);
        assert_eq!(f["feet"], serde_json::json!([400.0, 558.0]));
        assert_eq!(f["h"], serde_json::json!(480.0));
        assert_eq!(f["yaw"], serde_json::json!(30.0));
        assert_eq!(f["fps"], 30);
    }
}
