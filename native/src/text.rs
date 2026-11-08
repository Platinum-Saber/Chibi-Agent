//! Text helpers in Rust (branch rust/everything): the streamed-reply sentence splitter
//! (llm.SentenceSplitter) and a regex `Pattern` (fancy-regex: look-around like Python's re)
//! for the orchestrator's per-turn checks (CLAIM, CANT, URGENT, YES/NO, briefing, form).

use fancy_regex::Regex;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

/// A compiled pattern with the parts of Python's re API the agent uses.
#[pyclass(frozen)]
pub struct Pattern {
    re: Regex,
}

#[pymethods]
impl Pattern {
    #[new]
    #[pyo3(signature = (pattern, ignorecase = false))]
    fn new(pattern: &str, ignorecase: bool) -> PyResult<Self> {
        let p = if ignorecase { format!("(?i){pattern}") } else { pattern.to_string() };
        Regex::new(&p).map(|re| Pattern { re }).map_err(|e| PyValueError::new_err(e.to_string()))
    }

    /// The first match's groups (group 0 first, None for groups that didn't take part), or None.
    fn search(&self, text: &str) -> Option<Vec<Option<String>>> {
        let caps = self.re.captures(text).ok()??;
        Some(caps.iter().map(|g| g.map(|m| m.as_str().to_string())).collect())
    }

    fn is_match(&self, text: &str) -> bool {
        self.re.is_match(text).unwrap_or(false)
    }

    /// re.sub with a literal replacement; count 0 = all.
    #[pyo3(signature = (repl, text, count = 0))]
    fn sub(&self, repl: &str, text: &str, count: usize) -> String {
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        let mut n = 0;
        let mut at = 0;
        while at <= text.len() {
            let Ok(Some(m)) = self.re.find_from_pos(text, at) else { break };
            out.push_str(&text[last..m.start()]);
            out.push_str(repl);
            last = m.end();
            n += 1;
            if count != 0 && n == count {
                break;
            }
            at = if m.end() == m.start() {
                match text[m.end()..].chars().next() { Some(c) => m.end() + c.len_utf8(), None => text.len() + 1 }
            } else {
                m.end()
            };
        }
        out.push_str(&text[last.min(text.len())..]);
        out
    }
}

/// llm.SentenceSplitter: feed streamed text, get whole sentences as they end; a run-on longer
/// than max_chars (characters, as Python counts them) is cut at its last ", " or space.
#[pyclass]
pub struct SentenceSplitter {
    buf: String,
    #[pyo3(get)]
    max_chars: usize,
    boundary: Regex,
}

fn char_prefix(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) { Some((i, _)) => &s[..i], None => s }
}

#[pymethods]
impl SentenceSplitter {
    #[new]
    #[pyo3(signature = (max_chars = 160))]
    fn new(max_chars: usize) -> Self {
        SentenceSplitter { buf: String::new(), max_chars, boundary: Regex::new(r"(?<=[.?!])\s+|\n+").expect("valid") }
    }

    #[getter]
    fn buf(&self) -> &str {
        &self.buf
    }

    fn feed(&mut self, text: &str) -> Vec<String> {
        self.buf.push_str(text);
        let mut out = Vec::new();
        loop {
            if let Ok(Some(m)) = self.boundary.find(&self.buf) {
                let s = self.buf[..m.start()].trim().to_string();
                self.buf = self.buf[m.end()..].to_string();
                if !s.is_empty() { out.push(s); }
                continue;
            }
            if self.buf.chars().count() > self.max_chars {
                let head = char_prefix(&self.buf, self.max_chars);
                let cut = [head.rfind(", "), head.rfind(' ')].into_iter().flatten().max();
                if let Some(cut) = cut.filter(|&c| c > 0) {
                    out.push(self.buf[..cut + 1].trim().to_string());
                    self.buf = self.buf[cut + 1..].trim_start().to_string();
                    continue;
                }
            }
            return out;
        }
    }

    fn flush(&mut self) -> Vec<String> {
        let s = self.buf.trim().to_string();
        self.buf.clear();
        if s.is_empty() { vec![] } else { vec![s] }
    }
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Pattern>()?;
    m.add_class::<SentenceSplitter>()?;
    Ok(())
}
