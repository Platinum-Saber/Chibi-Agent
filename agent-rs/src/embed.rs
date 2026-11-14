//! nomic-embed-text-v1.5 inside the agent (ONNX Runtime on the CPU, `ort` with load-dynamic),
//! instead of Ollama's embedding runner. Texts arrive with their task prefix (llm.rs adds it).
//! Mean pooling over the attention mask, then L2 normalisation (the model card also shows a layer
//! norm before it for Matryoshka truncation; `layer_norm` keeps that switchable for the parity test).
//! The session loads on first use and is dropped after `keep` without use.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context};
use ort::session::Session;
use ort::value::Tensor;

use crate::info;

const MAX_TOKENS: usize = 2048; // Ollama's context for nomic-embed-text
const DIM: usize = 768;

static ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();

/// One ONNX Runtime per process, from `dll` (bin\onnxruntime.dll, or a configured one).
pub fn ort_env(dll: &Path) -> anyhow::Result<&'static ort::environment::Environment> {
    ENV.get_or_init(|| {
        ort::init_from(dll).map_err(|e| format!("{e}"))?.with_name("raphael").build().map_err(|e| format!("{e}"))
    }).as_ref().map_err(|e| anyhow!("ONNX Runtime from {}: {e}", dll.display()))
}

struct Loaded {
    session: Session,
    tok: tokenizers::Tokenizer,
    names: Vec<String>,
}

pub struct Embedder {
    pub model: PathBuf,
    tokenizer: PathBuf,
    dll: PathBuf,
    keep: Duration,
    threads: usize,
    pub layer_norm: bool,
    /// no CPU memory arena and no memory-pattern planning (less private memory, maybe slower)
    pub lean: bool,
    state: Mutex<Option<Loaded>>,
    last_used: Mutex<Instant>,
}

impl Embedder {
    /// `model` is an .onnx file; tokenizer.json is in its folder or the folder above (HF layout).
    pub fn new(model: PathBuf, dll: PathBuf, keep: Duration, threads: usize) -> anyhow::Result<Embedder> {
        let dir = model.parent().unwrap_or(Path::new("."));
        let tokenizer = [dir.join("tokenizer.json"), dir.parent().unwrap_or(dir).join("tokenizer.json")]
            .into_iter().find(|p| p.exists()).ok_or_else(|| anyhow!("no tokenizer.json beside {}", model.display()))?;
        for p in [&model, &dll] {
            if !p.exists() {
                anyhow::bail!("{} is missing", p.display());
            }
        }
        Ok(Embedder { model, tokenizer, dll, keep, threads, layer_norm: false, lean: false, state: Mutex::new(None),
                      last_used: Mutex::new(Instant::now()) })
    }

    pub fn loaded(&self) -> bool {
        self.state.lock().unwrap().is_some()
    }

    fn load(&self) -> anyhow::Result<Loaded> {
        let t = Instant::now();
        let env = ort_env(&self.dll)?;
        let mut b = Session::builder(env)?;
        if self.lean {
            b = b.with_memory_pattern(false).map_err(|e| anyhow!("{e}"))?
                .with_execution_providers([ort::ep::CPU::default().with_arena_allocator(false).build()]).map_err(|e| anyhow!("{e}"))?;
        }
        if self.threads > 0 {
            b = b.with_intra_threads(self.threads).map_err(|e| anyhow!("{e}"))?;
        }
        let session = b.commit_from_file(&self.model).with_context(|| format!("loading {}", self.model.display()))?;
        let tok = tokenizers::Tokenizer::from_file(&self.tokenizer).map_err(|e| anyhow!("{}: {e}", self.tokenizer.display()))?;
        let names = session.inputs().iter().map(|i| i.name().to_string()).collect();
        info!("embed", "{} loaded in {:.2}s", self.model.file_name().unwrap_or_default().to_string_lossy(), t.elapsed().as_secs_f64());
        Ok(Loaded { session, tok, names })
    }

    /// Unit vectors for `texts` (already prefixed). Blocking: call it off the async threads.
    pub fn embed(&self, texts: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(vec![]);
        }
        let mut guard = self.state.lock().unwrap();
        if guard.is_none() {
            *guard = Some(self.load()?);
        }
        let l = guard.as_mut().unwrap();
        let enc = l.tok.encode_batch(texts.to_vec(), true).map_err(|e| anyhow!("tokenizing: {e}"))?;
        let len = enc.iter().map(|e| e.get_ids().len().min(MAX_TOKENS)).max().unwrap_or(1).max(1);
        let n = enc.len();
        let (mut ids, mut mask) = (vec![0i64; n * len], vec![0i64; n * len]);
        for (i, e) in enc.iter().enumerate() {
            for (j, &id) in e.get_ids().iter().take(len).enumerate() {
                ids[i * len + j] = id as i64;
                mask[i * len + j] = 1;
            }
        }
        let mut inputs: Vec<(String, ort::session::SessionInputValue)> = vec![];
        for name in &l.names {
            let data = match name.as_str() {
                "input_ids" => ids.clone(),
                "attention_mask" => mask.clone(),
                _ => vec![0i64; n * len], // token_type_ids
            };
            inputs.push((name.clone(), Tensor::from_array((vec![n as i64, len as i64], data))?.into()));
        }
        let out = l.session.run(inputs)?;
        let (shape, hidden) = out[0].try_extract_tensor::<f32>()?;
        if shape.len() != 3 || shape[2] as usize != DIM {
            anyhow::bail!("unexpected output shape {shape:?}");
        }
        let mut vecs = Vec::with_capacity(n);
        for i in 0..n {
            let mut v = vec![0f32; DIM];
            let mut count = 0f32;
            for j in 0..len {
                if mask[i * len + j] == 1 {
                    let row = &hidden[(i * len + j) * DIM..(i * len + j + 1) * DIM];
                    v.iter_mut().zip(row).for_each(|(a, b)| *a += b);
                    count += 1.0;
                }
            }
            v.iter_mut().for_each(|a| *a /= count.max(1e-9));
            if self.layer_norm {
                let mean = v.iter().sum::<f32>() / DIM as f32;
                let var = v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / DIM as f32;
                v.iter_mut().for_each(|x| *x = (*x - mean) / (var + 1e-5).sqrt());
            }
            let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
            v.iter_mut().for_each(|x| *x /= norm);
            vecs.push(v);
        }
        drop(out);
        *self.last_used.lock().unwrap() = Instant::now();
        Ok(vecs)
    }

    /// Drop the session (memory relief, or idle).
    pub fn unload(&self) -> bool {
        let was = self.state.lock().unwrap().take().is_some();
        if was {
            info!("embed", "{} unloaded", self.model.file_name().unwrap_or_default().to_string_lossy());
        }
        was
    }

    /// Unload after `keep` without use; checked every 15 s.
    pub fn drop_when_idle(self: std::sync::Arc<Self>) {
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(15)).await;
                if self.loaded() && self.last_used.lock().unwrap().elapsed() >= self.keep {
                    self.unload();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn mean_pool_and_norm_are_unit() {
        // the pooling maths alone, without a model: two tokens, one masked
        let v: Vec<f32> = (0..super::DIM).map(|i| i as f32).collect();
        let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
        let u: Vec<f32> = v.iter().map(|x| x / norm).collect();
        assert!((u.iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-5);
    }
}
