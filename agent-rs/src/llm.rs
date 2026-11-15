//! Ollama client (agent/chibi_agent/llm.py): streamed chat with tools and images, the text model
//! for everyday turns and the vision model for images (never both on the GPU), warm, unload, and
//! the embedding model on the CPU (memory/__init__.py Embedder).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::util::cfg_str;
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
    keep_alive: Mutex<String>, // changeable at runtime (Raphael Studio)
    options: Mutex<Value>,
    http: reqwest::Client,
    vision_until: Mutex<Option<Instant>>,
    on_vision: Mutex<bool>,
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
            // how long Ollama keeps the embedding runner (408 MB private) after a call; it was a
            // fixed 30 min. In-process ONNX was measured and lost (perf report 2026-11-11, step 2).
            embed_keep_alive: cfg_str(cfg, "ollama", "embed_keep_alive", &ka).to_string(),
            keep_alive: Mutex::new(ka), options: Mutex::new(options),
            http: reqwest::Client::builder().connect_timeout(Duration::from_secs(5)).timeout(Duration::from_secs(300)).build().unwrap(),
            vision_until: Mutex::new(None), on_vision: Mutex::new(false),
        }
    }

    fn text(&self) -> String {
        self.text_model.lock().unwrap().clone()
    }

    /// The Ollama server this agent talks to.
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn keep_alive(&self) -> String {
        self.keep_alive.lock().unwrap().clone()
    }

    pub fn options(&self) -> Value {
        self.options.lock().unwrap().clone()
    }

    // --- changed at runtime by Raphael Studio (config_set); the next request uses them ---------
    pub fn set_text_model(&self, m: &str) {
        *self.text_model.lock().unwrap() = m.to_string();
    }
    pub fn set_keep_alive(&self, ka: &str) {
        *self.keep_alive.lock().unwrap() = ka.to_string();
    }
    pub fn set_option(&self, key: &str, v: Value) {
        self.options.lock().unwrap()[key] = v;
    }

    /// What Raphael Studio's Agent tab shows.
    pub fn settings(&self) -> Value {
        let o = self.options();
        json!({"model": self.text(), "vision_model": self.vision_model, "embed_model": self.embed_model,
               "temperature": o.get("temperature").cloned().unwrap_or(Value::Null), "num_ctx": o["num_ctx"], "keep_alive": self.keep_alive()})
    }

    /// The models Ollama has (`/api/tags`), sorted; empty when it doesn't answer.
    pub async fn list_models(&self) -> Vec<String> {
        let r = self.http.get(format!("{}/api/tags", self.url)).timeout(Duration::from_secs(3)).send().await;
        let Ok(r) = r else { return Vec::new() };
        let v: Value = r.json().await.unwrap_or(Value::Null);
        let mut names: Vec<String> = v["models"].as_array().map(|a| a.iter().filter_map(|m| m["name"].as_str().map(String::from)).collect()).unwrap_or_default();
        names.sort();
        names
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
        let ka = Duration::from_secs_f64(seconds(&self.keep_alive()));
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
                              "keep_alive": self.keep_alive(), "options": self.options()});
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
            .json(&json!({"model": model, "keep_alive": self.keep_alive(), "options": {"num_ctx": self.options()["num_ctx"]}}))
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
        let mut options = self.options();
        options["temperature"] = json!(0.2);
        let body = json!({"model": self.pick(&[]).await, "stream": false, "think": false, "keep_alive": self.keep_alive(),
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

    /// The embedding model out of RAM (memrelief.unload_embed).
    pub async fn unload_embed(&self) {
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
