//! Ollama client (agent/chibi_agent/llm.py): streamed chat with tools and images, the text model
//! for everyday turns and the vision model for images (never both on the GPU), warm, unload, and
//! the embedding model on the CPU (memory/__init__.py Embedder).
//!
//! Two hosts: the laptop's Ollama (`[ollama] url`) and, when `[ollama.remote] enabled`, the home
//! server's, reached through the SSH tunnel the supervisor keeps (`local_port`) or, with `connect =
//! "direct"`, at its own address on the home network. `route` sends each
//! kind of request to the server while it answers and holds that kind's model; a request the server
//! fails before answering goes to the laptop instead, never one that has started streaming.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::util::cfg_str;
use crate::{info, warn};

pub struct Chunk {
    pub text: String,
    pub tool_calls: Vec<Value>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Host {
    Local,
    Remote,
}

impl Host {
    pub fn name(self) -> &'static str {
        match self {
            Host::Local => "laptop",
            Host::Remote => "home server",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Text,
    Vision,
    Embed,
}

/// The kinds the home server takes: wanted by config and its model is there.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Routes {
    pub text: bool,
    pub vision: bool,
    pub embed: bool,
}

/// Where a request of `kind` goes.
pub fn route(kind: Kind, remote_up: bool, r: Routes) -> Host {
    let takes = match kind {
        Kind::Text => r.text,
        Kind::Vision => r.vision,
        Kind::Embed => r.embed,
    };
    if remote_up && takes { Host::Remote } else { Host::Local }
}

/// `[ollama.remote]`: the home server, seen through the tunnel or directly.
struct Remote {
    url: String,
    keep_alive: String,
    num_gpu: Option<Value>,
    wanted: Routes,
    routes: Mutex<Routes>,
    up: AtomicBool,
}

/// A request that failed before the server answered (refused, timed out, any error status): safe to
/// send again, nothing was streamed. A 4xx too: a model or setting the server doesn't take shouldn't
/// leave her mute while the laptop could answer.
fn before_answer(e: &anyhow::Error) -> bool {
    match e.downcast_ref::<reqwest::Error>() {
        Some(re) => re.is_connect() || re.is_timeout() || re.is_request(),
        None => e.to_string().starts_with("Ollama "),
    }
}

/// keep_alive as Ollama takes it: "-1" / "0" / "300" are numbers (seconds, -1 = forever); a string
/// without a unit is refused ("time: missing unit in duration").
fn ka_json(s: &str) -> Value {
    match s.trim().parse::<f64>() {
        Ok(n) if n.fract() == 0.0 => json!(n as i64),
        Ok(n) => json!(n),
        Err(_) => json!(s.trim()),
    }
}

pub struct Ollama {
    url: String,
    remote: Option<Remote>,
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

/// Requests to the home server still in flight, streams included: the tunnel only moves between
/// hosts when there are none (it would cut her off mid-sentence).
static REMOTE_BUSY: AtomicUsize = AtomicUsize::new(0);

pub fn remote_idle() -> bool {
    REMOTE_BUSY.load(Ordering::SeqCst) == 0
}

/// Counts as a request to the home server while alive.
struct Busy(bool);

impl Busy {
    fn new(remote: bool) -> Busy {
        if remote {
            REMOTE_BUSY.fetch_add(1, Ordering::SeqCst);
        }
        Busy(remote)
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        if self.0 {
            REMOTE_BUSY.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

pub struct ChatStream {
    _busy: Busy,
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
            remote: remote_cfg(cfg).map(|r| Remote {
                url: r.url(),
                keep_alive: r.keep_alive, num_gpu: r.num_gpu.map(|n| json!(n)),
                wanted: r.routes, routes: Mutex::new(r.routes), up: AtomicBool::new(false),
            }),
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

    /// Where `kind` goes now.
    pub fn host(&self, kind: Kind) -> Host {
        match &self.remote {
            Some(r) => route(kind, r.up.load(Ordering::Relaxed), *r.routes.lock().unwrap()),
            None => Host::Local,
        }
    }

    fn base(&self, host: Host) -> &str {
        match (host, &self.remote) {
            (Host::Remote, Some(r)) => &r.url,
            _ => &self.url,
        }
    }

    /// The home server holds its models for as long as it's told (`[ollama.remote] keep_alive`);
    /// the laptop's are freed after `keep_alive`.
    fn ka(&self, host: Host) -> Value {
        match (host, &self.remote) {
            (Host::Remote, Some(r)) => ka_json(&r.keep_alive),
            _ => ka_json(&self.keep_alive()),
        }
    }

    fn opts(&self, host: Host) -> Value {
        let mut o = self.options();
        if let (Host::Remote, Some(Remote { num_gpu: Some(n), .. })) = (host, &self.remote) {
            o["num_gpu"] = n.clone();
        }
        o
    }

    /// The Ollama server everyday turns go to now.
    pub fn url(&self) -> &str {
        self.base(self.host(Kind::Text))
    }

    /// True when the home server is configured.
    pub fn has_remote(&self) -> bool {
        self.remote.is_some()
    }

    /// The home server as the Studio shows it: null when it isn't used.
    pub fn server_status(&self) -> Value {
        match &self.remote {
            Some(r) => json!({"up": r.up.load(Ordering::Relaxed), "chat": self.host(Kind::Text) == Host::Remote,
                              "embed": self.host(Kind::Embed) == Host::Remote, "vision": self.host(Kind::Vision) == Host::Remote}),
            None => Value::Null,
        }
    }

    /// The server failed a request before answering: the laptop answers until the next probe sees it.
    fn remote_failed(&self, what: &str, e: &anyhow::Error) {
        if let Some(r) = &self.remote {
            if r.up.swap(false, Ordering::Relaxed) {
                warn!("llm", "home server failed a {what} request ({e}); the laptop answers until it's back");
            }
        }
    }

    /// One probe of the home server (every `[ollama.remote] probe_s`, see `probe_loop`): on the way up
    /// its models are checked and loaded and the laptop's chat models freed; on the way down the
    /// laptop takes over (its model loads on the next push-to-talk).
    pub async fn probe(&self) {
        let Some(r) = &self.remote else { return };
        let up = crate::supervisor::ollama_up(&r.url).await;
        let was = r.up.load(Ordering::Relaxed);
        if up == was {
            return;
        }
        if !up {
            r.up.store(false, Ordering::Relaxed);
            warn!("llm", "home server unreachable: the laptop answers");
            return;
        }
        // which of the wanted kinds the server can take: its models must be there
        let Ok(miss) = self.missing_on(Host::Remote, &[self.text(), self.vision_model.clone(), self.embed_model.clone()]).await else { return };
        let has = |m: &str| !miss.iter().any(|x| x.trim_end_matches(":latest") == m.trim_end_matches(":latest"));
        let routes = Routes { text: r.wanted.text && has(&self.text()), vision: r.wanted.vision && has(&self.vision_model),
                              embed: r.wanted.embed && has(&self.embed_model) };
        for (want, got, m) in [(r.wanted.text, routes.text, self.text()), (r.wanted.vision, routes.vision, self.vision_model.clone()),
                               (r.wanted.embed, routes.embed, self.embed_model.clone())] {
            if want && !got {
                warn!("llm", "the home server has no {m}: the laptop keeps that (packaging/homeserver/setup.sh)");
            }
        }
        *r.routes.lock().unwrap() = routes;
        r.up.store(true, Ordering::Relaxed);
        info!("llm", "home server up: text {}, vision {}, embeddings {}", self.host(Kind::Text).name(),
              self.host(Kind::Vision).name(), self.host(Kind::Embed).name());
        if routes.text {
            self.warm_on(Host::Remote, &self.text()).await;
        }
        if routes.embed {
            let _ = self.http.post(format!("{}/api/embed", r.url))
                .json(&json!({"model": self.embed_model, "input": [], "keep_alive": ka_json(&r.keep_alive), "options": self.embed_options})).send().await;
            self.unload_embed().await;
        }
        // what moved off the laptop leaves its memory now, not after keep_alive
        if routes.text {
            self.unload_on(Host::Local, &self.text()).await;
        }
        if routes.vision && self.vision_model != self.text() {
            self.unload_on(Host::Local, &self.vision_model).await;
        }
    }

    /// `probe` every `probe_s` seconds, for as long as the agent runs.
    pub async fn probe_loop(self: std::sync::Arc<Self>, every: Duration) {
        if self.remote.is_none() {
            return;
        }
        loop {
            self.probe().await;
            tokio::time::sleep(every).await;
        }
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
        let r = self.http.get(format!("{}/api/tags", self.url())).timeout(Duration::from_secs(3)).send().await;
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

    /// The model for these messages and where it runs. Switching between the text and vision models
    /// unloads the other one first when both are on the same host (never both on one GPU).
    async fn pick(&self, messages: &[Value]) -> (String, Host) {
        let text = self.text();
        let ka = Duration::from_secs_f64(seconds(&self.keep_alive()));
        if self.vision_model != text && messages.iter().any(|m| m.get("images").is_some()) {
            *self.vision_until.lock().unwrap() = Some(Instant::now() + ka);
        }
        let model = self.model();
        let vision = model == self.vision_model && self.vision_model != text;
        let host = self.host(if vision { Kind::Vision } else { Kind::Text });
        let switched = { let mut v = self.on_vision.lock().unwrap(); let s = *v != vision; *v = vision; s };
        if switched {
            let (other, other_host) = if vision { (text.clone(), self.host(Kind::Text)) } else { (self.vision_model.clone(), self.host(Kind::Vision)) };
            if other_host == host {
                info!("llm", "chat model: {model} on the {} (unloading {other})", host.name());
                self.unload_on(host, &other).await;
            } else {
                info!("llm", "chat model: {model} on the {} ({other} stays on the {})", host.name(), other_host.name());
            }
        }
        if vision {
            *self.vision_until.lock().unwrap() = Some(Instant::now() + ka);
        }
        (model, host)
    }

    /// POST `body` to `path` on `host`; an error or a non-2xx status means nothing was answered.
    async fn post(&self, host: Host, path: &str, body: &Value) -> anyhow::Result<reqwest::Response> {
        let resp = self.http.post(format!("{}{path}", self.base(host))).json(body).send().await?;
        if !resp.status().is_success() {
            let code = resp.status();
            anyhow::bail!("Ollama {code}: {}", resp.text().await.unwrap_or_default());
        }
        Ok(resp)
    }

    /// `post` with the host's keep_alive and options filled in (`body(host)`), sent to the laptop
    /// instead when the home server fails before answering.
    async fn post_with_fallback(&self, what: &str, host: Host, path: &str, body: impl Fn(Host) -> Value) -> anyhow::Result<reqwest::Response> {
        match self.post(host, path, &body(host)).await {
            Err(e) if host == Host::Remote && before_answer(&e) => {
                self.remote_failed(what, &e);
                self.post(Host::Local, path, &body(Host::Local)).await
            }
            r => r,
        }
    }

    pub async fn chat(&self, messages: &[Value], tools: Option<&Value>) -> anyhow::Result<ChatStream> {
        let (model, host) = self.pick(messages).await;
        let busy = Busy::new(host == Host::Remote);
        let body = |h: Host| {
            let mut b = json!({"model": model, "messages": messages, "stream": true, "think": false,
                               "keep_alive": self.ka(h), "options": self.opts(h)});
            if let Some(t) = tools {
                b["tools"] = t.clone();
            }
            b
        };
        let resp = self.post_with_fallback("chat", host, "/api/chat", body).await?;
        Ok(ChatStream { _busy: busy, resp, buf: Vec::new(), done: false })
    }

    /// Load the chat model where the next turn will go (push-to-talk down, startup).
    pub async fn warm(&self) {
        let model = self.model();
        let host = self.host(if model == self.vision_model && model != self.text() { Kind::Vision } else { Kind::Text });
        self.warm_on(host, &model).await;
    }

    async fn warm_on(&self, host: Host, model: &str) {
        let r = self.post(host, "/api/generate", &json!({"model": model, "keep_alive": self.ka(host), "options": self.opts(host)})).await;
        match r {
            Ok(_) => info!("llm", "{model} loaded on the {}", host.name()),
            Err(e) => warn!("llm", "could not warm {model} on the {}: {e}", host.name()),
        }
    }

    async fn unload_on(&self, host: Host, model: &str) {
        let _ = self.http.post(format!("{}/api/generate", self.base(host))).json(&json!({"model": model, "keep_alive": 0})).send().await;
    }

    /// llm.complete_json: one non-streamed answer shaped by a JSON schema (mail labels, memory mining).
    pub async fn complete_json(&self, prompt: &str, schema: &Value) -> anyhow::Result<Value> {
        let (model, host) = self.pick(&[]).await;
        let _busy = Busy::new(host == Host::Remote);
        let body = |h: Host| {
            let mut options = self.opts(h);
            options["temperature"] = json!(0.2);
            json!({"model": model, "stream": false, "think": false, "keep_alive": self.ka(h),
                   "format": schema, "options": options, "messages": [{"role": "user", "content": prompt}]})
        };
        let v: Value = self.post_with_fallback("json", host, "/api/chat", body).await?.json().await?;
        Ok(serde_json::from_str(v["message"]["content"].as_str().unwrap_or("null"))?)
    }

    /// llm.unload: both chat models off the laptop's GPU (gaming mode, memory relief, quitting). The
    /// home server keeps its own: they cost the laptop nothing.
    pub async fn unload(&self) {
        for m in self.models() {
            self.unload_on(Host::Local, &m).await;
        }
        *self.vision_until.lock().unwrap() = None;
        *self.on_vision.lock().unwrap() = false;
    }

    /// The laptop's embedding model out of RAM (memrelief.unload_embed).
    pub async fn unload_embed(&self) {
        let _ = self.http.post(format!("{}/api/embed", self.url))
            .json(&json!({"model": self.embed_model, "input": [], "keep_alive": 0})).send().await;
    }

    pub fn embed_model(&self) -> &str {
        &self.embed_model
    }

    /// Model names the laptop's Ollama has loaded now (/api/ps), ":latest" dropped.
    pub async fn loaded(&self) -> Vec<String> {
        let Ok(r) = self.http.get(format!("{}/api/ps", self.url)).timeout(Duration::from_secs(5)).send().await else { return vec![] };
        let v: Value = r.json().await.unwrap_or(json!({}));
        v["models"].as_array().cloned().unwrap_or_default().iter()
            .filter_map(|m| m["name"].as_str().map(|s| s.trim_end_matches(":latest").to_string())).collect()
    }

    /// Models the laptop's Ollama can't see (main._check_models).
    pub async fn missing(&self, wanted: &[String]) -> anyhow::Result<Vec<String>> {
        self.missing_on(Host::Local, wanted).await
    }

    async fn missing_on(&self, host: Host, wanted: &[String]) -> anyhow::Result<Vec<String>> {
        let tags: Value = self.http.get(format!("{}/api/tags", self.base(host))).timeout(Duration::from_secs(5)).send().await?.json().await?;
        let have: Vec<String> = tags["models"].as_array().cloned().unwrap_or_default().iter()
            .filter_map(|m| m["name"].as_str().map(|s| s.trim_end_matches(":latest").to_string())).collect();
        Ok(wanted.iter().filter(|w| !have.contains(&w.trim_end_matches(":latest").to_string())).cloned().collect())
    }

    /// nomic-embed-text vectors, with its task prefixes (the same model on both hosts, so the stored
    /// vectors in memory.db match whichever answered).
    pub async fn embed(&self, texts: &[String], query: bool) -> anyhow::Result<Vec<Vec<f32>>> {
        let prefix = if query { "search_query: " } else { "search_document: " };
        let input: Vec<String> = texts.iter().map(|t| format!("{prefix}{t}")).collect();
        let host = self.host(Kind::Embed);
        let _busy = Busy::new(host == Host::Remote);
        let body = |h: Host| {
            let ka = if h == Host::Remote { self.ka(h) } else { ka_json(&self.embed_keep_alive) };
            json!({"model": self.embed_model, "input": input, "keep_alive": ka, "options": self.embed_options})
        };
        let v: Value = self.post_with_fallback("embedding", host, "/api/embed", body).await?.json().await?;
        Ok(v["embeddings"].as_array().cloned().unwrap_or_default().iter()
            .map(|e| e.as_array().cloned().unwrap_or_default().iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect())
            .collect())
    }
}

/// `[ollama.remote]`, when enabled.
pub struct RemoteCfg {
    pub hosts: Vec<String>,
    pub user: String,
    pub host_key_alias: String,
    pub remote_port: u16,
    pub local_port: u16,
    pub keep_alive: String,
    pub num_gpu: Option<i64>,
    pub probe_s: f64,
    pub routes: Routes,
    /// no tunnel: plain HTTP to the first host's own address
    pub direct: bool,
}

impl RemoteCfg {
    /// Where its Ollama answers, as seen from here.
    pub fn url(&self) -> String {
        match self.hosts.first() {
            Some(h) if self.direct && h.contains(':') => format!("http://[{h}]:{}", self.remote_port),
            Some(h) if self.direct => format!("http://{h}:{}", self.remote_port),
            _ => format!("http://127.0.0.1:{}", self.local_port),
        }
    }
}

pub fn remote_cfg(cfg: &Value) -> Option<RemoteCfg> {
    let r = cfg.get("ollama")?.get("remote")?;
    if !r.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false) {
        return None;
    }
    let s = |k: &str, d: &str| r.get(k).and_then(|v| v.as_str()).unwrap_or(d).to_string();
    let n = |k: &str, d: i64| r.get(k).and_then(|v| v.as_i64()).unwrap_or(d);
    let hosts: Vec<String> = r.get("hosts").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|h| h.as_str().map(String::from)).collect())
        .unwrap_or_default();
    if hosts.is_empty() {
        warn!("llm", "[ollama.remote] enabled but no hosts: staying on the laptop");
        return None;
    }
    Some(RemoteCfg {
        hosts, user: s("user", ""), host_key_alias: s("host_key_alias", ""),
        remote_port: n("remote_port", 11435) as u16, local_port: n("local_port", 11436) as u16,
        keep_alive: s("keep_alive", "-1"), num_gpu: r.get("num_gpu").and_then(|v| v.as_i64()),
        probe_s: r.get("probe_s").and_then(|v| v.as_f64()).unwrap_or(5.0),
        routes: Routes { text: true, vision: s("vision_on", "local") == "remote", embed: r.get("embed").and_then(|v| v.as_bool()).unwrap_or(true) },
        direct: s("connect", "ssh") == "direct",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn routes_follow_the_server_and_its_models() {
        let all = Routes { text: true, vision: true, embed: true };
        let text_only = Routes { text: true, vision: false, embed: false };
        for kind in [Kind::Text, Kind::Vision, Kind::Embed] {
            assert_eq!(route(kind, false, all), Host::Local, "{kind:?}: a server that's down takes nothing");
            assert_eq!(route(kind, true, all), Host::Remote, "{kind:?}");
            assert_eq!(route(kind, true, Routes::default()), Host::Local, "{kind:?}: nothing wanted");
        }
        assert_eq!(route(Kind::Text, true, text_only), Host::Remote);
        assert_eq!(route(Kind::Vision, true, text_only), Host::Local);
        assert_eq!(route(Kind::Embed, true, text_only), Host::Local);
    }

    #[test]
    fn remote_config() {
        assert!(remote_cfg(&json!({})).is_none());
        assert!(remote_cfg(&json!({"ollama": {"remote": {"enabled": false, "hosts": ["a"]}}})).is_none());
        assert!(remote_cfg(&json!({"ollama": {"remote": {"enabled": true}}})).is_none(), "no hosts");
        let r = remote_cfg(&json!({"ollama": {"remote": {"enabled": true, "hosts": ["192.0.2.1", "192.0.2.20"], "num_gpu": 99}}})).unwrap();
        assert_eq!((r.remote_port, r.local_port, r.keep_alive.as_str(), r.num_gpu), (11435, 11436, "-1", Some(99)));
        assert_eq!(r.routes, Routes { text: true, vision: false, embed: true });
        assert_eq!(r.url(), "http://127.0.0.1:11436", "through the tunnel");
        let d = |h: &str| remote_cfg(&json!({"ollama": {"remote": {"enabled": true, "connect": "direct", "hosts": [h], "remote_port": 11434}}})).unwrap().url();
        assert_eq!((d("192.0.2.10").as_str(), d("fe80::1").as_str()), ("http://192.0.2.10:11434", "http://[fe80::1]:11434"));
        let r = remote_cfg(&json!({"ollama": {"remote": {"enabled": true, "hosts": ["h"], "vision_on": "remote", "embed": false}}})).unwrap();
        assert_eq!(r.routes, Routes { text: true, vision: true, embed: false });
    }

    /// A one-request-at-a-time HTTP stub: answers each request with `reply` and counts them.
    async fn stub(reply: &'static str) -> (u16, Arc<AtomicUsize>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let hits = Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                h.fetch_add(1, Ordering::SeqCst);
                let mut buf = vec![0u8; 65536];
                let _ = s.read(&mut buf).await;
                let _ = s.write_all(reply.as_bytes()).await;
                let _ = s.shutdown().await;
            }
        });
        (port, hits)
    }

