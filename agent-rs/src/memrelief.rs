//! memrelief.py: memory relief. When physical RAM stays above the threshold, she works out who
//! holds it and gives some back, cheapest and safest first:
//! 1. her own stack: F5 in the voice process once she hasn't spoken for a while (and only when
//!    RAM is very full), and her Ollama models (chat and embedding) once no turn is under way;
//! 2. working-set trims of idle background apps (low value: the pages fault back in);
//! 3. the largest idle app with a window: she names it and offers to close it through the
//!    confirmation gate. A yes posts WM_CLOSE (the app handles unsaved work); nothing is killed.
//! System processes, other users' processes, the Claude app, the foreground app and her own
//! processes are never trimmed or offered. Two samples in a row at or above the threshold make
//! RAM "high"; it stays high until it drops below threshold - hysteresis. While high she
//! intervenes at most once per cooldown.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::orch::Agent;
use crate::procs;
use crate::util::local_dir;
use crate::info;

const MB: f64 = 1048576.0;

/// Never trimmed or offered, whatever they hold (lower-case exe names).
const SYSTEM: [&str; 44] = ["system", "idle", "registry", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe",
    "lsass.exe", "lsaiso.exe", "svchost.exe", "dwm.exe", "msmpeng.exe", "mpdefendercoreservice.exe", "nissrv.exe",
    "securityhealthservice.exe", "memcompression", "memory compression", "explorer.exe", "sihost.exe", "ctfmon.exe",
    "fontdrvhost.exe", "audiodg.exe", "searchhost.exe", "searchindexer.exe", "startmenuexperiencehost.exe",
    "shellexperiencehost.exe", "runtimebroker.exe", "textinputhost.exe", "wmiprvse.exe", "spoolsv.exe", "taskhostw.exe",
    "dllhost.exe", "conhost.exe", "wudfhost.exe", "nvdisplay.container.exe", "nvcontainer.exe", "nvidia overlay.exe",
    "nvsphelper64.exe", "lockapp.exe", "systemsettings.exe", "smartscreen.exe", "widgets.exe", "widgetservice.exe"];

#[derive(Clone, Debug)]
pub struct Proc {
    pub pid: u32,
    pub name: String,
    pub exe: String,
    pub cmd: String,
    pub ppid: u32,
    pub private_mb: f64,
    pub ws_mb: f64,
    pub cpu_s: f64,
    pub mine: bool, // runs as Saber; other users' and SYSTEM's processes are skipped
}

pub fn snapshot() -> HashMap<u32, Proc> {
    procs::snapshot().into_iter().map(|r| (r.0, Proc { pid: r.0, name: r.1, exe: r.2, cmd: r.3, ppid: r.4,
        private_mb: r.5 as f64 / MB, ws_mb: r.6 as f64 / MB, cpu_s: r.7, mine: r.8 })).collect()
}

/// psutil's virtual_memory().percent.
pub fn ram_percent() -> f64 {
    let (total, avail) = procs::memory_status();
    if total == 0 { 0.0 } else { (((total - avail) as f64 / total as f64) * 1000.0).round() / 10.0 }
}

fn available_mb() -> f64 {
    procs::memory_status().1 as f64 / MB
}

fn descendants(procs: &HashMap<u32, Proc>, roots: &HashSet<u32>) -> HashSet<u32> {
    let mut kids: HashMap<u32, Vec<u32>> = HashMap::new();
    for p in procs.values() {
        if p.ppid != p.pid {
            kids.entry(p.ppid).or_default().push(p.pid);
        }
    }
    let (mut out, mut todo) = (roots.clone(), roots.iter().copied().collect::<Vec<_>>());
    while let Some(pid) = todo.pop() {
        for &k in kids.get(&pid).map(|v| v.as_slice()).unwrap_or(&[]) {
            if out.insert(k) {
                todo.push(k);
            }
        }
    }
    out
}

/// Her own processes (this agent, its children, the chibi_* pythons, Ollama, Godot): stage 1
/// handles them; stages 2 and 3 never touch them.
pub fn own_stack(procs: &HashMap<u32, Proc>, me: u32) -> HashSet<u32> {
    let mut roots: HashSet<u32> = HashSet::from([me]);
    for p in procs.values() {
        let (n, c) = (p.name.to_lowercase(), p.cmd.to_lowercase());
        if c.contains("chibi_") || c.contains("chibi.py") || c.contains("raphael-agent") || n.starts_with("ollama") || n.starts_with("godot") {
            roots.insert(p.pid);
        }
    }
    let mut pid = procs.get(&me).map(|p| p.ppid).unwrap_or(0);
    while let Some(p) = procs.get(&pid) { // a chibi.py / uv launcher above us
        if !p.name.to_lowercase().contains("python") || roots.contains(&pid) {
            break;
        }
        roots.insert(pid);
        pid = p.ppid;
    }
    descendants(procs, &roots)
}

