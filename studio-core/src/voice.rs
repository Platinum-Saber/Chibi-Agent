//! The Voice tab (plan B step 3): her engine (F5 clone or Kokoro), voice, speed and NFE, sent to the
//! agent as `voice_tune` (it relays it to the voice process, and the overlay keeps it in character.toml),
//! and "say this line" (`command: voice_test`), with the agent's timings for each test line.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// Kokoro's English groups first, as the Customize window lists them.
pub const KOKORO_GROUPS: [(&str, &str); 4] = [("af", "American female"), ("am", "American male"), ("bf", "British female"), ("bm", "British male")];
pub const TEST_LINE: &str = "Understood, Sir. The report is ready.";

#[derive(Clone, Debug, PartialEq)]
pub struct Tune {
    pub kokoro: bool,
    pub voice: String, // f5: a reference .wav ("" = config.toml's); kokoro: a voice id
    pub speed: f32,
    pub nfe: u32,
}

impl Tune {
    pub fn from_json(v: &Value) -> Tune {
        Tune {
            kokoro: v.get("engine").and_then(|e| e.as_str()) == Some("kokoro"),
            voice: v.get("voice").and_then(|e| e.as_str()).unwrap_or("").to_string(),
            speed: v.get("speed").and_then(|e| e.as_f64()).unwrap_or(0.9) as f32,
            nfe: v.get("nfe").and_then(|e| e.as_u64()).unwrap_or(8) as u32,
        }
    }

    pub fn msg(&self) -> Value {
        json!({"t": "voice_tune", "engine": if self.kokoro { "kokoro" } else { "f5" }, "voice": self.voice,
               "speed": (self.speed * 100.0).round() / 100.0, "nfe": self.nfe})
    }

    /// For a UI: the tune as JSON (engine, voice, speed, nfe, label).
    pub fn to_json(&self) -> Value {
        let mut m = self.msg();
        m.as_object_mut().map(|o| { o.remove("t"); o.insert("label".into(), json!(self.label())); });
        m
    }

