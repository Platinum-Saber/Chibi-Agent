//! The Animations tab (plan B step 7): her 3D clip slots (clips.gd) and the Mixamo takes that play
//! them (clip_sources.cfg). Edits go into a full copy of the cfg in %APPDATA%\ChibiAgent (deploy
//! mirrors the app folder, so the shipped file can't keep them), which raphael.gd reads when it
//! exists; saving sends `clips_reload` so her Godot bakes again. New takes are copied into
//! overlay3d/anims/mixamo/<group>/ (deploy adds that folder with /E and never deletes from it), then
//! the project is imported headless so Godot can load them.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::Instant;

use serde_json::{json, Value};

use crate::clipcfg::{looping_slots, ClipCfg};

pub const UNGROUPED: &str = "(ungrouped)";

#[derive(Default)]
pub struct AnimTab {
    pub project: Option<PathBuf>, // overlay3d
    pub cfg: Option<ClipCfg>,
    saved_text: String,
    pub from_user: bool,                // the cfg came from AppData (else the shipped one)
    pub slots: Vec<(String, bool)>,     // clips.gd slots and whether they loop
    pub library: Vec<(String, String)>, // (group, path under anims/mixamo, "/" separated)
    pub selected: String,
    pub take: String, // the take previewed (path under anims/mixamo), "" = the slot's own pick
    pub add_pick: String,
    pub group: String, // the group a new FBX goes into
    pub note: String,
    pub import: Option<Receiver<Result<(String, u128), String>>>,
    pub import_ms: Option<u128>,
    pub reload_at: Option<Instant>, // a clips_reload was sent (bake time read from Godot's log)
    pub bake_ms: Option<u128>,
}

pub fn user_cfg() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("ChibiAgent").join("clip_sources.cfg"))
}

/// Every .fbx under `root`, as (group, path under root): the first folder is the group.
pub fn scan(root: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().map(|x| x.eq_ignore_ascii_case("fbx")).unwrap_or(false) {
                let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                let group = rel.split_once('/').map(|(g, _)| g.to_string()).unwrap_or_else(|| UNGROUPED.to_string());
                out.push((group, rel));
            }
        }
    }
    out.sort_by(|a, b| (a.0 != UNGROUPED, &a.0, a.1.to_lowercase()).cmp(&(b.0 != UNGROUPED, &b.0, b.1.to_lowercase())));
    out
}

/// A take's name as raphael.gd knows it (Mixamo.Baked.name): the file name without .fbx.
pub fn take_name(rel: &str) -> String {
    Path::new(rel).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
}

/// A folder name a user typed, made safe: letters, digits, space, - and _ only.
pub fn clean_group(g: &str) -> String {
    let s: String = g.trim().chars().filter(|c| c.is_alphanumeric() || " -_".contains(*c)).collect();
    s.trim().to_lowercase()
}

/// The clip_sources.cfg in use for a project: the studio's copy in AppData, else the shipped one.
pub fn cfg_for(project: &Path) -> Option<ClipCfg> {
    let path = user_cfg().filter(|p| p.is_file()).unwrap_or_else(|| project.join("clip_sources.cfg"));
    std::fs::read_to_string(path).ok().map(|t| ClipCfg::parse(&t))
}

/// A slot's takes for a preview: each file that exists (absolute path) with its settings, the slot's
/// then the file's own (per_file), as raphael.gd reads them; plus whether the slot loops and varies.
pub fn slot_takes(project: &Path, slot: &str, loops_by_default: bool) -> Value {
    match cfg_for(project) {
        Some(cfg) => takes_in(&cfg, project, slot, loops_by_default),
        None => json!({"takes": [], "loop": loops_by_default, "vary": true}),
    }
}

/// slot_takes over a given cfg (the Animations tab's edit, before it's saved).
pub fn takes_in(cfg: &ClipCfg, project: &Path, slot: &str, loops_by_default: bool) -> Value {
    let per_file = cfg.value(slot, "per_file").unwrap_or(json!({}));
    let root = project.join("anims").join("mixamo");
    let takes: Vec<Value> = cfg.files(slot).into_iter().filter_map(|f| {
        let path = root.join(&f);
        if !path.is_file() {
            return None;
        }
        let mut o = serde_json::Map::new();
        for key in ["start", "end", "lift", "keep_height"] {
            if let Some(v) = cfg.value(slot, key) { o.insert(key.into(), v); }
        }
        if let Some(own) = per_file.get(&f).and_then(|x| x.as_object()) {
            for (k, v) in own { o.insert(k.clone(), v.clone()); }
        }
        o.insert("file".into(), json!(f));
        o.insert("path".into(), json!(path.display().to_string()));
        o.insert("name".into(), json!(take_name(&f)));
        Some(Value::Object(o))
    }).collect();
    json!({"takes": takes, "loop": cfg.value(slot, "loop").and_then(|v| v.as_bool()).unwrap_or(loops_by_default), "vary": cfg.value(slot, "vary").and_then(|v| v.as_bool()).unwrap_or(true)})
}

