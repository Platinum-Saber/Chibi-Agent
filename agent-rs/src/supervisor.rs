//! Starts and watches Ollama, the overlay and the voice (agent/chibi_agent/supervisor.py): each
//! restarts with backoff (1 s doubling to 30 s, reset after a minute up); the agent sits in a
//! kill-on-close job so the children never outlive it; Ollama breaks away (it's shared).

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::Value;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
    JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Threading::GetCurrentProcess;

use crate::util::{cfg_str, expand_vars, logs_dir};
use crate::{error, info, warn};

const NO_WINDOW: u32 = 0x0800_0000;
const BREAKAWAY: u32 = 0x0100_0000;

/// Put this process in a kill-on-close job (its handle is never closed: Windows closes it when we
/// exit, and every child in the job goes with us).
pub fn kill_on_exit_job() {
    unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        if job.is_null() {
            warn!("supervisor", "no job object: children may outlive a crashed agent");
            return;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const _,
                                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32);
        if AssignProcessToJobObject(job, GetCurrentProcess()) == 0 {
            warn!("supervisor", "could not join the job object");
        }
    }
}

struct Child {
    name: String,
    argv: Vec<String>,
    env: Vec<(String, String)>,
    cwd: Option<PathBuf>,
    flags: u32,
    /// exit code 0 means "leave me down" (the cat's "Hide cat" menu item), not a crash to restart
    stays_down_on_exit_0: bool,
}

pub struct Supervisor {
    stopping: Arc<AtomicBool>,
    procs: Arc<Mutex<Vec<(String, u32)>>>,
}

pub async fn ollama_up(url: &str) -> bool {
    reqwest::Client::new().get(format!("{url}/api/version")).timeout(Duration::from_millis(1500))
        .send().await.map(|r| r.status().is_success()).unwrap_or(false)
}

impl Supervisor {
    pub async fn start(cfg: &Value, root: &Path) -> Supervisor {
        let sup = Supervisor { stopping: Arc::new(AtomicBool::new(false)), procs: Arc::new(Mutex::new(Vec::new())) };
        let mut plan = Vec::new();
        let url = cfg_str(cfg, "ollama", "url", "http://127.0.0.1:11434").to_string();
        let start_ollama = cfg.get("ollama").and_then(|o| o.get("start_if_down")).and_then(|v| v.as_bool()).unwrap_or(true);
        if start_ollama {
            if ollama_up(&url).await {
                info!("supervisor", "ollama already running; not starting another");
            } else {
                let mut env = vec![("OLLAMA_FLASH_ATTENTION".to_string(), "1".to_string())];
                let md = expand_vars(cfg_str(cfg, "ollama", "models_dir", ""));
                if !md.is_empty() {
                    env.push(("OLLAMA_MODELS".into(), md));
                }
                plan.push(Child { name: "ollama".into(), argv: vec![expand_vars(cfg_str(cfg, "ollama", "exe", "ollama")), "serve".into()],
                                  env, cwd: None, flags: NO_WINDOW | BREAKAWAY, stays_down_on_exit_0: false });
            }
        }
        for name in ["overlay", "voice"] {
            let setting = cfg.get("processes").and_then(|p| p.get(name));
            // true / "python": the Python package; "rust": the voice in Rust (bin\raphael-voice.exe), when built
            let on = setting.map(|v| v.as_bool().unwrap_or(true)).unwrap_or(true) && setting.and_then(|v| v.as_str()) != Some("off");
            if !on {
                continue;
            }
            if name == "voice" && setting.and_then(|v| v.as_str()) == Some("rust") {
                let exe = root.join("bin").join("raphael-voice.exe");
                if exe.exists() {
                    plan.push(Child { name: name.into(), argv: vec![exe.display().to_string(), "--root".into(), root.display().to_string()],
                                      env: vec![], cwd: Some(root.join("voice")), flags: NO_WINDOW, stays_down_on_exit_0: false });
                    continue;
                }
                warn!("supervisor", "voice: [processes] voice = \"rust\" but {} is missing; starting the Python voice", exe.display());
            }
            let pkg = root.join(name);
            let py = pkg.join(".venv").join("Scripts").join("python.exe");
            if !py.exists() {
                warn!("supervisor", "{name}: no venv at {}; skipping", py.display());
                continue;
            }
            plan.push(Child { name: name.into(), argv: vec![py.display().to_string(), "-m".into(), format!("chibi_{name}")],
                              env: vec![], cwd: Some(pkg), flags: NO_WINDOW, stays_down_on_exit_0: false });
        }
        // the desktop cat (cat-rs/, bin\raphael-cat.exe): on unless [processes] cat = false
        if cat_on(cfg) {
            let exe = root.join("bin").join("raphael-cat.exe");
            if exe.exists() {
                plan.push(Child { name: "cat".into(), argv: vec![exe.display().to_string()], env: vec![], cwd: None,
                                  flags: NO_WINDOW, stays_down_on_exit_0: true });
            } else {
                info!("supervisor", "cat: {} isn't built; no cat", exe.display());
            }
        }
        for c in plan {
            let (stopping, procs) = (sup.stopping.clone(), sup.procs.clone());
            tokio::spawn(async move { keep_alive(c, stopping, procs).await });
        }
        sup
    }

