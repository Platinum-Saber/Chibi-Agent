//! The Agent tab (plan B step 4): her chat model, sampling, keep-alive and tool selection, each change
//! sent as `config_set` (the agent checks it, writes Saber's config.toml and applies it live when it
//! can), and a test turn typed here (`text_input`), whose streamed reply and tool pick come back.

use std::time::Instant;

use serde_json::{json, Value};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub model: String,
    pub vision_model: String,
    pub embed_model: String,
    pub temperature: f32,
    pub num_ctx: u32,
    pub keep_alive: String,
    pub select: bool,
    pub families: u32,
    pub margin: f32,
    pub min_sim: f32,
    pub sticky_turns: u32,
    pub quick_replies: bool,
    pub log_content: bool,
}

#[derive(Clone, Debug)]
pub struct Turn {
    pub asked: String,
    pub reply: String,
    pub picked: Option<String>,
    pub first_ms: Option<u128>,
    pub done_ms: Option<u128>,
    started: Instant,
}

#[derive(Default)]
pub struct AgentTab {
    pub got: Option<Settings>, // what the agent says is in use
    pub edit: Option<Settings>,
    pub models: Vec<String>,
    pub family_names: Vec<String>,
    pub last_pick: String,
    pub turns: Vec<Turn>, // newest last
    pub line: String,
    pub note: String, // the last config_state, for the status line
}

impl AgentTab {
    pub fn on_message(&mut self, m: &Value) {
        match m.get("t").and_then(|t| t.as_str()) {
            Some("studio_agent") => {
                let (l, t) = (&m["llm"], &m["tools"]);
                let s = Settings {
                    model: l["model"].as_str().unwrap_or("").into(),
                    vision_model: l["vision_model"].as_str().unwrap_or("").into(),
                    embed_model: l["embed_model"].as_str().unwrap_or("").into(),
                    temperature: l["temperature"].as_f64().unwrap_or(0.8) as f32, // Ollama's own default when unset
                    num_ctx: l["num_ctx"].as_u64().unwrap_or(8192) as u32,
                    keep_alive: l["keep_alive"].as_str().unwrap_or("120s").into(),
                    select: t["select"].as_bool().unwrap_or(true),
                    families: t["families"].as_u64().unwrap_or(3) as u32,
                    margin: t["margin"].as_f64().unwrap_or(0.03) as f32,
                    min_sim: t["min_sim"].as_f64().unwrap_or(0.35) as f32,
                    sticky_turns: t["sticky_turns"].as_u64().unwrap_or(2) as u32,
                    quick_replies: t["quick_replies"].as_bool().unwrap_or(true),
                    log_content: m["logging"]["content"].as_bool().unwrap_or(false),
                };
                let strs = |k: &str| m[k].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                let models: Vec<String> = strs("models");
                if !models.is_empty() {
                    self.models = models;
                }
                self.family_names = strs("family_names");
                self.last_pick = m["last_pick"].as_str().unwrap_or("").into();
                self.edit = Some(s.clone());
                self.got = Some(s);
            }
            Some("config_state") => {
                let what = format!("[{}] {}", m["section"].as_str().unwrap_or(""), m["key"].as_str().unwrap_or(""));
                self.note = if m["ok"].as_bool().unwrap_or(false) {
                    if m["live"].as_bool().unwrap_or(false) { format!("{what} = {} · applied, saved in your config.toml", m["value"]) } else { format!("{what} = {} · saved; takes effect when Raphael restarts", m["value"]) }
                } else {
                    format!("{what}: {}", m["error"].as_str().unwrap_or("refused"))
                };
            }
            Some("bubble") => {
                if let Some(t) = self.turns.last_mut().filter(|t| t.done_ms.is_none()) {
                    t.reply = m["text"].as_str().unwrap_or("").into();
                    if t.first_ms.is_none() && !t.reply.trim().is_empty() {
                        t.first_ms = Some(t.started.elapsed().as_millis());
                    }
                    if m["done"].as_bool().unwrap_or(false) {
                        t.done_ms = Some(t.started.elapsed().as_millis());
                    }
                }
            }
            Some("turn_tools") => {
                if let Some(t) = self.turns.last_mut().filter(|t| t.picked.is_none()) {
                    t.picked = m["picked"].as_str().map(String::from);
                }
            }
            _ => {}
        }
    }

