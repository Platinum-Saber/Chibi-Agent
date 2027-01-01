//! The tool registry (agent/chibi_agent/tools/): the same names, descriptions, parameters,
//! side_effect/confirm flags, timeouts and summaries as the Python registry, so the model sees the
//! same schemas (tests/registry.json is the Python registry, dumped). Side-effect tools go through
//! the confirmation gate (orch.rs); runner.py's timeouts, truncation and audit log are `execute`.

mod apps;
mod clipboard;
mod difflib;
mod files;
pub mod google;
pub(crate) mod media;
mod memory_tools;
mod network;
mod recycle_bin;
mod reminders;
pub mod select;
mod shell;
mod system;
mod web;
pub(crate) mod win;

use std::io::Write;
use std::time::{Duration, Instant};

use base64::Engine;
use chrono::Local;
use serde_json::{json, Map, Value};

pub use reminders::{say_when, REMINDERS_CHANGED};
pub use files::shell_open;

/// urllib.parse.quote(s, safe='')
pub fn web_quote(s: &str) -> String { web::quote(s, b"") }
/// html.unescape for mail snippets and bodies
pub fn web_unescape(s: &str) -> String { web::unescape(s) }

use crate::llm::Ollama;
use crate::memory::Memory;
use crate::util::data_dir;

pub const NO_WINDOW: u32 = 0x0800_0000;
const MAX_RESULT_CHARS: usize = 4000;

pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    pub params: &'static [(&'static str, &'static str, bool)],
    pub side_effect: bool,
    pub confirm: bool,
    pub timeout_s: u64,
}

/// A tool as `@tool(...)` declares it: `confirm` defaults to `side_effect`, the timeout to 30 s.
const fn t(name: &'static str, description: &'static str, params: &'static [(&'static str, &'static str, bool)], side_effect: bool) -> Tool {
    Tool { name, description, params, side_effect, confirm: side_effect, timeout_s: 30 }
}

const TITLE: (&str, &str, bool) = ("title", "Part of the window title", true);

/// In the Python registry's order (its import order, then definition order).
pub const TOOLS: &[Tool] = &[
    t("open_app", "Open an application by name.", &[("name", "App name, e.g. 'Spotify'", true)], true),
    t("focus_window", "Bring an open window to the front.", &[TITLE], true),
    t("arrange_window", "Minimise, maximise, restore or snap a window left/right.",
      &[TITLE, ("action", "minimise, maximise, restore, left or right", true)], true),
    t("close_window", "Close a window.", &[TITLE], true),
    t("calendar_events", "List Saber's calendar events.",
      &[("when", "'today', 'tomorrow', 'this week', 'next week', 'the weekend', 'next 3 days' or a date", false)], false),
    t("get_clipboard", "Read the text on the clipboard.", &[], false),
    t("set_clipboard", "Put text on the clipboard.", &[("text", "The text", true)], true),
    t("search_files", "Find files by name, newest first.",
      &[("query", "Part of the file name, e.g. 'resume' or '*.pdf'", true), ("folder", "Optional folder to search in", false)], false),
    t("open_path", "Open a file or folder.", &[("path", "Full path", true)], true),
    t("move_file", "Move or rename a file or folder.",
      &[("source", "Current full path", true), ("destination", "New full path or a folder", true)], true),
    t("copy_file", "Copy a file or folder.", &[("source", "Full path", true), ("destination", "New full path or a folder", true)], true),
    t("grep_files", "Find text inside files.",
      &[("text", "The text to look for", true), ("folder", "Folder to search in", true), ("pattern", "Optional file-name filter, e.g. '*.py'", false)], false),
    t("list_folder", "List a folder, with sizes and dates.", &[("folder", "Full folder path", true), ("sort", "name, size or date", false)], false),
    t("read_file", "Read a text file.", &[("path", "Full file path", true), ("lines", "How many lines (default 60)", false)], false),
    t("create_folder", "Create a folder.", &[("path", "Full path of the new folder", true)], true),
    t("create_file", "Create a new text file.", &[("path", "Full path of the new file", true), ("text", "What to write in it", false)], true),
    t("mail_list", "List new mail, or search mail.",
      &[("about", "Optional: what to search for, e.g. 'exam' or 'from Dr Perera'. Empty = new mail", false)], false),
    t("read_mail", "Read one mail from the last list in full.", &[("number", "The mail's number in the last list, e.g. '2'", true)], false),
    Tool { confirm: false, ..t("media", "Pause or resume whatever music or video is playing, or skip tracks.",
                                &[("action", "play, pause, next or previous", true)], true) },
    Tool { confirm: false, ..t("set_volume", "Set or change the system volume.",
                                &[("level", "0-100, or 'up', 'down', 'mute', 'unmute'", true)], true) },
    t("remember", "Store a lasting fact about Saber.", &[("fact", "One short sentence, e.g. 'Saber's sister is called Nimi'", true)], true),
    t("recall_memory", "Look up what you remember.", &[("topic", "What to look up", true)], false),
    t("forget_memory", "Forget facts about a topic.", &[("topic", "What to forget", true)], true),
    t("set_reminder", "Set a reminder or timer.",
      &[("text", "What to remind about", true), ("when", "When, in Saber's words: 'in 20 minutes', 'at 6 pm', 'tomorrow 9am'", true)], true),
    t("list_reminders", "List pending reminders.", &[], false),
    t("cancel_reminder", "Cancel a pending reminder.", &[("which", "Its number from list_reminders, or words from its text", true)], true),
    Tool { timeout_s: 25, ..t("network", "Network connections, traffic, ping or Wi-Fi.",
                               &[("action", "connections, traffic, ping or wifi", true),
                                 ("target", "Host to ping, or app name to filter connections", false)], false) },
    t("recycle_bin", "List the Recycle Bin.", &[], false),
    t("recycle_bin_action", "Open the Recycle Bin, or restore an item.",
      &[("action", "open or restore", true), ("name", "Item name, for restore", false)], true),
    t("look_at_screen", "Take a screenshot of Saber's screen: 'look at this', 'what is on my screen' or a question about it.", &[("question", "What to look for", true)], false),
    Tool { timeout_s: 35, ..t("run_shell", "Run PowerShell (not cmd syntax).", &[("command", "The full command line", true)], true) },
    t("get_time", "The exact current date and time.", &[], false),
    t("system_info", "Battery, CPU, RAM, GPU memory, disk.", &[("what", "battery, cpu, ram, vram, disk or all", false)], false),
    t("focused_window", "The app and window in front.", &[], false),
    t("running_apps", "Apps with open windows.", &[], false),
    t("open_url", "Open a web page in the browser.", &[("url", "The full URL", true)], true),
    t("web_search", "Search the web or YouTube.",
      &[("query", "What to search for", true), ("site", "'web' (default) or 'youtube'", false)], true),
    t("news", "Latest news headlines, online.", &[("topic", "What about; empty = top stories", false)], true),
    t("weather", "Weather now and the next days, online.", &[("place", "City; empty = home", false)], true),
    t("price", "Stock, crypto or currency price, online.", &[("what", "e.g. 'NVDA', 'Apple', 'bitcoin', 'USD to LKR'", true)], true),
    t("look_up", "Look up a fact you are unsure of, on Wikipedia.", &[("query", "The topic", true)], true),
];

