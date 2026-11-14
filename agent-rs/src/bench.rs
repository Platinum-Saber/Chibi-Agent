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
    let path = match llm.local_embedder() { Some(e) => format!("onnx:{}", e.model.display()), None => "ollama".into() };
    let mut r = json!({"path": path, "embed_keep_alive": crate::util::cfg_str(cfg, "ollama", "embed_keep_alive", "30m"),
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

// --- parity: Ollama's vectors against the in-process ones --------------------------------------

fn cos(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>()
        / (a.iter().map(|x| x * x).sum::<f32>().sqrt() * b.iter().map(|x| x * x).sum::<f32>().sqrt()).max(1e-12)
}

fn top(q: &[f32], docs: &[Vec<f32>], k: usize, min: f32) -> Vec<usize> {
    let mut s: Vec<(usize, f32)> = docs.iter().enumerate().map(|(i, d)| (i, cos(q, d))).filter(|(_, c)| *c >= min).collect();
    s.sort_by(|a, b| b.1.total_cmp(&a.1));
    s.into_iter().take(k).map(|(i, _)| i).collect()
}

fn overlap(a: &[usize], b: &[usize]) -> f64 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let inter = a.iter().filter(|x| b.contains(x)).count() as f64;
    inter / (a.len().max(b.len()) as f64)
}

fn stats(v: &[f32]) -> Value {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    json!({"min": s.first(), "median": s.get(s.len() / 2), "mean": s.iter().sum::<f32>() / s.len().max(1) as f32})
}

/// `--parity-embed <memory.db copy>`: the facts and summaries in it, plus fixed queries, embedded by
/// Ollama and in process (with and without the layer norm). Prints numbers only, never the texts.
pub async fn parity(cfg: &Value, db: &std::path::Path) -> anyhow::Result<()> {
    let llm = Ollama::new(cfg);
    let conn = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut docs: Vec<String> = vec![];
    for sql in ["SELECT text FROM facts", "SELECT summary FROM conversations WHERE summary IS NOT NULL AND summary != ''"] {
        let mut st = conn.prepare(sql)?;
        docs.extend(st.query_map([], |r| r.get::<_, String>(0))?.filter_map(|r| r.ok()));
    }
    let fixed = ["What's my favourite colour?", "Where do I work?", "What music do I like?", "What did we talk about yesterday?",
                 "Do I have any pets?", "What am I studying?", "Which games do I play?", "What's my name?",
                 "Remind me what I said about my exams", "What food do I like?"];
    // each stored text also stands in as a query for itself (self-retrieval)
    let queries: Vec<String> = fixed.iter().map(|s| s.to_string()).chain(docs.iter().cloned()).collect();
    let pre = |p: &str, v: &[String]| v.iter().map(|t| format!("{p}{t}")).collect::<Vec<_>>();
    let (dq, qq) = (pre("search_document: ", &docs), pre("search_query: ", &queries));
    let mut od = vec![];
    for c in dq.chunks(16) { od.extend(llm.embed_ollama(c).await?); }
    let mut oq = vec![];
    for c in qq.chunks(16) { oq.extend(llm.embed_ollama(c).await?); }

    let mut out = json!({"docs": docs.len(), "queries": queries.len()});
    for ln in [false, true] {
        let mut c = cfg.clone();
        c["ollama"]["embed_in_process"] = json!(true);
        c["ollama"]["embed_layer_norm"] = json!(ln);
        let e = crate::llm::build_local_embedder(&c, 120.0).ok_or_else(|| anyhow::anyhow!("no local embedder (model or DLL missing)"))?;
        let (ld, lq) = {
            let e2 = e.clone();
            let (dq, qq) = (dq.clone(), qq.clone());
            tokio::task::spawn_blocking(move || -> anyhow::Result<_> {
                let mut ld = vec![]; for c in dq.chunks(16) { ld.extend(e2.embed(c)?); }
                let mut lq = vec![]; for c in qq.chunks(16) { lq.extend(e2.embed(c)?); }
                Ok((ld, lq))
            }).await??
        };
        let dcos: Vec<f32> = od.iter().zip(&ld).map(|(a, b)| cos(a, b)).collect();
        let qcos: Vec<f32> = oq.iter().zip(&lq).map(|(a, b)| cos(a, b)).collect();
        let (mut mixed, mut full) = (vec![], vec![]);
        for (fact_min, k) in [(0.5f32, 8usize), (0.6, 3)] {
            for i in 0..queries.len() {
                let base = top(&oq[i], &od, k, fact_min);
                mixed.push(overlap(&base, &top(&lq[i], &od, k, fact_min))); // new queries against stored vectors
                full.push(overlap(&base, &top(&lq[i], &ld, k, fact_min)));  // after a re-embed
            }
        }
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
        let exact = |v: &[f64]| v.iter().filter(|x| **x >= 0.999).count();
        out[if ln { "layer_norm" } else { "plain" }] = json!({
            "doc_cos": stats(&dcos), "query_cos": stats(&qcos), "pairs_below_0_99": dcos.iter().chain(&qcos).filter(|c| **c < 0.99).count(),
            "retrieval_mixed": {"mean_overlap": mean(&mixed), "identical": exact(&mixed), "of": mixed.len()},
            "retrieval_reembedded": {"mean_overlap": mean(&full), "identical": exact(&full), "of": full.len()}});
    }
    println!("{out}");
    Ok(())
}
