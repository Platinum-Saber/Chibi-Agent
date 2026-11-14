//! `raphael-voice.exe --f5-worker --dir <graphs> --ep trt16ln --ort <onnxruntime.dll> --cuda-dirs a;b`:
//! F5 for the Python voice process (voice/chibi_voice/f5_worker.py F5Worker), the same protocol as
//! its PyTorch worker. Frames both ways: u32 LE length + JSON header, u32 LE length + raw bytes.
//! Requests {"cmd", "args"}; replies {"status": "ok", "value"} or {"status": "err", "error"}.
//! Commands: set [ref, ref_text, speed, nfe], load, synth [text] (payload: f32 LE at 24 kHz), ping,
//! stats, quit. Ends when stdin closes. stdout is the protocol; log lines go to stderr (voice.log).

use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Instant;

use serde_json::{json, Value};

use crate::f5::{self, Ep, Reference, F5};

fn log(msg: &str) {
    eprintln!("{} INFO raphael-voice[f5 worker]: {msg}", chrono_now());
}

fn chrono_now() -> String {
    // seconds since the epoch is enough beside voice.log's own timestamps
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("t={}.{:03}", t.as_secs(), t.subsec_millis())
}

pub fn read_block(r: &mut impl Read) -> std::io::Result<Vec<u8>> {
    let mut n = [0u8; 4];
    r.read_exact(&mut n)?;
    let mut buf = vec![0u8; u32::from_le_bytes(n) as usize];
    r.read_exact(&mut buf)?;
    Ok(buf)
}

pub fn write_frame(w: &mut impl Write, header: &Value, payload: &[u8]) -> std::io::Result<()> {
    let h = serde_json::to_vec(header)?;
    w.write_all(&(h.len() as u32).to_le_bytes())?;
    w.write_all(&h)?;
    w.write_all(&(payload.len() as u32).to_le_bytes())?;
    w.write_all(payload)?;
    w.flush()
}

struct State {
    dir: PathBuf,
    ep: Ep,
    dll: PathBuf,
    dirs: Vec<PathBuf>,
    voice: Option<(String, String, f32, usize)>, // ref, ref_text, speed, nfe
    f5: Option<F5>,
    reference: Option<((String, String), Reference)>,
}

impl State {
    fn reference(&mut self) -> anyhow::Result<()> {
        let (rf, rt, speed, nfe) = self.voice.clone().ok_or_else(|| anyhow::anyhow!("load before set"))?;
        let f = self.f5.as_mut().ok_or_else(|| anyhow::anyhow!("not loaded"))?;
        f.speed = speed;
        f.nfe = nfe;
        let key = (rf.clone(), rt.clone());
        if self.reference.as_ref().map(|(k, _)| k != &key).unwrap_or(true) {
            let t = Instant::now();
            let r = f.reference(std::path::Path::new(&rf), &rt)?;
            log(&format!("reference prepared in {:.2}s", t.elapsed().as_secs_f64()));
            self.reference = Some((key, r));
        }
        Ok(())
    }

    fn handle(&mut self, cmd: &str, args: &[Value]) -> anyhow::Result<(Value, Vec<u8>)> {
        match cmd {
            "set" => {
                let s = |i: usize| args.get(i).and_then(|v| v.as_str()).unwrap_or_default().to_string();
                let speed = args.get(2).and_then(|v| v.as_f64()).unwrap_or(0.9) as f32;
                let nfe = args.get(3).and_then(|v| v.as_u64()).unwrap_or(8) as usize;
                self.voice = Some((s(0), s(1), speed, nfe));
                if self.f5.is_some() {
                    self.reference()?;
                }
                Ok((Value::Null, vec![]))
            }
            "load" => {
                if self.f5.is_none() {
                    let t = Instant::now();
                    self.f5 = Some(F5::open(&self.dir, self.ep, &self.dll, &self.dirs)?);
                    self.reference()?;
                    let (f, (_, r)) = (self.f5.as_mut().unwrap(), self.reference.as_ref().unwrap());
                    f.synth_text(r, "Warming up.", Some(1))?; // builds the CUDA kernels / loads the engines
                    log(&format!("F5 ({:?}) loaded in {:.1}s", self.ep, t.elapsed().as_secs_f64()));
                }
                Ok((Value::Null, vec![]))
            }
            "synth" => {
                let text = args.first().and_then(|v| v.as_str()).unwrap_or_default();
                self.reference()?;
                let t = Instant::now();
                let (f, (_, r)) = (self.f5.as_mut().unwrap(), self.reference.as_ref().unwrap());
                let (wav, _) = f.synth_text(r, text, None)?;
                let bytes: Vec<u8> = wav.iter().flat_map(|s| s.to_le_bytes()).collect();
                Ok((json!({"sr": f5::audio::SR, "secs": t.elapsed().as_secs_f64()}), bytes))
            }
            "ping" | "stats" => Ok((json!({"pid": std::process::id(), "private_mb": crate::private_mb()}), vec![])),
            other => anyhow::bail!("unknown command {other:?}"),
        }
    }
}

pub fn serve(dir: PathBuf, ep: Ep, dll: PathBuf, dirs: Vec<PathBuf>) -> anyhow::Result<()> {
    let (mut inp, mut out) = (std::io::stdin().lock(), std::io::stdout().lock());
    let mut st = State { dir, ep, dll, dirs, voice: None, f5: None, reference: None };
    log(&format!("started (pid {}, {:?})", std::process::id(), ep));
    loop {
        let Ok(head) = read_block(&mut inp) else { return Ok(()) }; // the voice process went
        let Ok(_payload) = read_block(&mut inp) else { return Ok(()) };
        let req: Value = serde_json::from_slice(&head).unwrap_or(json!({}));
        let cmd = req["cmd"].as_str().unwrap_or_default().to_string();
        if cmd == "quit" {
            write_frame(&mut out, &json!({"status": "ok", "value": null}), &[])?;
            return Ok(());
        }
        let args = req["args"].as_array().cloned().unwrap_or_default();
        match st.handle(&cmd, &args) {
            Ok((value, bytes)) => write_frame(&mut out, &json!({"status": "ok", "value": value}), &bytes)?,
            Err(e) => {
                log(&format!("{cmd} failed: {e:#}"));
                write_frame(&mut out, &json!({"status": "err", "error": format!("{e:#}")}), &[])?;
            }
        }
    }
}