pub fn is_claude(p: &Proc) -> bool {
    let e = p.exe.to_lowercase();
    p.name.to_lowercase() == "claude.exe" || e.contains("\\windowsapps\\claude_") || e.contains("anthropicclaude")
}

/// pid -> why it is never trimmed or offered.
pub fn protected(procs: &HashMap<u32, Proc>, fg: u32) -> HashMap<u32, &'static str> {
    let mut why = HashMap::new();
    for pid in descendants(procs, &procs.values().filter(|p| is_claude(p)).map(|p| p.pid).collect()) {
        why.insert(pid, "Claude app");
    }
    let fg_name = procs.get(&fg).map(|p| p.name.to_lowercase());
    let fg_roots: HashSet<u32> = procs.values().filter(|p| fg_name.as_deref() == Some(&p.name.to_lowercase())).map(|p| p.pid).collect();
    for pid in descendants(procs, &fg_roots) {
        why.entry(pid).or_insert("foreground");
    }
    for p in procs.values() {
        if SYSTEM.contains(&p.name.to_lowercase().as_str()) || p.pid <= 4 {
            why.entry(p.pid).or_insert("system");
        } else if !p.mine {
            why.entry(p.pid).or_insert("not Saber's");
        }
    }
    why
}

pub fn gb(mb: f64) -> String {
    if mb >= 1024.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{mb:.0} MB") }
}

fn app(name: &str) -> String {
    if name.to_lowercase().ends_with(".exe") { name[..name.len() - 4].to_string() } else { name.to_string() }
}

/// memrelief.saved_engine: the voice the Customize window last chose ("f5" by default).
fn voice_engine() -> String {
    std::fs::read_to_string(local_dir().join("voice_tune.json")).ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v["engine"].as_str().map(String::from)).unwrap_or_else(|| "f5".into())
}

pub struct Cfg {
    enabled: bool,
    threshold: f64,
    low: f64,
    interval_s: f64,
    cooldown_s: f64,
    voice_idle_s: f64,
    voice_unload_pct: f64,
    startup_grace_s: f64,
    llm_idle_s: f64,
    own: bool,
    trim_on: bool,
    trim_min_mb: f64,
    offer_on: bool,
    close_min_mb: f64,
    settle_s: f64,
    idle_cpu: f64,
    decline_quiet_s: f64,
}

impl Cfg {
    pub fn from(cfg: &Value) -> Cfg {
        let m = cfg.get("memory_relief");
        let f = |k: &str, d: f64| m.and_then(|c| c.get(k)).and_then(|v| v.as_f64()).unwrap_or(d);
        let b = |k: &str, d: bool| m.and_then(|c| c.get(k)).and_then(|v| v.as_bool()).unwrap_or(d);
        let threshold = f("threshold", 70.0);
        Cfg { enabled: b("enabled", true), threshold, low: threshold - f("hysteresis", 5.0), interval_s: f("interval_s", 20.0),
              cooldown_s: f("cooldown_s", 600.0), voice_idle_s: f("voice_idle_s", 180.0), voice_unload_pct: f("voice_unload_pct", 95.0),
              startup_grace_s: f("startup_grace_s", 600.0), llm_idle_s: f("llm_idle_s", 60.0), own: b("own_stack", true),
              trim_on: b("trim_working_sets", true), trim_min_mb: f("trim_min_mb", 300.0), offer_on: b("offer_close", true),
              close_min_mb: f("close_min_mb", 700.0), settle_s: f("settle_s", 5.0), idle_cpu: f("idle_cpu", 0.02),
              decline_quiet_s: f("decline_quiet_s", 3600.0) }
    }
}

/// F5 unloaded by us and not reloaded since (shared with on_ptt).
static TTS_RELEASED_AT: Mutex<Option<Instant>> = Mutex::new(None);

fn tts_released(agent: &Agent) -> bool {
    // a reminder or a turn since then reloaded F5 in the voice process
    TTS_RELEASED_AT.lock().unwrap().is_some_and(|t| agent.idle_for() >= t.elapsed())
}

