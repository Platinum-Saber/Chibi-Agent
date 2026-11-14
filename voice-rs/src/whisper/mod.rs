//! Speech to text, two engines compared on the same test set (plan step 4d):
//! - `onnx`: Whisper small.en exported by onnx-community (fp16 encoder, decoder, decoder-with-past) on
//!   ONNX Runtime, greedy decoding here;
//! - CTranslate2 through ct2rs (the engine faster-whisper uses), when built with the `ct2` feature.
//! Shared: faster-whisper's log-mel features (feature_extractor.py) and its prompt with hotwords.

#[cfg(feature = "ct2")]
pub mod ct2;
pub mod vad;

use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use anyhow::anyhow;
use ort::session::Session;
use ort::value::Tensor;
use realfft::{RealFftPlanner, RealToComplex};

use crate::f5::{self, Ep};

pub const SR: usize = 16000;
const N_FFT: usize = 400;
const HOP: usize = 160;
const N_MELS: usize = 80;
pub const FRAMES: usize = 3000;
pub const HOTWORDS: &str = "Raphael, Saber, status report"; // voice/chibi_voice/stt.py

/// faster_whisper.FeatureExtractor: [80 * 3000] log-mel, row-major (mel, frame).
pub struct Features {
    fft: Arc<dyn RealToComplex<f32>>,
    window: Vec<f32>,
    filters: Vec<f32>, // [80 * 201]
}

impl Default for Features {
    fn default() -> Self {
        let window: Vec<f32> = (0..N_FFT).map(|n| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * n as f64 / N_FFT as f64).cos()) as f32).collect();
        Features { fft: RealFftPlanner::<f32>::new().plan_fft_forward(N_FFT), window, filters: mel_filters() }
    }
}

/// get_mel_filters(16000, 400, 80): Slaney mel scale and normalisation.
fn mel_filters() -> Vec<f32> {
    let bins = N_FFT / 2 + 1;
    let fft_freqs: Vec<f64> = (0..bins).map(|i| i as f64 * SR as f64 / N_FFT as f64).collect();
    let (max_mel, f_sp, min_log_hz) = (45.245640471924965f64, 200.0 / 3.0, 1000.0f64);
    let min_log_mel = min_log_hz / f_sp;
    let logstep = 6.4f64.ln() / 27.0;
    let freqs: Vec<f64> = (0..N_MELS + 2).map(|i| {
        let m = max_mel * i as f64 / (N_MELS + 1) as f64;
        if m >= min_log_mel { min_log_hz * (logstep * (m - min_log_mel)).exp() } else { f_sp * m }
    }).collect();
    let mut w = vec![0f32; N_MELS * bins];
    for m in 0..N_MELS {
        let enorm = 2.0 / (freqs[m + 2] - freqs[m]);
        for (b, &f) in fft_freqs.iter().enumerate() {
            let lower = -(freqs[m] - f) / (freqs[m + 1] - freqs[m]);
            let upper = (freqs[m + 2] - f) / (freqs[m + 2] - freqs[m + 1]);
            w[m * bins + b] = (lower.min(upper).max(0.0) * enorm) as f32;
        }
    }
    w
}

impl Features {
    pub fn compute(&self, audio: &[f32]) -> Vec<f32> {
        let mut x = audio.to_vec();
        x.extend(std::iter::repeat(0.0).take(HOP)); // padding=160
        let n = x.len();
        let pad = N_FFT / 2;
        let at = |i: isize| -> f32 {
            let mut j = i - pad as isize;
            if j < 0 { j = -j; }
            if j >= n as isize { j = 2 * (n as isize - 1) - j; }
            x[j as usize]
        };
        let frames = 1 + (n + 2 * pad - N_FFT) / HOP;
        let used = frames - 1; // stft[..., :-1]
        let bins = N_FFT / 2 + 1;
        let mut buf = self.fft.make_input_vec();
        let mut spec = self.fft.make_output_vec();
        let mut mel = vec![0f32; N_MELS * used];
        for f in 0..used {
            for k in 0..N_FFT {
                buf[k] = at((f * HOP + k) as isize) * self.window[k];
            }
            self.fft.process(&mut buf, &mut spec).expect("fft");
            let mag: Vec<f32> = spec.iter().map(|c| c.norm_sqr()).collect();
            for m in 0..N_MELS {
                let row = &self.filters[m * bins..(m + 1) * bins];
                mel[m * used + f] = row.iter().zip(&mag).map(|(a, b)| a * b).sum();
            }
        }
        mel.iter_mut().for_each(|v| *v = v.max(1e-10).log10());
        let top = mel.iter().cloned().fold(f32::MIN, f32::max);
        // pad_or_trim to 3000 frames with zeros, as faster-whisper does to the normalised features
        let mut out = vec![0f32; N_MELS * FRAMES];
        for m in 0..N_MELS {
            for f in 0..used.min(FRAMES) {
                out[m * FRAMES + f] = (mel[m * used + f].max(top - 8.0) + 4.0) / 4.0;
            }
        }
        out
    }
}