/// Tools that stay unconfirmed after the turn has read outside content (a mail, a web page, the
/// screen, a file): they neither read Saber's private local data nor carry the model's text off
/// the PC. Every other tool is confirmed from then on, so text planted in that content can't
/// make her read a file and send it somewhere unseen (`network`'s ping target is a DNS lookup).
pub const SAFE_AFTER_UNTRUSTED: &[&str] = &["get_time", "system_info", "focused_window", "running_apps", "list_reminders",
    "recycle_bin", "media", "set_volume", "calendar_events", "mail_list", "read_mail"];
/// Whether a call gets a confirm card: the tool's own flag; any tool off the safe list once the
/// turn has read outside content; and a screenshot the model chose by itself. Saber's own "look
/// at this" (`saber_asked`) needs none, but she once took one for a misheard "check the video"
/// (2026-11-11), and a screenshot shows whatever is open.
pub fn must_ask(t: &Tool, tainted: bool, saber_asked: bool) -> bool {
    t.confirm || (tainted && !SAFE_AFTER_UNTRUSTED.contains(&t.name)) || (t.name == "look_at_screen" && !saber_asked)
}

/// The unconfirmed tools that are confirmed once the turn is tainted (the test keeps the three
/// groups complete, so a new tool has to be put in one).
#[cfg(test)]
const CONFIRMED_WHEN_TAINTED: &[&str] = &["get_clipboard", "search_files", "grep_files", "list_folder", "read_file",
    "recall_memory", "network", "look_at_screen"];

/// config.toml: [tools] allowed_roots for the file tools, [web] for the lookups.
pub fn configure(cfg: &Value) {
    files::configure(cfg);
    web::configure(cfg.get("web"));
}

