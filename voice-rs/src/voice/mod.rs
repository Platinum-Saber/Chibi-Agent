//! Raphael's voice process in Rust (voice/chibi_voice/main.py VoiceApp + speech.py SpeechQueue):
//! push-to-talk capture and Whisper, the sentence queue (renders sentence N+1 while N plays, `stop` cancels
//! it all), clips, lip levels, Kokoro here and F5 in its worker process. Model work runs on blocking
//! threads (one lock per model, so calls into a model never overlap); the async side routes messages.
//!   raphael-voice.exe [--root <app folder>]      (default: the folder above this exe's folder)

pub mod audio;
pub mod clips;
pub mod link;
pub mod stt;
pub mod tts;

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::mpsc;

use audio::{Player, Recorder};
use clips::ClipCache;
use stt::Stt;
use tts::{SynthError, Tts, VoiceCfg};

/// voice.log lines in the Python voice's format (the supervisor sends stdout there).
pub fn log(name: &str, msg: &str) {
    println!("{} INFO raphael_voice.{name}: {msg}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S,%3f"));
}

const TTS_RETRY_S: f64 = 30.0;
const F5_IDLE_S: f64 = 600.0;

fn expand(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) => {
                match std::env::var(&after[..j]) {
                    Ok(v) if j > 0 => out.push_str(&v),
                    _ => out.push_str(&rest[i..i + j + 2]),
                }
                rest = &after[j + 1..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out + rest
}

fn merge(base: &mut toml::Table, over: toml::Table) {
    for (k, v) in over {
        match (base.get_mut(&k), v) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge(b, o),
            (_, v) => {
                base.insert(k, v);
            }
        }
    }
}

/// The app's config.toml with %APPDATA%\ChibiAgent\config.toml over it (as the agent loads it).
pub fn load_config(root: &Path) -> toml::Table {
    let read = |p: PathBuf| -> toml::Table {
        let Ok(s) = std::fs::read_to_string(&p) else { return toml::Table::new() };
        s.parse::<toml::Table>().unwrap_or_else(|e| {
            log("config", &format!("ERROR {} does not parse, its settings are ignored: {e}", p.display()));
            toml::Table::new()
        })
    };
    let mut cfg = read(root.join("config.toml"));
    merge(&mut cfg, read(PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("ChibiAgent").join("config.toml")));
    cfg
}

#[derive(Clone)]
struct Item {
    utt_id: String,
    text: String,
    clip: Option<String>,
    only_cached: bool,
}

struct Shared {
    tts: Arc<Mutex<Tts>>,
    stt: Arc<Mutex<Stt>>,
    clips: Mutex<ClipCache>,
    clips_root: PathBuf,
    player: Player,
    recorder: Recorder,
    link: link::Sender,
    failed_at: Mutex<Option<Instant>>,
    lazy: Mutex<bool>,
    loading: tokio::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    open: Mutex<VecDeque<String>>, // utt_ids not yet ended, in order
    last_voice: PathBuf,
    f5_idle_s: f64,
}

type App = Arc<Shared>;

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f).await.expect("blocking task panicked")
}

async fn emit(app: &App, utt_id: &str, state: &str) {
    app.link.send(link::msg("speak_state", json!({"utt_id": utt_id, "state": state}))).await;
}

async fn finish(app: &App, utt_id: &str, state: &str) {
    let was = {
        let mut o = app.open.lock().unwrap();
        o.iter().position(|u| u == utt_id).map(|i| o.remove(i)).is_some()
    };
    if was {
        emit(app, utt_id, state).await;
    }
}

fn wanted_back(app: &App) -> bool {
    let t = app.tts.lock().unwrap();
    if t.loaded() {
        return false;
    }
    // still loading counts too (the first load at start): Kokoro covers it instead of dropping the sentence;
    // so does a load task that has started but not yet reached the worker
    let task_running = app.loading.try_lock().map(|g| g.as_ref().map(|h| !h.is_finished()).unwrap_or(false)).unwrap_or(true);
    t.loading() || task_running || *app.lazy.lock().unwrap()
        || app.failed_at.lock().unwrap().map(|t| t.elapsed().as_secs_f64() >= TTS_RETRY_S).unwrap_or(false)
}

