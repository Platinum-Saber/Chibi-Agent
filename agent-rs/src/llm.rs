//! Ollama client (agent/chibi_agent/llm.py): streamed chat with tools and images, the text model
//! for everyday turns and the vision model for images (never both on the GPU), warm, unload, and
//! the embedding model on the CPU (memory/__init__.py Embedder).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::embed::Embedder;
use crate::util::{cfg_str, expand_vars};
use crate::{info, warn};

pub struct Chunk {
    pub text: String,
    pub tool_calls: Vec<Value>,
}

pub struct Ollama {
    url: String,
    text_model: Mutex<String>,
    vision_model: String,
    embed_model: String,
    embed_options: Value,
    embed_keep_alive: String,
    /// nomic-embed in this process ([ollama] embed_in_process); None: Ollama's runner
    local: Option<Arc<Embedder>>,
    local_failed: AtomicBool,
    keep_alive: String,
    keep_alive_s: f64,
    options: Value,
    http: reqwest::Client,
    vision_until: Mutex<Option<Instant>>,
    on_vision: Mutex<bool>,
}

/// [ollama] embed_in_process = true: nomic-embed-text in this process (embed.rs), dropped after
/// keep_alive without use. The model file and onnxruntime.dll must exist, else Ollama's runner.
pub fn build_local_embedder(cfg: &Value, keep_s: f64) -> Option<Arc<Embedder>> {
    let o = cfg.get("ollama")?;
    if !o.get("embed_in_process").and_then(|v| v.as_bool()).unwrap_or(false) {
        return None;
    }
    let model = expand_vars(cfg_str(cfg, "ollama", "embed_onnx",
        r"%LOCALAPPDATA%\ChibiAgent\models\nomic-embed-text-v1.5\onnx\model_int8.onnx"));
    let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())).unwrap_or_default();
    let dll = match o.get("onnxruntime_dll").and_then(|v| v.as_str()) {
        Some(d) if !d.is_empty() => std::path::PathBuf::from(expand_vars(d)),
        _ => exe_dir.join("onnxruntime.dll"),
    };
    let threads = o.get("embed_threads").and_then(|v| v.as_i64()).unwrap_or(0).max(0) as usize;
    match Embedder::new(model.into(), dll, Duration::from_secs_f64(keep_s.max(10.0)), threads) {
        Ok(mut e) => {
            e.layer_norm = o.get("embed_layer_norm").and_then(|v| v.as_bool()).unwrap_or(false);
            e.lean = o.get("embed_lean").and_then(|v| v.as_bool()).unwrap_or(false);
            info!("llm", "embeddings in process: {}", e.model.display());
            let e = Arc::new(e);
            if tokio::runtime::Handle::try_current().is_ok() {
                e.clone().drop_when_idle();
            }
            Some(e)
        }
        Err(err) => {
            warn!("llm", "embed_in_process is on but {err:#}: Ollama embeds");
            None
        }
    }
}

/// "120s", "5m", "1h", "300" -> seconds (llm.seconds)
pub fn seconds(s: &str) -> f64 {
    let t = s.trim();
    let (num, mult) = match t.chars().last() {
        Some('s') => (&t[..t.len() - 1], 1.0),
        Some('m') => (&t[..t.len() - 1], 60.0),
        Some('h') => (&t[..t.len() - 1], 3600.0),
        _ => (t, 1.0),
    };
    num.trim().parse::<f64>().map(|n| n * mult).unwrap_or(120.0)
}

pub struct ChatStream {
    resp: reqwest::Response,
    buf: Vec<u8>,
    done: bool,
}

impl ChatStream {
    /// The next streamed piece, or None at the end.
    pub async fn next(&mut self) -> Option<anyhow::Result<Chunk>> {
        loop {
            if let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=i).collect();
                let line = String::from_utf8_lossy(&line);
                if line.trim().is_empty() {
                    continue;
                }
                let v: Value = match serde_json::from_str(line.trim()) {
                    Ok(v) => v,
                    Err(e) => return Some(Err(e.into())),
                };
                let m = v.get("message").cloned().unwrap_or(json!({}));
                return Some(Ok(Chunk {
                    text: m.get("content").and_then(|c| c.as_str()).unwrap_or("").to_string(),
                    tool_calls: m.get("tool_calls").and_then(|c| c.as_array()).cloned().unwrap_or_default(),
                }));
            }
            if self.done {
                return None;
            }
            match self.resp.chunk().await {
                Ok(Some(b)) => self.buf.extend_from_slice(&b),
                Ok(None) => {
                    self.done = true;
                    if !self.buf.is_empty() {
                        self.buf.push(b'\n');
                    }
                }
                Err(e) => return Some(Err(e.into())),
            }
        }
    }
}

