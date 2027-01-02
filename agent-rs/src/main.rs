// No console window: it runs from a Start menu shortcut like Raphael.exe (logs go to agent.log).
#![windows_subsystem = "windows"]

//! raphael-agent: Raphael's agent process in Rust (experiment, branch rust/everything). It speaks
//! the Python agent's protocol, so the Python overlay and voice run against it unchanged.
//!     raphael-agent.exe [--root <app folder>]   (default: the folder above this exe's folder)
//! In the prototype: hub, supervisor, push-to-talk, the turn loop with memory recall, seven core
//! tools behind the confirmation gate, reminders, tray quit/restart/mute. Not in it: the Google
//! tools, mail and notification watchers, briefings, memory relief, gaming mode, memory mining.

mod bench;
mod bench_llm;
mod briefing;
mod control;
mod gestures;
mod google;
mod hub;
mod hotkey;
mod llm;
mod mailwatch;
mod mail_labels;
mod memory;
mod memrelief;
mod mining;
mod notify;
mod procs;
mod orch;
mod reactions;
mod screen;
mod server;
mod studio_config;
mod supervisor;
mod tools;
mod util;
mod vision;
mod vram;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use tokio::sync::mpsc::unbounded_channel;

use crate::hub::{Hub, Inbound};

fn root_dir() -> PathBuf {
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if a == "--root" {
            if let Some(r) = args.next() {
                return PathBuf::from(r);
            }
        }
    }
    let exe = std::env::current_exe().unwrap_or_default();
    exe.parent().and_then(|p| p.parent()).map(PathBuf::from).unwrap_or_default()
}

/// config.toml's [voice] as Raphael Studio's Voice tab needs it: paths expanded (%VARS%, relative to the
/// app folder), the F5 switch, engine and defaults.
fn voice_config(cfg: &serde_json::Value, root: &std::path::Path) -> serde_json::Value {
    let v = cfg.get("voice").cloned().unwrap_or(json!({}));
    let path = |k: &str| {
        let s = util::expand_vars(v.get(k).and_then(|x| x.as_str()).unwrap_or(""));
        if s.is_empty() { s } else {
            let p = std::path::PathBuf::from(&s);
            if p.is_absolute() { s } else { root.join(p).display().to_string() }
        }
    };
    json!({
        "f5": v.get("f5").and_then(|x| x.as_bool()).unwrap_or(false),
        "reference": path("reference"),
        "kokoro_dir": path("kokoro_dir"),
        "speed": v.get("speed").and_then(|x| x.as_f64()).unwrap_or(0.9),
        "nfe": v.get("nfe").and_then(|x| x.as_i64()).unwrap_or(8),
        "f5_engine": v.get("f5_engine").and_then(|x| x.as_str()).unwrap_or("torch"),
        "f5_onnx_ep": v.get("f5_onnx_ep").and_then(|x| x.as_str()).unwrap_or("trt16ln"),
        "stt_model": v.get("stt_model").and_then(|x| x.as_str()).unwrap_or("small.en"),
    })
}

/// [overlay.outfits] for Raphael Studio's Character tab: each outfit's chibi and serious rig as
/// {kind: sprites | godot | live2d | vector, path (absolute), map (absolute)}, the start outfit and
/// [overlay] bodies.
fn character_config(cfg: &serde_json::Value, root: &std::path::Path) -> serde_json::Value {
    let ov = cfg.get("overlay").cloned().unwrap_or(json!({}));
    let abs = |p: &str| {
        let p = util::expand_vars(p);
        let pb = std::path::PathBuf::from(&p);
        if pb.is_absolute() { p } else { root.join(pb).display().to_string() }
    };
    let rig = |spec: &str, map: &str| {
        let (kind, path) = if let Some(rest) = spec.strip_prefix("sprites:") {
            ("sprites", abs(rest))
        } else if let Some(rest) = spec.strip_prefix("godot:") {
            let (dir, file) = rest.split_once('#').unwrap_or((rest, ""));
            ("godot", if file.is_empty() { abs(dir) } else { std::path::Path::new(&abs(dir)).join("models").join(file).display().to_string() })
        } else if spec.starts_with("vector:") {
            ("vector", String::new())
        } else {
            ("live2d", abs(spec))
        };
        let map = if map.is_empty() { String::new() } else { root.join("overlay").join(map).display().to_string() };
        json!({"kind": kind, "path": path, "map": map})
    };
    let s = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    let (dchibi, dserious) = (s(&ov, "chibi_map"), s(&ov, "serious_map"));
    let mut outfits = serde_json::Map::new();
    if let Some(t) = ov.get("outfits").and_then(|o| o.as_object()) {
        for (name, o) in t {
            let cm = Some(s(o, "chibi_map")).filter(|x| !x.is_empty()).unwrap_or_else(|| dchibi.clone());
            let sm = Some(s(o, "serious_map")).filter(|x| !x.is_empty()).unwrap_or_else(|| dserious.clone());
            outfits.insert(name.clone(), json!({"chibi": rig(&s(o, "chibi_rig"), &cm), "serious": rig(&s(o, "serious_rig"), &sm)}));
        }
    }
    // the studio's 3D preview starts its own Godot (plan B step 6)
    let godot = s(&ov, "godot_exe");
    json!({"outfits": outfits, "start": s(&ov, "outfit"), "bodies": ov.get("bodies").cloned().unwrap_or(json!({})),
           "godot_exe": if godot.is_empty() { godot } else { abs(&godot) }})
}

