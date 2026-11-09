//! notifywatch.py: Windows toasts, labelled for the briefing and the cloud. Polled through the
//! WinRT UserNotificationListener (the change event needs package identity); one listing takes
//! 6-9 s, so it runs on a blocking thread. Only new toasts get their text read (each is a
//! cross-process call), as in native/src/toasts.rs.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use windows::UI::Notifications::Management::UserNotificationListener;
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};

use crate::mail_labels::{self, MailIn};
use crate::memory::{now, NotifRow};
use crate::orch::{Agent, NOTICE_LABELS};
use crate::{info, warn};

const BACKLOG_S: f64 = 2.0 * 3600.0;
const KEEP_S: f64 = 2.0 * 86400.0;
const CLOUD_MAX: usize = 3;

pub struct Toast {
    pub id: u32,
    pub app: String,
    pub title: String,
    pub body: String,
    pub created: f64, // unix seconds
}

impl Toast {
    /// ids may repeat after a reboot; the time keeps keys apart
    pub fn key(&self) -> String {
        format!("{}:{}", self.id, self.created.trunc() as i64)
    }
}

fn init_winrt() {
    // the blocking pool's threads: a multithreaded apartment (already set is fine)
    unsafe {
        let _ = windows::Win32::System::WinRT::RoInitialize(windows::Win32::System::WinRT::RO_INIT_MULTITHREADED);
    }
}

fn access_name(code: i32) -> &'static str {
    match code {
        0 => "unspecified",
        1 => "allowed",
        2 => "denied",
        _ => "unknown",
    }
}

/// UserNotificationListener access: allowed | denied | unspecified | unknown (on any error).
pub fn access(ask: bool) -> String {
    init_winrt();
    let r = (|| -> windows::core::Result<i32> {
        let l = UserNotificationListener::Current()?;
        Ok(if ask { l.RequestAccessAsync()?.get()?.0 } else { l.GetAccessStatus()?.0 })
    })();
    match r {
        Ok(c) => access_name(c).into(),
        Err(e) => {
            warn!("notifywatch", "notification access: {e}");
            "unknown".into()
        }
    }
}

/// The toasts in the action center; for keys in `skip` only id and time are read.
pub fn list(skip: &HashSet<String>) -> windows::core::Result<Vec<Toast>> {
    init_winrt();
    let l = UserNotificationListener::Current()?;
    let items = l.GetNotificationsAsync(NotificationKinds::Toast)?.get()?;
    let generic = KnownNotificationBindings::ToastGeneric()?;
    let mut out = Vec::with_capacity(items.Size().unwrap_or(0) as usize);
    for n in items {
        let Ok(id) = n.Id() else { continue };
        let Ok(t) = n.CreationTime() else { continue };
        let created = t.UniversalTime as f64 / 1e7 - 11_644_473_600.0; // 100 ns ticks since 1601
        let blank = Toast { id, app: String::new(), title: String::new(), body: String::new(), created };
        if skip.contains(&blank.key()) {
            out.push(blank);
            continue;
        }
        let detail = (|| -> windows::core::Result<(String, Vec<String>)> {
            let binding = n.Notification()?.Visual()?.GetBinding(&generic)?;
            let texts = binding.GetTextElements()?.into_iter().map(|e| e.Text().map(|s| s.to_string()))
                .collect::<windows::core::Result<Vec<_>>>()?;
            Ok((n.AppInfo()?.DisplayInfo()?.DisplayName()?.to_string(), texts))
        })();
        if let Ok((app, texts)) = detail { // no app info or generic binding: nothing to label
            let title = texts.first().cloned().unwrap_or_default();
            out.push(Toast { id, app, title, body: texts.get(1..).unwrap_or(&[]).join(" "), created });
        }
    }
    Ok(out)
}

