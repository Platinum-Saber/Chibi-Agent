//! `raphael-agent.exe --bench-embed [--wait-unload]`: times the embedding path the config selects,
//! with the agent's own code, and prints one JSON line (docs/perf-report-2026-11-11.md, step 2).
//! Run it with Raphael quit and Ollama up; it starts nothing else.
//!   cold query (model unloaded first), warm query (median of 10), warm tool-family batch (median of 5),
//!   the embedding runner's private memory, and with --wait-unload how long until it leaves.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::llm::Ollama;
use crate::procs;
use crate::tools::select::FAMILIES;

const QUERY: &str = "What's my favourite colour?";

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

fn ms(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 1e4).round() / 10.0
}

/// Ollama's runner processes (not the server): new since `before`, or any llama/runner process.
fn runners(before: &HashSet<u32>) -> Vec<procs::Row> {
    procs::snapshot().into_iter().filter(|r| {
        let name = r.1.to_lowercase();
        let cmd = r.3.to_lowercase();
        (name.contains("llama") || (name.contains("ollama") && cmd.contains("runner"))) && !before.contains(&r.0)
    }).collect()
}

fn private_mb() -> f64 {
    let me = std::process::id();
    procs::snapshot().iter().find(|r| r.0 == me).map(|r| (r.5 as f64 / 1048576.0).round()).unwrap_or(0.0)
}

pub async fn embed(cfg: &Value, wait_unload: bool) -> anyhow::Result<()> {
    let llm = Ollama::new(cfg);
    let families: Vec<String> = FAMILIES.iter().map(|(_, _, d)| d.to_string()).collect();
    let mut r = json!({"path": "ollama", "embed_keep_alive": crate::util::cfg_str(cfg, "ollama", "embed_keep_alive", crate::util::cfg_str(cfg, "ollama", "keep_alive", "120s")),
                       "agent_private_mb_start": private_mb()});

    llm.unload_embed().await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    let before: HashSet<u32> = procs::snapshot().iter().map(|r| r.0).collect();
    let t = Instant::now();
    let v = llm.embed(&[QUERY.to_string()], true).await?;
    r["cold_query_ms"] = json!(ms(t));
    r["dims"] = json!(v[0].len());
    r["norm"] = json!((v[0].iter().map(|x| x * x).sum::<f32>()).sqrt());

    let mut q = vec![];
    for _ in 0..10 {
        let t = Instant::now();
        llm.embed(&[QUERY.to_string()], true).await?;
        q.push(ms(t));
    }
    r["warm_query_ms"] = json!(median(q));
    let mut b = vec![];
    for _ in 0..5 {
        let t = Instant::now();
        llm.embed(&families, false).await?;
        b.push(ms(t));
    }
    r["warm_batch_ms"] = json!(median(b));
    r["batch_size"] = json!(families.len());
    r["agent_private_mb_loaded"] = json!(private_mb());

    let run = runners(&before);
    r["runner"] = json!(run.iter().map(|p| json!({"pid": p.0, "exe": p.1, "private_mb": (p.5 as f64 / 1048576.0).round(),
                                                  "ws_mb": (p.6 as f64 / 1048576.0).round()})).collect::<Vec<_>>());
    if wait_unload {
        let pids: Vec<u32> = run.iter().map(|p| p.0).collect();
        let t = Instant::now();
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let alive: HashSet<u32> = procs::snapshot().iter().map(|r| r.0).collect();
            if !pids.iter().any(|p| alive.contains(p)) || t.elapsed() > Duration::from_secs(2400) {
                r["runner_gone_after_s"] = json!(t.elapsed().as_secs());
                break;
            }
        }
    }
    println!("{r}");
    Ok(())
}