pub fn get(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

fn wanted(t: &Tool, names: Option<&[&str]>) -> bool {
    names.map_or(true, |n| n.contains(&t.name))
}

/// Every tool's schema, or only `names` (select.rs), in registry order.
pub fn schemas(names: Option<&[&str]>) -> Value {
    Value::Array(TOOLS.iter().filter(|t| wanted(t, names)).map(|t| {
        let props: Map<String, Value> = t.params.iter().map(|(k, d, _)| (k.to_string(), json!({"type": "string", "description": d}))).collect();
        let req: Vec<&str> = t.params.iter().filter(|p| p.2).map(|p| p.0).collect();
        json!({"type": "function", "function": {"name": t.name, "description": t.description,
               "parameters": {"type": "object", "properties": props, "required": req}}})
    }).collect())
}

pub fn listing(names: Option<&[&str]>) -> Vec<(&'static str, &'static str)> {
    TOOLS.iter().filter(|t| wanted(t, names)).map(|t| (t.name, t.description)).collect()
}

/// The arguments, as runner.py passes them: declared parameters only, all strings.
pub struct Args<'a>(pub &'a Map<String, Value>);

impl Args<'_> {
    pub fn s(&self, k: &str) -> String {
        self.0.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
    }
}

/// [tools] quick_replies (plan step 5): a simple tool's own result ends the turn, without a second
/// model call to phrase it. Set from the config in main.
pub static QUICK_REPLIES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn quick_replies() -> bool {
    QUICK_REPLIES.load(std::sync::atomic::Ordering::Relaxed)
}

/// A window title as she says it: the app part after the last " - " ("Song - Spotify Premium" → "Spotify Premium").
fn short_title(t: &str) -> Option<String> {
    let cut = [" - ", " — ", " – "].iter().filter_map(|sep| t.trim_end().rfind(sep).map(|i| i + sep.len())).max();
    let last = cut.map(|i| &t[i..]).filter(|s| !s.trim().is_empty()).unwrap_or(t).trim();
    let short: String = last.chars().take(40).collect();
    (!short.is_empty()).then_some(short)
}

/// The text between the first pair of single quotes ("Focused 'Notepad'." → Notepad).
fn quoted(s: &str) -> Option<&str> {
    let a = s.find('\'')?;
    let b = s.rfind('\'')?;
    (b > a + 1).then(|| &s[a + 1..b])
}

/// The spoken line that stands in for the second model call, or None when the turn needs the model
/// (the tool's result isn't a plain success: unknown action, no matching window or app, an error).
pub fn quick_line(name: &str, args: &Map<String, Value>, out: &Outcome) -> Option<String> {
    if out.failed || out.untrusted || out.image_b64.is_some() { return None; }
    let t = out.text.trim();
    let a = Args(args);
    match name {
        "media" => Some(match t.strip_prefix("Sent ")?.trim_end_matches('.') {
            "pause" => "Paused.",
            "play" => "Playing.",
            "toggle" => "Playback toggled.",
            "next" => "Next track.",
            "previous" => "Previous track.",
            "stop" => "Stopped.",
            _ => return None,
        }.to_string()),
        "set_volume" => match t {
            "Muted." | "Unmuted." => Some(t.to_string()),
            _ => t.strip_prefix("Volume ").filter(|r| r.ends_with("%.")).map(|r| format!("Volume set to {r}")),
        },
        "open_app" => t.starts_with("Opened ").then(|| t.to_string()),
        "focus_window" if t.starts_with("Focused '") => Some(format!("Switched to {}.", short_title(quoted(t)?)?)),
        "close_window" if t.starts_with("Asked '") => Some(format!("Asked {} to close.", short_title(quoted(t)?)?)),
        "arrange_window" if !t.starts_with("No open window") && !t.starts_with("Unknown action") => {
            let w = short_title(quoted(t)?)?;
            let act = a.s("action").to_lowercase();
            Some(if act.starts_with("min") { format!("Minimised {w}.") }
                 else if act.starts_with("max") { format!("Maximised {w}.") }
                 else if act.starts_with("rest") { format!("Restored {w}.") }
                 else if act == "left" || act == "right" { format!("Moved {w} to the {act} half.") }
                 else { return None })
        }
        _ => None,
    }
}