impl AnimTab {
    /// Load (or reload) for an overlay3d project: the user's cfg if there is one, clips.gd's slots,
    /// the take library.
    pub fn load(&mut self, project: &Path) {
        self.project = Some(project.to_path_buf());
        let user = user_cfg().filter(|p| p.is_file());
        self.from_user = user.is_some();
        let path = user.unwrap_or_else(|| project.join("clip_sources.cfg"));
        match std::fs::read_to_string(&path) {
            Ok(t) => {
                self.saved_text = t.clone();
                self.cfg = Some(ClipCfg::parse(&t));
            }
            Err(e) => self.note = format!("Can't read {}: {e}", path.display()),
        }
        self.slots = std::fs::read_to_string(project.join("clips.gd")).map(|t| looping_slots(&t)).unwrap_or_default();
        // slots only the cfg has (none today) still show
        if let Some(c) = &self.cfg {
            for s in c.sections() {
                if !self.slots.iter().any(|x| x.0 == s) {
                    self.slots.push((s, true));
                }
            }
        }
        self.rescan();
        if self.selected.is_empty() {
            self.selected = self.slots.first().map(|s| s.0.clone()).unwrap_or_default();
        }
    }

    pub fn rescan(&mut self) {
        if let Some(p) = &self.project {
            self.library = scan(&p.join("anims").join("mixamo"));
        }
    }

    pub fn dirty(&self) -> bool {
        self.cfg.as_ref().map(|c| c.text() != self.saved_text).unwrap_or(false)
    }

    pub fn files(&self, slot: &str) -> Vec<String> {
        self.cfg.as_ref().map(|c| c.files(slot)).unwrap_or_default()
    }

    pub fn loops(&self, slot: &str) -> bool {
        self.cfg.as_ref().and_then(|c| c.value(slot, "loop")).and_then(|v| v.as_bool()).unwrap_or_else(|| self.slots.iter().find(|s| s.0 == slot).map(|s| s.1).unwrap_or(true))
    }

    pub fn number(&self, slot: &str, key: &str) -> f64 {
        self.cfg.as_ref().and_then(|c| c.value(slot, key)).and_then(|v| v.as_f64()).unwrap_or(0.0)
    }

    pub fn flag(&self, slot: &str, key: &str, default: bool) -> bool {
        self.cfg.as_ref().and_then(|c| c.value(slot, key)).and_then(|v| v.as_bool()).unwrap_or(default)
    }

    /// Set a slot setting; the default value removes the line (so the file stays as short as it was).
    pub fn set(&mut self, slot: &str, key: &str, v: Value, default: Value) {
        if let Some(c) = self.cfg.as_mut() {
            if v == default {
                c.remove(slot, key);
            } else {
                c.set(slot, key, &v);
            }
        }
    }

    pub fn set_files(&mut self, slot: &str, files: &[String]) {
        if let Some(c) = self.cfg.as_mut() {
            c.set_files(slot, files);
        }
    }

    /// Write the cfg to AppData; true when written (the caller sends clips_reload).
    pub fn save(&mut self) -> bool {
        let (Some(c), Some(path)) = (self.cfg.as_ref(), user_cfg()) else { return false };
        let text = c.text();
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        match std::fs::write(&path, &text) {
            Ok(()) => {
                self.saved_text = text;
                self.from_user = true;
                self.note = format!("Saved to {} and sent to her renderers: they bake the takes again (a few seconds)", path.display());
                self.reload_at = Some(Instant::now());
                self.bake_ms = None;
                true
            }
            Err(e) => {
                self.note = format!("Can't save {}: {e}", path.display());
                false
            }
        }
    }

    pub fn revert(&mut self) {
        if let Some(p) = self.project.clone() {
            let sel = self.selected.clone();
            self.load(&p);
            self.selected = sel;
        }
    }

