//! Her voice for the Rust voice process (voice/chibi_voice/tts.py Tts): Kokoro in this process (CPU), F5 in a
//! child process (`raphael-voice.exe --f5-worker`, TensorRT) that ends when F5 is dropped, so its CUDA runtime
//! goes with it. Synth and unload run on the voice's TTS thread; an F5 load runs on its own thread (it takes
//! ~10-15 s) and its handle is published only when done, so Kokoro can speak meanwhile; an unload during a
//! load cancels it.

use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::anyhow;
use serde_json::{json, Value};

use super::log;
use crate::f5::text::{calm, speakable};
use crate::kokoro::Kokoro;

pub const MODEL: &str = "F5TTS_v1_Base";
pub const RENDER: &str = "tail1";
pub const KOKORO: &str = "kokoro-v1.0";

/// The F5 worker child and its pipes.
pub struct F5Worker {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl F5Worker {
    fn start(cmd: &[String]) -> anyhow::Result<F5Worker> {
        use std::os::windows::process::CommandExt;
        let mut child = Command::new(&cmd[0]).args(&cmd[1..]).stdin(Stdio::piped()).stdout(Stdio::piped())
            .stderr(Stdio::inherit()).creation_flags(0x0800_0000).spawn()?; // CREATE_NO_WINDOW
        let stdin = child.stdin.take().ok_or_else(|| anyhow!("no stdin"))?;
        let stdout = BufReader::new(child.stdout.take().ok_or_else(|| anyhow!("no stdout"))?);
        log("tts", &format!("f5 worker started (pid {})", child.id()));
        Ok(F5Worker { child, stdin, stdout })
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    fn call(&mut self, cmd: &str, args: Value) -> anyhow::Result<(Value, Vec<u8>)> {
        crate::worker::write_frame(&mut self.stdin, &json!({"cmd": cmd, "args": args}), &[])
            .map_err(|e| anyhow!("f5 worker ended during {cmd}: {e}"))?;
        let head = crate::worker::read_block(&mut self.stdout).map_err(|e| anyhow!("f5 worker ended during {cmd}: {e}"))?;
        let payload = crate::worker::read_block(&mut self.stdout).map_err(|e| anyhow!("f5 worker ended during {cmd}: {e}"))?;
        let reply: Value = serde_json::from_slice(&head)?;
        if reply["status"] != "ok" {
            anyhow::bail!("f5 worker: {}", reply["error"]);
        }
        Ok((reply["value"].clone(), payload))
    }

    fn close(mut self) {
        let _ = crate::worker::write_frame(&mut self.stdin, &json!({"cmd": "quit", "args": []}), &[]);
        let t = Instant::now();
        while t.elapsed().as_secs_f64() < 5.0 {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = self.child.kill();
    }
}

#[derive(Clone)]
pub struct VoiceCfg {
    pub f5_on: bool,
    pub default_ref: String,
    pub default_ref_text: String,
    pub speed: f64,
    pub nfe: u32,
    pub kokoro_dir: Option<PathBuf>,
    pub worker_cmd: Option<Vec<String>>, // raphael-voice.exe --f5-worker ...
    pub f5_ep: String,
    pub espeak_dll: PathBuf,
    pub espeak_data: PathBuf,
}

pub struct Tts {
    pub cfg: VoiceCfg,
    pub engine: String, // "f5" | "kokoro"
    pub kvoice: String,
    pub ref_wav: String,
    pub ref_text: String,
    pub speed: f64,
    pub nfe: u32,
    pub model: Mutex<Option<F5Worker>>,
    pending: Mutex<Option<u64>>, // the load in progress (a token: an unload clears it)
    next_token: Mutex<u64>,
    pub kokoro: Mutex<Option<Kokoro>>,
    pub last_used: Mutex<Instant>,
    pub crashed: Mutex<bool>,
    env: &'static ort::environment::Environment,
}

impl Tts {
    pub fn new(cfg: VoiceCfg, env: &'static ort::environment::Environment) -> Tts {
        let engine = if cfg.f5_on { "f5" } else { "kokoro" }.to_string();
        let speed = if cfg.f5_on { cfg.speed } else { 1.0 };
        Tts {
            engine, kvoice: "bf_emma".into(), ref_wav: cfg.default_ref.clone(), ref_text: cfg.default_ref_text.clone(),
            speed, nfe: cfg.nfe, cfg, model: Mutex::new(None), pending: Mutex::new(None), next_token: Mutex::new(0),
            kokoro: Mutex::new(None), last_used: Mutex::new(Instant::now()), crashed: Mutex::new(false), env,
        }
    }

    /// Tts.tune: switch voice; the caller (re)loads. An F5 choice with F5 off becomes Kokoro.
    pub fn tune(&mut self, engine: &str, voice: &str, speed: f64, nfe: u32) {
        let (mut engine, mut voice, mut speed) = (engine.to_string(), voice.to_string(), speed);
        if engine == "f5" && !self.cfg.f5_on {
            engine = "kokoro".into();
            voice = String::new();
            speed = speed.max(1.0);
        }
        if engine == "kokoro" {
            if !voice.is_empty() {
                self.kvoice = voice;
            }
        } else if !voice.is_empty() && Path::new(&voice).exists() {
            if let Ok(t) = reference_text(Path::new(&voice)) {
                self.ref_text = t;
                self.ref_wav = voice;
            }
        } else if voice.is_empty() {
            self.ref_wav = self.cfg.default_ref.clone();
            self.ref_text = self.cfg.default_ref_text.clone();
        }
        self.engine = engine;
        self.speed = speed.clamp(0.5, 2.0);
        self.nfe = nfe.clamp(4, 64);
        if self.engine == "f5" {
            let args = self.f5_args();
            let refused = self.model.lock().unwrap().as_mut().map(|w| w.call("set", args).is_err()).unwrap_or(false);
            if refused {
                log("tts", "f5 worker did not take the new voice; ending it");
                self.unload_f5();
            }
        }
    }

    fn f5_args(&self) -> Value {
        json!([self.ref_wav, self.ref_text, self.speed, self.nfe])
    }

    /// Identifies the voice for the clip cache (tts.voice_key, with the ONNX engine's suffix).
    pub fn voice_key(&self) -> String {
        if self.engine == "kokoro" {
            return format!("{KOKORO}:{}:{}", self.kvoice, super::clips::fmt_g(self.speed));
        }
        let model = format!("{MODEL}+{RENDER}+onnx-{}", self.cfg.f5_ep);
        super::clips::voice_id(Path::new(&self.ref_wav), &self.ref_text, self.speed, self.nfe, &model).unwrap_or_default()
    }

    pub fn loaded(&self) -> bool {
        if self.engine == "kokoro" { self.kokoro.lock().unwrap().is_some() } else { self.model.lock().unwrap().is_some() }
    }

    pub fn loading(&self) -> bool {
        self.pending.lock().unwrap().is_some()
    }

    fn new_kokoro(&self) -> anyhow::Result<Kokoro> {
        let dir = self.cfg.kokoro_dir.clone().ok_or_else(|| anyhow!("config [voice] kokoro_dir is not set"))?;
        let t = Instant::now();
        let k = Kokoro::open(&dir, self.env, &self.cfg.espeak_dll, &self.cfg.espeak_data)?;
        log("tts", &format!("tts {KOKORO} loaded in {:.1}s", t.elapsed().as_secs_f64()));
        Ok(k)
    }

    /// Load the current engine. F5 is a worker process; the handle is published when it is ready.
    pub fn load(this: &Arc<Mutex<Self>>) -> anyhow::Result<()> {
        let (engine, cmd, args) = {
            let t = this.lock().unwrap();
            (t.engine.clone(), t.cfg.worker_cmd.clone(), t.f5_args())
        };
        if engine == "kokoro" {
            let mut t = this.lock().unwrap();
            if t.model.lock().unwrap().is_some() || t.loading() {
                t.unload_f5();
            }
            if t.kokoro.lock().unwrap().is_none() {
                let k = t.new_kokoro()?;
                *t.kokoro.lock().unwrap() = Some(k);
            }
            return Ok(());
        }
        let token = {
            let t = this.lock().unwrap();
            if t.model.lock().unwrap().is_some() || t.loading() {
                return Ok(()); // loaded, or loading (it takes the newest voice when done)
            }
            let mut n = t.next_token.lock().unwrap();
            *n += 1;
            *t.pending.lock().unwrap() = Some(*n);
            *n
        };
        let t0 = Instant::now();
        let cmd = cmd.ok_or_else(|| anyhow!("no F5 worker (f5_onnx_dir, onnxruntime_dll or the exe missing)"))?;
        let result = (|| -> anyhow::Result<F5Worker> {
            let mut w = F5Worker::start(&cmd)?;
            w.call("set", args.clone())?;
            w.call("load", json!([]))?;
            Ok(w)
        })();
        let t = this.lock().unwrap();
        let current = *t.pending.lock().unwrap() == Some(token);
        match result {
            Ok(mut w) if current => {
                let now = t.f5_args();
                if now != args {
                    let _ = w.call("set", now); // a voice switch arrived while it loaded
                }
                log("tts", &format!("tts {MODEL} loaded in {:.1}s (worker pid {})", t0.elapsed().as_secs_f64(), w.pid()));
                *t.model.lock().unwrap() = Some(w);
                *t.pending.lock().unwrap() = None;
                *t.last_used.lock().unwrap() = Instant::now();
                *t.crashed.lock().unwrap() = false;
                *t.kokoro.lock().unwrap() = None; // back to her own voice: Kokoro's ~0.3 GB goes
                Ok(())
            }
            Ok(w) => {
                w.close();
                anyhow::bail!("F5 load cancelled")
            }
            Err(e) => {
                if current {
                    *t.pending.lock().unwrap() = None;
                    Err(e)
                } else {
                    anyhow::bail!("F5 load cancelled")
                }
            }
        }
    }

    pub fn unload_f5(&self) {
        let cancelled = self.pending.lock().unwrap().take().is_some();
        if cancelled {
            log("tts", &format!("tts {MODEL} load cancelled"));
        }
        if let Some(w) = self.model.lock().unwrap().take() {
            w.close();
            log("tts", &format!("tts {MODEL} unloaded (worker ended)"));
        }
    }

    pub fn unload(&self) {
        self.unload_f5();
        if self.kokoro.lock().unwrap().take().is_some() {
            log("tts", &format!("tts {KOKORO} unloaded"));
        }
    }

    pub fn can_fallback(&self) -> bool {
        self.engine == "f5" && self.cfg.kokoro_dir.as_ref().map(|d| d.join("kokoro-v1.0.onnx").exists()).unwrap_or(false)
    }

    /// One sentence in Kokoro while F5 is away.
    pub fn synth_fallback(&self, text: &str) -> anyhow::Result<(Vec<f32>, u32)> {
        let mut g = self.kokoro.lock().unwrap();
        if g.is_none() {
            *g = Some(self.new_kokoro()?);
        }
        let k = g.as_mut().unwrap();
        Ok((k.create(&calm(&speakable(text)), &self.kvoice, 1.0)?, 24000))
    }

    /// One sentence in the current voice. Err(Unloaded) when that engine is not loaded.
    pub fn synth(&self, text: &str) -> Result<(Vec<f32>, u32), SynthError> {
        if self.engine == "kokoro" {
            let mut g = self.kokoro.lock().unwrap();
            let k = g.as_mut().ok_or(SynthError::Unloaded)?;
            let speed = self.speed as f32;
            return k.create(&calm(&speakable(text)), &self.kvoice, speed).map(|a| (a, 24000)).map_err(SynthError::Other);
        }
        let mut g = self.model.lock().unwrap();
        let w = g.as_mut().ok_or(SynthError::Unloaded)?;
        match w.call("synth", json!([calm(&speakable(text))])) {
            Ok((v, bytes)) => {
                *self.last_used.lock().unwrap() = Instant::now();
                let sr = v["sr"].as_u64().unwrap_or(24000) as u32;
                Ok((bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect(), sr))
            }
            Err(e) if !e.to_string().starts_with("f5 worker:") => {
                // the worker process ended: a crash, not a refused sentence
                log("tts", &format!("{e}"));
                if let Some(w) = g.take() {
                    w.close();
                }
                *self.crashed.lock().unwrap() = true;
                Err(SynthError::Unloaded)
            }
            Err(e) => Err(SynthError::Other(e)),
        }
    }
}

#[derive(Debug)]
pub enum SynthError {
    Unloaded,
    Other(anyhow::Error),
}

impl std::fmt::Display for SynthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SynthError::Unloaded => write!(f, "tts is unloaded"),
            SynthError::Other(e) => write!(f, "{e:#}"),
        }
    }
}

/// tts.reference_text: the transcript beside a reference clip (same stem, or the stem without its last `_x`).
pub fn reference_text(wav: &Path) -> anyhow::Result<String> {
    let stem = wav.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
    let cands = [wav.with_extension("txt"), wav.with_file_name(format!("{}.txt", stem.rsplit_once('_').map(|(a, _)| a).unwrap_or(stem)))];
    for c in cands {
        if let Ok(t) = std::fs::read_to_string(&c) {
            return Ok(t.trim().to_string());
        }
    }
    anyhow::bail!("no transcript .txt beside {}", wav.display())
}
