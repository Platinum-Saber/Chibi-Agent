//! memory/__init__.py extract_due/_extract: finished conversations (quiet for 5 minutes, or all
//! of them at quit) are mined for durable facts about Saber and a one-sentence summary, which
//! later turns recall. Every 60 s, as main.py's _mine_memories does.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::llm::Ollama;
use crate::memory::{now, Memory, IDLE_S};
use crate::{info, warn};

const EXTRACT_PROMPT: &str = r#"You maintain long-term memory for Raphael, a desktop companion, about her user Saber.
Today is {today}. From what Saber said below, list durable facts about Saber worth remembering for weeks: preferences, people, projects, routines, yearly dates such as birthdays, how Saber likes things done. Each fact is one short sentence that starts with "Saber" and uses the name Saber, never he, she or they.
Do NOT store: small talk, one-off requests or tasks (reminders, opening apps, questions asked once), the time or date, or one-off events that are over within days (an exam, a meeting, a deadline or an appointment on a set day: the calendar and reminders keep those). Never write today, tonight, tomorrow, yesterday or next week in a fact. Return at most 6 facts, or none.
Also write a one-sentence summary of what Saber talked about. Never use a pronoun for Saber (no he/she/his/her/they/their): repeat the name, e.g. "Saber mentioned that Saber's sister is visiting."

What Saber said (Raphael's replies are left out):
{conversation}"#;

fn schema() -> Value {
    json!({"type": "object", "properties": {"facts": {"type": "array", "items": {"type": "string"}}, "summary": {"type": "string"}},
           "required": ["facts", "summary"]})
}

/// The transcript the model reads: the last 6000 characters.
pub fn transcript(msgs: &[(String, String)]) -> String {
    let convo = msgs.iter().map(|(r, c)| format!("{}: {c}", if r == "user" { "Saber" } else { "Raphael" })).collect::<Vec<_>>().join("\n");
    let n = convo.chars().count();
    if n > 6000 { convo.chars().skip(n - 6000).collect() } else { convo }
}

/// Only what Saber said: all the model mining a conversation gets to read. Raphael's replies
/// repeat what she read in mail, files, web pages and on the screen, and with them in the prompt
/// the model stored that as facts about Saber ("Saber is interested in buying teal paint" from a
/// file she read out, smoke.py 2026-11-10) however the prompt forbade it. Facts and summaries are
/// recalled into later prompts for good, so planted text must not reach them.
pub fn saber_lines(msgs: &[(String, String)]) -> String {
    let own: Vec<(String, String)> = msgs.iter().filter(|(r, _)| r == "user").cloned().collect();
    transcript(&own)
}

/// The facts and summary from the model's reply (at most 6 non-empty facts).
pub fn parse(out: &Value) -> (Vec<String>, String) {
    let facts = out["facts"].as_array().cloned().unwrap_or_default().iter()
        .filter_map(|f| f.as_str().map(str::trim).filter(|f| !f.is_empty()).map(String::from)).take(6).collect();
    (facts, out["summary"].as_str().unwrap_or("").trim().to_string())
}

/// A fact pinned to the day it was said ("an exam tomorrow"): stored, it stays "tomorrow" for good and
/// came back as upcoming days after the exam (2026-11-15). The prompt forbids them; this drops what
/// slips through.
pub fn relative_in_time(fact: &str) -> bool {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(
        r"(?i)\b(today|tonight|tomorrow|yesterday|this (morning|afternoon|evening|week|weekend)|next (week|month|weekend|monday|tuesday|wednesday|thursday|friday|saturday|sunday)|last night|in (a|an|two|three|\d+) (hours?|days?))\b").unwrap());
    RE.is_match(fact)
}