    /// A port nothing listens on (connection refused).
    async fn dead_port() -> u16 {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        l.local_addr().unwrap().port()
    }

    const OK: &str = "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n{\"message\":{\"content\":\"Answer.\"},\"done\":true}\n";
    const FAIL: &str = "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 4\r\nConnection: close\r\n\r\noops";
    // the server answered 200 and then the stream broke: tokens may already have been spoken
    const CUT: &str = "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nContent-Length: 400\r\nConnection: close\r\n\r\n{\"message\":{\"content\":\"Ans\"}}\n";

    fn client(local: u16, remote: u16) -> Ollama {
        let o = Ollama::new(&json!({"ollama": {"url": format!("http://127.0.0.1:{local}"), "model": "m",
                                               "remote": {"enabled": true, "hosts": ["h"], "local_port": remote}}}));
        o.remote.as_ref().unwrap().up.store(true, Ordering::SeqCst);
        o
    }

    async fn first_text(o: &Ollama) -> anyhow::Result<String> {
        let mut s = o.chat(&[json!({"role": "user", "content": "hi"})], None).await?;
        Ok(s.next().await.unwrap()?.text)
    }

    #[tokio::test]
    async fn refused_by_the_server_the_laptop_answers() {
        let (local, local_hits) = stub(OK).await;
        let o = client(local, dead_port().await);
        assert_eq!(first_text(&o).await.unwrap(), "Answer.");
        assert_eq!(local_hits.load(Ordering::SeqCst), 1);
        assert_eq!(o.host(Kind::Text), Host::Local, "marked down until the next probe");
    }