impl Ollama {
    pub fn new(cfg: &Value) -> Ollama {
        let text = cfg_str(cfg, "ollama", "model", "qwen3.5:4b").to_string();
        let vision = cfg_str(cfg, "ollama", "vision_model", &text).to_string();
        let mut options = json!({"num_ctx": cfg.get("ollama").and_then(|o| o.get("num_ctx")).and_then(|v| v.as_i64()).unwrap_or(8192)});
        if let Some(t) = cfg.get("ollama").and_then(|o| o.get("temperature")) {
            options["temperature"] = t.clone();
        }
        let ka = cfg_str(cfg, "ollama", "keep_alive", "120s").to_string();
        let on_gpu = cfg.get("ollama").and_then(|o| o.get("embed_on_gpu")).and_then(|v| v.as_bool()).unwrap_or(false);
        Ollama {
            url: cfg_str(cfg, "ollama", "url", "http://127.0.0.1:11434").to_string(),
            text_model: Mutex::new(text), vision_model: vision,
            embed_model: cfg_str(cfg, "ollama", "embed_model", "nomic-embed-text").to_string(),
            embed_options: if on_gpu { json!({}) } else { json!({"num_gpu": 0}) },
            // how long Ollama keeps the embedding runner (~408 MB private) after a call
            embed_keep_alive: cfg_str(cfg, "ollama", "embed_keep_alive", "30m").to_string(),
            local: build_local_embedder(cfg, seconds(&ka)), local_failed: AtomicBool::new(false),
            keep_alive_s: seconds(&ka), keep_alive: ka, options,
            http: reqwest::Client::builder().connect_timeout(Duration::from_secs(5)).timeout(Duration::from_secs(300)).build().unwrap(),
            vision_until: Mutex::new(None), on_vision: Mutex::new(false),
        }
    }

    fn text(&self) -> String {
        self.text_model.lock().unwrap().clone()
    }

    /// The chat model in use now.
    pub fn model(&self) -> String {
        match *self.vision_until.lock().unwrap() {
            Some(t) if Instant::now() < t => self.vision_model.clone(),
            _ => self.text(),
        }
    }

    pub fn models(&self) -> Vec<String> {
        let t = self.text();
        if t == self.vision_model { vec![t] } else { vec![t, self.vision_model.clone()] }
    }

    pub fn use_vision_for_text(&self) {
        *self.text_model.lock().unwrap() = self.vision_model.clone();
    }

    async fn pick(&self, messages: &[Value]) -> String {
        let text = self.text();
        let ka = Duration::from_secs_f64(self.keep_alive_s);
        if self.vision_model != text && messages.iter().any(|m| m.get("images").is_some()) {
            *self.vision_until.lock().unwrap() = Some(Instant::now() + ka);
        }
        let model = self.model();
        let vision = model == self.vision_model && self.vision_model != text;
        let switched = { let mut v = self.on_vision.lock().unwrap(); let s = *v != vision; *v = vision; s };
        if switched {
            let other = if vision { text.clone() } else { self.vision_model.clone() };
            info!("llm", "chat model: {model} (unloading {other})");
            self.unload_model(&other).await;
        }
        if vision {
            *self.vision_until.lock().unwrap() = Some(Instant::now() + ka);
        }
        model
    }

    pub async fn chat(&self, messages: &[Value], tools: Option<&Value>) -> anyhow::Result<ChatStream> {
        let mut body = json!({"model": self.pick(messages).await, "messages": messages, "stream": true, "think": false,
                              "keep_alive": self.keep_alive, "options": self.options});
        if let Some(t) = tools {
            body["tools"] = t.clone();
        }
        let resp = self.http.post(format!("{}/api/chat", self.url)).json(&body).send().await?;
        if !resp.status().is_success() {
            let code = resp.status();
            anyhow::bail!("Ollama {code}: {}", resp.text().await.unwrap_or_default());
        }
        Ok(ChatStream { resp, buf: Vec::new(), done: false })
    }

    pub async fn warm(&self) {
        let model = self.model();
        let r = self.http.post(format!("{}/api/generate", self.url))
            .json(&json!({"model": model, "keep_alive": self.keep_alive, "options": {"num_ctx": self.options["num_ctx"]}}))
            .send().await;
        match r {
            Ok(r) if r.status().is_success() => info!("llm", "{model} loaded"),
            Ok(r) => warn!("llm", "could not warm {model}: Ollama {}", r.status()),
            Err(e) => warn!("llm", "could not warm {model}: {e}"),
        }
    }

    async fn unload_model(&self, model: &str) {
        let _ = self.http.post(format!("{}/api/generate", self.url)).json(&json!({"model": model, "keep_alive": 0})).send().await;
    }