    /// The running children (name, pid), kept up to date as they start and stop.
    pub fn processes(&self) -> Arc<Mutex<Vec<(String, u32)>>> {
        self.procs.clone()
    }

    /// The children were sent `quit` over the hub: kill what's left after `grace`.
    pub async fn stop(&self, grace: Duration) {
        self.stopping.store(true, Ordering::SeqCst);
        tokio::time::sleep(grace).await;
        for (name, pid) in self.procs.lock().unwrap().iter() {
            if name != "ollama" {
                let _ = std::process::Command::new(crate::util::sys_exe("taskkill")).args(["/PID", &pid.to_string(), "/T", "/F"])
                    .creation_flags(NO_WINDOW).stdout(Stdio::null()).stderr(Stdio::null()).status();
            }
        }
    }
}

/// `[processes] cat`: true (the default) or false / "off".
fn cat_on(cfg: &Value) -> bool {
    match cfg.get("processes").and_then(|p| p.get("cat")) {
        None => true,
        Some(v) => v.as_bool().unwrap_or(true) && v.as_str() != Some("off"),
    }
}

async fn keep_alive(c: Child, stopping: Arc<AtomicBool>, procs: Arc<Mutex<Vec<(String, u32)>>>) {
    let mut delay = 1.0f64;
    while !stopping.load(Ordering::SeqCst) {
        let started = Instant::now();
        let log_path = logs_dir().join(format!("{}.log", c.name));
        crate::util::rotate_log(&log_path);
        let log = std::fs::OpenOptions::new().create(true).append(true).open(log_path);
        let mut cmd = tokio::process::Command::new(&c.argv[0]);
        cmd.args(&c.argv[1..]).creation_flags(c.flags).envs(c.env.iter().cloned());
        if let Some(d) = &c.cwd {
            cmd.current_dir(d);
        }
        if let Ok(f) = log {
            if let Ok(f2) = f.try_clone() {
                cmd.stdout(Stdio::from(f)).stderr(Stdio::from(f2));
            }
        }
        let mut child = match cmd.spawn() {
            Ok(ch) => ch,
            Err(e) => {
                error!("supervisor", "could not start {}: {e}", c.name);
                return;
            }
        };
        let pid = child.id().unwrap_or(0);
        procs.lock().unwrap().push((c.name.clone(), pid));
        info!("supervisor", "started {} (pid {pid})", c.name);
        let code = child.wait().await.ok().and_then(|s| s.code());
        procs.lock().unwrap().retain(|(_, p)| *p != pid);
        if stopping.load(Ordering::SeqCst) {
            return;
        }
        if c.stays_down_on_exit_0 && code == Some(0) {
            info!("supervisor", "{} closed itself (exit 0); not restarting it", c.name);
            return;
        }
        if started.elapsed() > Duration::from_secs(60) {
            delay = 1.0;
        }
        warn!("supervisor", "{} exited with {code:?}; restarting in {delay:.0}s", c.name);
        tokio::time::sleep(Duration::from_secs_f64(delay)).await;
        delay = (delay * 2.0).min(30.0);
    }
}

#[cfg(test)]
mod tests {
    use super::cat_on;
    use serde_json::json;

    #[test]
    fn cat_setting() {
        assert!(cat_on(&json!({})));
        assert!(cat_on(&json!({"processes": {"cat": true}})));
        assert!(!cat_on(&json!({"processes": {"cat": false}})));
        assert!(!cat_on(&json!({"processes": {"cat": "off"}})));
    }
}