/// NotifyWatch.cloud_items: newest first, urgent and reply toasts of the last day that no
/// briefing has covered, one per sender.
pub fn cloud_items(rows: &[NotifRow]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for r in rows.iter().rev() {
        let item = if r.title.is_empty() { r.app.clone() } else { format!("{}: {}", r.app, r.title) };
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out.truncate(CLOUD_MAX);
    out
}

struct Watch {
    agent: Arc<Agent>,
    ignore: HashSet<String>,
    cap: usize,
    started: f64,
    seen: HashSet<String>, // keys settled this run: stored, ignored or backlog
}

impl Watch {
    async fn refresh_access(&self, ask: bool) -> String {
        let a = tokio::task::spawn_blocking(move || access(ask)).await.unwrap_or_else(|_| "unknown".into());
        self.agent.set_notif_access(&a);
        a
    }

    /// NotifyWatch.poll: list, label and store the new toasts; returns how many were labelled.
    async fn poll(&mut self) -> usize {
        let Some(mem) = self.agent.mem.clone() else { return 0 };
        if self.agent.notif_access() != "allowed" || self.agent.gaming() {
            return 0;
        }
        let skip = self.seen.clone();
        let toasts = match tokio::task::spawn_blocking(move || list(&skip)).await {
            Ok(Ok(t)) => t,
            Ok(Err(e)) => {
                warn!("notifywatch", "notification watch: {e}");
                return 0;
            }
            Err(_) => return 0,
        };
        let mut fresh: Vec<&Toast> = toasts.iter().filter(|t| !self.seen.contains(&t.key())).collect();
        fresh.sort_by(|a, b| a.created.total_cmp(&b.created));
        let known = mem.known_notif_keys(&fresh.iter().map(|t| t.key()).collect::<Vec<_>>());
        let backlog = self.started - BACKLOG_S;
        let today = chrono::Local::now().format("%A %d %B %Y").to_string();
        let (mut asked, mut done) = (0, 0);
        for t in &fresh {
            let key = t.key();
            if known.contains(&key) || self.ignore.contains(&t.app.to_lowercase()) || t.created < backlog {
                self.seen.insert(key);
                continue;
            }
            if self.agent.is_busy() || self.agent.gaming() { // Saber's turn goes first; the rest wait
                break;
            }
            let item = MailIn { key: key.clone(), sender_name: t.app.clone(), sender_addr: String::new(),
                                subject: t.title.clone(), snippet: t.body.clone() };
            let (label, reason) = if asked < self.cap {
                asked += 1;
                mail_labels::label(&self.agent.llm, &item, &today, "notification").await
            } else { // a flood (a busy chat) must not hold Ollama for minutes
                let (l, r) = mail_labels::rules_fallback(&item);
                (l.to_string(), r.to_string())
            };
            mem.add_notif(&NotifRow { key: key.clone(), app: t.app.chars().take(80).collect(), title: t.title.chars().take(200).collect(),
                                      received: t.created, label, reason, state: "new".into() });
            self.seen.insert(key);
            done += 1;
        }
        let current: HashSet<String> = toasts.iter().map(|t| t.key()).collect();
        self.seen.retain(|k| current.contains(k)); // dismissed toasts never come back
        if done > 0 {
            info!("notifywatch", "notifications: {} unseen, {done} labelled", fresh.len() - known.len());
        }
        mem.prune_notif(now() - KEEP_S);
        done
    }
}

/// NotifyWatch._run: every poll_seconds (first poll 2 min in), and the cloud every 15 s.
pub async fn watch(agent: Arc<Agent>, cfg: Value) {
    if agent.mem.is_none() {
        return;
    }
    let n = cfg.get("notifications");
    let period = n.and_then(|c| c.get("poll_seconds")).and_then(|v| v.as_f64()).unwrap_or(60.0);
    let ignore = n.and_then(|c| c.get("ignore_apps")).and_then(|v| v.as_array()).cloned().unwrap_or_default()
        .iter().filter_map(|a| a.as_str().map(|s| s.to_lowercase())).collect();
    let cap = n.and_then(|c| c.get("max_labels_per_poll")).and_then(|v| v.as_u64()).unwrap_or(5) as usize;
    let mut w = Watch { agent: agent.clone(), ignore, cap, started: now(), seen: HashSet::new() };
    let mut last_poll = now() - period + 120.0; // her start-up loads and the mail poll go first
    w.refresh_access(false).await; // so the tray shows the real state from the start
    loop {
        if now() - last_poll >= period && !agent.gaming() && !agent.is_busy() {
            if agent.notif_access() != "allowed" { // Saber may turn it on in Settings at any time
                w.refresh_access(false).await;
            }
            w.poll().await;
            last_poll = now();
        }
        if let Some(mem) = agent.mem.as_deref() {
            agent.set_cloud(cloud_items(&mem.notif_since(now() - 86400.0, &NOTICE_LABELS, &["new"])));
        }
        tokio::time::sleep(Duration::from_secs(15)).await;
    }
}

/// The tray's "Allow notification access": ask Windows; if it isn't allowed, open its settings page.
pub async fn ask_access(agent: Arc<Agent>) {
    let a = tokio::task::spawn_blocking(|| access(true)).await.unwrap_or_else(|_| "unknown".into());
    agent.set_notif_access(&a);
    if a != "allowed" {
        crate::tools::shell_open("ms-settings:privacy-notifications");
    }
    agent.push_state();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(app: &str, title: &str) -> NotifRow {
        NotifRow { key: format!("{app}{title}"), app: app.into(), title: title.into(), received: 0.0,
                   label: "reply".into(), reason: String::new(), state: "new".into() }
    }

    #[test]
    fn cloud_is_newest_first_one_per_sender() {
        let rows = [row("WhatsApp", "Nimal"), row("Teams", ""), row("WhatsApp", "Kasun"), row("WhatsApp", "Nimal"), row("Discord", "x")];
        assert_eq!(cloud_items(&rows), vec!["Discord: x", "WhatsApp: Nimal", "WhatsApp: Kasun"]);
    }

    #[test]
    fn keys_like_python() {
        let t = Toast { id: 7, app: String::new(), title: String::new(), body: String::new(), created: 1793044800.9 };
        assert_eq!(t.key(), "7:1793044800");
    }

    /// Lists the real action center (needs notification access): cargo test --release live_toasts -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_toasts() {
        println!("access: {}", access(false));
        let toasts = list(&HashSet::new()).unwrap();
        println!("{} toasts; apps: {:?}", toasts.len(), toasts.iter().map(|t| t.app.as_str()).collect::<HashSet<_>>());
    }
}