    /// llm.complete_json: one non-streamed answer shaped by a JSON schema (mail labels, memory mining).
    pub async fn complete_json(&self, prompt: &str, schema: &Value) -> anyhow::Result<Value> {
        let mut options = self.options.clone();
        options["temperature"] = json!(0.2);
        let body = json!({"model": self.pick(&[]).await, "stream": false, "think": false, "keep_alive": self.keep_alive,
                          "format": schema, "options": options, "messages": [{"role": "user", "content": prompt}]});
        let r = self.http.post(format!("{}/api/chat", self.url)).json(&body).send().await?;
        if !r.status().is_success() {
            anyhow::bail!("Ollama {}", r.status());
        }
        let v: Value = r.json().await?;
        Ok(serde_json::from_str(v["message"]["content"].as_str().unwrap_or("null"))?)
    }

    /// llm.unload: both chat models off the GPU (gaming mode, memory relief, quitting).
    pub async fn unload(&self) {
        for m in self.models() {
            self.unload_model(&m).await;
        }
        *self.vision_until.lock().unwrap() = None;
        *self.on_vision.lock().unwrap() = false;
    }

    /// The in-process embedder, when it is the path in use.
    pub fn local_embedder(&self) -> Option<&Arc<Embedder>> {
        self.local.as_ref().filter(|_| !self.local_failed.load(Ordering::Relaxed))
    }

    /// The embedding model out of RAM (memrelief.unload_embed).
    pub async fn unload_embed(&self) {
        if let Some(e) = self.local_embedder() {
            e.unload();
            return;
        }
        let _ = self.http.post(format!("{}/api/embed", self.url))
            .json(&json!({"model": self.embed_model, "input": [], "keep_alive": 0})).send().await;
    }

    pub fn embed_model(&self) -> &str {
        &self.embed_model
    }

    /// Model names Ollama has loaded now (/api/ps), ":latest" dropped.
    pub async fn loaded(&self) -> Vec<String> {
        let Ok(r) = self.http.get(format!("{}/api/ps", self.url)).timeout(Duration::from_secs(5)).send().await else { return vec![] };
        let v: Value = r.json().await.unwrap_or(json!({}));
        v["models"].as_array().cloned().unwrap_or_default().iter()
            .filter_map(|m| m["name"].as_str().map(|s| s.trim_end_matches(":latest").to_string())).collect()
    }

    /// Models this Ollama can't see (main._check_models).
    pub async fn missing(&self, wanted: &[String]) -> anyhow::Result<Vec<String>> {
        let tags: Value = self.http.get(format!("{}/api/tags", self.url)).send().await?.json().await?;
        let have: Vec<String> = tags["models"].as_array().cloned().unwrap_or_default().iter()
            .filter_map(|m| m["name"].as_str().map(|s| s.trim_end_matches(":latest").to_string())).collect();
        Ok(wanted.iter().filter(|w| !have.contains(&w.trim_end_matches(":latest").to_string())).cloned().collect())
    }

    /// nomic-embed-text vectors, with its task prefixes.
    pub async fn embed(&self, texts: &[String], query: bool) -> anyhow::Result<Vec<Vec<f32>>> {
        let prefix = if query { "search_query: " } else { "search_document: " };
        let input: Vec<String> = texts.iter().map(|t| format!("{prefix}{t}")).collect();
        if let Some(e) = self.local_embedder().cloned() {
            let inp = input.clone();
            match tokio::task::spawn_blocking(move || e.embed(&inp)).await? {
                Ok(v) => return Ok(v),
                Err(err) => {
                    // one failure (model or DLL unusable) and Ollama does it from now on
                    self.local_failed.store(true, Ordering::Relaxed);
                    warn!("llm", "in-process embeddings failed, using Ollama from now on: {err:#}");
                }
            }
        }
        self.embed_ollama(&input).await
    }

    /// Ollama's runner, texts already prefixed (the parity check calls it beside the local path).
    pub async fn embed_ollama(&self, input: &[String]) -> anyhow::Result<Vec<Vec<f32>>> {
        let v: Value = self.http.post(format!("{}/api/embed", self.url))
            .json(&json!({"model": self.embed_model, "input": input, "keep_alive": self.embed_keep_alive, "options": self.embed_options}))
            .send().await?.error_for_status()?.json().await?;
        Ok(v["embeddings"].as_array().cloned().unwrap_or_default().iter()
            .map(|e| e.as_array().cloned().unwrap_or_default().iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn keep_alive_seconds() {
        assert_eq!(super::seconds("120s"), 120.0);
        assert_eq!(super::seconds("5m"), 300.0);
        assert_eq!(super::seconds("1h"), 3600.0);
        assert_eq!(super::seconds("90"), 90.0);
        assert_eq!(super::seconds("nonsense"), 120.0);
    }
}
