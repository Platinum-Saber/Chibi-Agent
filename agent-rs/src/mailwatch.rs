//! mailwatch.py: mail polling, urgent-mail warnings and the morning briefing.
//! - Every poll_minutes, new inbox mail from every account is labelled one mail at a time
//!   (mail_labels: rules first, then the model) and stored without its text. A new urgent mail
//!   is announced once, outside quiet hours, never while gaming or mid-turn, and only while it is
//!   under 2 hours old; otherwise it waits for the briefing. Polling pauses in gaming mode.
//! - Once a day, the morning briefing: on the first start after morning_after, or at morning_at
//!   if she was already running.

use std::sync::Arc;
use std::time::Duration;

use chrono::{Local, NaiveDateTime, NaiveTime, TimeDelta};
use serde_json::Value;

use crate::briefing::{urgent_sentences, Mail};
use crate::google;
use crate::mail_labels::{self, MailIn};
use crate::memory::{now, MailRow};
use crate::orch::{local, Agent};
use crate::tools::google as gtools;
use crate::{info, warn};

const WATCH_QUERY: &str = "in:inbox newer_than:1d -category:promotions -category:social -category:forums";
const ANNOUNCE_WITHIN_S: f64 = 2.0 * 3600.0;
const MORNING_KEY: &str = "morning_briefed";

fn hm(s: &str) -> NaiveTime {
    NaiveTime::parse_from_str(s.trim(), "%H:%M").unwrap_or(NaiveTime::MIN)
}

/// mailwatch.in_quiet_hours: a range that may wrap midnight.
pub fn in_quiet_hours(now: NaiveDateTime, from: &str, to: &str) -> bool {
    let (start, end, t) = (hm(from), hm(to), now.time());
    if start > end { t >= start || t < end } else { start <= t && t < end }
}

fn cfg_s(cfg: &Value, k: &str, d: &str) -> String {
    cfg.get("briefing").and_then(|b| b.get(k)).and_then(|v| v.as_str()).unwrap_or(d).to_string()
}

struct Watch {
    agent: Arc<Agent>,
    cfg: Value,
    started: f64,
}

impl Watch {
    fn quiet(&self, t: NaiveDateTime) -> bool {
        in_quiet_hours(t, &cfg_s(&self.cfg, "quiet_from", "23:00"), &cfg_s(&self.cfg, "quiet_to", "07:00"))
    }

    /// MailWatch.poll: fetch, label and store new mail; returns how many were labelled.
    async fn poll(&self) -> usize {
        let Some(mem) = self.agent.mem.clone() else { return 0 };
        let emails = google::accounts();
        if emails.is_empty() || self.agent.gaming() {
            return 0;
        }
        let (found, problems) = google::each_account(&emails, |e| gtools::list_account(e, WATCH_QUERY.to_string())).await;
        for p in problems { // names the account only, never mail text
            warn!("mailwatch", "mail poll: {}", p.split(':').next().unwrap_or(""));
        }
        let all: Vec<(String, String, Value)> = found.into_iter()
            .flat_map(|(e, ms)| ms.into_iter().map(move |m| (format!("{e}:{}", m["id"].as_str().unwrap_or("")), e.clone(), m)))
            .collect();
        let known = mem.known_mail_keys(&all.iter().map(|x| x.0.clone()).collect::<Vec<_>>());
        let new: Vec<&(String, String, Value)> = all.iter().filter(|x| !known.contains(&x.0)).collect();
        let today = Local::now().format("%A %d %B %Y").to_string();
        let mut done = 0;
        for (key, email, m) in &new {
            if self.agent.is_busy() { // Ollama runs one request at a time: Saber's turn goes first;
                break;                // the rest stay unstored, so the next poll labels them
            }
            let h = gtools::headers(m);
            let from = h.get("from").cloned().unwrap_or_default();
            let mail = MailIn { key: key.clone(), sender_name: gtools::sender_name(&from), sender_addr: gtools::sender_addr(&from),
                                subject: h.get("subject").cloned().unwrap_or_default(), snippet: m["snippet"].as_str().unwrap_or("").to_string() };
            let (label, reason) = mail_labels::label(&self.agent.llm, &mail, &today, "email").await;
            mem.add_mail(&MailRow { key: key.clone(), account: email.clone(), sender: mail.sender_name.clone(),
                                    subject: mail.subject.chars().take(200).collect(), received: gtools::received(m),
                                    label, reason, state: "new".into() });
            done += 1;
        }
        if !new.is_empty() {
            info!("mailwatch", "mail poll: {} new, {done} labelled", new.len());
        }
        mem.prune_mail(now() - 7.0 * 86400.0);
        done
    }