/// Saber is talking to her: bring her voice back while she speaks.
pub fn on_ptt(agent: &Arc<Agent>) {
    if tts_released(agent) {
        info!("memrelief", "memrelief: PTT, reloading the voice model");
        *TTS_RELEASED_AT.lock().unwrap() = None;
        agent.voice("load", json!({"what": "tts"}));
    }
}

struct Relief {
    agent: Arc<Agent>,
    c: Cfg,
    started: Instant,
    declined: HashMap<String, Instant>, // app -> when Saber said no
}

impl Relief {
    async fn snap(&self) -> HashMap<u32, Proc> {
        tokio::task::spawn_blocking(snapshot).await.unwrap_or_default()
    }

    async fn relieve(&mut self, mut pct: f64) {
        let avail0 = available_mb();
        let (mut done, mut items): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        let mut procs = self.snap().await;
        let me = std::process::id();
        let mut top: Vec<&Proc> = procs.values().collect();
        top.sort_by(|a, b| b.private_mb.total_cmp(&a.private_mb));
        info!("memrelief", "memrelief: RAM {pct:.0}%, {} available. Top private: {}", gb(avail0),
              top.iter().take(8).map(|p| format!("{}[{}] {:.0}", p.name, p.pid, p.private_mb)).collect::<Vec<_>>().join(", "));

        // 1. her own stack
        if self.c.own {
            let mut targets: HashMap<u32, f64> = HashMap::new();
            let idle = self.agent.idle_for().as_secs_f64();
            let voice: Vec<&Proc> = procs.values().filter(|p| p.cmd.contains("chibi_voice") || p.cmd.contains("raphael-voice")).collect();
            if voice.is_empty() {
                info!("memrelief", "memrelief: [own] no voice process");
            } else if voice_engine() != "f5" {
                info!("memrelief", "memrelief: [own] {} voice in use: F5 is not loaded", voice_engine());
            } else if tts_released(&self.agent) {
                info!("memrelief", "memrelief: [own] voice model already unloaded");
            } else if pct < self.c.voice_unload_pct {
                info!("memrelief", "memrelief: [own] RAM {pct:.0}% < {:.0}%: keeping F5", self.c.voice_unload_pct);
            } else if self.started.elapsed().as_secs_f64() < self.c.startup_grace_s {
                info!("memrelief", "memrelief: [own] started {:.0}s ago: keeping F5 while it loads and renders", self.started.elapsed().as_secs_f64());
            } else if idle < self.c.voice_idle_s {
                info!("memrelief", "memrelief: [own] voice active {idle:.0}s ago (< {:.0}s): keeping F5", self.c.voice_idle_s);
            } else {
                let mb: f64 = voice.iter().map(|p| p.private_mb).sum();
                info!("memrelief", "memrelief: [own] voice idle {idle:.0}s, process holds {mb:.0} MB private: unloading F5");
                self.agent.voice("unload", json!({"what": "tts", "reason": "memory"}));
                *TTS_RELEASED_AT.lock().unwrap() = Some(Instant::now());
                targets.extend(voice.iter().map(|p| (p.pid, p.private_mb)));
                done.push("unloaded my voice model".into());
            }
            self.llm_stage(idle, &procs, &mut targets, &mut done).await;
            if !targets.is_empty() {
                tokio::time::sleep(Duration::from_secs_f64(self.c.settle_s)).await;
                let after = self.snap().await;
                for (pid, before) in &targets {
                    let now = after.get(pid).map(|p| p.private_mb).unwrap_or(0.0);
                    let name = procs.get(pid).map(|p| p.name.clone()).unwrap_or_default();
                    info!("memrelief", "memrelief: [own] {name}[{pid}] private {before:.0} -> {now:.0} MB");
                    if before - now >= 10.0 {
                        items.push(format!("{}: {before:.0} -> {now:.0} MB", app(&name)));
                    }
                }
                procs = after; // fresh numbers for the next stages
            }
            pct = ram_percent();
            if pct < self.c.low {
                return self.finish(pct, avail0, &done, &items);
            }
        }

        // 2 and 3 need an idle window: CPU time over settle_s
        let prev = procs;
        tokio::time::sleep(Duration::from_secs_f64(self.c.settle_s)).await;
        let procs = self.snap().await;
        let guard = protected(&procs, procs::foreground_pid());
        let mine = own_stack(&procs, me);
        let (window, idle_cpu) = (self.c.settle_s.max(1e-6), self.c.idle_cpu);
        let idle_proc = |p: &Proc| prev.get(&p.pid).is_some_and(|q| (p.cpu_s - q.cpu_s) / window <= idle_cpu);
        let free: Vec<&Proc> = procs.values().filter(|p| !guard.contains_key(&p.pid) && !mine.contains(&p.pid)).collect();
        let mut big: Vec<&Proc> = procs.values().filter(|p| guard.contains_key(&p.pid) && p.private_mb >= self.c.trim_min_mb).collect();
        big.sort_by(|a, b| b.private_mb.total_cmp(&a.private_mb));
        for p in big.iter().take(6) {
            info!("memrelief", "memrelief: [skip] {}[{}] {:.0} MB: {}", p.name, p.pid, p.private_mb, guard[&p.pid]);
        }

        // 2. trim idle background working sets; her voice process joins once she has been quiet
        if self.c.trim_on {
            let (mut trimmed, mut total) = (0, 0.0);
            let quiet = self.c.own && self.agent.idle_for().as_secs_f64() >= self.c.voice_idle_s;
            let voice: Vec<&Proc> = procs.values().filter(|p| quiet && (p.cmd.contains("chibi_voice") || p.cmd.contains("raphael-voice"))).collect();
            let mut cands: Vec<&Proc> = free.iter().copied().chain(voice.iter().copied()).collect();
            cands.sort_by(|a, b| b.ws_mb.total_cmp(&a.ws_mb));
            for p in cands {
                if p.ws_mb < self.c.trim_min_mb {
                    break;
                }
                let is_voice = voice.iter().any(|v| v.pid == p.pid);
                if !is_voice && !idle_proc(p) { // her audio stream keeps the voice at ~3 % CPU
                    info!("memrelief", "memrelief: [trim] {}[{}] ws {:.0} MB busy: skipped", p.name, p.pid, p.ws_mb);
                    continue;
                }
                let pid = p.pid;
                if !tokio::task::spawn_blocking(move || procs::trim(pid)).await.unwrap_or(false) {
                    info!("memrelief", "memrelief: [trim] {}[{}] access denied", p.name, p.pid);
                    continue;
                }
                let now = procs::working_set(pid).map(|b| b as f64 / MB).unwrap_or(0.0);
                info!("memrelief", "memrelief: [trim] {}[{}] ws {:.0} -> {now:.0} MB", p.name, p.pid, p.ws_mb);
                trimmed += 1;
                total += (p.ws_mb - now).max(0.0);
            }
            if trimmed > 0 {
                done.push(format!("trimmed {trimmed} idle app{}", if trimmed > 1 { "s" } else { "" }));
                items.push(format!("Trimmed {trimmed}: {} of working set", gb(total)));
            }
            pct = ram_percent();
            if pct < self.c.low {
                return self.finish(pct, avail0, &done, &items);
            }
        }

        // 3. offer to close the largest idle app with a window
        if self.c.offer_on {
            self.offer(pct, &free, &idle_proc, &mut done, &mut items).await;
            pct = ram_percent();
        }
        self.finish(pct, avail0, &done, &items)
    }

