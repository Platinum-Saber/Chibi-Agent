//! `raphael-agent.exe --bench-llm <ollama | remote | http://127.0.0.1:PORT> [--runs N]`: the plan's step 4 spike.
//! Replays tool turns as the orchestrator builds them (its system prompt for the picked tools, a short
//! history, the context line, the user's words, the tools' schemas) and times both calls of each turn:
//! the first (the model picks a tool) and the second (the model phrases the tool's result).
//! `ollama`: /api/chat as llm.rs sends it. A URL: llama-server's /v1/chat/completions with its prompt cache
//! on (`cache_prompt`), the same sampling (Ollama's model parameters with the agent's temperature).
//! Prints one JSON line per call: time to first token, total, prompt tokens, prompt time, cached tokens.
//! `BENCH_ALL_TOOLS=1` sends every tool on every turn (a fixed prompt start), to test prefix reuse.

use std::collections::HashSet;
use std::time::Instant;

use futures_util::StreamExt;
use serde_json::{json, Value};

use crate::llm::Ollama;
use crate::tools;

const TURNS: [(&str, &str); 3] = [
    ("Pause the music.", "Paused."),
    ("What's the weather like today?", "Colombo: 29°C, partly cloudy, humidity 78%, wind 12 km/h from the south-west. Rain 40% this afternoon, clearing by 18:00. Tomorrow: 30°C, scattered showers."),
    ("Open Spotify.", "Opened Spotify."),
];

fn history() -> Vec<Value> {
    vec![
        json!({"role": "user", "content": "Good evening, Raphael."}),
        json!({"role": "assistant", "content": "Good evening, Saber. Everything is in order."}),
        json!({"role": "user", "content": "How much battery do I have left?"}),
        json!({"role": "assistant", "content": "Answer. Your battery is at 64% and discharging, about two hours left."}),
        json!({"role": "user", "content": "Remind me to stretch in twenty minutes."}),
        json!({"role": "assistant", "content": "Confirmed. I will remind you to stretch at 21:40."}),
    ]
}

struct Call {
    ttft_ms: f64,
    total_ms: f64,
    prompt_n: i64,
    prompt_ms: f64,
    cached_n: i64,
    text: String,
    tool: Option<(String, Value)>,
}

fn ms(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 1e4).round() / 10.0
}

async fn ollama_call(http: &reqwest::Client, url: &str, model: &str, messages: &[Value], tools: &Value, options: &Value) -> anyhow::Result<Call> {
    let body = json!({"model": model, "messages": messages, "stream": true, "think": false, "keep_alive": "10m",
                      "options": options, "tools": tools});
    let t0 = Instant::now();
    let resp = http.post(format!("{url}/api/chat")).json(&body).send().await?.error_for_status()?;
    let mut s = resp.bytes_stream();
    let (mut buf, mut ttft, mut text, mut tool) = (Vec::new(), None, String::new(), None);
    let (mut prompt_n, mut prompt_ms) = (0, 0.0);
    while let Some(chunk) = s.next().await {
        buf.extend_from_slice(&chunk?);
        while let Some(i) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=i).collect();
            let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
            let m = &v["message"];
            let c = m["content"].as_str().unwrap_or("");
            if ttft.is_none() && (!c.is_empty() || m["tool_calls"].is_array()) {
                ttft = Some(ms(t0));
            }
            text.push_str(c);
            if let Some(tc) = m["tool_calls"].as_array().and_then(|a| a.first()) {
                tool = Some((tc["function"]["name"].as_str().unwrap_or("").to_string(), tc["function"]["arguments"].clone()));
            }
            if v["done"] == true {
                prompt_n = v["prompt_eval_count"].as_i64().unwrap_or(0);
                prompt_ms = v["prompt_eval_duration"].as_f64().unwrap_or(0.0) / 1e6;
            }
        }
    }
    Ok(Call { ttft_ms: ttft.unwrap_or(f64::NAN), total_ms: ms(t0), prompt_n, prompt_ms, cached_n: -1, text, tool })
}

