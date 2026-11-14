//! F5-TTS through ONNX Runtime: the graphs from tools/export_f5_onnx.py (f5_text, f5_step, vocos) and
//! everything around them in Rust, as voice/chibi_voice/tts.py F5Engine + f5_tts's inference ran it:
//! reference prep, mel, text ids, duration (F5's estimate and the short-line fix_duration room), the Euler
//! loop over the sway schedule with CFG, Vocos, the inverse STFT, trim_tail.

pub mod audio;
pub mod text;

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{anyhow, Context};
use ort::session::Session;
use ort::value::Tensor;
use rand::SeedableRng;
use rand_distr::{Distribution, StandardNormal};

use audio::{Dsp, Pcm, HOP, N_MELS, SR};

pub const TARGET_RMS: f32 = 0.1;
pub const SHORT_S: f64 = 2.5;
pub const TAIL_S: f64 = 0.5;
pub const TAIL_KEEP_S: f64 = 0.12;
pub const CFG: f32 = 2.0;
pub const SWAY: f32 = -1.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ep {
    Cpu,
    Cuda,
    TensorRt { fp16: bool, ln32: bool }, // ln32: TensorRT keeps layer norms in fp32
}

impl std::str::FromStr for Ep {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> anyhow::Result<Ep> {
        Ok(match s {
            "cpu" => Ep::Cpu,
            "cuda" => Ep::Cuda,
            "trt" => Ep::TensorRt { fp16: false, ln32: false },
            "trt16" => Ep::TensorRt { fp16: true, ln32: false },
            "trt16ln" => Ep::TensorRt { fp16: true, ln32: true },
            _ => anyhow::bail!("ep: cpu | cuda | trt | trt16 | trt16ln"),
        })
    }
}

static ENV: std::sync::OnceLock<Result<ort::environment::Environment, String>> = std::sync::OnceLock::new();

/// One ONNX Runtime per process. `dll_dirs` go on PATH first so the CUDA EP finds cuBLAS, cuDNN, cuFFT.
pub fn ort_env(dll: &Path, dll_dirs: &[PathBuf]) -> anyhow::Result<&'static ort::environment::Environment> {
    ENV.get_or_init(|| {
        let mut path: Vec<PathBuf> = dll_dirs.to_vec();
        if let Some(d) = dll.parent() {
            path.insert(0, d.to_path_buf());
        }
        if let Some(old) = std::env::var_os("PATH") {
            path.extend(std::env::split_paths(&old));
        }
        if let Ok(p) = std::env::join_paths(path) {
            std::env::set_var("PATH", p);
        }
        ort::init_from(dll).map_err(|e| format!("{e}"))?.with_name("raphael-voice").build().map_err(|e| format!("{e}"))
    }).as_ref().map_err(|e| anyhow!("ONNX Runtime from {}: {e}", dll.display()))
}

pub fn session(env: &ort::environment::Environment, path: &Path, ep: Ep, cache: &Path) -> anyhow::Result<Session> {
    let mut b = Session::builder(env)?;
    b = match ep {
        Ep::Cpu => b,
        Ep::Cuda => b.with_execution_providers([ort::ep::CUDA::default().build().error_on_failure()]).map_err(|e| anyhow!("{e}"))?,
        Ep::TensorRt { fp16, ln32 } => {
            // engine cache names hash the graph, not these options: one folder per variant
            let cache = cache.with_file_name(format!("trt-cache{}", if ln32 { "-ln32" } else { "" }));
            std::fs::create_dir_all(&cache).ok();
            let c = cache.display().to_string();
            // one engine for every length: frames 64..4096 (F5's cap), tuned for ~1200 (a sentence)
            let prof = |n: usize| -> String {
                match path.file_stem().and_then(|s| s.to_str()) {
                    Some("f5_text") => format!("ids:1x{n}"),
                    Some("f5_step") => format!("x:1x{n}x100,cond:1x{n}x100,text_cond:1x{n}x512,text_uncond:1x{n}x512"),
                    _ => format!("mel:1x100x{n}"),
                }
            };
            b.with_execution_providers([
                ort::ep::TensorRT::default().with_fp16(fp16).with_layer_norm_fp32_fallback(ln32).with_engine_cache(true).with_engine_cache_path(&c)
                    .with_timing_cache(true).with_timing_cache_path(&c)
                    .with_profile_min_shapes(prof(64)).with_profile_opt_shapes(prof(1200)).with_profile_max_shapes(prof(4096))
                    .build().error_on_failure(),
                ort::ep::CUDA::default().build().error_on_failure(),
            ]).map_err(|e| anyhow!("{e}"))?
        }
    };
    b.commit_from_file(path).with_context(|| format!("loading {}", path.display()))
}

