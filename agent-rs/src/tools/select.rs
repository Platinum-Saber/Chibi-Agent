//! tools/select.py: per-turn tool selection. The 4B model gets only the tool families this
//! request needs, not all the schemas: small models pick tools better from a short list.
//! Selection is by family, so multi-step flows keep their partners (search_files -> move_file).
//! Each family has a descriptor for nomic-embed-text; anything unsure falls back to every tool.
//! The families and descriptors are Python's, including the ones whose tools this agent doesn't
//! have yet (mail, calendar), so the scores and cut-offs are the same.

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value;

use super::TOOLS;
use crate::llm::Ollama;
use crate::{info, warn};

pub const FAMILIES: &[(&str, &[&str], &str)] = &[
    ("windows", &["open_app", "focus_window", "arrange_window", "close_window"],
     "Open, launch, start, switch to, focus, close, minimise, maximise or snap application windows. \
      Open Spotify. Switch to Chrome. Close it. Snap this window to the left. Launch VS Code."),
    ("files", &["search_files", "open_path", "move_file", "copy_file", "grep_files", "list_folder", "read_file", "create_folder", "create_file"],
     "Files and folders on the PC: find, open, move, rename, copy, list, read or create files and folders, \
      search text inside documents. Where is my resume? Move report.docx to Documents. \
      What's in my Downloads folder? Make a new folder."),
    ("mail", &["mail_list", "read_mail"],
     "Email and Gmail: new mail, unread messages, inbox, search mail, read an email from someone. \
      Any new mail? Did the professor email me? Read the second one."),
    ("calendar", &["calendar_events"],
     "Calendar, schedule and events: meetings, classes, appointments today, tomorrow or this week. \
      What's on today? Am I free on Friday? When is my next meeting?"),
    ("memory", &["remember", "recall_memory", "forget_memory"],
     "Long-term memory about Saber: remember a fact or preference, recall what you know, forget something. \
      Remember that my sister is called Aiko. What do you know about my project? Forget that."),
    ("reminders", &["set_reminder", "list_reminders", "cancel_reminder"],
     "Reminders, timers and alarms: remind me later, set a timer, list or cancel reminders. \
      Remind me at 6 to call mum. Set a timer for ten minutes. What reminders do I have?"),
    ("media", &["media", "set_volume"],
     "Music, video and sound: play, pause, resume, skip or go back a track, volume up or down, mute. \
      Pause the music. Skip this song. Turn it up. Set volume to 30."),
    ("web", &["open_url", "web_search"],
     "The internet and browser: search the web, look something up online, YouTube, open a website or link. \
      Search YouTube for lo-fi. Open github.com in the browser."),
    ("lookup", &["news", "weather", "price", "look_up"],
     "Find out something current or unknown online: news, headlines, weather, forecast, rain, \
      stock prices, crypto, exchange rates, facts. What's the news on the election? Will it rain \
      tomorrow? How much is Nvidia stock? USD to LKR. Who invented the transistor?"),
    ("system", &["get_time", "system_info", "focused_window", "running_apps", "network"],
     "The PC's state: time and date, battery, CPU, RAM, GPU memory, disk space, which apps are running, \
      the window in front, internet connection, Wi-Fi, ping. How much battery is left? Is my internet down?"),
    ("screen", &["look_at_screen"],
     "Take a screenshot and see what Saber sees: look at this, what's this error, read what's on screen, what is on my screen."),
    ("clipboard", &["get_clipboard", "set_clipboard"],
     "The clipboard: what did I copy, read the clipboard, copy this text, paste."),
    ("shell", &["run_shell"],
     "Run a PowerShell or terminal command, a script, processes, advanced system tasks. \
      Show which processes use the most memory, using PowerShell."),
    ("recycle", &["recycle_bin", "recycle_bin_action"],
     "The Recycle Bin and trash: what's in the bin, restore a deleted file, open the Recycle Bin."),
];

/// Cheap, frequent, and asked for in phrases too short to embed well ("look at this").
const CORE: &[&str] = &["look_at_screen", "remember", "open_app"];
/// "read the second one" means little alone: let the last turn's topic count too
const PREV_WEIGHT: f32 = 0.7;