/// Ollama-style messages to OpenAI style (tool call ids, arguments as a string). Qwen's own chat template
/// (llama-server `--jinja`) refuses a system message after the first, so the context line is folded into
/// the start of the next message; the prefix before it stays identical, which is what the cache needs.
fn to_openai(messages: &[Value]) -> Vec<Value> {
    let mut folded: Vec<Value> = Vec::new();
    let mut carry = String::new();
    for (i, m) in messages.iter().enumerate() {
        if i > 0 && m["role"] == "system" {
            carry.push_str(m["content"].as_str().unwrap_or(""));
            carry.push_str("\n\n");
            continue;
        }
        let mut m = m.clone();
        if !carry.is_empty() {
            m["content"] = json!(format!("{carry}{}", m["content"].as_str().unwrap_or("")));
            carry.clear();
        }
        folded.push(m);
    }
    folded.iter().map(|m| {
        let mut m = m.clone();
        if let Some(calls) = m["tool_calls"].as_array().cloned() {
            m["tool_calls"] = json!(calls.iter().enumerate().map(|(i, c)| json!({"id": format!("call_{i}"), "type": "function",
                "function": {"name": c["function"]["name"], "arguments": c["function"]["arguments"].to_string()}})).collect::<Vec<_>>());
        }
        if m["role"] == "tool" {
            m.as_object_mut().unwrap().remove("tool_name");
            m["tool_call_id"] = json!("call_0");
        }
        m
    }).collect()
}

async fn llama_call(http: &reqwest::Client, url: &str, messages: &[Value], tools: &Value, temp: f64) -> anyhow::Result<Call> {
    let body = json!({"messages": to_openai(messages), "tools": tools, "stream": true, "cache_prompt": true,
                      "temperature": temp, "top_k": 20, "top_p": 0.95, "presence_penalty": 1.5,
                      "chat_template_kwargs": {"enable_thinking": false}});
    let t0 = Instant::now();
    let resp = http.post(format!("{url}/v1/chat/completions")).json(&body).send().await?.error_for_status()?;
    let mut s = resp.bytes_stream();
    let (mut buf, mut ttft, mut text) = (Vec::new(), None, String::new());
    let (mut name, mut args) = (String::new(), String::new());
    let (mut prompt_n, mut prompt_ms, mut cached_n) = (0, 0.0, 0);
    while let Some(chunk) = s.next().await {
        buf.extend_from_slice(&chunk?);
        while let Some(i) = buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = buf.drain(..=i).collect();
            let line = String::from_utf8_lossy(&line);
            let Some(data) = line.trim().strip_prefix("data: ") else { continue };
            let Ok(v) = serde_json::from_str::<Value>(data) else { continue };
            let d = &v["choices"][0]["delta"];
            let c = d["content"].as_str().unwrap_or("");
            if ttft.is_none() && (!c.is_empty() || d["tool_calls"].is_array()) {
                ttft = Some(ms(t0));
            }
            text.push_str(c);
            if let Some(tc) = d["tool_calls"].as_array().and_then(|a| a.first()) {
                name.push_str(tc["function"]["name"].as_str().unwrap_or(""));
                args.push_str(tc["function"]["arguments"].as_str().unwrap_or(""));
            }
            if let Some(t) = v.get("timings") {
                prompt_n = t["prompt_n"].as_i64().unwrap_or(0);
                prompt_ms = t["prompt_ms"].as_f64().unwrap_or(0.0);
                cached_n = t["cache_n"].as_i64().unwrap_or(0);
            }
        }
    }
    let tool = (!name.is_empty()).then(|| (name, serde_json::from_str(&args).unwrap_or(json!({}))));
    Ok(Call { ttft_ms: ttft.unwrap_or(f64::NAN), total_ms: ms(t0), prompt_n, prompt_ms, cached_n, text, tool })
}