/// A reference clip as F5 conditions on it.
pub struct Reference {
    pub mel: Vec<[f32; N_MELS]>, // cond frames (len / hop + 1)
    pub ref_len: usize,          // len / hop: the duration base and the trim before Vocos
    pub rms: f32,                // before normalising
    pub ref_text: String,        // as infer_batch_process uses it (". " plus F5's extra space)
    pub fix_text: String,        // as preprocess returns it (F5Engine._fix_duration's)
    pub processed_s: f64,        // the prepared clip's length (sf.info(ref).duration)
}

pub struct Timing {
    pub text_ms: f64,
    pub steps_ms: f64,
    pub vocos_ms: f64,
    pub frames: usize,
}

pub struct F5 {
    text: Session,
    step: Session,
    voc: Session,
    pub vocab: text::Vocab,
    dsp: Dsp,
    pub nfe: usize,
    pub speed: f32,
    pub ep: Ep,
}

impl F5 {
    pub fn open(dir: &Path, ep: Ep, dll: &Path, dll_dirs: &[PathBuf]) -> anyhow::Result<F5> {
        let env = ort_env(dll, dll_dirs)?;
        let cache = dir.join("trt-cache");
        let vocab = text::Vocab::parse(&std::fs::read_to_string(dir.join("vocab.txt"))?);
        // Vocos stays on CUDA under TensorRT (its STFT-domain layers gain little and build slowly)
        let voc_ep = if matches!(ep, Ep::TensorRt { .. }) { Ep::Cuda } else { ep };
        Ok(F5 {
            text: session(env, &dir.join("f5_text.onnx"), ep, &cache)?,
            step: session(env, &dir.join("f5_step.onnx"), ep, &cache)?,
            voc: session(env, &dir.join("vocos.onnx"), voc_ep, &cache)?,
            vocab, dsp: Dsp::default(), nfe: 8, speed: 0.9, ep,
        })
    }

    /// preprocess_ref_audio_text + infer_batch_process's reference half.
    pub fn reference(&self, wav: &Path, transcript: &str) -> anyhow::Result<Reference> {
        let pcm = Pcm::read_wav(wav)?;
        let prepared = audio::prepare_reference(&pcm);
        let processed_s = prepared.s.len() as f64 / prepared.rate as f64;
        let mut x = prepared.to_f32();
        // summed in f64: a running f32 sum over 378k samples drifts (torch sums pairwise)
        let rms = (x.iter().map(|&v| v as f64 * v as f64).sum::<f64>() / x.len().max(1) as f64).sqrt() as f32;
        if rms < TARGET_RMS {
            x.iter_mut().for_each(|v| *v *= TARGET_RMS / rms);
        }
        let x = audio::resample(&x, prepared.rate, SR);
        let mut fix_text = transcript.trim().to_string();
        if !fix_text.ends_with(". ") && !fix_text.ends_with('。') {
            fix_text.push_str(if fix_text.ends_with('.') { " " } else { ". " });
        }
        let mut ref_text = fix_text.clone();
        if ref_text.chars().last().map(|c| c.len_utf8() == 1).unwrap_or(false) {
            ref_text.push(' ');
        }
        Ok(Reference { mel: self.dsp.log_mel(&x), ref_len: x.len() / HOP, rms, ref_text, fix_text, processed_s })
    }