async fn extract(llm: &Ollama, mem: &Memory, cid: i64) -> bool {
    let msgs = mem.messages(cid);
    let convo = saber_lines(&msgs);
    let (mut facts, mut summary) = (Vec::new(), String::new());
    if !convo.trim().is_empty() {
        let today = chrono::Local::now().format("%A %Y-%m-%d").to_string();
        match llm.complete_json(&EXTRACT_PROMPT.replace("{today}", &today).replace("{conversation}", &convo), &schema()).await {
            Ok(out) => {
                (facts, summary) = parse(&out);
                let n = facts.len();
                facts.retain(|f| !relative_in_time(f));
                if facts.len() < n {
                    info!("memory", "conversation {cid}: {} fact(s) tied to the day dropped", n - facts.len());
                }
            }
            Err(e) => {
                warn!("memory", "extraction failed for conversation {cid}: {e}");
                return false; // stays unextracted; retried next time
            }
        }
    }
    for f in &facts {
        let text = format!("{}.", f.trim().trim_end_matches('.'));
        match llm.embed(&[text.clone()], false).await {
            Ok(v) if !v.is_empty() => { mem.store_fact(&text, &v[0], &format!("conversation:{cid}")); }
            _ => {
                warn!("memory", "extraction failed for conversation {cid}: the embedding model");
                return false;
            }
        }
    }
    let vec = if summary.is_empty() { None } else { llm.embed(&[summary.clone()], false).await.ok().and_then(|v| v.into_iter().next()) };
    mem.set_summary(cid, &summary, vec.as_deref());
    info!("memory", "conversation {cid}: {} facts, a summary of {} chars", facts.len(), summary.chars().count());
    true
}

/// Memory.extract_due: every finished conversation (quiet for IDLE_S, or all if `force`).
pub async fn extract_due(llm: &Ollama, mem: &Memory, force: bool) -> usize {
    let t = now();
    let before = if force { t + 1.0 } else { t - IDLE_S };
    let (live, last) = mem.live_conversation();
    let mut done = 0;
    for cid in mem.unextracted(before) {
        if Some(cid) == live && !force && now() - last < IDLE_S {
            continue;
        }
        if extract(llm, mem, cid).await {
            mem.end_conversation(cid);
            done += 1;
        }
    }
    done
}

/// main._mine_memories: every 60 s, when she isn't busy (Ollama runs one request at a time).
pub async fn run(agent: Arc<crate::orch::Agent>) {
    let Some(mem) = agent.mem.clone() else { return };
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        if agent.is_busy() || agent.gaming() {
            continue;
        }
        extract_due(&agent.llm, &mem, false).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facts_tied_to_the_day_are_dropped() {
        // the fact that brought back an exam that was over (memory.db #113, 2026-11-09)
        assert!(relative_in_time("Saber has an exam scheduled from 09:00 to 11:00 tomorrow in CS4533."));
        assert!(relative_in_time("Saber is meeting Nimi next Friday."));
        assert!(relative_in_time("Saber has a deadline in 3 days."));
        assert!(!relative_in_time("Saber's favourite colour is teal."));
        assert!(!relative_in_time("Saber studies parallel and concurrent programming."));
        assert!(!relative_in_time("Saber's birthday is on 12 March."));
    }

    #[test]
    fn transcript_and_reply() {
        let msgs = vec![("user".to_string(), "My sister Nimi visits on Friday".to_string()), ("assistant".to_string(), "Noted.".to_string())];
        assert_eq!(transcript(&msgs), "Saber: My sister Nimi visits on Friday\nRaphael: Noted.");
        let long = vec![("user".to_string(), "x".repeat(7000))];
        assert_eq!(transcript(&long).chars().count(), 6000);
        let (f, s) = parse(&json!({"facts": ["Saber's sister is Nimi.", "  ", 3, "a", "b", "c", "d", "e", "f"], "summary": " Talked about Nimi. "}));
        assert_eq!(f.len(), 6);
        assert_eq!(f[0], "Saber's sister is Nimi.");
        assert_eq!(s, "Talked about Nimi.");
        assert!(EXTRACT_PROMPT.contains("{conversation}"));
        assert_eq!(saber_lines(&msgs), "Saber: My sister Nimi visits on Friday");
    }
}