pub async fn run(cfg: &Value, target: &str, runs: usize) -> anyhow::Result<()> {
    let llm = Ollama::new(cfg);
    let picker = tools::select::Picker::new(cfg);
    picker.warm(&llm).await;
    let http = reqwest::Client::new();
    let model = crate::util::cfg_str(cfg, "ollama", "model", "qwen3.5-text:4b").to_string();
    let temp = cfg.get("ollama").and_then(|o| o.get("temperature")).and_then(|v| v.as_f64()).unwrap_or(0.4);
    // `ollama`: the laptop's; `remote`: the home server's through the tunnel the running agent keeps
    // ([ollama.remote]), with its options; anything else: a llama-server URL
    let mut options = json!({"num_ctx": 8192, "temperature": temp});
    let ollama_url = match target {
        "ollama" => Some(crate::util::cfg_str(cfg, "ollama", "url", "http://127.0.0.1:11434").to_string()),
        "remote" => {
            let r = crate::llm::remote_cfg(cfg).ok_or_else(|| anyhow::anyhow!("[ollama.remote] isn't enabled"))?;
            if let Some(n) = r.num_gpu {
                options["num_gpu"] = json!(n);
            }
            Some(format!("http://127.0.0.1:{}", r.local_port))
        }
        _ => None,
    };
    let call = |messages: Vec<Value>, schemas: Value| {
        let (http, model, target, url, options) = (http.clone(), model.clone(), target.to_string(), ollama_url.clone(), options.clone());
        async move {
            match url {
                Some(u) => ollama_call(&http, &u, &model, &messages, &schemas, &options).await,
                None => llama_call(&http, &target, &messages, &schemas, temp).await,
            }
        }
    };
    for run in 0..=runs { // run 0 warms the server (model load, first kernels) and is not reported
        for (i, (text, result)) in TURNS.iter().enumerate() {
            let vec = llm.embed(&[text.to_string()], true).await?.into_iter().next();
            let names = if std::env::var_os("BENCH_ALL_TOOLS").is_some() { None } // experiment: a fixed tool set
                        else { picker.pick(vec.as_deref(), None, &HashSet::new()) };
            let mut messages = vec![json!({"role": "system", "content": crate::orch::system_prompt(names.as_deref())})];
            messages.extend(history());
            messages.push(json!({"role": "system", "content": format!("It is now Sunday 15 November 2026, 21:20. Saber's user folder is C:\\Users\\User.")}));
            messages.push(json!({"role": "user", "content": text}));
            let schemas = tools::schemas(names.as_deref());
            let c1 = call(messages.clone(), schemas.clone()).await?;
            let Some((tname, targs)) = c1.tool.clone() else {
                if run > 0 {
                    println!("{}", json!({"server": target, "run": run, "turn": i, "call": 1, "no_tool": true, "ttft_ms": c1.ttft_ms,
                                          "total_ms": c1.total_ms, "prompt_n": c1.prompt_n, "prompt_ms": c1.prompt_ms, "cached_n": c1.cached_n}));
                }
                continue;
            };
            messages.push(json!({"role": "assistant", "content": c1.text, "tool_calls": [{"function": {"name": tname, "arguments": targs}}]}));
            messages.push(json!({"role": "tool", "tool_name": tname, "content": result}));
            let c2 = call(messages, schemas).await?;
            if run > 0 {
                for (n, c) in [(1, &c1), (2, &c2)] {
                    println!("{}", json!({"server": target, "run": run, "turn": i, "call": n, "tool": tname, "ttft_ms": c.ttft_ms,
                        "total_ms": c.total_ms, "prompt_n": c.prompt_n, "prompt_ms": (c.prompt_ms * 10.0).round() / 10.0,
                        "cached_n": c.cached_n, "reply": c.text.chars().take(60).collect::<String>()}));
                }
            }
        }
    }
    Ok(())
}
