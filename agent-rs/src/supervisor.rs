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
    /// further command lines to try in turn when one exits within a minute (the tunnel's other hosts)
    alts: Vec<Vec<String>>,
    env: Vec<(String, String)>,
    cwd: Option<PathBuf>,
    flags: u32,
    /// exit code 0 means "leave me down" (the cat's "Hide cat" menu item), not a crash to restart
    stays_down_on_exit_0: bool,
    /// the longest wait between restarts
    max_delay: f64,
    /// after this many quick exits in a row, restarts are logged once and then quietly (a server
    /// that's off for the night isn't news every 10 s)
    quiet_after: u32,
    /// while running one of `alts`, the first command line's address (host, port) is tried every
    /// `prefer_every`; once it answers, the child is restarted on the first line (the cable is back)
    prefer: Option<(String, u16)>,
    prefer_every: Duration,
}

impl Child {
    fn new(name: &str, argv: Vec<String>, env: Vec<(String, String)>, cwd: Option<PathBuf>, flags: u32) -> Child {
        Child { name: name.into(), argv, alts: vec![], env, cwd, flags, stays_down_on_exit_0: false, max_delay: 30.0,
                quiet_after: u32::MAX, prefer: None, prefer_every: Duration::from_secs(30) }
    }
}

/// The tunnel child: one command line per host, back to the first host (the Ethernet cable) when
/// its SSH port answers again.
fn tunnel_child(r: &crate::llm::RemoteCfg) -> Child {
    let mut argvs = tunnel_argvs(r);
    let first = argvs.remove(0);
    let mut c = Child::new("tunnel", first, vec![], None, NO_WINDOW);
    c.alts = argvs;
    c.max_delay = 10.0;
    c.quiet_after = 3;
    if !c.alts.is_empty() {
        c.prefer = r.hosts.first().map(|h| (h.clone(), 22));
    }
    c
}

/// Does `host:port` take a TCP connection within `wait`?
async fn reachable(host: &str, port: u16, wait: Duration) -> bool {
    matches!(tokio::time::timeout(wait, tokio::net::TcpStream::connect((host, port))).await, Ok(Ok(_)))
}

/// Resolves once `prefer` answers twice, `every / 3` apart (a cable just plugged in drops the
/// first connections while the adapter settles), with nothing in flight to the home server
/// (checked every `every`); never, when there's nothing to prefer.
async fn preferred_back(prefer: Option<&(String, u16)>, every: Duration, idle: impl Fn() -> bool) {
    let Some((host, port)) = prefer else { return std::future::pending().await };
    let wait = Duration::from_secs(2);
    loop {
        tokio::time::sleep(every).await;
        if !reachable(host, *port, wait).await {
            continue;
        }
        tokio::time::sleep(every / 3).await;
        if idle() && reachable(host, *port, wait).await && idle() {
            return;
        }
    }
}