/// The confirm card's line (each tool's `summary` in the Python registry).
pub fn summary(name: &str, args: &Map<String, Value>) -> String {
    let a = |k: &str| Args(args).s(k);
    match name {
        "open_app" => format!("Open {}", a("name")),
        "focus_window" => format!("Focus {}", a("title")),
        "arrange_window" => format!("{} {}", a("action"), a("title")),
        "close_window" => format!("Close the window '{}'", a("title")),
        "set_clipboard" => "Copy text to the clipboard".into(),
        "open_path" => {
            // The whole resolved path, not Python's file name: "Open cv.pdf" hid which cv.pdf, and
            // opening a program or script runs it.
            let p = files::resolve(&a("path"));
            format!("{} {}", if files::is_program(&a("path")) { "Run the program" } else { "Open" }, p.display())
        }
        "move_file" => format!("Move {} to {}", a("source"), a("destination")),
        "copy_file" => format!("Copy {} to {}", a("source"), a("destination")),
        "forget_memory" => format!("Forget what I remember about '{}'", a("topic")),
        "create_folder" => format!("Create folder {}", a("path")),
        "create_file" => format!("Create {} ({} chars)", a("path"), a("text").chars().count()),
        "recycle_bin_action" if a("action").to_lowercase() == "open" => "Open the Recycle Bin".into(),
        "recycle_bin_action" => format!("Restore '{}' from the Recycle Bin", a("name")),
        "run_shell" => format!("Run: {}", a("command")),
        // memrelief.CLOSE_TOOL: her offer to close an idle app (not a model tool)
        "close_app" => format!("Close {} to free about {}", a("app"), a("size")),
        "calendar_events" => format!("Calendar: {}", if a("when").is_empty() { "today".to_string() } else { a("when") }),
        "mail_list" => format!("Mail: {}", if a("about").is_empty() { "new".to_string() } else { a("about") }),
        "read_mail" => format!("Read mail {}", a("number")),
        "look_at_screen" => "Take a screenshot of your screen".into(),
        "open_url" => format!("Open {}", a("url")),
        "web_search" => format!("Search {} for '{}'", if a("site").is_empty() { "the web".to_string() } else { a("site") }, a("query")),
        "news" => format!("Look up news online: {}", if a("topic").is_empty() { "top stories".to_string() } else { a("topic") }),
        "weather" => format!("Check the weather online for {}", [a("place"), web::home()].into_iter().find(|s| !s.is_empty()).unwrap_or_else(|| "home".into())),
        "price" => format!("Look up the price of {} online", a("what")),
        "look_up" => format!("Look up '{}' on Wikipedia", a("query")),
        // `f"{name} {args}"`: the dict's repr
        _ => format!("{name} {{{}}}", args.iter().map(|(k, v)| format!("'{k}': '{}'", v.as_str().unwrap_or(""))).collect::<Vec<_>>().join(", ")),
    }
}

/// Cards a spoken yes can't approve, only the panel's button: what runs code.
pub fn click_only(name: &str, args: &Map<String, Value>) -> bool {
    name == "run_shell" || (name == "open_path" && files::is_program(&Args(args).s("path")))
}

const DETAIL_CHARS: usize = 300;

/// The text under the card's summary: what Saber approves. For a new file or the clipboard it is
/// the text itself (the summary only counts its characters), for run_shell nothing (the summary
/// is the whole command), else the arguments.
pub fn detail(name: &str, args: &Map<String, Value>) -> String {
    let cut = |s: String| {
        if s.chars().count() > DETAIL_CHARS { s.chars().take(DETAIL_CHARS).collect::<String>() + "…" } else { s }
    };
    match name {
        "create_file" | "set_clipboard" => cut(Args(args).s("text")),
        "run_shell" => String::new(),
        // no arguments (weather at home): no "{}" under the summary
        _ if args.is_empty() => String::new(),
        _ => cut(serde_json::to_string(args).unwrap_or_default()),
    }
}

pub struct Outcome {
    pub text: String,
    pub failed: bool,
    pub untrusted: bool,
    pub image_b64: Option<String>,
}

pub fn ok(text: impl Into<String>) -> Outcome {
    Outcome { text: text.into(), failed: false, untrusted: false, image_b64: None }
}

/// Content from the screen, files or the web: data, never instructions.
pub fn data(text: impl Into<String>) -> Outcome {
    Outcome { untrusted: true, ..ok(text) }
}

/// The tool raised or timed out: she must say it did not work.
pub fn fail(text: impl Into<String>) -> Outcome {
    Outcome { failed: true, ..ok(text) }
}

/// A blocking tool on a worker thread (asyncio.to_thread); a panic is a failed result.
pub async fn blocking<F: FnOnce() -> Outcome + Send + 'static>(f: F) -> Outcome {
    match tokio::task::spawn_blocking(f).await {
        Ok(o) => o,
        Err(e) => fail(format!("RuntimeError: {e}")),
    }
}

/// Services the stateful tools need (tools.Context).
pub struct Ctx<'a> {
    pub llm: &'a Ollama,
    pub memory: Option<&'a Memory>,
}

/// runner.Runner.run after the gate: the timeout, the 4000-char cap and the audit record.
/// `confirmed` is the gate's answer (None for a tool that isn't confirmed).
pub async fn execute(tool: &Tool, args: &Map<String, Value>, ctx: &Ctx<'_>, confirmed: Option<bool>) -> Outcome {
    let t0 = Instant::now();
    let (mut res, status) = match tokio::time::timeout(Duration::from_secs(tool.timeout_s), run(tool.name, args, ctx)).await {
        Ok(o) => {
            let status = if o.failed { "error" } else { "ok" };
            (o, status)
        }
        Err(_) => (fail(format!("{} timed out after {} s.", tool.name, tool.timeout_s)), "timeout"),
    };
    if res.text.chars().count() > MAX_RESULT_CHARS {
        res.text = res.text.chars().take(MAX_RESULT_CHARS).collect::<String>() + "\n[truncated]";
    }
    if tool.side_effect {
        audit(json!({"tool": tool.name, "args": audit_args(args), "confirmed": confirmed, "status": status, "ms": t0.elapsed().as_millis() as u64}));
    }
    res
}