    #[tokio::test]
    async fn a_server_error_before_answering_goes_to_the_laptop() {
        let (local, local_hits) = stub(OK).await;
        let (remote, remote_hits) = stub(FAIL).await;
        let o = client(local, remote);
        assert_eq!(first_text(&o).await.unwrap(), "Answer.");
        assert_eq!((remote_hits.load(Ordering::SeqCst), local_hits.load(Ordering::SeqCst)), (1, 1));
    }

    #[tokio::test]
    async fn a_stream_that_broke_after_answering_is_not_sent_again() {
        let (local, local_hits) = stub(OK).await;
        let (remote, _) = stub(CUT).await;
        let o = client(local, remote);
        let mut s = o.chat(&[json!({"role": "user", "content": "hi"})], None).await.unwrap();
        assert_eq!(s.next().await.unwrap().unwrap().text, "Ans");
        assert!(s.next().await.unwrap().is_err(), "the break surfaces to the turn");
        assert_eq!(local_hits.load(Ordering::SeqCst), 0, "never a second answer from the laptop");
        assert_eq!(o.host(Kind::Text), Host::Remote);
    }

    #[tokio::test]
    async fn the_server_answers_while_up() {
        let (local, local_hits) = stub(OK).await;
        let (remote, remote_hits) = stub(OK).await;
        let o = client(local, remote);
        assert_eq!(first_text(&o).await.unwrap(), "Answer.");
        assert_eq!((remote_hits.load(Ordering::SeqCst), local_hits.load(Ordering::SeqCst)), (1, 0));
    }

    #[test]
    fn keep_alive_as_ollama_takes_it() {
        assert_eq!(ka_json("-1"), json!(-1));
        assert_eq!(ka_json("0"), json!(0));
        assert_eq!(ka_json("300"), json!(300));
        assert_eq!(ka_json("120s"), json!("120s"));
        assert_eq!(ka_json("5m"), json!("5m"));
    }

    const BAD: &str = "HTTP/1.1 400 Bad Request\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";

    #[tokio::test]
    async fn a_request_the_server_refuses_goes_to_the_laptop() {
        let (local, local_hits) = stub(OK).await;
        let (remote, _) = stub(BAD).await;
        let o = client(local, remote);
        assert_eq!(first_text(&o).await.unwrap(), "Answer.");
        assert_eq!(local_hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn keep_alive_seconds() {
        assert_eq!(super::seconds("120s"), 120.0);
        assert_eq!(super::seconds("5m"), 300.0);
        assert_eq!(super::seconds("1h"), 3600.0);
        assert_eq!(super::seconds("90"), 90.0);
        assert_eq!(super::seconds("nonsense"), 120.0);
    }
}
