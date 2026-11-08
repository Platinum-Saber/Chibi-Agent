//! The prototype's tools (agent/chibi_agent/tools/): the same names, descriptions and parameters
//! as the Python registry, so the model sees the same schemas. Side-effect tools go through the
//! confirmation gate (orch.rs). The rest of the registry stays with the Python agent.

use std::os::windows::process::CommandExt;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine;
use chrono::{Local, NaiveDateTime, TimeZone};
use serde_json::{json, Map, Value};

#[path = "../../native/src/when.rs"]
mod when;

use crate::llm::Ollama;
use crate::memory::Memory;

const NO_WINDOW: u32 = 0x0800_0000;

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub params: &'static [(&'static str, &'static str, bool)],
    pub confirm: bool,
}

pub const TOOLS: &[Tool] = &[
    Tool { name: "get_time", description: "The exact current date and time.", params: &[], confirm: false },
    Tool { name: "open_app", description: "Open an application by name.", params: &[("name", "App name, e.g. 'Spotify'", true)], confirm: true },
    Tool { name: "remember", description: "Store a lasting fact about Saber.",
           params: &[("fact", "One short sentence, e.g. 'Saber's sister is called Nimi'", true)], confirm: true },
    Tool { name: "recall_memory", description: "Look up what you remember.", params: &[("topic", "What to look up", true)], confirm: false },
    Tool { name: "set_reminder", description: "Set a reminder or timer.",
           params: &[("text", "What to remind about", true), ("when", "When, in Saber's words: 'in 20 minutes', 'at 6 pm', 'tomorrow 9am'", true)],
           confirm: true },
    Tool { name: "look_at_screen", description: "See Saber's screen: for 'look at this', 'what's this' or a question about it.",
           params: &[("question", "What to look for", true)], confirm: false },
    Tool { name: "run_shell", description: "Run PowerShell (not cmd syntax).", params: &[("command", "The full command line", true)], confirm: true },
];

