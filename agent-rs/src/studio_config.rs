//! Raphael Studio's Agent tab (plan B step 4): the settings it may change, how they're checked, how they
//! go into Saber's own %APPDATA%\ChibiAgent\config.toml (toml_edit: comments and the rest kept; the
//! shipped config.toml is never touched), and which apply live.

use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Name,             // a model name
    Bool,
    Float(f64, f64),  // inclusive range
    Int(i64, i64),
    Duration,         // Ollama keep_alive: "120s", "10m", "1h", "300", "-1"
}

/// (section, key, kind, applies live)
pub const KEYS: &[(&str, &str, Kind, bool)] = &[
    ("ollama", "model", Kind::Name, true),
    ("ollama", "vision_model", Kind::Name, false),
    ("ollama", "temperature", Kind::Float(0.0, 2.0), true),
    ("ollama", "num_ctx", Kind::Int(1024, 65536), true),
    ("ollama", "keep_alive", Kind::Duration, true),
    ("ollama", "embed_on_gpu", Kind::Bool, false),
    ("tools", "select", Kind::Bool, true),
    ("tools", "families", Kind::Int(1, 14), true),
    ("tools", "margin", Kind::Float(0.0, 0.5), true),
    ("tools", "min_sim", Kind::Float(0.0, 1.0), true),
    ("tools", "sticky_turns", Kind::Int(0, 6), true),
    ("tools", "quick_replies", Kind::Bool, true),
    ("logging", "content", Kind::Bool, true),
];

/// The setting's kind and whether it applies live, or why it can't be set.
pub fn find(section: &str, key: &str) -> Result<(Kind, bool), String> {
    KEYS.iter().find(|k| k.0 == section && k.1 == key).map(|k| (k.2, k.3)).ok_or_else(|| format!("[{section}] {key} can't be set from the studio"))
}

/// The value checked and normalised (JSON), or why not.
pub fn check(kind: Kind, v: &Value) -> Result<Value, String> {
    match kind {
        Kind::Bool => v.as_bool().map(Value::from).ok_or_else(|| "needs true or false".into()),
        Kind::Float(lo, hi) => match v.as_f64() {
            Some(f) if f >= lo && f <= hi => Ok(json!((f * 1000.0).round() / 1000.0)),
            _ => Err(format!("needs a number from {lo} to {hi}")),
        },
        Kind::Int(lo, hi) => match v.as_i64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64)) {
            Some(i) if i >= lo && i <= hi => Ok(json!(i)),
            _ => Err(format!("needs a whole number from {lo} to {hi}")),
        },
        Kind::Name => match v.as_str().map(str::trim) {
            Some(s) if !s.is_empty() && s.len() <= 120 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._:/-".contains(c)) => Ok(json!(s)),
            _ => Err("needs a model name (letters, digits and . _ : / -)".into()),
        },
        Kind::Duration => match v.as_str().map(str::trim) {
            Some(s) if is_duration(s) => Ok(json!(s)),
            _ => Err("needs a time such as 120s, 10m, 1h, 300 or -1 (forever)".into()),
        },
    }
}

fn is_duration(s: &str) -> bool {
    let body = s.strip_suffix(['s', 'm', 'h']).unwrap_or(s);
    let body = body.strip_prefix('-').unwrap_or(body);
    !body.is_empty() && body.chars().all(|c| c.is_ascii_digit() || c == '.') && body.chars().filter(|&c| c == '.').count() <= 1 && s.len() <= 12
}

/// `text` (a config.toml) with `[section] key = value` set; everything else, comments included, kept.
pub fn set_in(text: &str, section: &str, key: &str, v: &Value) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("your config.toml doesn't parse: {e}"))?;
    if !doc.contains_table(section) {
        if doc.contains_key(section) {
            return Err(format!("[{section}] in your config.toml isn't a table"));
        }
        doc[section] = toml_edit::table();
    }
    let item = match v {
        Value::Bool(b) => toml_edit::value(*b),
        Value::Number(n) if n.is_i64() => toml_edit::value(n.as_i64().unwrap()),
        Value::Number(n) => toml_edit::value(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => toml_edit::value(s.as_str()),
        _ => return Err("unsupported value".into()),
    };
    doc[section][key] = item;
    Ok(doc.to_string())
}

/// Write it into %APPDATA%\ChibiAgent\config.toml (created if missing).
pub fn write_user(section: &str, key: &str, v: &Value) -> Result<(), String> {
    let path = crate::util::data_dir().join("config.toml");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let new = set_in(&text, section, key, v)?;
    std::fs::create_dir_all(crate::util::data_dir()).map_err(|e| e.to_string())?;
    std::fs::write(&path, new).map_err(|e| format!("couldn't write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_keys() {
        assert!(find("ollama", "temperature").is_ok());
        assert!(find("tools", "allowed_roots").is_err()); // file access stays hand-edited
        assert!(find("processes", "agent").is_err());
    }

    #[test]
    fn values_are_checked() {
        assert_eq!(check(Kind::Float(0.0, 2.0), &json!(0.4)), Ok(json!(0.4)));
        assert!(check(Kind::Float(0.0, 2.0), &json!(3.0)).is_err());
        assert_eq!(check(Kind::Int(1024, 65536), &json!(8192.0)), Ok(json!(8192)));
        assert!(check(Kind::Int(1, 14), &json!(0)).is_err());
        assert_eq!(check(Kind::Name, &json!(" qwen3.5-text:4b ")), Ok(json!("qwen3.5-text:4b")));
        assert!(check(Kind::Name, &json!("rm -rf /")).is_err());
        for ok in ["120s", "10m", "1h", "300", "-1", "1.5h"] {
            assert!(check(Kind::Duration, &json!(ok)).is_ok(), "{ok}");
        }
        for bad in ["", "s", "10 m", "1h2m", "forever"] {
            assert!(check(Kind::Duration, &json!(bad)).is_err(), "{bad}");
        }
        assert!(check(Kind::Bool, &json!("yes")).is_err());
    }

    #[test]
    fn writing_keeps_comments_and_other_keys() {
        let text = "# Saber's overrides\n[ollama]\nmodel = \"qwen3.5-text:4b\"  # everyday\nkeep_alive = \"120s\"\n\n[voice]\nf5 = true\n";
        let out = set_in(text, "ollama", "temperature", &json!(0.5)).unwrap();
        assert!(out.contains("# Saber's overrides") && out.contains("# everyday") && out.contains("f5 = true"));
        assert!(out.contains("temperature = 0.5"));
        let out = set_in(&out, "ollama", "keep_alive", &json!("10m")).unwrap();
        assert!(out.contains("keep_alive = \"10m\"") && !out.contains("120s"));
        let out = set_in("", "tools", "quick_replies", &json!(false)).unwrap();
        assert!(out.contains("[tools]") && out.contains("quick_replies = false"));
        assert!(set_in("ollama = 3\n", "ollama", "model", &json!("x")).is_err());
    }
}
