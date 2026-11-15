//! A Godot ConfigFile editor for `clip_sources.cfg` (plan B step 7) that keeps the file as written:
//! comments, blank lines, section order and line endings. Values are read as Godot's text form,
//! which for this file (strings, string arrays, numbers, bools, dictionaries of them) is JSON;
//! an edit rewrites only the one `key=value` line it touches (or adds one), so an unchanged file
//! saves byte for byte.

use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct ClipCfg {
    lines: Vec<String>,
    crlf: bool,
}

/// `[Name]` -> Name
fn header(line: &str) -> Option<&str> {
    let t = line.trim();
    (t.starts_with('[') && t.ends_with(']')).then(|| &t[1..t.len() - 1])
}

/// `key=value` -> (key, value); comments and blanks -> None
fn pair(line: &str) -> Option<(&str, &str)> {
    let t = line.trim_start();
    if t.is_empty() || t.starts_with(';') || t.starts_with('#') || t.starts_with('[') {
        return None;
    }
    let (k, v) = t.split_once('=')?;
    Some((k.trim(), v.trim()))
}

/// A string list in Godot's text form: ["a", "b"]
pub fn string_list(items: &[String]) -> String {
    format!("[{}]", items.iter().map(|s| Value::String(s.clone()).to_string()).collect::<Vec<_>>().join(", "))
}

impl ClipCfg {
    pub fn parse(text: &str) -> ClipCfg {
        let crlf = text.contains("\r\n");
        ClipCfg { lines: text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect(), crlf }
    }

    pub fn text(&self) -> String {
        self.lines.join(if self.crlf { "\r\n" } else { "\n" })
    }

    pub fn sections(&self) -> Vec<String> {
        self.lines.iter().filter_map(|l| header(l).map(String::from)).collect()
    }

    /// The line range of a section's body: (header line, end exclusive).
    fn span(&self, section: &str) -> Option<(usize, usize)> {
        let start = self.lines.iter().position(|l| header(l) == Some(section))?;
        let end = self.lines[start + 1..].iter().position(|l| header(l).is_some()).map(|i| start + 1 + i).unwrap_or(self.lines.len());
        Some((start, end))
    }

    fn line_of(&self, section: &str, key: &str) -> Option<usize> {
        let (s, e) = self.span(section)?;
        (s + 1..e).find(|&i| pair(&self.lines[i]).map(|(k, _)| k == key).unwrap_or(false))
    }

    pub fn raw(&self, section: &str, key: &str) -> Option<&str> {
        self.line_of(section, key).and_then(|i| pair(&self.lines[i]).map(|(_, v)| v))
    }

    pub fn value(&self, section: &str, key: &str) -> Option<Value> {
        serde_json::from_str(self.raw(section, key)?).ok()
    }

    pub fn files(&self, section: &str) -> Vec<String> {
        self.value(section, "files").and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().filter_map(|x| x.as_str().map(String::from)).collect()
    }

    /// Set `key=raw` in a section: the existing line is rewritten in place, else the line goes after
    /// the section's last key (comments after it belong to the next section), else a new section is
    /// added at the end.
    pub fn set_raw(&mut self, section: &str, key: &str, raw: &str) {
        let line = format!("{key}={raw}");
        if let Some(i) = self.line_of(section, key) {
            self.lines[i] = line;
            return;
        }
        if let Some((s, e)) = self.span(section) {
            let after = (s + 1..e).rev().find(|&i| pair(&self.lines[i]).is_some()).unwrap_or(s);
            self.lines.insert(after + 1, line);
            return;
        }
        // a new section: a blank line before it, and keep the file's final newline last
        let tail_blank = self.lines.last().map(|l| l.is_empty()).unwrap_or(false);
        if tail_blank {
            self.lines.pop();
        }
        if self.lines.last().map(|l| !l.trim().is_empty()).unwrap_or(false) {
            self.lines.push(String::new());
        }
        self.lines.push(format!("[{section}]"));
        self.lines.push(line);
        if tail_blank {
            self.lines.push(String::new());
        }
    }

    pub fn set(&mut self, section: &str, key: &str, v: &Value) {
        self.set_raw(section, key, &v.to_string());
    }

    pub fn remove(&mut self, section: &str, key: &str) {
        if let Some(i) = self.line_of(section, key) {
            self.lines.remove(i);
        }
    }

    pub fn set_files(&mut self, section: &str, files: &[String]) {
        self.set_raw(section, "files", &string_list(files));
    }
}

/// clips.gd's slots and whether each loops (its `const LOOPING := { "Idle": true, ... }`), in order.
pub fn looping_slots(clips_gd: &str) -> Vec<(String, bool)> {
    let Some(start) = clips_gd.find("const LOOPING") else { return Vec::new() };
    let body = &clips_gd[start..];
    let (Some(open), Some(close)) = (body.find('{'), body.find('}')) else { return Vec::new() };
    body[open + 1..close]
        .split(',')
        .filter_map(|kv| {
            let (k, v) = kv.split_once(':')?;
            let k = k.trim().trim_matches('"');
            (!k.is_empty()).then(|| (k.to_string(), v.trim() == "true"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SHIPPED: &str = include_str!("../../overlay3d/clip_sources.cfg");

    #[test]
    fn shipped_round_trips_byte_for_byte() {
        let c = ClipCfg::parse(SHIPPED);
        assert_eq!(c.text(), SHIPPED);
        assert!(c.sections().contains(&"Talk".to_string()));
        assert_eq!(c.files("Idle"), vec!["Idle-breathing.fbx", "weight shift.fbx"]);
        assert_eq!(c.value("Carried", "lift"), Some(json!(-0.35)));
        assert_eq!(c.value("Sleep", "per_file").unwrap()["Sleeping Idle.fbx"]["cover"], "Cover_Side");
    }

    #[test]
    fn edits_touch_only_their_lines() {
        let mut c = ClipCfg::parse(SHIPPED);
        let mut f = c.files("Wave");
        f.push("emotes/Bow.fbx".into());
        c.set_files("Wave", &f);
        assert_eq!(c.files("Wave"), vec!["Waving.fbx", "emotes/Bow.fbx"]);
        // HardLand: start goes after its last key, before the comment that opens the next section
        c.set("HardLand", "end", &json!(2.5));
        let t = c.text();
        let i = t.find("end=2.5").unwrap();
        assert!(i > t.find("[HardLand]").unwrap() && i < t.find("; Dropped while Carried").unwrap());
        c.set("Brand", "files", &json!(["emotes/Bow.fbx"]));
        assert!(c.text().ends_with("[Brand]\r\nfiles=[\"emotes/Bow.fbx\"]\r\n") || c.text().ends_with("[Brand]\nfiles=[\"emotes/Bow.fbx\"]\n"));
        c.remove("HardLand", "end");
        c.set_files("Wave", &["Waving.fbx".to_string()]);
        c.remove("Brand", "files");
        let after = c.text();
        let changed: Vec<_> = SHIPPED.lines().zip(after.lines()).filter(|(a, b)| a != b).collect();
        assert!(changed.is_empty(), "{changed:?}");
    }

    #[test]
    fn slots_from_clips_gd() {
        let s = looping_slots(include_str!("../../overlay3d/clips.gd"));
        assert_eq!(s[0], ("Idle".to_string(), true));
        assert!(s.contains(&("Surprised".to_string(), false)));
        assert!(s.len() >= 28);
    }
}