pub fn get(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

pub fn schemas() -> Value {
    Value::Array(TOOLS.iter().map(|t| {
        let props: Map<String, Value> = t.params.iter().map(|(k, d, _)| (k.to_string(), json!({"type": "string", "description": d}))).collect();
        let req: Vec<&str> = t.params.iter().filter(|p| p.2).map(|p| p.0).collect();
        json!({"type": "function", "function": {"name": t.name, "description": t.description,
               "parameters": {"type": "object", "properties": props, "required": req}}})
    }).collect())
}

pub fn listing() -> Vec<(&'static str, &'static str)> {
    TOOLS.iter().map(|t| (t.name, t.description)).collect()
}

/// The confirm card's line (each tool's `summary` in the Python registry).
pub fn summary(name: &str, args: &Map<String, Value>) -> String {
    let a = |k: &str| args.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    match name {
        "open_app" => format!("Open {}", a("name")),
        "run_shell" => format!("Run: {}", a("command")),
        _ => format!("{name} {{{}}}", args.iter().map(|(k, v)| format!("'{k}': '{}'", v.as_str().unwrap_or(""))).collect::<Vec<_>>().join(", ")),
    }
}

pub struct Outcome {
    pub text: String,
    pub failed: bool,
    pub untrusted: bool,
    pub image_b64: Option<String>,
}

fn ok(text: impl Into<String>) -> Outcome {
    Outcome { text: text.into(), failed: false, untrusted: false, image_b64: None }
}

/// Run one tool (after the gate). `args` are strings, checked against its parameters.
pub async fn run(name: &str, args: &Map<String, Value>, llm: &Ollama, memory: Option<&Memory>) -> Outcome {
    let a = |k: &str| args.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    match name {
        "get_time" => ok(Local::now().format("%A %d %B %Y, %H:%M").to_string()),
        "open_app" => {
            let q = a("name");
            match tokio::task::spawn_blocking(move || open_app(&q)).await {
                Ok(o) => o,
                Err(e) => Outcome { text: format!("open_app failed: {e}"), failed: true, untrusted: false, image_b64: None },
            }
        }
        "remember" => {
            let Some(mem) = memory else { return ok("Memory is unavailable.") };
            let fact = a("fact");
            let text = format!("{}.", fact.trim().trim_end_matches('.'));
            match llm.embed(&[text.clone()], false).await {
                Ok(v) if !v.is_empty() => ok(format!("Remembered ({}): {fact}", mem.store_fact(&text, &v[0], "told"))),
                Ok(_) | Err(_) => Outcome { text: "Memory is unavailable.".into(), failed: true, untrusted: false, image_b64: None },
            }
        }
        "recall_memory" => {
            let Some(mem) = memory else { return ok("Memory is unavailable.") };
            match llm.embed(&[a("topic")], true).await {
                Ok(v) if !v.is_empty() => {
                    let hits = mem.search_facts(&v[0], 8, 0.45);
                    ok(if hits.is_empty() { "Nothing remembered about that.".to_string() }
                       else { hits.iter().map(|h| format!("- {}", h.text)).collect::<Vec<_>>().join("\n") })
                }
                _ => ok("Memory is unavailable."),
            }
        }
        "set_reminder" => {
            let Some(mem) = memory else { return ok("Reminders are unavailable.") };
            let (text, phrase) = (a("text"), a("when"));
            match parse_when(&phrase, Local::now().naive_local()) {
                Some(due) => {
                    let ts = Local.from_local_datetime(&due).earliest().map(|d| d.timestamp_millis() as f64 / 1000.0).unwrap_or(0.0);
                    mem.add_reminder(&text, ts);
                    REMINDERS_CHANGED.notify_one();
                    ok(format!("Reminder set for {}: {text}", say_when(ts, None)))
                }
                None => ok(format!("I could not understand the time '{phrase}'. Ask Saber for a clearer time.")),
            }
        }
        "look_at_screen" => {
            let q = a("question");
            match tokio::task::spawn_blocking(crate::screen::capture_png_b64).await {
                Ok(Ok(b64)) => Outcome { text: format!("Screenshot attached for: {q}"), failed: false, untrusted: true, image_b64: Some(b64) },
                Ok(Err(e)) => Outcome { text: format!("The screen capture failed: {e}"), failed: true, untrusted: false, image_b64: None },
                Err(e) => Outcome { text: format!("The screen capture failed: {e}"), failed: true, untrusted: false, image_b64: None },
            }
        }
        "run_shell" => {
            let cmd = a("command");
            match tokio::task::spawn_blocking(move || run_shell(&cmd)).await {
                Ok(o) => o,
                Err(e) => Outcome { text: format!("run_shell failed: {e}"), failed: true, untrusted: false, image_b64: None },
            }
        }
        _ => ok(format!("Error: there is no tool named {name}.")),
    }
}

pub static REMINDERS_CHANGED: tokio::sync::Notify = tokio::sync::Notify::const_new();

// --- reminders: schedulers.parse_when / say_when ----------------------------------------------
pub fn parse_when(text: &str, now: NaiveDateTime) -> Option<NaiveDateTime> {
    let without_next = regex::Regex::new(r"(?i)\bnext\s+").unwrap().replace_all(text, "").to_string();
    for cand in [text.to_string(), without_next] {
        let (known, t) = when::parse(&cand, now);
        if !known {
            continue; // Python asks dateparser here; this prototype only knows her usual phrases
        }
        if let Some(mut w) = t {
            if w <= now && w.date() == now.date() && cand.chars().any(|c| c.is_ascii_digit()) {
                w += chrono::Duration::days(1); // "at 6 am" said at 7 am means tomorrow
            }
            return (w > now).then_some(w);
        }
        // no time in this candidate (dateparser's None): try the next, as parse_when does
    }
    None
}

fn clock(d: &chrono::DateTime<Local>) -> String {
    d.format("%I:%M %p").to_string().trim_start_matches('0').to_string()
}

pub fn say_when(t: f64, now: Option<f64>) -> String {
    let d = Local.timestamp_millis_opt((t * 1000.0) as i64).single().unwrap_or_else(Local::now);
    let n = now.and_then(|n| Local.timestamp_millis_opt((n * 1000.0) as i64).single()).unwrap_or_else(Local::now);
    if d.date_naive() == n.date_naive() {
        format!("today at {}", clock(&d))
    } else if d.date_naive() == (n + chrono::Duration::days(1)).date_naive() {
        format!("tomorrow at {}", clock(&d))
    } else {
        format!("{}{}", d.format("%A %d %B at "), clock(&d))
    }
}

// --- open_app: tools/apps.py best_app over Get-StartApps ---------------------------------------
static APPS: Mutex<Option<(Instant, Vec<(String, String)>)>> = Mutex::new(None);

fn start_apps() -> Vec<(String, String)> {
    let mut g = APPS.lock().unwrap();
    if let Some((t, a)) = g.as_ref() {
        if t.elapsed() < Duration::from_secs(600) && !a.is_empty() {
            return a.clone();
        }
    }
    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-Command", "Get-StartApps | Select-Object Name, AppID | ConvertTo-Json -Compress"])
        .creation_flags(NO_WINDOW).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let v: Value = serde_json::from_str(&out).unwrap_or(json!([]));
    let rows = if v.is_array() { v.as_array().cloned().unwrap_or_default() } else { vec![v] };
    let apps: Vec<(String, String)> = rows.iter().filter_map(|r| Some((r["Name"].as_str()?.to_string(), r["AppID"].as_str()?.to_string()))).collect();
    *g = Some((Instant::now(), apps.clone()));
    apps
}

pub fn best_app(apps: &[(String, String)], name: &str) -> Option<usize> {
    let q = name.to_lowercase();
    let q = q.trim();
    let lower: Vec<String> = apps.iter().map(|(n, _)| n.to_lowercase()).collect();
    if let Some(i) = lower.iter().position(|l| l == q) {
        return Some(i);
    }
    let shortest = |f: &dyn Fn(&String) -> bool| lower.iter().enumerate().filter(|(_, l)| f(l)).min_by_key(|(_, l)| l.len()).map(|(i, _)| i);
    if let Some(i) = shortest(&|l: &String| l.starts_with(q) || l.split_whitespace().any(|w| w == q)) {
        return Some(i);
    }
    if let Some(i) = shortest(&|l: &String| l.contains(q)) {
        return Some(i);
    }
    let initials: String = q.chars().filter(|c| !c.is_whitespace()).collect();
    if initials.chars().count() >= 2 {
        let two: String = initials.chars().take(2).collect();
        if let Some(i) = shortest(&|l: &String| {
            let acro: String = l.split_whitespace().filter_map(|w| w.chars().next()).collect();
            acro.starts_with(&two) && q.split_whitespace().all(|p| l.contains(p) || p.chars().count() <= 2)
        }) {
            return Some(i);
        }
    }
    None // (Python also tries difflib's close matches)
}

fn open_app(name: &str) -> Outcome {
    let apps = start_apps();
    match best_app(&apps, name) {
        None => ok(format!("No installed application matches '{name}'.")),
        Some(i) => {
            let _ = std::process::Command::new("explorer.exe").arg(format!("shell:AppsFolder\\{}", apps[i].1))
                .creation_flags(NO_WINDOW).spawn();
            ok(format!("Opened {}.", apps[i].0))
        }
    }
}

// --- run_shell: tools/shell.py -------------------------------------------------------------
fn run_shell(command: &str) -> Outcome {
    let blocked = fancy_regex::Regex::new(
        r"(?ix)\b(remove-item|rm|rmdir|del|erase|rd|format-volume|clear-disk|remove-partition|stop-computer|restart-computer|reg\s+delete|bcdedit|cipher\s+/w|clear-recyclebin|emptyrecyclebin|shemptyrecyclebin)\b|-verb\s+runas|sudo\b").unwrap();
    if blocked.is_match(command).unwrap_or(false) {
        return ok("That command deletes data, needs elevation or shuts the PC down; that ability has not been granted in this version.");
    }
    let child = std::process::Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", command])
        .creation_flags(NO_WINDOW).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn();
    let Ok(child) = child else { return Outcome { text: "PowerShell didn't start.".into(), failed: true, untrusted: false, image_b64: None } };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { let _ = tx.send(child.wait_with_output()); });
    match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Ok(o)) => {
            let (out, err) = (String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string());
            let mut text = out;
            if !err.trim().is_empty() {
                text.push_str("\n[stderr]\n");
                text.push_str(&err);
            }
            Outcome { text: format!("exit code {}\n{}", o.status.code().unwrap_or(-1), text.trim()), failed: false, untrusted: true, image_b64: None }
        }
        _ => ok("The command ran longer than 30 s and was stopped."),
    }
}