    /// Copy an FBX into anims/mixamo/<group>/ and import the project headless in a thread.
    pub fn add_fbx(&mut self, src: &Path, godot_exe: &str) {
        let Some(project) = self.project.clone() else { return };
        let group = clean_group(&self.group);
        let group = if group.is_empty() { "takes".to_string() } else { group };
        let dir = project.join("anims").join("mixamo").join(&group);
        let Some(name) = src.file_name() else { return };
        let dest = dir.join(name);
        if dest.exists() {
            self.note = format!("{}/{} is already there", group, name.to_string_lossy());
            return;
        }
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::copy(src, &dest).map(|_| ())) {
            self.note = format!("Can't copy it into {}: {e}", dir.display());
            return;
        }
        let rel = format!("{group}/{}", name.to_string_lossy());
        self.note = format!("Copied to anims/mixamo/{rel}; importing it (Godot, headless)…");
        let (tx, rx) = channel();
        let exe = PathBuf::from(godot_exe);
        std::thread::spawn(move || {
            let t = Instant::now();
            use std::os::windows::process::CommandExt;
            let r = std::process::Command::new(&exe).arg("--headless").arg("--path").arg(&project).arg("--import")
                .creation_flags(0x0800_0000).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
            let _ = tx.send(match r {
                Ok(s) if s.success() => Ok((rel, t.elapsed().as_millis())),
                Ok(s) => Err(format!("Godot's import ended with {s}")),
                Err(e) => Err(format!("can't run Godot to import: {e}")),
            });
        });
        self.import = Some(rx);
    }

    /// The import finished: Some(path under anims/mixamo) of the new take.
    pub fn poll_import(&mut self) -> Option<String> {
        let r = self.import.as_ref()?.try_recv().ok()?;
        self.import = None;
        match r {
            Ok((rel, ms)) => {
                self.import_ms = Some(ms);
                self.rescan();
                self.note = format!("Imported {rel} in {:.1} s: add it to a slot, then Save", ms as f64 / 1000.0);
                self.add_pick = rel.clone();
                Some(rel)
            }
            Err(e) => {
                self.note = e;
                None
            }
        }
    }

    /// After a reload, Godot logs how long the bake took ("baked in N ms"): read it from its log.
    pub fn read_bake(&mut self, log: &Path) {
        let Some(at) = self.reload_at else { return };
        if self.bake_ms.is_some() || at.elapsed().as_secs() > 60 {
            return;
        }
        let Ok(t) = std::fs::read_to_string(log) else { return };
        let mut seen = 0;
        for line in t.lines().filter(|l| l.starts_with("RAPHAEL3D clips: Mixamo for")) {
            seen += 1;
            if let Some(ms) = line.rsplit("baked in ").next().and_then(|r| r.trim_end_matches(" ms").trim().parse().ok()) {
                if seen > 1 {
                    self.bake_ms = Some(ms); // the first line is the start's own load
                }
            } else if seen > 1 && line.contains("from the bake cache") {
                self.bake_ms = Some(0);
            }
        }
    }

    /// Everything a UI shows for the tab, as JSON: the slots, the library, the selected slot's
    /// files and settings (from the edit), its takes for the preview, and what's pending.
    pub fn view(&self) -> Value {
        let slot = self.selected.clone();
        let loops_default = self.slots.iter().find(|s| s.0 == slot).map(|s| s.1).unwrap_or(true);
        let takes = match (&self.cfg, &self.project) {
            (Some(c), Some(p)) => takes_in(c, p, &slot, loops_default),
            _ => json!({"takes": [], "loop": loops_default, "vary": true}),
        };
        json!({
            "project": self.project.as_ref().map(|p| p.display().to_string()),
            "slots": self.slots.iter().map(|(n, l)| json!({"name": n, "loops": l, "takes": self.files(n).len()})).collect::<Vec<_>>(),
            "library": self.library.iter().map(|(g, r)| json!({"group": g, "file": r})).collect::<Vec<_>>(),
            "selected": slot,
            "files": self.files(&slot),
            "settings": {"loop": self.loops(&slot), "loop_default": loops_default, "vary": self.flag(&slot, "vary", true),
                "keep_height": self.flag(&slot, "keep_height", false), "start": self.number(&slot, "start"),
                "end": self.number(&slot, "end"), "lift": self.number(&slot, "lift")},
            "takes": takes,
            "take": self.take,
            "dirty": self.dirty(),
            "from_user": self.from_user,
            "importing": self.import.is_some(),
            "import_ms": self.import_ms.map(|m| m as u64),
            "group": self.group,
            "note": self.note,
        })
    }

    pub fn reload_msg() -> Value {
        json!({"t": "clips_reload"})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_groups_and_names() {
        let d = std::env::temp_dir().join(format!("studio-anims-{}", std::process::id()));
        std::fs::create_dir_all(d.join("emotes")).unwrap();
        for f in ["Waving.fbx", "emotes/Bow.fbx", "emotes/Bow.fbx.import", "Idle.FBX"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        let l = scan(&d);
        assert_eq!(l, vec![(UNGROUPED.to_string(), "Idle.FBX".to_string()), (UNGROUPED.to_string(), "Waving.fbx".to_string()), ("emotes".to_string(), "emotes/Bow.fbx".to_string())]);
        assert_eq!(take_name("emotes/Bow.fbx"), "Bow");
        assert_eq!(clean_group(" Emotes/../x "), "emotes..x".replace("..", ""));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn settings_at_default_leave_no_line() {
        let mut a = AnimTab { cfg: Some(ClipCfg::parse("[Wave]\nfiles=[\"Waving.fbx\"]\n")), saved_text: "[Wave]\nfiles=[\"Waving.fbx\"]\n".into(), slots: vec![("Wave".into(), true)], ..Default::default() };
        assert!(a.loops("Wave") && !a.dirty());
        a.set("Wave", "loop", json!(false), json!(true));
        assert!(!a.loops("Wave") && a.dirty());
        a.set("Wave", "loop", json!(true), json!(true));
        assert!(!a.dirty());
    }
}