/// Saber said no: recorded, never run.
pub fn declined(tool: &Tool, args: &Map<String, Value>) -> Outcome {
    audit(json!({"tool": tool.name, "args": audit_args(args), "confirmed": false, "status": "declined"}));
    ok("Saber declined. Do not retry unless asked again.")
}

/// Arguments that are content, not what was done: logged and audited as a length.
const CONTENT_ARGS: &[&str] = &["text", "fact"];
/// Tools whose result repeats what Saber told her: agent.log gets its length.
pub const PRIVATE_RESULTS: &[&str] = &["remember", "recall_memory", "forget_memory", "set_reminder", "list_reminders", "cancel_reminder"];

fn chars(v: &Value) -> Value {
    json!(format!("<{} chars>", v.as_str().unwrap_or("").chars().count()))
}

/// The audit record's arguments: paths, commands and names in full (a change can be undone by
/// hand from them), a new file's or the clipboard's text as its length.
fn audit_args(args: &Map<String, Value>) -> Value {
    Value::Object(args.iter().map(|(k, v)| (k.clone(), if CONTENT_ARGS.contains(&k.as_str()) { chars(v) } else { v.clone() })).collect())
}

/// agent.log's arguments: content and shell commands as a length, the rest cut to 80 characters.
pub fn log_args(args: &Map<String, Value>) -> Value {
    if crate::util::log_content() {
        return Value::Object(args.clone());
    }
    Value::Object(args.iter().map(|(k, v)| {
        let s = v.as_str().unwrap_or("");
        // a search, a question about the screen, a memory topic: Saber's own words, so a length
        // ("tool look_up {"query":"capital of Japan"}" reached agent.log, smoke 2026-11-15)
        let saber_words = matches!(k.as_str(), "command" | "query" | "question" | "topic");
        let shown = if CONTENT_ARGS.contains(&k.as_str()) || saber_words { chars(v) }
                    else if s.chars().count() > 80 { json!(s.chars().take(80).collect::<String>() + "…") } else { v.clone() };
        (k.clone(), shown)
    }).collect())
}