async fn load_tts(app: App) {
    let t = app.tts.clone();
    match blocking(move || Tts::load(&t)).await {
        Ok(()) => {
            *app.failed_at.lock().unwrap() = None;
            *app.lazy.lock().unwrap() = false;
            let made = ensure_clips(&app, clips::LINES.iter().map(|s| s.to_string()).collect()).await;
            if made > 0 {
                log("voice", &format!("rendered {made} clips"));
            }
            let a = app.clone();
            tokio::spawn(render_reactions(a));
        }
        Err(e) if e.to_string().contains("cancelled") => log("voice", &format!("tts load stopped: {e}")),
        Err(e) => {
            if !app.tts.lock().unwrap().loaded() {
                *app.failed_at.lock().unwrap() = Some(Instant::now());
                *app.lazy.lock().unwrap() = false;
            }
            log("voice", &format!("tts load failed: {e:#}"));
        }
    }
}

/// One TTS load at a time, however many sentences or key presses ask for it.
async fn ensure_loading(app: &App) -> tokio::task::JoinHandle<()> {
    let mut g = app.loading.lock().await;
    if g.as_ref().map(|h| !h.is_finished()).unwrap_or(false) {
        // a watcher on the running load
        let a = app.clone();
        return tokio::spawn(async move {
            while a.loading.lock().await.as_ref().map(|h| !h.is_finished()).unwrap_or(false) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        });
    }
    let a = app.clone();
    *g = Some(tokio::spawn(load_tts(a)));
    let a = app.clone();
    tokio::spawn(async move {
        while a.loading.lock().await.as_ref().map(|h| !h.is_finished()).unwrap_or(false) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
}

/// Render missing clips on the TTS thread, keyed by the voice that renders them.
async fn ensure_clips(app: &App, lines: Vec<String>) -> usize {
    let (tts, root) = (app.tts.clone(), app.clips_root.clone());
    blocking(move || {
        let t = tts.lock().unwrap();
        let cache = ClipCache::new(root, t.voice_key(), lines);
        let mut made = 0;
        for text in cache.missing() {
            match t.synth(&text) {
                Ok((a, sr)) => {
                    if cache.store(&text, &a, sr).is_ok() {
                        made += 1;
                    }
                }
                Err(e) => {
                    log("voice", &format!("clip {text:?} not rendered: {e}"));
                    break;
                }
            }
        }
        made
    }).await
}

async fn render_reactions(app: App) {
    let all = clips::all_lines();
    let mut made = 0;
    for line in all.into_iter().skip(clips::LINES.len()) {
        if !app.tts.lock().unwrap().loaded() {
            break;
        }
        made += ensure_clips(&app, vec![line]).await;
    }
    if made > 0 {
        log("voice", &format!("rendered {made} reaction clips"));
    }
}

enum Rendered {
    Audio(Vec<f32>, u32),
    Skip(String),
}

async fn render(app: &App, item: &Item) -> anyhow::Result<Rendered> {
    if let Some(c) = &item.clip {
        let found = app.clips.lock().unwrap().lookup(c);
        if let Some(p) = found {
            let (a, sr) = blocking(move || ClipCache::read(&p)).await?;
            return Ok(Rendered::Audio(a, sr));
        }
        if item.only_cached {
            return Ok(Rendered::Skip(format!("no clip for {c:?} yet")));
        }
        log("voice", &format!("no clip for {c:?}; synthesising it"));
    }
    let text = if item.text.is_empty() { item.clip.clone().unwrap_or_default() } else { item.text.clone() };
    for _ in 0..2 {
        if wanted_back(app) {
            let task = ensure_loading(app).await;
            if app.tts.lock().unwrap().can_fallback() {
                log("voice", &format!("F5 is loading; Kokoro speaks {} meanwhile", item.utt_id));
                let (tts, t) = (app.tts.clone(), text.clone());
                let (a, sr) = blocking(move || tts.lock().unwrap().synth_fallback(&t)).await?;
                return Ok(Rendered::Audio(a, sr));
            }
            log("voice", "tts is away; loading it for live speech");
            let _ = task.await;
        }
        let (tts, t) = (app.tts.clone(), text.clone());
        match blocking(move || tts.lock().unwrap().synth(&t)).await {
            Ok((a, sr)) => return Ok(Rendered::Audio(a, sr)),
            Err(SynthError::Unloaded) => {
                let crashed = std::mem::take(&mut *app.tts.lock().unwrap().crashed.lock().unwrap());
                if !crashed {
                    anyhow::bail!("tts is unloaded");
                }
                log("voice", "the F5 worker ended; starting it again");
                *app.lazy.lock().unwrap() = true;
            }
            Err(SynthError::Other(e)) => return Err(e),
        }
    }
    anyhow::bail!("tts is unloaded")
}

/// The sentence queue: a renderer one sentence ahead of the player; `stop` aborts both.
struct Queue {
    tx: mpsc::UnboundedSender<Item>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
}

fn start_queue(app: &App) -> Queue {
    let (tx, mut rx) = mpsc::unbounded_channel::<Item>();
    let (ptx, mut prx) = mpsc::channel::<(Item, Vec<f32>, u32)>(1);
    let a = app.clone();
    let renderer = tokio::spawn(async move {
        while let Some(item) = rx.recv().await {
            match render(&a, &item).await {
                Ok(Rendered::Audio(audio, sr)) => {
                    if ptx.send((item, audio, sr)).await.is_err() {
                        return;
                    }
                }
                Ok(Rendered::Skip(why)) => {
                    log("speech", &format!("skipped {}: {why}", item.utt_id));
                    finish(&a, &item.utt_id, "cancel").await;
                }
                Err(e) => {
                    log("speech", &format!("could not render {}: {e:#}", item.utt_id));
                    finish(&a, &item.utt_id, "cancel").await;
                }
            }
        }
    });
    let a = app.clone();
    let player = tokio::spawn(async move {
        while let Some((item, audio, sr)) = prx.recv().await {
            let (l1, l2, id) = (a.link.clone(), a.link.clone(), item.utt_id.clone());
            let started = async move {
                l1.send(link::msg("speak_state", json!({"utt_id": id, "state": "start"}))).await;
            };
            let lip = move |v: f32| {
                let l = l2.clone();
                tokio::spawn(async move { l.send(link::msg("lip", json!({"rms": (v * 1000.0).round() / 1000.0}))).await; });
            };
            match a.player.play(&audio, sr, started, lip).await {
                Ok(()) => finish(&a, &item.utt_id, "end").await,
                Err(e) => {
                    log("speech", &format!("could not play {}: {e:#}", item.utt_id));
                    finish(&a, &item.utt_id, "cancel").await;
                }
            }
        }
    });
    Queue { tx, tasks: vec![renderer, player] }
}

async fn stop_queue(app: &App, q: Queue) -> Queue {
    for t in &q.tasks {
        t.abort();
    }
    for t in q.tasks {
        let _ = t.await;
    }
    let ids: Vec<String> = app.open.lock().unwrap().drain(..).collect();
    for id in ids {
        emit(app, &id, "cancel").await;
    }
    start_queue(app)
}

async fn ptt_up(app: App) {
    let a = app.clone();
    let audio = blocking(move || a.recorder.stop()).await;
    let t0 = Instant::now();
    let (stt, buf) = (app.stt.clone(), audio.clone());
    let text = match blocking(move || stt.lock().unwrap().transcribe(&buf)).await {
        Ok(t) => t,
        Err(e) => {
            log("voice", &format!("transcription failed: {e:#}"));
            String::new()
        }
    };
    let ms = t0.elapsed().as_millis() as i64;
    let peak = audio.iter().fold(0f32, |m, v| m.max(v.abs()));
    let rms = if audio.is_empty() { 0.0 } else { (audio.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / audio.len() as f64).sqrt() };
    // the words stay out of the log (they are in the agent's chat store)
    log("voice", &format!("transcript ({:.1}s audio, peak {peak:.3}, rms {:.0} dBFS, mic {}, {ms} ms): {} chars",
        audio.len() as f64 / 16000.0, 20.0 * rms.max(1e-9).log10(), app.recorder.device.lock().unwrap(), text.chars().count()));
    app.link.send(link::msg("transcript", json!({"text": text, "ms": ms}))).await;
}

async fn retune(app: App, m: Value) {
    let (engine, voice) = (m["engine"].as_str().unwrap_or("f5").to_string(), m["voice"].as_str().unwrap_or("").to_string());
    let (speed, nfe) = (m["speed"].as_f64().unwrap_or(0.9), m["nfe"].as_u64().unwrap_or(8) as u32);
    let tts = app.tts.clone();
    let (e2, v2) = (engine.clone(), voice.clone());
    let res = blocking(move || -> anyhow::Result<bool> {
        let was = {
            let mut t = tts.lock().unwrap();
            let was = t.model.lock().unwrap().is_some() || t.kokoro.lock().unwrap().is_some() || t.loading();
            t.tune(&e2, &v2, speed, nfe);
            was
        };
        if was {
            Tts::load(&tts)?; // gaming mode's unload stays an unload
        }
        Ok(was)
    }).await;
    let loaded = match res {
        Ok(l) => l,
        Err(e) => {
            log("voice", &format!("voice switch failed: {e:#}"));
            *app.failed_at.lock().unwrap() = Some(Instant::now());
            return;
        }
    };
    let (key, eng, kv, sp) = {
        let t = app.tts.lock().unwrap();
        (t.voice_key(), t.engine.clone(), t.kvoice.clone(), t.speed)
    };
    *app.clips.lock().unwrap() = ClipCache::new(app.clips_root.clone(), key, clips::all_lines());
    // what she really uses (an F5 choice becomes Kokoro while F5 is off): memrelief reads this
    let saved = json!({"engine": eng, "voice": if eng == "kokoro" { kv.clone() } else { voice.clone() }, "speed": sp, "nfe": nfe});
    if let Err(e) = std::fs::create_dir_all(app.last_voice.parent().unwrap()).and_then(|_| std::fs::write(&app.last_voice, saved.to_string())) {
        log("voice", &format!("could not save the voice choice: {e}"));
    }
    log("voice", &format!("voice -> {eng} {} (speed {sp:.2})", if eng == "kokoro" { kv } else { voice }));
    if loaded && app.tts.lock().unwrap().loaded() {
        let made = ensure_clips(&app, clips::LINES.iter().map(|s| s.to_string()).collect()).await;
        if made > 0 {
            log("voice", &format!("rendered {made} clips"));
        }
        tokio::spawn(render_reactions(app.clone()));
    }
}

async fn relieve(app: App) {
    let (has, f5) = {
        let t = app.tts.lock().unwrap();
        let has = t.model.lock().unwrap().is_some();
        (has, t.engine == "f5")
    };
    if !has {
        log("voice", "memory relief: F5 is not loaded; nothing to unload");
        return;
    }
    if f5 {
        *app.lazy.lock().unwrap() = true;
    }
    let t = app.tts.clone();
    blocking(move || t.lock().unwrap().unload_f5()).await;
}

fn worker_cmd(root: &Path, v: &toml::Table, dirs: &[PathBuf], dll: &Path) -> Option<Vec<String>> {
    let graphs = PathBuf::from(expand(v.get("f5_onnx_dir").and_then(|x| x.as_str()).unwrap_or("")));
    if !graphs.join("f5_step.onnx").is_file() || !dll.is_file() {
        log("voice", "F5 worker unavailable (f5_onnx_dir or onnxruntime_dll missing): Kokoro speaks");
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    let _ = root;
    Some(vec![exe.display().to_string(), "--f5-worker".into(), "--dir".into(), graphs.display().to_string(),
              "--ep".into(), v.get("f5_onnx_ep").and_then(|x| x.as_str()).unwrap_or("trt16ln").into(),
              "--ort".into(), dll.display().to_string(),
              "--cuda-dirs".into(), dirs.iter().map(|d| d.display().to_string()).collect::<Vec<_>>().join(";")])
}

pub async fn run(root: PathBuf) -> anyhow::Result<()> {
    let cfg = load_config(&root);
    let empty = toml::Table::new();
    let v = cfg.get("voice").and_then(|x| x.as_table()).unwrap_or(&empty);
    let s = |k: &str| expand(v.get(k).and_then(|x| x.as_str()).unwrap_or(""));
    let venv = root.join("voice").join(".venv").join("Lib").join("site-packages");
    // CUDA DLLs: the voice venv's NVIDIA wheels (cuBLAS, cuDNN, runtime), torch's lib, TensorRT
    let mut dirs: Vec<PathBuf> = ["nvidia/cublas/bin", "nvidia/cudnn/bin", "nvidia/cuda_runtime/bin", "torch/lib"]
        .iter().map(|p| venv.join(p)).filter(|p| p.is_dir()).collect();
    if let Some(list) = v.get("cuda_dll_dirs").and_then(|x| x.as_array()) {
        dirs.extend(list.iter().filter_map(|x| x.as_str()).map(|x| PathBuf::from(expand(x))));
    }
    if !s("tensorrt_dir").is_empty() {
        dirs.push(PathBuf::from(s("tensorrt_dir")));
    }
    let dll = if s("onnxruntime_dll").is_empty() { root.join("bin").join("onnxruntime.dll") } else { PathBuf::from(s("onnxruntime_dll")) };
    let env = crate::f5::ort_env(&dll, &dirs)?; // also puts the CUDA folders on PATH for the delay-loaded DLLs
    let (espeak_dll, espeak_data) = crate::kokoro::espeak_paths(&venv);
    let (rf, rt) = (s("reference"), s("reference_text"));
    let mut f5_on = v.get("f5").and_then(|x| x.as_bool()).unwrap_or(true);
    if f5_on && !(Path::new(&rf).is_file() && Path::new(&rt).is_file()) {
        log("voice", "[voice] f5 is on but reference / reference_text aren't set or found: Kokoro speaks");
        f5_on = false;
    }
    let worker = if f5_on { worker_cmd(&root, v, &dirs, &dll) } else { None };
    if worker.is_none() {
        f5_on = false;
    }
    let vcfg = VoiceCfg {
        f5_on, default_ref: rf, default_ref_text: std::fs::read_to_string(&rt).map(|t| t.trim().to_string()).unwrap_or_default(),
        speed: v.get("speed").and_then(|x| x.as_float()).unwrap_or(0.9), nfe: v.get("nfe").and_then(|x| x.as_integer()).unwrap_or(8) as u32,
        kokoro_dir: (!s("kokoro_dir").is_empty()).then(|| PathBuf::from(s("kokoro_dir"))),
        worker_cmd: worker, f5_ep: v.get("f5_onnx_ep").and_then(|x| x.as_str()).unwrap_or("trt16ln").into(), espeak_dll, espeak_data,
    };
    let mut t = Tts::new(vcfg, env);
    let last_voice = link::local_dir().join("voice_tune.json");
    if let Some(saved) = std::fs::read_to_string(&last_voice).ok().and_then(|x| serde_json::from_str::<Value>(&x).ok()) {
        t.tune(saved["engine"].as_str().unwrap_or("f5"), saved["voice"].as_str().unwrap_or(""),
               saved["speed"].as_f64().unwrap_or(0.9), saved["nfe"].as_u64().unwrap_or(8) as u32);
    }
    let hf = s("hf_home");
    let model = v.get("stt_model").and_then(|x| x.as_str()).unwrap_or("small.en");
    let snap = PathBuf::from(&hf).join("hub").join(format!("models--Systran--faster-whisper-{model}")).join("snapshots")
        .join("d1d751a5f8271d482d14ca55d9e2deeebbae577f"); // voice/chibi_voice/env.py STT_REVISIONS
    let stt = Stt::new(snap, venv.join("faster_whisper/assets/silero_vad_v6.onnx"), env);
    let clips_root = link::local_dir().join("clips");
    let key = t.voice_key();
    let (sender, mut inbox) = link::start();
    let app: App = Arc::new(Shared {
        tts: Arc::new(Mutex::new(t)), stt: Arc::new(Mutex::new(stt)),
        clips: Mutex::new(ClipCache::new(clips_root.clone(), key, clips::all_lines())), clips_root,
        player: Player::default(), recorder: Recorder::default(), link: sender,
        failed_at: Mutex::new(None), lazy: Mutex::new(false), loading: tokio::sync::Mutex::new(None),
        open: Mutex::new(VecDeque::new()), last_voice, f5_idle_s: v.get("f5_idle_s").and_then(|x| x.as_float()).unwrap_or(F5_IDLE_S),
    });
    log("voice", &format!("Rust voice starting (root {})", root.display()));
    if let Err(e) = app.player.open() {
        log("voice", &format!("no audio output; will retry on the first sentence: {e:#}"));
    }
    let mut queue = start_queue(&app);
    {
        let a = app.clone();
        tokio::spawn(async move {
            let s = a.stt.clone();
            if let Err(e) = blocking(move || s.lock().unwrap().load("cuda")).await {
                log("voice", &format!("stt load failed: {e:#}"));
            }
        });
        let _ = ensure_loading(&app).await;
    }
    {
        let a = app.clone(); // the output stream closes after 30 s of silence
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;
                if a.player.close_if_idle() {
                    log("voice", "output stream closed (idle)");
                }
            }
        });
        let a = app.clone(); // F5's worker ends after f5_idle_s without a sentence
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(30)).await;
                let (go, idle) = {
                    let t = a.tts.lock().unwrap();
                    let idle = t.last_used.lock().unwrap().elapsed().as_secs_f64();
                    let has = t.model.lock().unwrap().is_some();
                    (a.f5_idle_s > 0.0 && t.engine == "f5" && has && a.open.lock().unwrap().is_empty() && idle >= a.f5_idle_s, idle)
                };
                if go {
                    log("voice", &format!("F5 unused for {idle:.0} s: ending its worker until she speaks again"));
                    *a.lazy.lock().unwrap() = true;
                    let t = a.tts.clone();
                    blocking(move || t.lock().unwrap().unload_f5()).await;
                }
            }
        });
    }
    while let Some(m) = inbox.recv().await {
        match m["t"].as_str().unwrap_or("") {
            "quit" => {
                log("voice", "quit");
                break;
            }
            "ptt" if m["down"].as_bool().unwrap_or(false) => {
                if let Err(e) = app.recorder.start() {
                    log("voice", &format!("no microphone: {e:#}"));
                }
                let a = app.clone();
                tokio::spawn(async move {
                    let _ = blocking(move || a.player.open()).await; // ready while Saber speaks
                });
                if wanted_back(&app) {
                    let _ = ensure_loading(&app).await;
                }
                if app.stt.try_lock().map(|s| s.lazy_cpu).unwrap_or(false) { // locked: a load is already running
                    let s = app.stt.clone(); // the CPU copy loads while Saber speaks
                    tokio::spawn(async move {
                        if let Err(e) = blocking(move || s.lock().unwrap().ensure()).await {
                            log("voice", &format!("stt load failed: {e:#}"));
                        }
                    });
                }
            }
            "ptt" => {
                if app.recorder.recording() {
                    tokio::spawn(ptt_up(app.clone()));
                }
            }
            "speak" => {
                let item = Item {
                    utt_id: m["utt_id"].as_str().unwrap_or("").into(), text: m["text"].as_str().unwrap_or("").into(),
                    clip: m["clip"].as_str().map(|s| s.to_string()), only_cached: m["only_cached"].as_bool().unwrap_or(false),
                };
                app.open.lock().unwrap().push_back(item.utt_id.clone());
                let _ = queue.tx.send(item);
            }
            "stop" => queue = stop_queue(&app, queue).await,
            "voice_tune" => {
                tokio::spawn(retune(app.clone(), m));
            }
            t @ ("load" | "unload") => {
                let what = m["what"].as_str().unwrap_or("all");
                let (stt, tts) = (what == "stt" || what == "all", what == "tts" || what == "all");
                if t == "load" {
                    if stt {
                        let s = app.stt.clone();
                        tokio::spawn(async move {
                            if let Err(e) = blocking(move || s.lock().unwrap().load("cuda")).await {
                                log("voice", &format!("stt load failed: {e:#}"));
                            }
                        });
                    }
                    if tts {
                        let _ = ensure_loading(&app).await;
                    }
                } else {
                    if stt {
                        let s = app.stt.clone();
                        tokio::spawn(async move {
                            if let Err(e) = blocking(move || s.lock().unwrap().unload()).await {
                                log("voice", &format!("stt unload failed: {e:#}"));
                            }
                        });
                    }
                    if tts && m["reason"] == "memory" {
                        tokio::spawn(relieve(app.clone()));
                    } else if tts {
                        *app.failed_at.lock().unwrap() = None;
                        *app.lazy.lock().unwrap() = false;
                        let t = app.tts.clone();
                        tokio::spawn(async move { blocking(move || t.lock().unwrap().unload()).await });
                    }
                }
            }
            _ => {}
        }
    }
    for t in &queue.tasks {
        t.abort();
    }
    app.player.close();
    let _ = app.recorder.stop();
    let t = app.tts.clone();
    blocking(move || t.lock().unwrap().unload_f5()).await;
    Ok(())
}