    /// Her Ollama models: the chat models and the embedding model (408 MB private for its
    /// keep-alive, [ollama] embed_keep_alive). Both reload by themselves on the next turn.
    async fn llm_stage(&self, idle: f64, procs: &HashMap<u32, Proc>, targets: &mut HashMap<u32, f64>, done: &mut Vec<String>) {
        let loaded = self.agent.llm.loaded().await;
        info!("memrelief", "memrelief: [own] Ollama has loaded: {}", if loaded.is_empty() { "nothing".into() } else { loaded.join(", ") });
        let base = |s: &str| s.trim_end_matches(":latest").to_string();
        let chat: Vec<String> = self.agent.llm.models().iter().map(|m| base(m)).collect();
        let mut mine: Vec<(String, &str)> = chat.iter().map(|m| (m.clone(), "the language model")).collect();
        mine.push((base(self.agent.llm.embed_model()), "the embedding model"));
        for (model, what) in mine {
            if !loaded.contains(&model) {
                continue;
            }
            if idle < self.c.llm_idle_s {
                info!("memrelief", "memrelief: [own] last turn {idle:.0}s ago (< {:.0}s): keeping {model}", self.c.llm_idle_s);
                continue;
            }
            let label = format!("unloaded {what}");
            if done.contains(&label) {
                continue; // unload() already dropped both chat models
            }
            info!("memrelief", "memrelief: [own] {model} loaded, idle: unloading (keep_alive 0)");
            if chat.contains(&model) { self.agent.llm.unload().await; } else { self.agent.llm.unload_embed().await; }
            done.push(label);
        }
        if done.iter().any(|d| d.starts_with("unloaded the")) {
            targets.extend(procs.values().filter(|p| { let n = p.name.to_lowercase(); n.starts_with("ollama") || n.starts_with("llama-server") })
                .map(|p| (p.pid, p.private_mb)));
        }
    }