    /// MailWatch.warn: urgent mail since she started, under 2 h old, not yet announced.
    fn warn(&self) {
        let Some(mem) = self.agent.mem.as_deref() else { return };
        let rows = mem.mail_since(self.started.max(now() - ANNOUNCE_WITHIN_S), &["urgent"], &["new"]);
        if rows.is_empty() || self.agent.gaming() || self.agent.is_busy() || self.quiet(Local::now().naive_local()) {
            return;
        }
        let mails: Vec<Mail> = rows.iter().map(|r| Mail { key: r.key.clone(), sender: r.sender.clone(), subject: r.subject.clone(),
                                                           label: r.label.clone(), at: local(r.received) }).collect();
        let sentences = urgent_sentences(&mails);
        if !sentences.is_empty() {
            let items: Vec<String> = mails.iter().map(|m| format!("{}: {}", m.sender, m.subject)).collect();
            self.agent.report(&sentences, "Urgent mail", &items, true);
        }
        mem.set_mail_state(&rows.iter().map(|r| r.key.clone()).collect::<Vec<_>>(), "announced");
    }

    /// MorningBriefing.due
    fn morning_due(&self, started: NaiveDateTime) -> bool {
        let Some(mem) = self.agent.mem.as_deref() else { return false };
        let n = Local::now().naive_local();
        if mem.get_kv(MORNING_KEY) == n.date().to_string() {
            return false;
        }
        let (after, at) = (hm(&cfg_s(&self.cfg, "morning_after", "06:00")), hm(&cfg_s(&self.cfg, "morning_at", "07:30")));
        if n.time() < after {
            return false;
        }
        let first_seen = if started.date() == n.date() { started } else { n.date().and_hms_opt(0, 0, 0).unwrap_or(n) };
        let when = if first_seen.time() < after { n.date().and_time(at) } else { first_seen + TimeDelta::seconds(10) };
        if n < when {
            return false;
        }
        !(self.agent.gaming() || self.quiet(n) || self.agent.is_busy()) && self.agent.voice_ready()
    }

    async fn morning(&self) {
        let Some(mem) = self.agent.mem.as_deref() else { return };
        let n = Local::now().naive_local();
        mem.set_kv(MORNING_KEY, &n.date().to_string());
        let b = self.agent.brief(n).await;
        let titles: Vec<String> = b.items.iter().map(|i| i.title.clone()).collect();
        self.agent.report(&b.sentences, "Morning status report", &titles, false);
    }
}

/// MailWatch._run and MorningBriefing._run together: mail every poll_minutes (first poll 90 s
/// in), warnings every 30 s, the morning briefing checked every 15 s.
pub async fn watch(agent: Arc<Agent>, cfg: Value) {
    if agent.mem.is_none() {
        return;
    }
    let w = Watch { agent: agent.clone(), cfg: cfg.clone(), started: now() };
    let started = Local::now().naive_local();
    let period = 60.0 * cfg.get("briefing").and_then(|b| b.get("poll_minutes")).and_then(|v| v.as_f64()).unwrap_or(5.0);
    let mut last_poll = now() - period + 90.0; // her start-up loads come first
    let mut tick = 0u64;
    loop {
        if w.morning_due(started) {
            w.morning().await;
        }
        if tick % 2 == 0 {
            if now() - last_poll >= period && !agent.gaming() && !agent.is_busy() {
                w.poll().await;
                last_poll = now();
            }
            w.warn(); // held back by quiet hours or gaming, it goes out when allowed
        }
        tick += 1;
        tokio::time::sleep(Duration::from_secs(15)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn quiet_hours_wrap_midnight() {
        let at = |h, m| NaiveDate::from_ymd_opt(2026, 11, 9).unwrap().and_hms_opt(h, m, 0).unwrap();
        assert!(in_quiet_hours(at(23, 30), "23:00", "07:00"));
        assert!(in_quiet_hours(at(6, 59), "23:00", "07:00"));
        assert!(!in_quiet_hours(at(7, 0), "23:00", "07:00"));
        assert!(!in_quiet_hours(at(12, 0), "23:00", "07:00"));
        assert!(in_quiet_hours(at(13, 0), "12:00", "14:00") && !in_quiet_hours(at(14, 0), "12:00", "14:00"));
    }
}
