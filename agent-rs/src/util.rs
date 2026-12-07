//! Paths, config, logging and message helpers shared by the Rust agent's modules.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Map, Value};

/// %APPDATA%\ChibiAgent (memory.db, the user's config.toml, audit.jsonl)
pub fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("ChibiAgent")
}

/// %LOCALAPPDATA%\ChibiAgent (run.json, logs)
pub fn local_dir() -> PathBuf {
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("ChibiAgent")
}

pub fn logs_dir() -> PathBuf {
    local_dir().join("logs")
}

// --- logging: the Python agent's format, into the same agent.log -------------------------------
static LOG: OnceLock<Mutex<std::fs::File>> = OnceLock::new();

/// [logging] content: what Saber said, written and remembered text and shell commands go into
/// agent.log in full instead of as a length (debugging; cases_live.py reads arguments from it).
pub static LOG_CONTENT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn log_content() -> bool {
    LOG_CONTENT.load(std::sync::atomic::Ordering::Relaxed)
}

const LOG_MAX_BYTES: u64 = 5_000_000;

/// Before a log is opened for appending: past 5 MB it becomes `<name>.1` (the one before is
/// dropped), so the logs stop at about 10 MB each. They grew for good.
pub fn rotate_log(path: &Path) {
    if std::fs::metadata(path).map(|m| m.len() > LOG_MAX_BYTES).unwrap_or(false) {
        let mut old = path.as_os_str().to_owned();
        old.push(".1");
        let _ = std::fs::remove_file(&old);
        let _ = std::fs::rename(path, &old);
    }
}

pub fn log_init() {
    let _ = std::fs::create_dir_all(logs_dir());
    rotate_log(&logs_dir().join("agent.log"));
    if let Ok(f) = OpenOptions::new().create(true).append(true).open(logs_dir().join("agent.log")) {
        let _ = LOG.set(Mutex::new(f));
    }
}

pub fn log(level: &str, module: &str, msg: &str) {
    let line = format!("{} {level} chibi_agent_rs.{module}: {msg}\n",
                       chrono::Local::now().format("%Y-%m-%d %H:%M:%S,%3f"));
    if let Some(f) = LOG.get() {
        if let Ok(mut f) = f.lock() {
            let _ = f.write_all(line.as_bytes());
        }
    } else {
        eprint!("{line}");
    }
}

#[macro_export]
macro_rules! info { ($m:expr, $($a:tt)*) => { $crate::util::log("INFO", $m, &format!($($a)*)) } }
#[macro_export]
macro_rules! warn { ($m:expr, $($a:tt)*) => { $crate::util::log("WARNING", $m, &format!($($a)*)) } }
#[macro_export]
macro_rules! error { ($m:expr, $($a:tt)*) => { $crate::util::log("ERROR", $m, &format!($($a)*)) } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_config_parses() {
        // a broken config.toml reached a deploy once (2026-11-14) and was read as empty
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("config.toml");
        let s = std::fs::read_to_string(&p).expect("config.toml");
        if let Err(e) = s.parse::<toml::Table>() {
            panic!("config.toml does not parse: {e}");
        }
    }

    #[test]
    fn a_big_log_is_set_aside_once() {
        let d = std::env::temp_dir().join(format!("rs-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (log, old) = (d.join("agent.log"), d.join("agent.log.1"));
        std::fs::write(&log, "small").unwrap();
        rotate_log(&log);
        assert!(log.exists() && !old.exists());
        std::fs::write(&old, "older").unwrap();
        std::fs::write(&log, vec![b'x'; LOG_MAX_BYTES as usize + 1]).unwrap();
        rotate_log(&log);
        assert!(!log.exists() && std::fs::metadata(&old).unwrap().len() > LOG_MAX_BYTES);
        let _ = std::fs::remove_dir_all(&d);
    }
}

// --- config: config.toml merged with %APPDATA%\ChibiAgent\config.toml (shared/chibi_shared/config.py)
fn merge(base: &mut toml::Table, over: toml::Table) {
    for (k, v) in over {
        match (base.get_mut(&k), v) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge(b, o),
            (_, v) => {
                base.insert(k, v);
            }
        }
    }
}

pub fn load_config(root: &Path) -> Value {
    let read = |p: PathBuf| -> toml::Table {
        let Ok(s) = std::fs::read_to_string(&p) else { return toml::Table::new() };
        match s.parse::<toml::Table>() {
            Ok(t) => t,
            Err(e) => {
                // a broken file used to be read as empty without a word (2026-11-14: two stray lines)
                crate::error!("config", "{} does not parse, its settings are ignored: {e}", p.display());
                toml::Table::new()
            }
        }
    };
    let mut cfg = read(root.join("config.toml"));
    merge(&mut cfg, read(data_dir().join("config.toml")));
    serde_json::to_value(cfg).unwrap_or(json!({}))
}

/// A Windows program by its full path. By bare name, the search starts in the folder of her own
/// exe, which Saber's account can write to: a `powershell.exe` planted there would run instead.
pub fn sys_exe(name: &str) -> PathBuf {
    let root = PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()));
    let p = match name {
        "powershell" => root.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
        "ssh" => root.join(r"System32\OpenSSH\ssh.exe"),
        "explorer" => root.join("explorer.exe"),
        n => root.join("System32").join(format!("{n}.exe")),
    };
    if p.is_file() { p } else { PathBuf::from(name) }
}

/// %VARS% expanded (config.path's first step).
pub fn expand_vars(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('%') {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        match after.find('%') {
            Some(j) => {
                let name = &after[..j];
                match std::env::var(name) {
                    Ok(v) if !name.is_empty() => out.push_str(&v),
                    _ => out.push_str(&rest[i..i + j + 2]),
                }
                rest = &after[j + 1..];
            }
            None => {
                out.push_str(&rest[i..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn cfg_str<'a>(cfg: &'a Value, section: &str, key: &str, default: &'a str) -> &'a str {
    cfg.get(section).and_then(|s| s.get(key)).and_then(|v| v.as_str()).unwrap_or(default)
}

// --- protocol: shared/chibi_shared/protocol.py envelopes -------------------------------------
pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn uuid_hex() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// A message with its type, a fresh id and ts, and `fields`.
pub fn msg(t: &str, fields: Value) -> Value {
    let mut m = Map::new();
    m.insert("id".into(), json!(uuid_hex()));
    m.insert("ts".into(), json!(now_ms()));
    m.insert("t".into(), json!(t));
    if let Value::Object(f) = fields {
        m.extend(f);
    }
    Value::Object(m)
}