    /// F5Engine._fix_duration: total seconds with room for a short line's last sound, or None.
    pub fn fix_duration(&self, r: &Reference, text: &str) -> Option<f64> {
        let n = text.len();
        if n < 10 {
            return None;
        }
        let est = r.processed_s / r.fix_text.len() as f64 * n as f64 / self.speed as f64;
        if est < SHORT_S { Some(r.processed_s + est + TAIL_S) } else { None }
    }

    /// Text ids padded to the frame count, and that count (infer_batch_process + CFM.sample).
    pub fn plan(&self, r: &Reference, line: &str) -> (String, Vec<i64>, usize, Option<f64>) {
        self.plan_text(r, &text::calm(&text::speakable(line)))
    }

    /// `plan` for text already through speakable and calm (the Python voice does that before sending).
    pub fn plan_text(&self, r: &Reference, text: &str) -> (String, Vec<i64>, usize, Option<f64>) {
        let text = text.to_string();
        let fix = self.fix_duration(r, &text);
        let local_speed = if text.len() < 10 { 0.3 } else { self.speed as f64 };
        let chars = text::chars(&format!("{}{}", r.ref_text, text));
        let ids = self.vocab.ids(&chars);
        let mut dur = match fix {
            Some(f) => (f * SR as f64 / HOP as f64) as usize,
            None => r.ref_len + (r.ref_len as f64 / r.ref_text.len() as f64 * text.len() as f64 / local_speed) as usize,
        };
        dur = dur.max(ids.len().max(r.mel.len()) + 1).min(4096);
        let mut padded = vec![-1i64; dur];
        for (p, id) in padded.iter_mut().zip(&ids) {
            *p = *id;
        }
        (text, padded, dur, fix)
    }

    pub fn schedule(&self) -> Vec<f32> {
        (0..=self.nfe).map(|k| {
            let t = k as f32 / self.nfe as f32;
            t + SWAY * ((std::f32::consts::PI / 2.0 * t).cos() - 1.0 + t)
        }).collect()
    }

    /// The flow: ids [n] (-1 padded), noise y0 [n*100] -> mel [n*100] with the reference frames restored.
    pub fn sample(&mut self, r: &Reference, ids: &[i64], y0: Vec<f32>, tm: &mut Timing) -> anyhow::Result<Vec<f32>> {
        let n = ids.len();
        let cf = r.mel.len().min(n);
        let mut cond = vec![0f32; n * N_MELS];
        for (i, row) in r.mel.iter().take(cf).enumerate() {
            cond[i * N_MELS..(i + 1) * N_MELS].copy_from_slice(row);
        }
        let t0 = Instant::now();
        let out = self.text.run(ort::inputs!["ids" => Tensor::from_array((vec![1i64, n as i64], ids.to_vec()))?])?;
        let (_, tc) = out["text_cond"].try_extract_tensor::<f32>()?;
        let (_, tu) = out["text_uncond"].try_extract_tensor::<f32>()?;
        let (tc, tu) = (tc.to_vec(), tu.to_vec());
        drop(out);
        tm.text_ms = t0.elapsed().as_secs_f64() * 1e3;
        let sched = self.schedule();
        let t1 = Instant::now();
        let shape3 = |d: usize| vec![1i64, n as i64, d as i64];
        let text_c = Tensor::from_array((shape3(512), tc))?;
        let text_u = Tensor::from_array((shape3(512), tu))?;
        let cond_t = Tensor::from_array((shape3(N_MELS), cond.clone()))?;
        let cfg_t = Tensor::from_array((vec![1i64], vec![CFG]))?;
        let mut y = y0;
        for k in 0..self.nfe {
            let x = Tensor::from_array((shape3(N_MELS), y.clone()))?;
            let t = Tensor::from_array((vec![1i64], vec![sched[k]]))?;
            let out = self.step.run(ort::inputs![
                "x" => x, "cond" => &cond_t, "text_cond" => &text_c, "text_uncond" => &text_u, "t" => t, "cfg" => &cfg_t])?;
            let (_, v) = out["v"].try_extract_tensor::<f32>()?;
            let dt = sched[k + 1] - sched[k];
            y.iter_mut().zip(v).for_each(|(a, b)| *a += dt * b);
        }
        tm.steps_ms = t1.elapsed().as_secs_f64() * 1e3;
        y[..cf * N_MELS].copy_from_slice(&cond[..cf * N_MELS]);
        tm.frames = n;
        Ok(y)
    }