/// The picker's settings ([tools]), changeable at runtime from Raphael Studio (config_set).
#[derive(Clone, Copy, Debug)]
pub struct PickCfg {
    pub enabled: bool,
    pub k: usize,
    pub margin: f32,
    pub min_sim: f32,
    pub sticky_turns: usize,
}

pub struct Picker {
    cfg: Mutex<PickCfg>,
    vecs: Mutex<Option<Vec<Vec<f32>>>>, // unit vectors, one per family
    last: Mutex<String>,                // the last pick, as logged ("media 0.61, calendar 0.58" / "all")
}

fn unit(v: &[f32]) -> Vec<f32> {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 { v.iter().map(|x| x / n).collect() } else { vec![0.0; v.len()] }
}

fn family_of(tool: &str) -> Option<usize> {
    FAMILIES.iter().position(|(_, ts, _)| ts.contains(&tool))
}

impl Picker {
    /// [tools] select, families, margin, min_sim, sticky_turns (Python's defaults).
    pub fn new(cfg: &Value) -> Picker {
        let t = cfg.get("tools");
        let f = |k: &str, d: f64| t.and_then(|t| t.get(k)).and_then(|v| v.as_f64()).unwrap_or(d);
        Picker {
            cfg: Mutex::new(PickCfg {
                enabled: t.and_then(|t| t.get("select")).and_then(|v| v.as_bool()).unwrap_or(true),
                k: f("families", 3.0) as usize,
                margin: f("margin", 0.03) as f32,
                min_sim: f("min_sim", 0.35) as f32,
                sticky_turns: f("sticky_turns", 2.0) as usize,
            }),
            vecs: Mutex::new(None),
            last: Mutex::new(String::new()),
        }
    }

    pub fn settings(&self) -> PickCfg {
        *self.cfg.lock().unwrap()
    }

    pub fn set(&self, c: PickCfg) {
        *self.cfg.lock().unwrap() = c;
    }

    pub fn sticky_turns(&self) -> usize {
        self.settings().sticky_turns
    }

    /// The families the last turn's pick sent, as logged.
    pub fn last(&self) -> String {
        self.last.lock().unwrap().clone()
    }

    pub fn enabled(&self) -> bool {
        self.settings().enabled
    }

    /// Embed the family descriptors once; retried on the next turn if Ollama wasn't up yet.
    pub async fn warm(&self, llm: &Ollama) -> bool {
        if !self.enabled() {
            return false;
        }
        if self.vecs.lock().unwrap().is_some() {
            return true;
        }
        let texts: Vec<String> = FAMILIES.iter().map(|(_, _, d)| d.to_string()).collect();
        match tokio::time::timeout(Duration::from_secs(10), llm.embed(&texts, false)).await {
            Ok(Ok(v)) if v.len() == FAMILIES.len() => {
                *self.vecs.lock().unwrap() = Some(v.iter().map(|x| unit(x)).collect());
                true
            }
            Ok(Ok(_)) => false,
            Ok(Err(e)) => {
                warn!("select", "tool selection off for now: {e}");
                false
            }
            Err(_) => {
                warn!("select", "tool selection off for now: the descriptors took over 10 s");
                false
            }
        }
    }

    fn scores(&self, q: &[f32]) -> Option<Vec<f32>> {
        let g = self.vecs.lock().unwrap();
        let q = unit(q);
        Some(g.as_ref()?.iter().map(|u| u.iter().zip(&q).map(|(a, b)| a * b).sum()).collect())
    }