/// Raphael Studio's status (Agent::studio_status) with Ollama checked first.
async fn send_studio_status(agent: &std::sync::Arc<orch::Agent>) {
    let up = supervisor::ollama_up(agent.llm.url()).await;
    agent.hub.send("studio", agent.studio_status(up));
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    util::log_init();
    unsafe {
        // physical pixels for look_at_screen, as mss gets them
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let started = std::time::Instant::now();
    let root = root_dir();
    let cfg = util::load_config(&root);
    if let Some(target) = std::env::args().skip_while(|a| a != "--bench-llm").nth(1) {
        let runs = std::env::args().skip_while(|a| a != "--runs").nth(1).and_then(|r| r.parse().ok()).unwrap_or(3);
        return bench_llm::run(&cfg, &target, runs).await;
    }
    if std::env::args().any(|a| a == "--bench-embed") {
        return bench::embed(&cfg, std::env::args().any(|a| a == "--wait-unload")).await;
    }
    tools::configure(&cfg);
    vram::configure(&cfg);
    util::LOG_CONTENT.store(cfg["logging"]["content"].as_bool().unwrap_or(false), std::sync::atomic::Ordering::Relaxed);
    tools::QUICK_REPLIES.store(cfg["tools"]["quick_replies"].as_bool().unwrap_or(true), std::sync::atomic::Ordering::Relaxed);
    info!("main", "Rust agent starting (root {})", root.display());
    let Some(lock) = control::single_instance() else {
        warn!("main", "another agent is running (Local\\ChibiAgent.agent): not starting a second one");
        return Ok(());
    };
    supervisor::kill_on_exit_job();

    let (inbox_tx, mut inbox) = unbounded_channel::<Inbound>();
    let hub = Hub::start(inbox_tx).await?;
    let sup = supervisor::Supervisor::start(&cfg, &root).await;
    let llm = Arc::new(llm::Ollama::new(&cfg));
    let cfg_probe = cfg.clone();
    {
        let llm = llm.clone();
        tokio::spawn(async move {
            // the home server first: when it answers, the laptop doesn't load a model at all
            if llm.has_remote() {
                for _ in 0..3 {
                    llm.probe().await;
                    if llm.host(llm::Kind::Text) == llm::Host::Remote { break; }
                    tokio::time::sleep(Duration::from_secs(2)).await; // the tunnel may still be connecting
                }
                let every = llm::remote_cfg(&cfg_probe).map(|r| r.probe_s).unwrap_or(5.0);
                tokio::spawn(llm.clone().probe_loop(Duration::from_secs_f64(every.max(1.0))));
            }
            llm.warm().await;
            let wanted = llm.models();
            for _ in 0..30 {
                match llm.missing(&wanted).await {
                    Ok(miss) => {
                        let text = wanted[0].clone();
                        if miss.contains(&text) && wanted.len() > 1 && !miss.contains(&wanted[1]) {
                            warn!("main", "{text} is missing (setup creates it): the vision model answers everything");
                            llm.use_vision_for_text();
                            llm.warm().await;
                        } else if !miss.is_empty() {
                            error!("main", "Ollama can't see {}", miss.join(", "));
                        }
                        return;
                    }
                    Err(_) => tokio::time::sleep(Duration::from_secs(1)).await,
                }
            }
        });
    }
    let mem = match memory::Memory::open(&root) {
        Ok(m) => Some(Arc::new(m)),
        Err(e) => {
            warn!("main", "memory off: {e}");
            None
        }
    };
    let picker = Arc::new(tools::select::Picker::new(&cfg));
    {
        // the family descriptors are embedded once, while Saber hasn't spoken yet
        let (picker, llm) = (picker.clone(), llm.clone());
        tokio::spawn(async move {
            for _ in 0..30 {
                if !picker.enabled() || picker.warm(&llm).await { return; }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
        });
    }
    let agent = orch::Agent::new(hub.clone(), llm.clone(), mem, picker);
    let voice_on = cfg.get("processes").and_then(|p| p.get("voice")).and_then(|v| v.as_bool()).unwrap_or(true);
    agent.voice_expected.store(voice_on, std::sync::atomic::Ordering::Relaxed);
    tokio::spawn(orch::reminders(agent.clone()));
    tokio::spawn(notify::watch(agent.clone(), cfg.clone()));
    tokio::spawn(mailwatch::watch(agent.clone(), cfg.clone()));
    tokio::spawn(mining::run(agent.clone()));
    tokio::spawn(memrelief::run(agent.clone(), cfg.clone()));
    // Raphael Studio's Live processes pane: a status every 5 s while a studio is connected
    *agent.server_saved.lock().unwrap() = server::view(&cfg);
    let _ = agent.server_running.set(server::view(&cfg));
    let _ = agent.procs.set(sup.processes());
    let _ = agent.voice_cfg.set(voice_config(&cfg, &root));
    let _ = agent.character_cfg.set(character_config(&cfg, &root));
    // the webcam: off unless Saber turns it on (tray, Studio's Vision tab, [vision] enabled)
    {
        let v = vision::Vision::new(&cfg, &root);
        let _ = agent.gestures.set(Arc::new(gestures::Gestures::new(&cfg)));
        let _ = agent.vision.set(v.clone());
        tokio::spawn(vision::run(agent.clone(), v, sup.processes()));
    }
    {
        let agent = agent.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;
                if agent.hub.has("studio") {
                    send_studio_status(&agent).await;
                }
            }
        });
    }

    let (ptt_tx, mut ptt_rx) = unbounded_channel::<bool>();
    hotkey::start(util::cfg_str(&cfg, "hotkeys", "push_to_talk", "alt+1"), ptt_tx);
    info!("main", "ready in {:.2} s", started.elapsed().as_secs_f64());

    loop {
        tokio::select! {
            Some(down) = ptt_rx.recv() => agent.ptt(down),
            Some(ev) = inbox.recv() => match ev {
                Inbound::Connected(role) => {
                    agent.connected(&role);
                    // the studio gets its first full status at once; the overlay or voice arriving
                    // changes what an open studio should show
                    if agent.hub.has("studio") {
                        let a = agent.clone();
                        let studio = role == "studio";
                        tokio::spawn(async move {
                            send_studio_status(&a).await;
                            if studio {
                                // the Agent tab: Ollama's models, read once a connect
                                let models = a.llm.list_models().await;
                                *a.models.lock().unwrap() = models;
                                a.hub.send("studio", a.studio_agent());
                            }
                        });
                    }
                }
                Inbound::Message(role, m) => {
                    if !agent.on_message(&role, &m) {
                        break;
                    }
                }
            },
        }
    }
    info!("main", "quitting");
    // main.py's order: mine what's left (30 s at most), then free the GPU (5 s), then the others quit
    if let Some(mem) = agent.mem.clone() {
        if tokio::time::timeout(Duration::from_secs(30), mining::extract_due(&llm, &mem, true)).await.is_err() {
            warn!("main", "memory extraction at quit took over 30 s; the rest waits for the next start");
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(5), llm.unload()).await;
    hub.send("overlay", util::msg("quit", json!({})));
    hub.send("voice", util::msg("quit", json!({})));
    hub.send("vision", util::msg("vision_quit", json!({})));
    sup.stop(Duration::from_secs(3)).await;
    hub.stop();
    if agent.restart.load(std::sync::atomic::Ordering::Relaxed) {
        control::relaunch(Some(lock));
    }
    Ok(())
}