    async fn offer(&mut self, pct: f64, free: &[&Proc], idle_proc: &(dyn Fn(&Proc) -> bool + Sync), done: &mut Vec<String>, items: &mut Vec<String>) {
        let mut groups: HashMap<String, Vec<&Proc>> = HashMap::new();
        for p in free {
            groups.entry(p.name.clone()).or_default().push(p);
        }
        let mut wins: HashMap<u32, Vec<isize>> = HashMap::new();
        for (pid, h) in procs::visible_windows() {
            wins.entry(pid).or_default().push(h);
        }
        let mut cands: Vec<(f64, String, Vec<isize>)> = Vec::new();
        for (name, ps) in &groups {
            let mb: f64 = ps.iter().map(|p| p.private_mb).sum();
            if mb < self.c.close_min_mb {
                continue;
            }
            let hwnds: Vec<isize> = ps.iter().flat_map(|p| wins.get(&p.pid).cloned().unwrap_or_default()).collect();
            if hwnds.is_empty() {
                info!("memrelief", "memrelief: [offer] {name} {mb:.0} MB has no window: not offered");
            } else if !ps.iter().all(|p| idle_proc(p)) {
                info!("memrelief", "memrelief: [offer] {name} {mb:.0} MB is busy: not offered");
            } else if self.declined.get(name).is_some_and(|t| t.elapsed().as_secs_f64() < self.c.decline_quiet_s) {
                info!("memrelief", "memrelief: [offer] {name} {mb:.0} MB: Saber declined recently");
            } else {
                cands.push((mb, name.clone(), hwnds));
            }
        }
        let Some((mb, name, hwnds)) = cands.into_iter().max_by(|a, b| a.0.total_cmp(&b.0)) else {
            info!("memrelief", "memrelief: [offer] no large idle app to offer");
            return;
        };
        let a = app(&name);
        let question = format!("{a} holds {} and has been idle. Shall I close it, Sir?", gb(mb));
        info!("memrelief", "memrelief: [offer] {name} ({} windows): {question}", hwnds.len());
        self.agent.overlay("bubble", json!({"text": format!("Notice. Memory is at {pct:.0} percent. {question}"), "done": true}));
        self.speak(&["Notice.".into(), format!("Memory is at {pct:.0} percent."), question]);
        let mut args = Map::new();
        args.insert("app".into(), json!(a));
        args.insert("size".into(), json!(gb(mb)));
        if !self.agent.ask("close_app", &args, false).await {
            info!("memrelief", "memrelief: [offer] Saber declined (or no answer): {name} stays");
            self.declined.insert(name, Instant::now());
            return;
        }
        info!("memrelief", "memrelief: [offer] Saber said yes: WM_CLOSE to {name}");
        procs::close_windows(hwnds);
        done.push(format!("asked {a} to close"));
        items.push(format!("Closed {a}: {}", gb(mb)));
    }

    /// Her own words, unless F5 was just unloaded: then only the marker clip, so the report
    /// doesn't load the voice model straight back (the bubble has the full text).
    fn speak(&self, sentences: &[String]) {
        let n = if tts_released(&self.agent) { 1 } else { sentences.len() };
        for (i, s) in sentences.iter().take(n).enumerate() {
            self.agent.say(s, i == 0);
        }
    }