    /// Tool names in registry order, or None for every tool.
    pub fn pick(&self, vec: Option<&[f32]>, prev: Option<&[f32]>, sticky: &HashSet<String>) -> Option<Vec<&'static str>> {
        let now = self.scores(vec?)?;
        let before = prev.and_then(|p| self.scores(p)).unwrap_or_else(|| vec![0.0; now.len()]);
        let scores: Vec<f32> = now.iter().zip(&before).map(|(a, b)| a.max(PREV_WEIGHT * b)).collect();
        let mut ranked: Vec<usize> = (0..scores.len()).collect();
        ranked.sort_by(|&a, &b| scores[b].partial_cmp(&scores[a]).unwrap()); // stable, as sorted()
        let best = ranked[0];
        let c = self.settings();
        if scores[best] < c.min_sim {
            let why = format!("all (best family {} {:.2} is unsure)", FAMILIES[best].0, scores[best]);
            info!("select", "tools: {why}");
            *self.last.lock().unwrap() = why;
            return None;
        }
        let cut = scores[ranked[c.k.clamp(1, ranked.len()) - 1]] - c.margin;
        let mut chosen: HashSet<usize> = ranked.iter().copied().filter(|&f| scores[f] >= cut).collect();
        chosen.extend(sticky.iter().filter_map(|t| family_of(t)));
        let picked = ranked.iter().filter(|f| chosen.contains(f)).map(|&f| format!("{} {:.2}", FAMILIES[f].0, scores[f])).collect::<Vec<_>>().join(", ");
        info!("select", "tools: {picked}");
        *self.last.lock().unwrap() = picked;
        let names: HashSet<&str> = CORE.iter().copied().chain(chosen.iter().flat_map(|&f| FAMILIES[f].1.iter().copied())).collect();
        // a tool with no family is always sent rather than silently hidden
        Some(TOOLS.iter().map(|t| t.name).filter(|n| names.contains(n) || family_of(n).is_none()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_match_python() {
        let py = include_str!("../../../agent/chibi_agent/tools/select.py");
        for (name, tools, _) in FAMILIES {
            let quoted: Vec<String> = tools.iter().map(|t| format!("\"{t}\"")).collect();
            assert!(py.contains(&format!("\"{name}\": ((")), "{name}");
            for q in quoted {
                assert!(py.contains(&q), "{q}");
            }
        }
        // every local tool has a family
        for t in TOOLS {
            assert!(family_of(t.name).is_some(), "{}", t.name);
        }
    }

    fn picker_with(vecs: Vec<Vec<f32>>) -> Picker {
        let p = Picker::new(&serde_json::json!({}));
        *p.vecs.lock().unwrap() = Some(vecs.iter().map(|v| unit(v)).collect());
        p
    }

    /// One axis per family: a query along an axis scores 1 for that family, 0 for the rest.
    fn axis(i: usize, w: f32) -> Vec<f32> {
        let mut v = vec![0.0; FAMILIES.len()];
        v[i] = w;
        v
    }

    #[test]
    fn picks_families_core_and_sticky() {
        let fam = |n: &str| FAMILIES.iter().position(|f| f.0 == n).unwrap();
        let p = picker_with((0..FAMILIES.len()).map(|i| axis(i, 1.0)).collect());
        // media first, then system and clipboard: the top 3 (k) families, nothing else
        let mut media = axis(fam("media"), 1.0);
        media[fam("system")] = 0.9;
        media[fam("clipboard")] = 0.8;
        let got = p.pick(Some(&media), None, &HashSet::new()).unwrap();
        let mut want: Vec<&str> = TOOLS.iter().map(|t| t.name).filter(|n| {
            ["media", "set_volume", "get_time", "system_info", "focused_window", "running_apps", "network",
             "get_clipboard", "set_clipboard", "look_at_screen", "remember", "open_app"].contains(n)
        }).collect();
        assert_eq!(got, want);
        // the previous turn's topic counts at 0.7: "read the second one" after a files question
        let files = axis(fam("files"), 1.0);
        let got = p.pick(Some(&media), Some(&files), &HashSet::new()).unwrap();
        assert!(got.contains(&"read_file"));
        // a sticky tool keeps its family
        let sticky: HashSet<String> = ["list_folder".to_string()].into();
        let got = p.pick(Some(&media), None, &sticky).unwrap();
        assert!(got.contains(&"move_file") && got.contains(&"set_volume"));
        // unsure: every tool
        let mut weak = vec![0.1; FAMILIES.len()];
        weak.push(1.0); // mostly off every family axis
        let p2 = picker_with((0..FAMILIES.len()).map(|i| { let mut v = axis(i, 1.0); v.push(0.0); v }).collect());
        assert!(p2.pick(Some(&weak), None, &HashSet::new()).is_none());
        want.clear();
    }
}
