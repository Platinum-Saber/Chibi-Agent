//! Silero VAD v6 as faster-whisper's transcribe(vad_filter=True) runs it (faster_whisper/vad.py):
//! 512-sample windows with 64 samples of context, speech probabilities from the ONNX model on one CPU
//! thread, then get_speech_timestamps with VadOptions(max_speech_duration_s=30, min_silence_duration_ms=160)
//! and collect_chunks: the speech, padded by 400 ms, concatenated. The model file ships with faster-whisper
//! (faster_whisper/assets/silero_vad_v6.onnx).

use std::path::Path;

use ort::session::Session;
use ort::value::Tensor;

const WIN: usize = 512;
const CTX: usize = 64;
const SR: f64 = 16000.0;

pub struct Vad {
    session: Session,
}

pub struct Opts {
    pub threshold: f32,
    pub min_speech_ms: f64,
    pub max_speech_s: f64,
    pub min_silence_ms: f64,
    pub speech_pad_ms: f64,
}

impl Default for Opts {
    /// transcribe()'s defaults when vad_parameters is None
    fn default() -> Self {
        Opts { threshold: 0.5, min_speech_ms: 0.0, max_speech_s: 30.0, min_silence_ms: 160.0, speech_pad_ms: 400.0 }
    }
}

impl Vad {
    pub fn open(model: &Path, env: &ort::environment::Environment) -> anyhow::Result<Vad> {
        let session = Session::builder(env)?
            .with_intra_threads(1).map_err(|e| anyhow::anyhow!("{e}"))?
            .with_inter_threads(1).map_err(|e| anyhow::anyhow!("{e}"))?
            .with_execution_providers([ort::ep::CPU::default().with_arena_allocator(false).build()]).map_err(|e| anyhow::anyhow!("{e}"))?
            .commit_from_file(model)?;
        Ok(Vad { session })
    }

    /// SileroVADModel.__call__: one probability per 512-sample window.
    fn probs(&mut self, audio: &[f32]) -> anyhow::Result<Vec<f32>> {
        let n = audio.len() / WIN;
        let mut batch = vec![0f32; n * (CTX + WIN)];
        for i in 0..n {
            let row = &mut batch[i * (CTX + WIN)..(i + 1) * (CTX + WIN)];
            if i > 0 {
                row[..CTX].copy_from_slice(&audio[i * WIN - CTX..i * WIN]); // the previous window's tail
            }
            row[CTX..].copy_from_slice(&audio[i * WIN..(i + 1) * WIN]);
        }
        let mut out = Vec::with_capacity(n);
        let (mut h, mut c) = (vec![0f32; 128], vec![0f32; 128]);
        for start in (0..n).step_by(10000) {
            let m = (n - start).min(10000);
            let part = batch[start * (CTX + WIN)..(start + m) * (CTX + WIN)].to_vec();
            let res = self.session.run(ort::inputs![
                "input" => Tensor::from_array((vec![m as i64, (CTX + WIN) as i64], part))?,
                "h" => Tensor::from_array((vec![1i64, 1, 128], h.clone()))?,
                "c" => Tensor::from_array((vec![1i64, 1, 128], c.clone()))?])?;
            let names: Vec<String> = res.keys().map(|k| k.to_string()).collect();
            out.extend_from_slice(res[names[0].as_str()].try_extract_tensor::<f32>()?.1);
            h = res[names[1].as_str()].try_extract_tensor::<f32>()?.1.to_vec();
            c = res[names[2].as_str()].try_extract_tensor::<f32>()?.1.to_vec();
        }
        Ok(out)
    }

    /// get_speech_timestamps: [start, end) sample ranges of speech, padded.
    pub fn speech(&mut self, audio: &[f32], o: &Opts) -> anyhow::Result<Vec<(usize, usize)>> {
        let w = WIN as f64;
        let min_speech = SR * o.min_speech_ms / 1000.0;
        let pad = SR * o.speech_pad_ms / 1000.0;
        let max_speech = SR * o.max_speech_s - w - 2.0 * pad;
        let min_silence = SR * o.min_silence_ms / 1000.0;
        let min_silence_at_max = SR * 98.0 / 1000.0;
        let len = audio.len();
        let mut padded = audio.to_vec();
        padded.extend(std::iter::repeat(0.0).take(WIN - len % WIN));
        let probs = self.probs(&padded)?;
        let neg = (o.threshold - 0.15).max(0.01);
        let (mut triggered, mut temp_end, mut prev_end, mut next_start) = (false, 0usize, 0usize, 0usize);
        let mut speeches: Vec<(usize, usize)> = vec![];
        let mut cur: Option<usize> = None; // current speech start
        for (i, &p) in probs.iter().enumerate() {
            let at = WIN * i;
            if p >= o.threshold && temp_end != 0 {
                temp_end = 0;
                if next_start < prev_end {
                    next_start = at;
                }
            }
            if p >= o.threshold && !triggered {
                triggered = true;
                cur = Some(at);
                continue;
            }
            if triggered && (at - cur.unwrap_or(0)) as f64 > max_speech {
                if prev_end != 0 {
                    speeches.push((cur.unwrap_or(0), prev_end));
                    cur = None;
                    if next_start < prev_end { triggered = false } else { cur = Some(next_start) }
                    prev_end = 0; next_start = 0; temp_end = 0;
                } else {
                    speeches.push((cur.unwrap_or(0), at));
                    cur = None;
                    prev_end = 0; next_start = 0; temp_end = 0;
                    triggered = false;
                    continue;
                }
            }
            if p < neg && triggered {
                if temp_end == 0 {
                    temp_end = at;
                }
                if (at - temp_end) as f64 > min_silence_at_max {
                    prev_end = temp_end;
                }
                if ((at - temp_end) as f64) < min_silence {
                    continue;
                }
                let s = cur.unwrap_or(0);
                if (temp_end - s) as f64 > min_speech {
                    speeches.push((s, temp_end));
                }
                cur = None;
                prev_end = 0; next_start = 0; temp_end = 0;
                triggered = false;
                continue;
            }
        }
        if let Some(s) = cur {
            if (len - s) as f64 > min_speech {
                speeches.push((s, len));
            }
        }
        let n = speeches.len();
        for i in 0..n {
            if i == 0 {
                speeches[0].0 = (speeches[0].0 as f64 - pad).max(0.0) as usize;
            }
            if i != n - 1 {
                let silence = speeches[i + 1].0 as i64 - speeches[i].1 as i64;
                if (silence as f64) < 2.0 * pad {
                    speeches[i].1 += (silence / 2) as usize;
                    speeches[i + 1].0 = (speeches[i + 1].0 as i64 - silence / 2).max(0) as usize;
                } else {
                    speeches[i].1 = ((speeches[i].1 as f64 + pad).min(len as f64)) as usize;
                    speeches[i + 1].0 = (speeches[i + 1].0 as f64 - pad).max(0.0) as usize;
                }
            } else {
                speeches[i].1 = ((speeches[i].1 as f64 + pad).min(len as f64)) as usize;
            }
        }
        Ok(speeches)
    }

    /// The speech of a push-to-talk clip, concatenated (collect_chunks; her clips stay under 30 s).
    pub fn collect(&mut self, audio: &[f32]) -> anyhow::Result<Vec<f32>> {
        let mut out = vec![];
        for (s, e) in self.speech(audio, &Opts::default())? {
            out.extend_from_slice(&audio[s..e.min(audio.len())]);
        }
        Ok(out)
    }
}
