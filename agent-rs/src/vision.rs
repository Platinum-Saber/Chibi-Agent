//! The webcam process (bin\raphael-vision.exe --serve, vision-rs/): started only while Saber has the
//! camera on (tray, Studio's Vision tab, `[vision] enabled`), stopped in gaming mode and started
//! again after. Off means no process at all: no camera, no ONNX Runtime, no RAM.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::util::{cfg_str, logs_dir, msg};
use crate::{info, warn};

const NO_WINDOW: u32 = 0x0800_0000;

pub struct Vision {
    argv: Vec<String>,
    pub wanted: AtomicBool,
    running: Mutex<Option<tokio::process::Child>>,
    pid: Mutex<Option<u32>>,
    last_vis: Mutex<Instant>,
    pub ready: Mutex<Option<Value>>,
    /// `--camera`: a device name (picked in the Studio) or an index (config.toml)
    camera: Mutex<String>,
    /// the connected cameras, from `raphael-vision --list`
    cameras: Mutex<Vec<String>>,
    /// a new camera was picked: the run loop restarts the process on it
    restart: AtomicBool,
}

/// `[vision] camera`: a name, or an index as config.toml has it by default.
fn camera_of(cfg: &Value) -> String {
    match cfg.get("vision").and_then(|x| x.get("camera")) {
        Some(Value::String(s)) if !s.trim().is_empty() => s.trim().to_string(),
        Some(v) if v.is_i64() => v.to_string(),
        _ => "0".into(),
    }
}

/// `raphael-vision --list` prints `index: name` lines.
fn parse_list(out: &str) -> Vec<String> {
    out.lines().filter_map(|l| l.split_once(": ").map(|(_, n)| n.trim().to_string())).filter(|n| !n.is_empty()).collect()
}

/// The command line from `[vision]`: device, EP, fps, mirror; models and samples in the data folder.
pub fn argv(cfg: &Value, root: &Path) -> Vec<String> {
    let exe = root.join("bin").join("raphael-vision.exe");
    let mut a = vec![exe.display().to_string(), "--serve".into()];
    let v = |k: &str, d: &str| cfg_str(cfg, "vision", k, d).to_string();
    // [vision] models_dir, else the shipped models\vision, else raphael-vision's own default
    let mut models = crate::util::expand_vars(&v("models_dir", ""));
    let shipped = root.join("models").join("vision");
    if models.is_empty() && shipped.join("palm_detection_mediapipe_2023feb.onnx").exists() {
        models = shipped.display().to_string();
    }
    if !models.is_empty() {
        a.extend(["--models".into(), models]);
    }
    let data = crate::util::expand_vars(&v("data_dir", ""));
    if !data.is_empty() {
        a.extend(["--data".into(), data]);
    }
    let ort = crate::util::expand_vars(&v("ort_dll", ""));
    if !ort.is_empty() {
        a.extend(["--ort".into(), ort]);
    }
    a.extend(["--ep".into(), v("ep", "cpu")]);
    let fps = cfg.get("vision").and_then(|x| x.get("fps")).and_then(|x| x.as_i64()).unwrap_or(30);
    a.extend(["--fps".into(), fps.to_string()]);
    if cfg.get("vision").and_then(|x| x.get("mirror")).and_then(|x| x.as_bool()) == Some(false) {
        a.push("--no-mirror".into());
    }
    a
}

impl Vision {
    pub fn new(cfg: &Value, root: &Path) -> Arc<Vision> {
        let on = cfg.get("vision").and_then(|v| v.get("enabled")).and_then(|v| v.as_bool()).unwrap_or(false);
        Arc::new(Vision {
            argv: argv(cfg, root),
            wanted: AtomicBool::new(on),
            running: Mutex::new(None),
            pid: Mutex::new(None),
            last_vis: Mutex::new(Instant::now()),
            ready: Mutex::new(None),
            camera: Mutex::new(camera_of(cfg)),
            cameras: Mutex::new(Vec::new()),
            restart: AtomicBool::new(false),
        })
    }

    pub fn exe(&self) -> PathBuf {
        PathBuf::from(&self.argv[0])
    }

    pub fn is_running(&self) -> bool {
        self.pid.lock().unwrap().is_some()
    }

    pub fn saw_vis(&self) {
        *self.last_vis.lock().unwrap() = Instant::now();
    }

    pub fn status(&self, gaming: bool) -> Value {
        let cameras = self.cameras.lock().unwrap().clone();
        let cam = self.camera.lock().unwrap().clone();
        // an index from config.toml shows as that camera's name
        let camera = cam.parse::<usize>().ok().and_then(|i| cameras.get(i).cloned()).unwrap_or(cam);
        json!({"wanted": self.wanted.load(Ordering::Relaxed), "running": self.is_running(), "paused_for_game": gaming && self.wanted.load(Ordering::Relaxed),
               "built": self.exe().exists(), "ready": self.ready.lock().unwrap().clone(),
               "camera": camera, "cameras": cameras})
    }

    /// Ask raphael-vision for the connected cameras (blocking: Media Foundation takes ~0.1–0.5 s).
    pub fn refresh_cameras(&self) {
        if !self.exe().exists() {
            return;
        }
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new(self.exe()).arg("--list").creation_flags(NO_WINDOW).stdin(Stdio::null()).output();
        match out {
            Ok(o) => *self.cameras.lock().unwrap() = parse_list(&String::from_utf8_lossy(&o.stdout)),
            Err(e) => warn!("vision", "couldn't list the cameras: {e}"),
        }
    }