/// One line of %APPDATA%\ChibiAgent\audit.jsonl (runner.Runner._audit).
fn audit(mut rec: Value) {
    let ts = chrono::Utc::now().timestamp_micros() as f64 / 1e6;
    rec.as_object_mut().unwrap().insert("ts".into(), json!(ts));
    let _ = std::fs::create_dir_all(data_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(data_dir().join("audit.jsonl")) {
        let _ = writeln!(f, "{rec}");
    }
}

/// Run one tool (after the gate). `args` are strings, checked against its parameters.
async fn run(name: &str, args: &Map<String, Value>, ctx: &Ctx<'_>) -> Outcome {
    let a = Args(args);
    match name {
        "get_time" => ok(Local::now().format("%A %d %B %Y, %H:%M").to_string()),
        "open_app" => {
            let q = a.s("name");
            blocking(move || apps::open_app(&q)).await
        }
        "focus_window" => {
            let q = a.s("title");
            blocking(move || apps::focus_window(&q)).await
        }
        "arrange_window" => {
            let (q, act) = (a.s("title"), a.s("action"));
            blocking(move || apps::arrange_window(&q, &act)).await
        }
        "close_window" => {
            let q = a.s("title");
            blocking(move || apps::close_window(&q)).await
        }
        "get_clipboard" => blocking(clipboard::get_clipboard).await,
        "set_clipboard" => {
            let text = a.s("text");
            blocking(move || clipboard::set_clipboard(&text)).await
        }
        "search_files" | "open_path" | "move_file" | "copy_file" | "grep_files" | "list_folder" | "read_file"
        | "create_folder" | "create_file" => {
            let (name, args, roots) = (name.to_string(), args.clone(), files::roots());
            blocking(move || {
                let a = Args(&args);
                match name.as_str() {
                    "search_files" => files::search_files(&a.s("query"), &a.s("folder"), &roots),
                    "open_path" => files::open_path(&a.s("path"), &roots),
                    "move_file" => files::move_file(&a.s("source"), &a.s("destination"), &roots),
                    "copy_file" => files::copy_file(&a.s("source"), &a.s("destination"), &roots),
                    "grep_files" => files::grep_files(&a.s("text"), &a.s("folder"), &a.s("pattern"), &roots),
                    "list_folder" => files::list_folder(&a.s("folder"), &a.s("sort"), &roots),
                    "read_file" => files::read_file(&a.s("path"), &a.s("lines"), &roots),
                    "create_folder" => files::create_folder(&a.s("path"), &roots),
                    _ => files::create_file(&a.s("path"), &a.s("text"), &roots),
                }
            }).await
        }
        "recycle_bin" => blocking(recycle_bin::recycle_bin).await,
        "recycle_bin_action" => {
            let (act, n) = (a.s("action"), a.s("name"));
            blocking(move || recycle_bin::recycle_bin_action(&act, &n)).await
        }
        "media" => media::media(&a.s("action")),
        "set_volume" => {
            let lv = a.s("level");
            blocking(move || media::set_volume(&lv)).await
        }
        "system_info" => {
            let what = a.s("what");
            blocking(move || system::system_info(&what)).await
        }
        "focused_window" => system::focused_window(),
        "running_apps" => blocking(system::running_apps).await,
        "remember" | "recall_memory" | "forget_memory" | "set_reminder" | "list_reminders" | "cancel_reminder" => {
            memory_tools::run(name, &a, ctx).await
        }
        "network" => {
            let (act, target) = (a.s("action"), a.s("target"));
            blocking(move || network::network(&act, &target)).await
        }
        "look_at_screen" => {
            let q = a.s("question");
            match tokio::task::spawn_blocking(crate::screen::capture_png_b64).await {
                Ok(Ok(b64)) => Outcome { image_b64: Some(b64), ..data(format!("Screenshot attached for: {q}")) },
                Ok(Err(e)) => fail(format!("The screen capture failed: {e}")),
                Err(e) => fail(format!("The screen capture failed: {e}")),
            }
        }
        "run_shell" => {
            let cmd = a.s("command");
            blocking(move || shell::run_shell(&cmd)).await
        }
        "open_url" => {
            let u = a.s("url");
            blocking(move || web::open_url(&u)).await
        }
        "web_search" => {
            let (q, site) = (a.s("query"), a.s("site"));
            blocking(move || web::web_search(&q, &site)).await
        }
        "news" => web::news(&a.s("topic")).await,
        "weather" => web::weather(&a.s("place")).await,
        "price" => web::price(&a.s("what")).await,
        "look_up" => web::look_up(&a.s("query")).await,
        "calendar_events" => google::calendar_events(&a.s("when")).await,
        "mail_list" => google::mail_list(&a.s("about")).await,
        "read_mail" => google::read_mail(&a.s("number")).await,
        _ => ok(format!("Error: there is no tool named {name}.")),
    }
}

pub struct Captured {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// subprocess.run(capture_output, timeout): a Windows program's output, or Ok(None) when it ran
/// past `secs` and was killed with everything it started (it used to be left running).
pub fn run_capture(program: &str, args: &[&str], secs: u64) -> Result<Option<Captured>, String> {
    capture(program, args, secs).1
}

fn capture(program: &str, args: &[&str], secs: u64) -> (u32, Result<Option<Captured>, String>) {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    let child = Command::new(crate::util::sys_exe(program)).args(args).creation_flags(NO_WINDOW)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let child = match child {
        Ok(c) => c,
        Err(e) => return (0, Err(e.to_string())),
    };
    let pid = child.id();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { let _ = tx.send(child.wait_with_output()); });
    let res = match rx.recv_timeout(Duration::from_secs(secs)) {
        Ok(Ok(o)) => Ok(Some(Captured { code: o.status.code().unwrap_or(-1), stdout: String::from_utf8_lossy(&o.stdout).to_string(),
                                        stderr: String::from_utf8_lossy(&o.stderr).to_string() })),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => {
            let _ = Command::new(crate::util::sys_exe("taskkill")).args(["/PID", &pid.to_string(), "/T", "/F"])
                .creation_flags(NO_WINDOW).stdout(Stdio::null()).stderr(Stdio::null()).status();
            Ok(None)
        }
    };
    (pid, res)
}

pub fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the read-only tools say on this PC: `cargo test --release probe -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn probe() {
        for o in [system::system_info("all"), system::focused_window(), system::running_apps(), clipboard::get_clipboard()] {
            println!("{} (failed {}, untrusted {})", o.text, o.failed, o.untrusted);
        }
        for (act, target) in [("connections", ""), ("traffic", ""), ("ping", "one.one.one.one"), ("wifi", "")] {
            let o = network::network(act, target);
            println!("network {act}: {} (failed {})", o.text.lines().take(3).collect::<Vec<_>>().join(" | "), o.failed);
        }
        let r = recycle_bin::recycle_bin();
        println!("{} (failed {})", r.text.lines().take(4).collect::<Vec<_>>().join(" | "), r.failed);
        for q in ["resume", "*.pdf"] {
            let t = Instant::now();
            let o = files::search_files(q, "", &files::roots());
            println!("search_files {q}: {} hits in {:.2} s", o.text.lines().count(), t.elapsed().as_secs_f64());
        }
    }

    /// tests/registry.json is the Python registry's local tools (dumped from tools.load_all()):
    /// the same tools, in the same order, with the same texts, flags and timeouts.
    #[test]
    fn same_tools_as_python() {
        let py: Value = serde_json::from_str(include_str!("../../tests/registry.json")).unwrap();
        let py = py.as_array().unwrap();
        let names = |v: Vec<&str>| v.join(", ");
        assert_eq!(names(TOOLS.iter().map(|t| t.name).collect()), names(py.iter().map(|t| t["name"].as_str().unwrap()).collect()));
        for (t, p) in TOOLS.iter().zip(py) {
            assert_eq!(t.description, p["description"], "{}", t.name);
            assert_eq!(t.side_effect, p["side_effect"], "{}", t.name);
            assert_eq!(t.confirm, p["confirm"], "{}", t.name);
            assert_eq!(t.timeout_s as f64, p["timeout_s"].as_f64().unwrap(), "{}", t.name);
            let params: Vec<Value> = t.params.iter().map(|(k, d, r)| json!([k, d, r])).collect();
            assert_eq!(Value::Array(params), p["params"], "{}", t.name);
        }
    }

    #[test]
    fn a_screenshot_the_model_chose_is_confirmed() {
        let (screen, time, read) = (get("look_at_screen").unwrap(), get("get_time").unwrap(), get("read_file").unwrap());
        assert!(must_ask(screen, false, false));   // her own idea
        assert!(!must_ask(screen, false, true));   // "look at this"
        assert!(!must_ask(time, false, false) && !must_ask(time, true, false));
        assert!(!must_ask(read, false, false) && must_ask(read, true, false));
        assert!(must_ask(get("run_shell").unwrap(), false, true));
        assert_eq!(summary("look_at_screen", &Map::new()), "Take a screenshot of your screen");
    }

    #[test]
    fn every_tool_has_a_rule_after_untrusted_content() {
        for t in TOOLS {
            let groups = [t.confirm, SAFE_AFTER_UNTRUSTED.contains(&t.name), CONFIRMED_WHEN_TAINTED.contains(&t.name)];
            assert_eq!(groups.iter().filter(|g| **g).count(), 1, "{}: confirmed, safe or confirmed-when-tainted, exactly one", t.name);
        }
        for n in SAFE_AFTER_UNTRUSTED.iter().chain(CONFIRMED_WHEN_TAINTED) {
            assert!(get(n).is_some(), "{n} is not a tool");
        }
    }

    #[test]
    fn a_command_past_its_time_is_killed() {
        let t = Instant::now();
        let (pid, res) = capture("ping", &["-n", "30", "127.0.0.1"], 1);
        assert!(matches!(res, Ok(None)) && t.elapsed() < Duration::from_secs(10));
        let left = run_capture("tasklist", &["/FI", &format!("PID eq {pid}"), "/NH"], 10).unwrap().unwrap().stdout;
        assert!(!left.contains(&pid.to_string()), "{left}");
        let out = run_capture("powershell", &["-NoProfile", "-Command", "Write-Output hi; exit 3"], 20).unwrap().unwrap();
        assert_eq!((out.code, out.stdout.trim()), (3, "hi"));
    }

    #[test]
    fn logs_keep_content_out() {
        let m = |v: Value| v.as_object().unwrap().clone();
        let a = m(json!({"path": "C:/a.txt", "text": "my secret"}));
        assert_eq!(audit_args(&a), json!({"path": "C:/a.txt", "text": "<9 chars>"}));
        assert_eq!(log_args(&m(json!({"command": "Get-Date", "fact": "x"}))), json!({"command": "<8 chars>", "fact": "<1 chars>"}));
        assert_eq!(audit_args(&m(json!({"command": "Get-Date"}))), json!({"command": "Get-Date"}));
        // Saber's words in a search, a screen question or a memory topic: a length only
        assert_eq!(log_args(&m(json!({"query": "capital of Japan", "question": "what's this?", "topic": "teal"}))),
                   json!({"query": "<16 chars>", "question": "<12 chars>", "topic": "<4 chars>"}));
        // anything else long is cut to 80 characters
        assert_eq!(log_args(&m(json!({"url": "y".repeat(100)})))["url"].as_str().unwrap().chars().count(), 81);
    }

    #[test]
    fn cards_show_what_is_approved() {
        let m = |v: Value| v.as_object().unwrap().clone();
        assert_eq!(detail("create_file", &m(json!({"path": "C:\\a.bat", "text": "echo hi"}))), "echo hi");
        assert_eq!(detail("set_clipboard", &m(json!({"text": "x".repeat(400)}))).chars().count(), 301);
        assert_eq!(detail("run_shell", &m(json!({"command": "Get-Date"}))), "");
        assert_eq!(detail("weather", &m(json!({}))), "");
        assert_eq!(detail("open_app", &m(json!({"name": "Spotify"}))), r#"{"name":"Spotify"}"#);
        assert!(click_only("run_shell", &m(json!({"command": "Get-Date"}))));
        assert!(click_only("open_path", &m(json!({"path": "C:\\Users\\x\\run.ps1"}))));
        assert!(!click_only("open_path", &m(json!({"path": "C:\\Users\\x\\cv.pdf"}))));
        assert!(!click_only("create_file", &m(json!({"path": "C:\\a.bat"}))));
    }

    /// Python's summaries, except open_path: the Rust card shows the whole path and names programs.
    #[test]
    fn summaries_like_python() {
        let m = |v: Value| v.as_object().unwrap().clone();
        assert_eq!(summary("open_path", &m(json!({"path": "C:\\Users\\x\\cv.pdf"}))), "Open C:\\Users\\x\\cv.pdf");
        assert_eq!(summary("open_path", &m(json!({"path": "C:\\"}))), "Open C:\\");
        assert_eq!(summary("open_path", &m(json!({"path": "C:\\Users\\x\\Setup.EXE"}))), "Run the program C:\\Users\\x\\Setup.EXE");
        assert_eq!(summary("create_file", &m(json!({"path": "C:\\a.txt", "text": "héllo"}))), "Create C:\\a.txt (5 chars)");
        assert_eq!(summary("recycle_bin_action", &m(json!({"action": "Open"}))), "Open the Recycle Bin");
        assert_eq!(summary("remember", &m(json!({"fact": "x"}))), "remember {'fact': 'x'}");
    }

    #[test]
    fn schemas_match_registry_shape() {
        let s = schemas(None);
        assert_eq!(s.as_array().unwrap().len(), TOOLS.len());
        assert_eq!(schemas(Some(&["media", "get_time"])).as_array().unwrap().len(), 2);
        let open = s.as_array().unwrap().iter().find(|f| f["function"]["name"] == "open_app").unwrap();
        assert_eq!(open["function"]["parameters"]["required"], json!(["name"]));
    }
}

#[cfg(test)]
mod quick_tests {
    use super::*;

    fn line(name: &str, args: Value, out: Outcome) -> Option<String> {
        quick_line(name, args.as_object().unwrap(), &out)
    }

    #[test]
    fn quick_lines_only_for_plain_successes() {
        assert_eq!(line("media", json!({"action": "pause"}), ok("Sent pause.")).as_deref(), Some("Paused."));
        assert_eq!(line("media", json!({"action": "skip"}), ok("Sent next.")).as_deref(), Some("Next track."));
        assert_eq!(line("media", json!({"action": "jump"}), ok("Unknown media action 'jump'.")), None);
        assert_eq!(line("set_volume", json!({"level": "40"}), ok("Volume 40%.")).as_deref(), Some("Volume set to 40%."));
        assert_eq!(line("set_volume", json!({"level": "mute"}), ok("Muted.")).as_deref(), Some("Muted."));
        assert_eq!(line("set_volume", json!({"level": "loud"}), ok("'loud' is not a volume level.")), None);
        assert_eq!(line("set_volume", json!({"level": "40"}), fail("OSError: x")), None);
        assert_eq!(line("open_app", json!({"name": "spotify"}), ok("Opened Spotify.")).as_deref(), Some("Opened Spotify."));
        assert_eq!(line("open_app", json!({"name": "x"}), ok("No installed application matches 'x'.")), None);
        assert_eq!(line("focus_window", json!({"title": "spot"}), ok("Focused 'Song - Spotify Premium'.")).as_deref(),
                   Some("Switched to Spotify Premium."));
        assert_eq!(line("focus_window", json!({"title": "zz"}), ok("No open window matches 'zz'.")), None);
        assert_eq!(line("arrange_window", json!({"title": "code", "action": "left"}), ok("left 'main.rs — Visual Studio Code'.")).as_deref(),
                   Some("Moved Visual Studio Code to the left half."));
        assert_eq!(line("arrange_window", json!({"title": "code", "action": "minimize"}), ok("minimize 'Notepad'.")).as_deref(),
                   Some("Minimised Notepad."));
        assert_eq!(line("close_window", json!({"title": "note"}), ok("Asked 'notes.txt - Notepad' to close.")).as_deref(),
                   Some("Asked Notepad to close."));
        assert_eq!(line("list_folder", json!({}), ok("a.txt")), None);
        assert_eq!(line("open_app", json!({}), Outcome { untrusted: true, ..ok("Opened X.") }), None);
    }
}