pub struct Timing {
    pub features_ms: f64,
    pub encoder_ms: f64,
    pub decoder_ms: f64,
    pub tokens: usize,
}

pub struct WhisperOnnx {
    enc: Session,
    dec: Session,
    dec_past: Session,
    tok: tokenizers::Tokenizer,
    feats: Features,
    suppress: Vec<usize>,
    eot: i64,
    sot: i64,
    sot_prev: i64,
    no_ts: i64,
    ts_begin: usize,
    on_gpu: bool,
}

impl WhisperOnnx {
    pub fn open(dir: &Path, ep: Ep, dll: &Path, dll_dirs: &[std::path::PathBuf], lean: bool) -> anyhow::Result<WhisperOnnx> {
        let env = f5::ort_env(dll, dll_dirs)?;
        let cache = dir.join("trt-cache");
        let tok = tokenizers::Tokenizer::from_file(dir.join("tokenizer.json")).map_err(|e| anyhow!("tokenizer.json: {e}"))?;
        let id = |s: &str| tok.token_to_id(s).map(|i| i as i64).ok_or_else(|| anyhow!("no token {s}"));
        let gen: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("generation_config.json"))?)?;
        // faster-whisper's suppress_tokens=[-1]: the non-speech tokens (generation_config's list) and the specials
        let mut suppress: Vec<usize> = gen["suppress_tokens"].as_array().into_iter().flatten().filter_map(|v| v.as_u64()).map(|v| v as usize).collect();
        for s in ["<|transcribe|>", "<|translate|>", "<|startoftranscript|>", "<|startofprev|>", "<|startoflm|>", "<|nocaptions|>"] {
            suppress.push(id(s)? as usize);
        }
        let open = |f: &str| -> anyhow::Result<Session> {
            let path = dir.join("onnx").join(f);
            if !lean || ep == Ep::Cpu {
                return f5::session(env, &path, ep, &cache);
            }
            // lean: the CUDA arena grows by what is asked, no memory-pattern planning, no CPU arena
            Ok(Session::builder(env)?
                .with_memory_pattern(false).map_err(|e| anyhow!("{e}"))?
                .with_execution_providers([
                    ort::ep::CUDA::default().with_arena_extend_strategy(ort::ep::ArenaExtendStrategy::SameAsRequested).build().error_on_failure(),
                    ort::ep::CPU::default().with_arena_allocator(false).build(),
                ]).map_err(|e| anyhow!("{e}"))?
                .commit_from_file(&path)?)
        };
        Ok(WhisperOnnx {
            enc: open("encoder_model_fp16.onnx")?,
            dec: open("decoder_model_fp16.onnx")?,
            dec_past: open("decoder_with_past_model_fp16.onnx")?,
            eot: id("<|endoftext|>")?, sot: id("<|startoftranscript|>")?, sot_prev: id("<|startofprev|>")?,
            no_ts: id("<|notimestamps|>")?, ts_begin: id("<|0.00|>")? as usize,
            tok, feats: Features::default(), suppress, on_gpu: ep != Ep::Cpu,
        })
    }

    fn pick(&self, logits: &[f32], first: bool) -> i64 {
        let mut l = logits.to_vec();
        for &s in &self.suppress {
            if s < l.len() { l[s] = f32::NEG_INFINITY; }
        }
        for t in self.ts_begin..l.len() {
            l[t] = f32::NEG_INFINITY; // no timestamps
        }
        if first {
            l[220] = f32::NEG_INFINITY; // begin_suppress_tokens: blank and end
            l[self.eot as usize] = f32::NEG_INFINITY;
        }
        l.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i as i64).unwrap_or(self.eot)
    }

    /// 16 kHz mono -> text (greedy, hotwords prompt, no timestamps). The encoder output and the key/value
    /// cache stay on the device between steps (I/O binding); only the logits come back to the host.
    pub fn transcribe(&mut self, audio: &[f32], hotwords: &str) -> anyhow::Result<(String, Timing)> {
        use std::collections::HashMap;
        use ort::memory::{AllocationDevice, AllocatorType, MemoryInfo, MemoryType};
        let mut tm = Timing { features_ms: 0.0, encoder_ms: 0.0, decoder_ms: 0.0, tokens: 0 };
        let dev = if self.on_gpu { MemoryInfo::new(AllocationDevice::CUDA, 0, AllocatorType::Device, MemoryType::Default)? }
                  else { MemoryInfo::new(AllocationDevice::CPU, 0, AllocatorType::Device, MemoryType::CPUOutput)? };
        let host = MemoryInfo::new(AllocationDevice::CPU, 0, AllocatorType::Device, MemoryType::CPUOutput)?; // logits, read here
        let t = Instant::now();
        let feats = self.feats.compute(audio);
        tm.features_ms = t.elapsed().as_secs_f64() * 1e3;

        let t = Instant::now();
        let mut b = self.enc.create_binding()?;
        b.bind_input("input_features", &Tensor::from_array((vec![1i64, N_MELS as i64, FRAMES as i64], feats))?)?;
        b.bind_output_to_device("last_hidden_state", &dev)?;
        let hidden = self.enc.run_binding(&b)?.remove("last_hidden_state").ok_or_else(|| anyhow!("no encoder output"))?;
        tm.encoder_ms = t.elapsed().as_secs_f64() * 1e3;

        let t = Instant::now();
        let hot = self.tok.encode(format!(" {}", hotwords.trim()), false).map_err(|e| anyhow!("{e}"))?;
        let mut prompt = vec![self.sot_prev];
        prompt.extend(hot.get_ids().iter().map(|&i| i as i64));
        prompt.extend([self.sot, self.no_ts]);
        let plen = prompt.len() as i64;
        let names: Vec<String> = self.dec.outputs().iter().map(|o| o.name().to_string()).collect();
        let mut b = self.dec.create_binding()?;
        b.bind_input("input_ids", &Tensor::from_array((vec![1i64, plen], prompt))?)?;
        b.bind_input("encoder_hidden_states", &hidden)?;
        for n in &names {
            b.bind_output_to_device(n.as_str(), if n == "logits" { &host } else { &dev })?;
        }
        let mut out = self.dec.run_binding(&b)?;
        let (lshape, logits) = out["logits"].try_extract_tensor::<f32>()?;
        let v = lshape[2] as usize;
        let mut last = logits[logits.len() - v..].to_vec();
        let mut past: HashMap<String, ort::value::DynValue> = HashMap::new();
        for n in names.iter().filter(|n| n.starts_with("present.")) {
            past.insert(format!("past_key_values.{}", &n["present.".len()..]), out.remove(n.as_str()).unwrap());
        }
        drop(out);
        drop(b);
        let past_names: Vec<String> = self.dec_past.outputs().iter().map(|o| o.name().to_string()).collect();
        let mut tokens = vec![];
        let mut next = self.pick(&last, true);
        while next != self.eot && tokens.len() < 224 {
            tokens.push(next);
            let mut b = self.dec_past.create_binding()?;
            b.bind_input("input_ids", &Tensor::from_array((vec![1i64, 1], vec![next]))?)?;
            for (n, val) in &past {
                b.bind_input(n.as_str(), val)?;
            }
            for n in &past_names {
                b.bind_output_to_device(n.as_str(), if n == "logits" { &host } else { &dev })?;
            }
            let mut out = self.dec_past.run_binding(&b)?;
            last = out["logits"].try_extract_tensor::<f32>()?.1.to_vec();
            for n in past_names.iter().filter(|n| n.starts_with("present.")) {
                past.insert(format!("past_key_values.{}", &n["present.".len()..]), out.remove(n.as_str()).unwrap());
            }
            drop(out);
            next = self.pick(&last, false);
        }
        tm.decoder_ms = t.elapsed().as_secs_f64() * 1e3;
        tm.tokens = tokens.len();
        let ids: Vec<u32> = tokens.iter().map(|&t| t as u32).collect();
        let text = self.tok.decode(&ids, true).map_err(|e| anyhow!("{e}"))?;
        Ok((text.trim().to_string(), tm))
    }
}