/// `ssh -N -L` to the home server's Ollama, one command line per host in `[ollama.remote] hosts`.
fn tunnel_argvs(r: &crate::llm::RemoteCfg) -> Vec<Vec<String>> {
    r.hosts.iter().map(|h| {
        let mut a: Vec<String> = vec![crate::util::sys_exe("ssh").display().to_string(), "-N".into()];
        for o in ["BatchMode=yes", "ExitOnForwardFailure=yes", "ServerAliveInterval=5", "ServerAliveCountMax=2", "ConnectTimeout=5"] {
            a.extend(["-o".into(), o.into()]);
        }
        if !r.host_key_alias.is_empty() {
            a.extend(["-o".into(), format!("HostKeyAlias={}", r.host_key_alias)]);
        }
        a.extend(["-L".into(), format!("127.0.0.1:{}:127.0.0.1:{}", r.local_port, r.remote_port)]);
        a.push(if r.user.is_empty() { h.clone() } else { format!("{}@{h}", r.user) });
        a
    }).collect()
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
                plan.push(Child::new("ollama", vec![expand_vars(cfg_str(cfg, "ollama", "exe", "ollama")), "serve".into()],
                                     env, None, NO_WINDOW | BREAKAWAY));
            }
        }
        // the home server's Ollama through SSH (llm.rs routes to it while it answers); unlike Ollama
        // the tunnel is ours, so it goes with the agent
        if let Some(r) = crate::llm::remote_cfg(cfg) {
            let c = tunnel_child(&r);
            info!("supervisor", "tunnel to the home server's Ollama via {} on 127.0.0.1:{}", r.hosts.join(", then "), r.local_port);
            plan.push(c);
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
                    plan.push(Child::new(name, vec![exe.display().to_string(), "--root".into(), root.display().to_string()],
                                         vec![], Some(root.join("voice")), NO_WINDOW));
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
            plan.push(Child::new(name, vec![py.display().to_string(), "-m".into(), format!("chibi_{name}")], vec![], Some(pkg), NO_WINDOW));
        }
        // the desktop cat (cat-rs/, bin\raphael-cat.exe): on unless [processes] cat = false
        if cat_on(cfg) {
            let exe = root.join("bin").join("raphael-cat.exe");
            if exe.exists() {
                let mut c = Child::new("cat", vec![exe.display().to_string()], vec![], None, NO_WINDOW);
                c.stays_down_on_exit_0 = true;
                plan.push(c);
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

/// Which command line to run next: a run that lasted a minute keeps its line, a quick exit moves on
/// to the next one (the next host), wrapping around.
fn next_argv(i: usize, count: usize, ran_long: bool) -> usize {
    if ran_long || count == 0 { i } else { (i + 1) % count }
}

async fn keep_alive(c: Child, stopping: Arc<AtomicBool>, procs: Arc<Mutex<Vec<(String, u32)>>>) {
    let mut delay = 1.0f64;
    let argvs: Vec<&Vec<String>> = std::iter::once(&c.argv).chain(c.alts.iter()).collect();
    let (mut which, mut quick_exits) = (0usize, 0u32);
    while !stopping.load(Ordering::SeqCst) {
        let started = Instant::now();
        let argv = argvs[which];
        let log_path = logs_dir().join(format!("{}.log", c.name));
        crate::util::rotate_log(&log_path);
        let log = std::fs::OpenOptions::new().create(true).append(true).open(log_path);
        let mut cmd = tokio::process::Command::new(&argv[0]);
        cmd.args(&argv[1..]).creation_flags(c.flags).envs(c.env.iter().cloned());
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
        if quick_exits < c.quiet_after {
            let to = if argvs.len() > 1 { format!(" -> {}", argv.last().map(String::as_str).unwrap_or("")) } else { String::new() };
            info!("supervisor", "started {}{to} (pid {pid})", c.name);
        }
        let prefer = if which != 0 { c.prefer.as_ref() } else { None };
        let code = tokio::select! {
            s = child.wait() => s.ok().and_then(|s| s.code()),
            _ = preferred_back(prefer, c.prefer_every, crate::llm::remote_idle) => {
                let _ = child.kill().await;
                procs.lock().unwrap().retain(|(_, p)| *p != pid);
                if stopping.load(Ordering::SeqCst) {
                    return;
                }
                info!("supervisor", "{} answers again: moving {} back to it", argvs[0].last().map(String::as_str).unwrap_or(""), c.name);
                (which, delay, quick_exits) = (0, 1.0, 0);
                continue;
            }
        };
        procs.lock().unwrap().retain(|(_, p)| *p != pid);
        if stopping.load(Ordering::SeqCst) {
            return;
        }
        if c.stays_down_on_exit_0 && code == Some(0) {
            info!("supervisor", "{} closed itself (exit 0); not restarting it", c.name);
            return;
        }
        let ran_long = started.elapsed() > Duration::from_secs(60);
        if ran_long {
            delay = 1.0;
            quick_exits = 0;
        } else {
            quick_exits = quick_exits.saturating_add(1);
        }
        which = next_argv(which, argvs.len(), ran_long);
        if quick_exits <= c.quiet_after {
            warn!("supervisor", "{} exited with {code:?}; restarting in {delay:.0}s{}", c.name,
                  if quick_exits == c.quiet_after { " (and quietly from now on, until it stays up)" } else { "" });
        }
        tokio::time::sleep(Duration::from_secs_f64(delay)).await;
        delay = (delay * 2.0).min(c.max_delay);
    }
}

#[cfg(test)]
mod tests {
    use super::{cat_on, next_argv, preferred_back, reachable, tunnel_argvs, tunnel_child};
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn the_tunnel_prefers_its_first_host() {
        let cfg = json!({"ollama": {"remote": {"enabled": true, "hosts": ["169.254.10.1", "192.168.1.10"], "user": "hanzo"}}});
        let c = tunnel_child(&crate::llm::remote_cfg(&cfg).unwrap());
        assert_eq!(c.prefer, Some(("169.254.10.1".to_string(), 22)));
        assert_eq!(c.alts.len(), 1);
        let one = json!({"ollama": {"remote": {"enabled": true, "hosts": ["192.168.1.10"]}}});
        assert_eq!(tunnel_child(&crate::llm::remote_cfg(&one).unwrap()).prefer, None, "nothing to go back to");
    }

    #[tokio::test]
    async fn the_preferred_host_is_noticed_once_it_answers() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        assert!(reachable("127.0.0.1", port, Duration::from_secs(1)).await);
        let to = ("127.0.0.1".to_string(), port);
        let busy = tokio::time::timeout(Duration::from_millis(300), preferred_back(Some(&to), Duration::from_millis(50), || false)).await;
        assert!(busy.is_err(), "not while she's answering from the home server");
        let back = tokio::time::timeout(Duration::from_secs(2), preferred_back(Some(&to), Duration::from_millis(50), || true)).await;
        assert!(back.is_ok());
        drop(l);
        assert!(!reachable("127.0.0.1", port, Duration::from_secs(1)).await, "nothing listens now");
        let never = tokio::time::timeout(Duration::from_millis(200), preferred_back(None, Duration::from_millis(10), || true)).await;
        assert!(never.is_err());
    }

    #[test]
    fn quick_exits_move_on_to_the_next_host() {
        assert_eq!(next_argv(0, 2, false), 1);
        assert_eq!(next_argv(1, 2, false), 0, "wraps around");
        assert_eq!(next_argv(1, 2, true), 1, "a run that lasted keeps its host");
        assert_eq!(next_argv(0, 1, false), 0);
    }

    #[test]
    fn tunnel_command_lines() {
        let cfg = json!({"ollama": {"remote": {"enabled": true, "hosts": ["169.254.10.1", "192.168.1.10"], "user": "hanzo",
                                               "host_key_alias": "192.168.1.10"}}});
        let a = tunnel_argvs(&crate::llm::remote_cfg(&cfg).unwrap());
        assert_eq!(a.len(), 2);
        assert!(a[0][0].ends_with(r"OpenSSH\ssh.exe"));
        assert_eq!(a[0].last().unwrap(), "hanzo@169.254.10.1");
        assert_eq!(a[1].last().unwrap(), "hanzo@192.168.1.10");
        for want in ["-N", "BatchMode=yes", "ExitOnForwardFailure=yes", "HostKeyAlias=192.168.1.10", "127.0.0.1:11436:127.0.0.1:11435"] {
            assert!(a[0].iter().any(|x| x == want), "{want}");
        }
    }

    #[test]
    fn cat_setting() {
        assert!(cat_on(&json!({})));
        assert!(cat_on(&json!({"processes": {"cat": true}})));
        assert!(!cat_on(&json!({"processes": {"cat": false}})));
        assert!(!cat_on(&json!({"processes": {"cat": "off"}})));
    }
}