    fn finish(&self, pct: f64, avail0: f64, done: &[String], items: &[String]) {
        let freed = (available_mb() - avail0).max(0.0);
        info!("memrelief", "memrelief: done: {}; {} freed, RAM now {pct:.0}%",
              if done.is_empty() { "nothing to release".into() } else { done.join("; ") }, gb(freed));
        if done.is_empty() {
            return; // nothing to say: the log has it
        }
        let what = if done.len() > 1 { format!("{} and {}", done[..done.len() - 1].join(", "), done[done.len() - 1]) } else { done[0].clone() };
        let line = format!("I {what}: about {} freed. Memory is now at {pct:.0} percent.", gb(freed));
        self.agent.overlay("mood", json!({"mood": "working", "ttl_ms": 6000}));
        let hud: Vec<String> = if items.is_empty() { done.to_vec() } else { items.to_vec() };
        self.agent.overlay("hud", json!({"title": "Memory relief", "items": hud.into_iter().take(6).collect::<Vec<_>>()}));
        self.agent.overlay("bubble", json!({"text": format!("Notice. {line}"), "done": true}));
        self.speak(&["Notice.".into(), line]);
        let hub = self.agent.hub.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(12)).await;
            hub.send("overlay", crate::util::msg("hud", json!({"title": "", "items": []})));
        });
    }
}

/// MemoryRelief._run / tick: a sample every interval_s.
pub async fn run(agent: Arc<Agent>, cfg: Value) {
    let c = Cfg::from(&cfg);
    if !c.enabled {
        return;
    }
    let mut r = Relief { agent: agent.clone(), c, started: Instant::now(), declined: HashMap::new() };
    let (mut high, mut above, mut last_run): (bool, u32, Option<Instant>) = (false, 0, None);
    loop {
        tokio::time::sleep(Duration::from_secs_f64(r.c.interval_s)).await;
        let pct = ram_percent();
        if pct < r.c.threshold {
            above = 0;
            if high && pct < r.c.low {
                info!("memrelief", "memrelief: RAM {pct:.0}%, back under {:.0}%", r.c.low);
                high = false;
            }
            continue;
        }
        above += 1;
        if !high && above >= 2 {
            info!("memrelief", "memrelief: RAM {pct:.0}% (threshold {:.0}%)", r.c.threshold);
            high = true;
        }
        if !high || last_run.is_some_and(|t| t.elapsed().as_secs_f64() < r.c.cooldown_s) {
            continue;
        }
        if agent.is_busy() || agent.gaming() { // mid-turn: the next sample; gaming already dropped her models
            continue;
        }
        last_run = Some(Instant::now());
        r.relieve(pct).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, name: &str, ppid: u32, cmd: &str, mine: bool) -> Proc {
        Proc { pid, name: name.into(), exe: String::new(), cmd: cmd.into(), ppid, private_mb: 100.0, ws_mb: 100.0, cpu_s: 0.0, mine }
    }

    fn tree() -> HashMap<u32, Proc> {
        [p(4, "System", 0, "", false), p(100, "explorer.exe", 4, "", true), p(200, "python.exe", 100, "python chibi.py", true),
         p(300, "raphael-agent.exe", 200, "raphael-agent.exe --root x", true), p(301, "python.exe", 300, "python -m chibi_voice", true),
         p(302, "ollama.exe", 300, "", true), p(400, "claude.exe", 100, "", true), p(401, "node.exe", 400, "", true),
         p(500, "chrome.exe", 100, "", true), p(501, "chrome.exe", 500, "", true), p(600, "Spotify.exe", 100, "", true),
         p(700, "svchost.exe", 4, "", false), p(800, "someone.exe", 4, "", false)]
            .into_iter().map(|x| (x.pid, x)).collect()
    }

    #[test]
    fn own_stack_is_her_processes() {
        let mine = own_stack(&tree(), 300);
        for pid in [300, 301, 302, 200] {
            assert!(mine.contains(&pid), "{pid}");
        }
        assert!(!mine.contains(&100) && !mine.contains(&500));
    }

    #[test]
    fn protected_like_python() {
        let why = protected(&tree(), 501); // a Chrome window in front
        assert_eq!(why[&400], "Claude app");
        assert_eq!(why[&401], "Claude app");
        assert_eq!(why[&500], "foreground"); // the whole Chrome family
        assert_eq!(why[&700], "system");
        assert_eq!(why[&4], "system");
        assert_eq!(why[&800], "not Saber's");
        assert!(!why.contains_key(&600)); // Spotify may be trimmed or offered
    }

    #[test]
    fn sizes_read_like_python() {
        assert_eq!(gb(700.0), "700 MB");
        assert_eq!(gb(1536.0), "1.5 GB");
        assert_eq!(app("Spotify.exe"), "Spotify");
    }

    #[test]
    fn the_real_snapshot() {
        let s = snapshot();
        let me = s.get(&std::process::id()).expect("this process");
        assert!(me.mine && me.private_mb > 0.0);
        assert!((1.0..100.0).contains(&ram_percent()));
    }
}