    /// Generated frames (after ref_len) through Vocos and the inverse STFT; volume back if the ref was quiet.
    pub fn vocode(&mut self, r: &Reference, mel: &[f32], tm: &mut Timing) -> anyhow::Result<Vec<f32>> {
        let n = mel.len() / N_MELS;
        let t = n - r.ref_len;
        let mut m = vec![0f32; N_MELS * t]; // [1, 100, T]
        for f in 0..t {
            for c in 0..N_MELS {
                m[c * t + f] = mel[(r.ref_len + f) * N_MELS + c];
            }
        }
        let t0 = Instant::now();
        let out = self.voc.run(ort::inputs!["mel" => Tensor::from_array((vec![1i64, N_MELS as i64, t as i64], m))?])?;
        let (_, re) = out["real"].try_extract_tensor::<f32>()?;
        let (_, im) = out["imag"].try_extract_tensor::<f32>()?;
        let mut wav = self.dsp.istft(re, im, t);
        tm.vocos_ms = t0.elapsed().as_secs_f64() * 1e3;
        if r.rms < TARGET_RMS {
            wav.iter_mut().for_each(|v| *v *= r.rms / TARGET_RMS);
        }
        Ok(wav)
    }

    /// One sentence: 24 kHz samples.
    pub fn synth(&mut self, r: &Reference, line: &str, seed: Option<u64>) -> anyhow::Result<(Vec<f32>, Timing)> {
        self.synth_text(r, &text::calm(&text::speakable(line)), seed)
    }

    /// `synth` for text already through speakable and calm.
    pub fn synth_text(&mut self, r: &Reference, text: &str, seed: Option<u64>) -> anyhow::Result<(Vec<f32>, Timing)> {
        let (_, ids, n, fix) = self.plan_text(r, text);
        let mut rng = match seed { Some(s) => rand::rngs::StdRng::seed_from_u64(s), None => rand::rngs::StdRng::from_entropy() };
        let y0: Vec<f32> = (0..n * N_MELS).map(|_| StandardNormal.sample(&mut rng)).collect();
        let mut tm = Timing { text_ms: 0.0, steps_ms: 0.0, vocos_ms: 0.0, frames: 0 };
        let mel = self.sample(r, &ids, y0, &mut tm)?;
        let wav = self.vocode(r, &mel, &mut tm)?;
        Ok((if fix.is_some() { trim_tail(&wav, SR) } else { wav }, tm))
    }
}

/// tts.trim_tail: drop trailing silence below -45 dB of the peak, keeping TAIL_KEEP_S.
pub fn trim_tail(wav: &[f32], sr: u32) -> Vec<f32> {
    let hop = ((sr as f64 * 0.01) as usize).max(1);
    if wav.len() < hop {
        return wav.to_vec();
    }
    let peak = wav.iter().fold(0f32, |m, v| m.max(v.abs()));
    let floor = peak * 10f32.powf(-45.0 / 20.0);
    let frames = wav.len() / hop;
    let loud = (0..frames).rev().find(|&f| {
        let s = &wav[f * hop..(f + 1) * hop];
        (s.iter().map(|v| v * v).sum::<f32>() / hop as f32).sqrt() > floor
    });
    match loud {
        None => wav.to_vec(),
        Some(f) => wav[..wav.len().min((f + 1) * hop + (sr as f64 * TAIL_KEEP_S) as usize)].to_vec(),
    }
}