    pub fn has_cameras(&self) -> bool {
        !self.cameras.lock().unwrap().is_empty()
    }

    /// Use this camera from now on (saved in Saber's config.toml); restarts a running process on it.
    pub fn set_camera(&self, name: &str) -> Result<(), String> {
        let name: String = name.chars().filter(|c| !c.is_control()).take(128).collect::<String>().trim().to_string();
        if name.is_empty() {
            return Err("no camera named".into());
        }
        crate::studio_config::write_user("vision", "camera", &json!(name))?;
        info!("vision", "camera picked: {name}");
        *self.camera.lock().unwrap() = name;
        if self.is_running() {
            self.restart.store(true, Ordering::Relaxed);
        }
        Ok(())
    }

    fn spawn(&self, procs: &Arc<Mutex<Vec<(String, u32)>>>) -> bool {
        let log_path = logs_dir().join("vision.log");
        crate::util::rotate_log(&log_path);
        let mut cmd = tokio::process::Command::new(&self.argv[0]);
        let camera = self.camera.lock().unwrap().clone();
        cmd.args(&self.argv[1..]).args(["--camera", camera.as_str()]).creation_flags(NO_WINDOW).kill_on_drop(true);
        if let Ok(f) = std::fs::OpenOptions::new().create(true).append(true).open(log_path) {
            if let Ok(f2) = f.try_clone() {
                cmd.stdout(Stdio::from(f)).stderr(Stdio::from(f2));
            }
        }
        match cmd.spawn() {
            Ok(ch) => {
                let pid = ch.id().unwrap_or(0);
                info!("vision", "camera on: raphael-vision pid {pid}");
                procs.lock().unwrap().push(("vision".into(), pid));
                *self.pid.lock().unwrap() = Some(pid);
                *self.running.lock().unwrap() = Some(ch);
                *self.last_vis.lock().unwrap() = Instant::now();
                true
            }
            Err(e) => {
                warn!("vision", "could not start {}: {e}", self.argv[0]);
                false
            }
        }
    }

    fn kill(&self, procs: &Arc<Mutex<Vec<(String, u32)>>>) {
        if let Some(mut ch) = self.running.lock().unwrap().take() {
            let _ = ch.start_kill();
        }
        if let Some(pid) = self.pid.lock().unwrap().take() {
            procs.lock().unwrap().retain(|(_, p)| *p != pid);
        }
        *self.ready.lock().unwrap() = None;
    }

    /// Whether the child has exited (and forget it if so).
    fn exited(&self, procs: &Arc<Mutex<Vec<(String, u32)>>>) -> Option<String> {
        let code = {
            let mut r = self.running.lock().unwrap();
            match r.as_mut().map(|c| c.try_wait()) {
                Some(Ok(Some(st))) => Some(format!("{st}")),
                Some(Err(e)) => Some(format!("{e}")),
                _ => None,
            }
        };
        if code.is_some() {
            self.kill(procs);
        }
        code
    }
}

/// Every half second: run the process while wanted and not gaming; restart it (with backoff) if it
/// dies or goes quiet.
pub async fn run(agent: Arc<crate::orch::Agent>, v: Arc<Vision>, procs: Arc<Mutex<Vec<(String, u32)>>>) {
    let mut delay = 1.0f64;
    let mut retry_at = Instant::now();
    let mut was_on = false;
    loop {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let should = v.wanted.load(Ordering::Relaxed) && !agent.gaming() && v.exe().exists();
        if let Some(code) = v.exited(&procs) {
            warn!("vision", "raphael-vision exited ({code}); see logs\\vision.log");
            retry_at = Instant::now() + Duration::from_secs_f64(delay);
            delay = (delay * 2.0).min(30.0);
            agent.vision_stopped();
        }
        if v.is_running() && v.last_vis.lock().unwrap().elapsed() > crate::gestures::VIS_TIMEOUT {
            warn!("vision", "no frames for {:?}: restarting raphael-vision", crate::gestures::VIS_TIMEOUT);
            v.kill(&procs);
            agent.vision_stopped();
        }
        if v.restart.swap(false, Ordering::Relaxed) && v.is_running() {
            agent.hub.send("vision", msg("vision_quit", json!({})));
            tokio::time::sleep(Duration::from_millis(800)).await;
            v.kill(&procs);
            agent.vision_stopped();
            delay = 1.0;
            retry_at = Instant::now();
        }
        if should && !v.is_running() && Instant::now() >= retry_at {
            v.spawn(&procs);
        } else if !should && v.is_running() {
            agent.hub.send("vision", msg("vision_quit", json!({})));
            tokio::time::sleep(Duration::from_millis(800)).await;
            v.kill(&procs);
            info!("vision", "camera off");
            agent.vision_stopped();
            delay = 1.0;
        }
        if should != was_on {
            was_on = should;
            agent.push_vision();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_list_and_config() {
        assert_eq!(parse_list("0: Integrated Camera
1: Demonoid (Windows Virtual Camera)
"), vec!["Integrated Camera", "Demonoid (Windows Virtual Camera)"]);
        assert_eq!(camera_of(&json!({"vision": {"camera": 1}})), "1");
        assert_eq!(camera_of(&json!({"vision": {"camera": "Integrated Camera"}})), "Integrated Camera");
        assert_eq!(camera_of(&json!({})), "0");
    }
}