    /// Everything a UI shows for the tab, as JSON.
    pub fn view(&self) -> Value {
        let set = |s: &Settings| json!({"model": s.model, "vision_model": s.vision_model, "embed_model": s.embed_model,
            "temperature": (s.temperature as f64 * 100.0).round() / 100.0, "num_ctx": s.num_ctx, "keep_alive": s.keep_alive,
            "select": s.select, "families": s.families, "margin": (s.margin as f64 * 1000.0).round() / 1000.0,
            "min_sim": (s.min_sim as f64 * 1000.0).round() / 1000.0, "sticky_turns": s.sticky_turns,
            "quick_replies": s.quick_replies, "log_content": s.log_content});
        json!({
            "got": self.got.as_ref().map(set),
            "edit": self.edit.as_ref().map(set),
            "models": self.models,
            "family_names": self.family_names,
            "last_pick": self.turns.iter().rev().find_map(|t| t.picked.clone()).unwrap_or_else(|| self.last_pick.clone()),
            "turns": self.turns.iter().map(|t| json!({"asked": t.asked, "reply": t.reply, "picked": t.picked, "first_ms": t.first_ms.map(|m| m as u64), "done_ms": t.done_ms.map(|m| m as u64)})).collect::<Vec<_>>(),
            "note": self.note,
        })
    }

    /// The edit from a UI's JSON (any subset of the settings' fields), clamped to the agent's ranges.
    pub fn set_edit(&mut self, v: &Value) {
        let Some(e) = self.edit.as_mut() else { return };
        let f = |k: &str| v.get(k).and_then(|x| x.as_f64());
        let u = |k: &str| v.get(k).and_then(|x| x.as_u64());
        let b = |k: &str| v.get(k).and_then(|x| x.as_bool());
        if let Some(m) = v.get("model").and_then(|x| x.as_str()) { e.model = m.into(); }
        if let Some(x) = f("temperature") { e.temperature = (x as f32).clamp(0.0, 2.0); }
        if let Some(x) = u("num_ctx") { e.num_ctx = (x as u32).clamp(1024, 131072); }
        if let Some(k) = v.get("keep_alive").and_then(|x| x.as_str()) { e.keep_alive = k.into(); }
        if let Some(x) = b("select") { e.select = x; }
        if let Some(x) = u("families") { e.families = (x as u32).clamp(1, 14); }
        if let Some(x) = f("margin") { e.margin = (x as f32).clamp(0.0, 0.2); }
        if let Some(x) = f("min_sim") { e.min_sim = (x as f32).clamp(0.0, 1.0); }
        if let Some(x) = u("sticky_turns") { e.sticky_turns = (x as u32).min(6); }
        if let Some(x) = b("quick_replies") { e.quick_replies = x; }
        if let Some(x) = b("log_content") { e.log_content = x; }
    }

    /// The config_set message for one setting.
    pub fn set(&self, section: &str, key: &str, value: Value) -> Value {
        json!({"t": "config_set", "section": section, "key": key, "value": value})
    }

    /// Compare the edit with what's in use and return a config_set for each difference.
    pub fn changes(&self) -> Vec<Value> {
        let (Some(e), Some(g)) = (&self.edit, &self.got) else { return Vec::new() };
        let mut out = Vec::new();
        let close = |a: f32, b: f32| (a - b).abs() < 0.0005;
        if e.model != g.model { out.push(self.set("ollama", "model", json!(e.model))); }
        if !close(e.temperature, g.temperature) { out.push(self.set("ollama", "temperature", json!((e.temperature as f64 * 100.0).round() / 100.0))); }
        if e.num_ctx != g.num_ctx { out.push(self.set("ollama", "num_ctx", json!(e.num_ctx))); }
        if e.keep_alive != g.keep_alive { out.push(self.set("ollama", "keep_alive", json!(e.keep_alive))); }
        if e.select != g.select { out.push(self.set("tools", "select", json!(e.select))); }
        if e.families != g.families { out.push(self.set("tools", "families", json!(e.families))); }
        if !close(e.margin, g.margin) { out.push(self.set("tools", "margin", json!((e.margin as f64 * 1000.0).round() / 1000.0))); }
        if !close(e.min_sim, g.min_sim) { out.push(self.set("tools", "min_sim", json!((e.min_sim as f64 * 1000.0).round() / 1000.0))); }
        if e.sticky_turns != g.sticky_turns { out.push(self.set("tools", "sticky_turns", json!(e.sticky_turns))); }
        if e.quick_replies != g.quick_replies { out.push(self.set("tools", "quick_replies", json!(e.quick_replies))); }
        if e.log_content != g.log_content { out.push(self.set("logging", "content", json!(e.log_content))); }
        out
    }