pub fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_matching_like_python() {
        let apps: Vec<(String, String)> = ["Spotify", "Visual Studio Code", "Microsoft Edge", "Notepad", "Notepad++"]
            .iter().map(|n| (n.to_string(), format!("id:{n}"))).collect();
        let name = |q: &str| best_app(&apps, q).map(|i| apps[i].0.clone());
        assert_eq!(name("spotify").as_deref(), Some("Spotify"));
        assert_eq!(name("notepad").as_deref(), Some("Notepad"));
        assert_eq!(name("edge").as_deref(), Some("Microsoft Edge"));
        assert_eq!(name("vs code").as_deref(), Some("Visual Studio Code"));
        assert_eq!(name("photoshop"), None);
    }

    #[test]
    fn parse_when_future_only() {
        let now = NaiveDateTime::parse_from_str("2026-11-09 19:30:00", "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(parse_when("at 6 pm", now).unwrap().to_string(), "2026-11-10 18:00:00");
        assert_eq!(parse_when("in 20 minutes", now).unwrap().to_string(), "2026-11-09 19:50:00");
        assert_eq!(parse_when("next monday 10am", now).unwrap().to_string(), "2026-11-16 10:00:00");
        assert!(parse_when("whenever", now).is_none());
    }

    #[test]
    fn schemas_match_registry_shape() {
        let s = schemas();
        assert_eq!(s.as_array().unwrap().len(), TOOLS.len());
        assert_eq!(s[1]["function"]["parameters"]["required"], json!(["name"]));
    }
}