    pub fn label(&self) -> String {
        if self.kokoro {
            format!("Kokoro · {}", if self.voice.is_empty() { "bf_emma" } else { &self.voice })
        } else {
            let name = Path::new(&self.voice).file_name().map(|n| n.to_string_lossy().to_string());
            format!("F5 · {}", name.unwrap_or_else(|| "config's reference".into()))
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Config {
    pub f5: bool,
    pub reference: String,
    pub kokoro_dir: String,
    pub speed: f32,
    pub nfe: u32,
    pub f5_engine: String,
    pub f5_onnx_ep: String,
    pub stt_model: String,
}

#[derive(Clone, Debug)]
pub struct Test {
    pub utt: String,
    pub text: String,
    pub first_ms: Option<u64>,
    pub total_ms: Option<u64>,
    pub cancelled: bool,
    pub tune: String,
}

#[derive(Default)]
pub struct VoiceTab {
    pub config: Option<Config>,
    pub current: Option<Tune>, // what Raphael uses (None until the agent says)
    pub edit: Option<Tune>,    // what the tab shows
    pub kokoro: Vec<String>,
    pub refs: Vec<PathBuf>,
    pub line: String,
    pub history: Vec<Test>, // newest first
    pub pending_tune: Option<String>, // the tune label of the next test line
}

impl VoiceTab {
    pub fn new() -> VoiceTab {
        VoiceTab { line: TEST_LINE.into(), ..Default::default() }
    }

    /// config.toml's own voice: her F5 clone, or Kokoro's bf_emma while F5 is off.
    pub fn config_tune(&self) -> Tune {
        match &self.config {
            Some(c) if c.f5 => Tune { kokoro: false, voice: String::new(), speed: c.speed, nfe: c.nfe },
            Some(c) => Tune { kokoro: true, voice: "bf_emma".into(), speed: 1.0, nfe: c.nfe },
            None => Tune { kokoro: false, voice: String::new(), speed: 0.9, nfe: 8 },
        }
    }

    pub fn dirty(&self) -> bool {
        self.edit.is_some() && self.edit != self.current.clone().or_else(|| Some(self.config_tune()))
    }

    pub fn on_message(&mut self, m: &Value) {
        match m.get("t").and_then(|t| t.as_str()) {
            Some("studio_voice") => {
                let c = &m["config"];
                let cfg = Config {
                    f5: c["f5"].as_bool().unwrap_or(false),
                    reference: c["reference"].as_str().unwrap_or("").to_string(),
                    kokoro_dir: c["kokoro_dir"].as_str().unwrap_or("").to_string(),
                    speed: c["speed"].as_f64().unwrap_or(0.9) as f32,
                    nfe: c["nfe"].as_u64().unwrap_or(8) as u32,
                    f5_engine: c["f5_engine"].as_str().unwrap_or("torch").to_string(),
                    f5_onnx_ep: c["f5_onnx_ep"].as_str().unwrap_or("").to_string(),
                    stt_model: c["stt_model"].as_str().unwrap_or("").to_string(),
                };
                self.kokoro = kokoro_voices(Path::new(&cfg.kokoro_dir));
                self.refs = f5_refs(&cfg.reference);
                self.config = Some(cfg);
                let was_clean = !self.dirty();
                self.current = m.get("current").filter(|c| !c.is_null()).map(Tune::from_json);
                if self.edit.is_none() || was_clean {
                    self.edit = Some(self.current.clone().unwrap_or_else(|| self.config_tune()));
                }
            }
            Some("speak_timing") => {
                let utt = m["utt_id"].as_str().unwrap_or("").to_string();
                let ms = m["ms"].as_u64();
                let i = match self.history.iter().position(|t| t.utt == utt) {
                    Some(i) => i,
                    None => {
                        let tune = self.pending_tune.take().unwrap_or_else(|| self.current.clone().unwrap_or_else(|| self.config_tune()).label());
                        self.history.insert(0, Test { utt, text: m["text"].as_str().unwrap_or("").to_string(), first_ms: None, total_ms: None, cancelled: false, tune });
                        self.history.truncate(20);
                        0
                    }
                };
                let t = &mut self.history[i];
                match m["state"].as_str() {
                    Some("start") => t.first_ms = ms,
                    Some("end") => t.total_ms = ms,
                    Some("cancel") => {
                        t.cancelled = true;
                        t.total_ms = ms;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// What to send for "Say": the voice first when it was changed, then the line.
    pub fn say(&mut self) -> Vec<Value> {
        let mut out = Vec::new();
        if self.dirty() {
            out.extend(self.apply());
        }
        let text: String = self.line.trim().chars().take(300).collect();
        if !text.is_empty() {
            self.pending_tune = Some(self.edit.clone().unwrap_or_else(|| self.config_tune()).label());
            out.push(json!({"t": "command", "name": "voice_test", "arg": text}));
        }
        out
    }

    pub fn apply(&mut self) -> Option<Value> {
        let e = self.edit.clone()?;
        self.current = Some(e.clone());
        Some(e.msg())
    }

    /// Everything a UI shows for the tab, as JSON.
    pub fn view(&self) -> Value {
        let cfg = self.config.as_ref().map(|c| json!({"f5": c.f5, "reference": c.reference, "kokoro_dir": c.kokoro_dir, "speed": c.speed, "nfe": c.nfe,
            "f5_engine": c.f5_engine, "f5_onnx_ep": c.f5_onnx_ep, "stt_model": c.stt_model}));
        let in_use = self.current.clone().unwrap_or_else(|| self.config_tune());
        json!({
            "config": cfg,
            "current": in_use.to_json(),
            "edit": self.edit.clone().unwrap_or_else(|| self.config_tune()).to_json(),
            "dirty": self.dirty(),
            "kokoro": self.kokoro.iter().map(|id| json!({"id": id, "group": group_of(id)})).collect::<Vec<_>>(),
            "refs": self.refs.iter().map(|p| json!({"path": p.display().to_string(), "name": p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default(),
                "transcript": p.with_extension("txt").is_file()})).collect::<Vec<_>>(),
            "line": self.line,
            "history": self.history.iter().map(|t| json!({"utt": t.utt, "text": t.text, "first_ms": t.first_ms, "total_ms": t.total_ms, "cancelled": t.cancelled, "tune": t.tune})).collect::<Vec<_>>(),
        })
    }

    /// The edit from a UI's JSON (engine, voice, speed, nfe), clamped like the agent clamps it.
    pub fn set_edit(&mut self, v: &Value) {
        let mut t = Tune::from_json(v);
        t.speed = t.speed.clamp(0.5, 1.6);
        t.nfe = t.nfe.clamp(4, 32);
        self.edit = Some(t);
    }

    /// Back to config.toml's voice (sent on Apply).
    pub fn reset(&mut self) {
        self.edit = Some(self.config_tune());
    }
}

/// The voice ids in Kokoro's voices-v1.0.bin (an .npz: a zip of <id>.npy), English groups first.
pub fn kokoro_voices(dir: &Path) -> Vec<String> {
    let Ok(bytes) = std::fs::read(dir.join("voices-v1.0.bin")) else { return Vec::new() };
    let mut names: Vec<String> = zip_names(&bytes).into_iter().filter_map(|n| n.strip_suffix(".npy").map(String::from)).collect();
    let rank = |n: &str| KOKORO_GROUPS.iter().position(|g| n.starts_with(g.0)).unwrap_or(KOKORO_GROUPS.len());
    names.sort_by(|a, b| rank(a).cmp(&rank(b)).then(a.cmp(b)));
    names
}

pub fn group_of(id: &str) -> &'static str {
    KOKORO_GROUPS.iter().find(|g| id.starts_with(g.0)).map(|g| g.1).unwrap_or("other language")
}

/// File names in a zip's central directory (end-of-central-directory record, then the entries).
pub fn zip_names(b: &[u8]) -> Vec<String> {
    let u16le = |i: usize| b.get(i..i + 2).map(|s| u16::from_le_bytes([s[0], s[1]]) as usize);
    let u32le = |i: usize| b.get(i..i + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize);
    let Some(eocd) = (0..b.len().saturating_sub(21)).rev().take(70_000).find(|&i| b[i..].starts_with(&[0x50, 0x4b, 0x05, 0x06])) else { return Vec::new() };
    let (Some(count), Some(mut at)) = (u16le(eocd + 10), u32le(eocd + 16)) else { return Vec::new() };
    let mut out = Vec::new();
    for _ in 0..count {
        if !b.get(at..).map(|s| s.starts_with(&[0x50, 0x4b, 0x01, 0x02])).unwrap_or(false) {
            break;
        }
        let (Some(n), Some(x), Some(c)) = (u16le(at + 28), u16le(at + 30), u16le(at + 32)) else { break };
        if let Some(name) = b.get(at + 46..at + 46 + n) {
            out.push(String::from_utf8_lossy(name).to_string());
        }
        at += 46 + n + x + c;
    }
    out
}

/// F5 reference clips: the .wav files beside config.toml's reference (each needs its .txt transcript).
pub fn f5_refs(reference: &str) -> Vec<PathBuf> {
    let Some(dir) = Path::new(reference).parent().filter(|d| !d.as_os_str().is_empty()) else { return Vec::new() };
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|r| r.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().map(|x| x.eq_ignore_ascii_case("wav")).unwrap_or(false)).collect())
        .unwrap_or_default();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zip with only a central directory and an end record: enough for zip_names.
    fn fake_zip(names: &[&str]) -> Vec<u8> {
        let mut cd = Vec::new();
        for n in names {
            let mut e = vec![0x50, 0x4b, 0x01, 0x02];
            e.extend([0u8; 24]); // versions, flags, method, time, date, crc, sizes
            e.extend((n.len() as u16).to_le_bytes());
            e.extend([0u8; 2]); // extra length
            e.extend([0u8; 2]); // comment length
            e.extend([0u8; 12]); // disk, attributes, local header offset
            e.extend(n.as_bytes());
            cd.extend(e);
        }
        let mut z = vec![0u8; 8]; // stand-in for the file data before the central directory
        let at = z.len() as u32;
        z.extend(&cd);
        z.extend([0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
        z.extend((names.len() as u16).to_le_bytes());
        z.extend((names.len() as u16).to_le_bytes());
        z.extend((cd.len() as u32).to_le_bytes());
        z.extend(at.to_le_bytes());
        z.extend([0u8; 2]);
        z
    }

    #[test]
    fn reads_zip_names() {
        assert_eq!(zip_names(&fake_zip(&["bf_emma.npy", "af_heart.npy"])), vec!["bf_emma.npy", "af_heart.npy"]);
        assert!(zip_names(b"not a zip").is_empty());
    }

    #[test]
    fn kokoro_list_puts_english_first() {
        let d = std::env::temp_dir().join(format!("studio-kokoro-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("voices-v1.0.bin"), fake_zip(&["zf_xiaobei.npy", "bm_george.npy", "af_heart.npy", "bf_emma.npy"])).unwrap();
        assert_eq!(kokoro_voices(&d), vec!["af_heart", "bf_emma", "bm_george", "zf_xiaobei"]);
        assert_eq!(group_of("zf_xiaobei"), "other language");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn edits_apply_and_say() {
        let mut v = VoiceTab::new();
        v.on_message(&json!({"t": "studio_voice", "config": {"f5": true, "speed": 0.9, "nfe": 8}, "current": null}));
        assert_eq!(v.edit, Some(Tune { kokoro: false, voice: "".into(), speed: 0.9, nfe: 8 }));
        assert!(!v.dirty());
        // say with no change: only the test line
        let out = v.say();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0]["name"], "voice_test");
        // switch to Kokoro: say sends the voice first
        v.edit = Some(Tune { kokoro: true, voice: "bf_emma".into(), speed: 1.0, nfe: 8 });
        assert!(v.dirty());
        let out = v.say();
        assert_eq!(out[0], json!({"t": "voice_tune", "engine": "kokoro", "voice": "bf_emma", "speed": 1.0, "nfe": 8}));
        assert!(!v.dirty());
        // the agent's echo of what's in use doesn't overwrite an edit in progress
        v.edit.as_mut().unwrap().speed = 1.2;
        v.on_message(&json!({"t": "studio_voice", "config": {"f5": true}, "current": {"engine": "kokoro", "voice": "bf_emma", "speed": 1.0, "nfe": 8}}));
        assert_eq!(v.edit.as_ref().unwrap().speed, 1.2);
    }

    #[test]
    fn timings_fill_the_history() {
        let mut v = VoiceTab::new();
        v.pending_tune = Some("Kokoro · bf_emma".into());
        v.on_message(&json!({"t": "speak_timing", "utt_id": "test-1", "text": "Hi", "state": "start", "ms": 420}));
        v.on_message(&json!({"t": "speak_timing", "utt_id": "test-1", "text": "Hi", "state": "end", "ms": 1810}));
        assert_eq!(v.history.len(), 1);
        let t = &v.history[0];
        assert_eq!((t.first_ms, t.total_ms, t.tune.as_str()), (Some(420), Some(1810), "Kokoro · bf_emma"));
    }
}