    /// A test turn: the message to send, and a new entry in the log.
    pub fn send_turn(&mut self) -> Option<Value> {
        let text: String = self.line.trim().chars().take(2000).collect();
        if text.is_empty() {
            return None;
        }
        self.turns.push(Turn { asked: text.clone(), reply: String::new(), picked: None, first_ms: None, done_ms: None, started: Instant::now() });
        if self.turns.len() > 20 {
            self.turns.remove(0);
        }
        self.line.clear();
        Some(json!({"t": "text_input", "text": text}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status() -> Value {
        json!({"t": "studio_agent", "llm": {"model": "qwen3.5-text:4b", "vision_model": "qwen3.5:4b", "embed_model": "nomic-embed-text", "temperature": 0.4, "num_ctx": 8192, "keep_alive": "120s"},
               "tools": {"select": true, "families": 3, "margin": 0.03, "min_sim": 0.35, "sticky_turns": 2, "quick_replies": true},
               "logging": {"content": false}, "models": ["qwen3.5-text:4b", "qwen3.5:4b"], "family_names": ["windows", "files"], "last_pick": ""})
    }

    #[test]
    fn only_changes_are_sent() {
        let mut a = AgentTab::default();
        a.on_message(&status());
        assert!(a.changes().is_empty());
        let e = a.edit.as_mut().unwrap();
        e.temperature = 0.6;
        e.keep_alive = "10m".into();
        e.quick_replies = false;
        let c = a.changes();
        assert_eq!(c.len(), 3);
        assert_eq!(c[0], json!({"t": "config_set", "section": "ollama", "key": "temperature", "value": 0.6}));
        assert_eq!(c[2]["key"], "quick_replies");
    }

    #[test]
    fn a_test_turn_collects_its_reply() {
        let mut a = AgentTab::default();
        a.line = "What's on tomorrow?".into();
        let m = a.send_turn().unwrap();
        assert_eq!(m, json!({"t": "text_input", "text": "What's on tomorrow?"}));
        a.on_message(&json!({"t": "turn_tools", "picked": "calendar 0.61"}));
        a.on_message(&json!({"t": "bubble", "text": "Tomorrow you", "stream": true, "done": false}));
        a.on_message(&json!({"t": "bubble", "text": "Tomorrow you have a lab at two.", "stream": true, "done": true}));
        let t = a.turns.last().unwrap();
        assert_eq!((t.reply.as_str(), t.picked.as_deref()), ("Tomorrow you have a lab at two.", Some("calendar 0.61")));
        assert!(t.first_ms.is_some() && t.done_ms.is_some());
        // a bubble after the turn ended (a reminder, say) doesn't overwrite it
        a.on_message(&json!({"t": "bubble", "text": "Notice. Something else", "done": true}));
        assert_eq!(a.turns.last().unwrap().reply, "Tomorrow you have a lab at two.");
    }

    #[test]
    fn config_state_reads_back() {
        let mut a = AgentTab::default();
        a.on_message(&json!({"t": "config_state", "section": "ollama", "key": "vision_model", "ok": true, "value": "x", "live": false}));
        assert!(a.note.contains("restarts"));
        a.on_message(&json!({"t": "config_state", "section": "tools", "key": "allowed_roots", "ok": false, "error": "[tools] allowed_roots can't be set from the studio"}));
        assert!(a.note.contains("can't be set"));
    }
}
