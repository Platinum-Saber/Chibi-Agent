//! The Character tab (plan B step 5): her outfits, form and body (sent to the overlay through the agent)
//! and her look (character.toml's outfits.<name> and behaviour, sent as `character_patch`), with a 2D
//! preview of a drawn outfit: a mood's clip from the outfit's rig map, shown as the sprite pack's pose
//! or expression image (decoded with sprites-core). The 3D body's preview is step 6.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

pub const PREVIEW_H: usize = 600; // images are scaled to this height for the preview texture

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rig {
    pub kind: String, // sprites | godot | live2d | vector
    pub path: String,
    pub map: String,
}

#[derive(Clone, Debug, Default)]
pub struct Worn {
    pub outfit: String,
    pub outfits: Vec<String>,
    pub body: String,
    pub form: String,
    pub kinds: HashMap<String, String>,
    pub error: String,
}

#[derive(Default)]
pub struct CharacterTab {
    pub rigs: HashMap<String, (Rig, Rig)>, // outfit -> (chibi, serious)
    pub order: Vec<String>,
    pub worn: Option<Worn>,
    pub character: Option<Value>, // character.toml's tables, as the overlay sent them
    pub selected: String,         // the outfit shown and edited here
    pub form: String,             // the form previewed ("chibi" / "serious")
    pub mood: String,
    pub moods: Vec<(String, String, String)>, // (mood, motion, expression) of the selected rig's map
    moods_for: String,                         // the map those moods came from
    map_height: i64,                           // the rig map's height_dip (the default height)
    map_walk: i64,                             // the rig map's walk_px_s (else the stage's 90)
    pub edit: Option<Look>,                    // the Properties being edited
    sent: Option<Look>,                        // what Raphael has (or was last sent)
    edit_for: String,                          // the outfit `edit` belongs to
    pub note: String,
    pub godot_exe: String, // [overlay] godot_exe, for the 3D preview
}

/// The look settings the Properties pane edits: the selected outfit's tweaks and her panel font size.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub height: i64,
    pub walk: i64,
    pub sword: bool,
    pub font_size: f64,
}

/// The pose image a sprite sequence starts with (sprites.py SEQUENCES), for the preview; motions not
/// here show the mood's expression image instead.
pub fn pose_of(motion: &str) -> Option<&'static str> {
    Some(match motion {
        "Held" => "poses/held",
        "Fall" => "poses/fall",
        "Land" => "poses/land_squash",
        "Walk" => "poses/walk_contact_left",
        "Sleep" => "poses/sleep",
        "Sit" => "poses/sit",
        "Think" => "poses/think",
        "Analyse" => "poses/analyse",
        "Notice" => "poses/notice",
        "LookAround" => "poses/point",
        "Stretch" => "poses/stretch",
        "Wave" => "poses/wave",
        "Talk" => "poses/talk",
        "Dance" | "DanceVibe" | "DanceExcited" => "poses/dance",
        _ => return None,
    })
}

/// The moods of a rig map ([moods] name = { motion, expression }), in the map's order.
pub fn read_moods(map: &Path) -> Vec<(String, String, String)> {
    let Ok(text) = std::fs::read_to_string(map) else { return Vec::new() };
    let Ok(v) = text.parse::<toml::Table>() else { return Vec::new() };
    let Some(moods) = v.get("moods").and_then(|m| m.as_table()) else { return Vec::new() };
    moods
        .iter()
        .map(|(k, c)| (k.clone(), c.get("motion").and_then(|x| x.as_str()).unwrap_or("").to_string(), c.get("expression").and_then(|x| x.as_str()).unwrap_or("").to_string()))
        .collect()
}

/// The image to preview for a mood in a sprite pack: its motion's pose, else its expression, else
/// the pack's master drawing.
pub fn image_for(pack: &Path, motion: &str, expression: &str) -> Option<PathBuf> {
    let candidates = pose_of(motion).map(|p| pack.join(format!("{p}.png"))).into_iter().chain(
        (!expression.is_empty()).then(|| pack.join("expressions").join(format!("{expression}.png"))),
    );
    for c in candidates {
        if c.is_file() {
            return Some(c);
        }
    }
    std::fs::read_dir(pack.join("masters")).ok()?.filter_map(|e| e.ok().map(|e| e.path())).find(|p| p.extension().map(|x| x == "png").unwrap_or(false))
}

/// Decode a sprite PNG (sprites-core) and scale it to PREVIEW_H tall: RGBA for a texture.
pub fn load_preview(path: &Path) -> Result<(usize, usize, Vec<u8>), String> {
    let (w, h, bgra, _, _, _) = sprites_core::decode(path.to_str().ok_or("path")?, false)?;
    let (tw, th) = ((w * PREVIEW_H / h.max(1)).max(1), PREVIEW_H.min(h));
    let (tw, th) = if h <= PREVIEW_H { (w, h) } else { (tw, th) };
    let mut out = vec![0u8; tw * th * 4];
    for y in 0..th {
        let (y0, y1) = (y * h / th, ((y + 1) * h / th).max(y * h / th + 1));
        for x in 0..tw {
            let (x0, x1) = (x * w / tw, ((x + 1) * w / tw).max(x * w / tw + 1));
            let mut acc = [0u32; 4];
            for sy in y0..y1 {
                for sx in x0..x1 {
                    let i = (sy * w + sx) * 4;
                    let a = bgra[i + 3] as u32;
                    // premultiply while averaging, so transparent pixels don't darken the edges
                    acc[0] += bgra[i + 2] as u32 * a;
                    acc[1] += bgra[i + 1] as u32 * a;
                    acc[2] += bgra[i] as u32 * a;
                    acc[3] += a;
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            let o = (y * tw + x) * 4;
            if acc[3] > 0 {
                for c in 0..3 {
                    out[o + c] = (acc[c] / acc[3]) as u8;
                }
            }
            out[o + 3] = (acc[3] / n) as u8;
        }
    }
    Ok((tw, th, out))
}

impl CharacterTab {
    pub fn on_message(&mut self, m: &Value) {
        match m.get("t").and_then(|t| t.as_str()) {
            Some("studio_character") => {
                self.rigs.clear();
                self.order.clear();
                self.godot_exe = m["godot_exe"].as_str().unwrap_or("").into();
                let rig = |v: &Value| Rig {
                    kind: v["kind"].as_str().unwrap_or("").into(),
                    path: v["path"].as_str().unwrap_or("").into(),
                    map: v["map"].as_str().unwrap_or("").into(),
                };
                if let Some(o) = m["outfits"].as_object() {
                    for (name, r) in o {
                        self.rigs.insert(name.clone(), (rig(&r["chibi"]), rig(&r["serious"])));
                        self.order.push(name.clone());
                    }
                }
            }
            Some("outfit_state") => {
                let kinds = m["kinds"].as_object().map(|k| k.iter().map(|(a, b)| (a.clone(), b.as_str().unwrap_or("").to_string())).collect()).unwrap_or_default();
                let w = Worn {
                    outfit: m["outfit"].as_str().unwrap_or("").into(),
                    outfits: m["outfits"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
                    body: m["body"].as_str().unwrap_or("").into(),
                    form: m["form"].as_str().unwrap_or("").into(),
                    kinds,
                    error: m["error"].as_str().unwrap_or("").into(),
                };
                if !w.error.is_empty() {
                    self.note = format!("The overlay refused: {}", w.error);
                }
                if self.selected.is_empty() {
                    self.selected = w.outfit.clone();
                }
                if self.form.is_empty() {
                    self.form = if w.form.is_empty() { "chibi".into() } else { w.form.clone() };
                }
                self.worn = Some(w);
            }
            Some("character_state") => {
                // re-read the Properties from what she has now (also after a refusal)
                self.edit = None;
                if m["ok"].as_bool().unwrap_or(true) {
                    self.character = Some(m["character"].clone());
                } else {
                    self.note = format!("The overlay refused the change: {}", m["error"].as_str().unwrap_or(""));
                }
            }
            _ => {}
        }
    }

    /// The outfits to list: the overlay's (what she can wear), else the config's.
    pub fn outfits(&self) -> Vec<String> {
        match &self.worn {
            Some(w) if !w.outfits.is_empty() => w.outfits.clone(),
            _ => self.order.clone(),
        }
    }

    pub fn rig(&self) -> Option<Rig> {
        let (c, s) = self.rigs.get(&self.selected)?;
        Some(if self.form == "serious" { s.clone() } else { c.clone() })
    }

    /// Re-read the selected rig's moods when the rig map changed.
    pub fn refresh_moods(&mut self) {
        let map = self.rig().map(|r| r.map).unwrap_or_default();
        if map != self.moods_for {
            self.moods = if map.is_empty() { Vec::new() } else { read_moods(Path::new(&map)) };
            let t = std::fs::read_to_string(&map).ok().and_then(|t| t.parse::<toml::Table>().ok()).unwrap_or_default();
            self.map_height = t.get("height_dip").and_then(|x| x.as_integer()).unwrap_or(320);
            self.map_walk = t.get("walk_px_s").and_then(|x| x.as_integer()).unwrap_or(90);
            self.moods_for = map;
            self.edit = None;
            if !self.moods.iter().any(|m| m.0 == self.mood) {
                self.mood = self.moods.iter().find(|m| m.0 == "idle").or(self.moods.first()).map(|m| m.0.clone()).unwrap_or_default();
            }
        }
    }

    /// The preview image for the selected outfit, form and mood (sprite packs only).
    pub fn preview_path(&self) -> Option<PathBuf> {
        let rig = self.rig()?;
        if rig.kind != "sprites" {
            return None;
        }
        let (_, motion, expression) = self.moods.iter().find(|m| m.0 == self.mood).cloned().unwrap_or_default();
        image_for(Path::new(&rig.path), &motion, &expression)
    }

    /// The selected outfit's tweaks (character.toml outfits.<name>): height, sword, walking speed.
    pub fn tweak(&self, key: &str) -> Option<Value> {
        self.character.as_ref()?.get("outfits")?.get(&self.selected)?.get(key).cloned()
    }

    pub fn behaviour(&self, key: &str) -> Option<Value> {
        self.character.as_ref()?.get("behaviour")?.get(key).cloned()
    }

    /// The selected outfit's look as she has it (a tweak, else the rig map's value).
    pub fn look(&self) -> Look {
        Look {
            height: self.tweak("height_dip").and_then(|v| v.as_i64()).filter(|&h| h > 0).unwrap_or(if self.map_height > 0 { self.map_height } else { 320 }),
            walk: self.tweak("walk_px_s").and_then(|v| v.as_i64()).filter(|&w| w > 0).unwrap_or(if self.map_walk > 0 { self.map_walk } else { 90 }),
            sword: self.tweak("sword").and_then(|v| v.as_bool()).unwrap_or(true),
            font_size: self.behaviour("panel_font_size").and_then(|v| v.as_f64()).unwrap_or(11.5),
        }
    }

    /// Start (or restart) editing when the outfit changed or Raphael answered.
    pub fn sync_edit(&mut self) {
        if self.edit.is_none() || self.edit_for != self.selected {
            let l = self.look();
            self.edit = Some(l.clone());
            self.sent = Some(l);
            self.edit_for = self.selected.clone();
        }
    }

    /// The character_patch messages for what was edited since the last send (one per field).
    pub fn changes(&mut self) -> Vec<Value> {
        let (Some(e), Some(s)) = (self.edit.clone(), self.sent.clone()) else { return Vec::new() };
        if self.character.is_none() || self.selected.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        if e.height != s.height {
            out.push(self.patch_outfit("height_dip", json!(e.height)));
        }
        if e.walk != s.walk {
            out.push(self.patch_outfit("walk_px_s", json!(e.walk)));
        }
        if e.sword != s.sword {
            out.push(self.patch_outfit("sword", json!(e.sword)));
        }
        if (e.font_size - s.font_size).abs() > 1e-6 {
            out.push(self.patch_behaviour("panel_font_size", json!((e.font_size * 10.0).round() / 10.0)));
        }
        self.sent = Some(e);
        out
    }

    /// What a card shows for an outfit: whose it is, the variant and its picture.
    fn card(&self, outfit: &str, worn: &Worn) -> Value {
        let who = crate::names::character_of(outfit);
        let picture = self.rigs.get(outfit).and_then(|(c, s)| crate::names::picture(c).or_else(|| crate::names::picture(s)));
        json!({"name": outfit, "kind": worn.kinds.get(outfit).cloned().unwrap_or_default(), "wearing": outfit == worn.outfit,
            "character": who, "character_name": crate::names::character_name(who), "variant": crate::names::variant_name(outfit),
            "picture": picture.map(|p| p.display().to_string())})
    }

    /// Everything a UI shows for the tab, as JSON (moods re-read and the edit started first).
    pub fn view(&mut self) -> Value {
        self.refresh_moods();
        self.sync_edit();
        let worn = self.worn.clone().unwrap_or_default();
        let rig = self.rig().unwrap_or_default();
        let look = self.edit.clone().unwrap_or_else(|| self.look());
        json!({
            "outfits": self.outfits().iter().map(|n| self.card(n, &worn)).collect::<Vec<_>>(),
            "selected": self.selected,
            "worn": {"outfit": worn.outfit, "body": worn.body, "form": worn.form, "card": self.card(&worn.outfit, &worn)},
            "form": self.form,
            "mood": self.mood,
            "moods": self.moods.iter().map(|m| json!({"name": m.0, "motion": m.1, "expression": m.2})).collect::<Vec<_>>(),
            "rig": {"kind": rig.kind, "path": rig.path, "map": rig.map},
            "has_sword": rig.kind == "sprites" && Path::new(&rig.path).join("extras").join("sword_sheathed.png").is_file(),
            "preview_image": self.preview_path().map(|p| p.display().to_string()),
            "look": {"height": look.height, "walk": look.walk, "sword": look.sword, "font_size": look.font_size},
            "has_character": self.character.is_some(),
            "note": self.note,
        })
    }

    /// The look from a UI's JSON (any of height, walk, sword, font_size), clamped like the overlay checks it.
    pub fn set_look(&mut self, v: &Value) {
        self.sync_edit();
        let Some(e) = self.edit.as_mut() else { return };
        if let Some(h) = v.get("height").and_then(|x| x.as_i64()) { e.height = h.clamp(160, 640); }
        if let Some(w) = v.get("walk").and_then(|x| x.as_i64()) { e.walk = w.clamp(30, 240); }
        if let Some(b) = v.get("sword").and_then(|x| x.as_bool()) { e.sword = b; }
        if let Some(f) = v.get("font_size").and_then(|x| x.as_f64()) { e.font_size = f.clamp(8.0, 20.0); }
    }

    pub fn patch_outfit(&self, key: &str, v: Value) -> Value {
        json!({"t": "character_patch", "patch": {"outfits": {self.selected.clone(): {key: v}}}})
    }

    pub fn patch_behaviour(&self, key: &str, v: Value) -> Value {
        json!({"t": "character_patch", "patch": {"behaviour": {key: v}}})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moods_map_to_pack_images() {
        let d = std::env::temp_dir().join(format!("studio-pack-{}", std::process::id()));
        for sub in ["poses", "expressions", "masters"] {
            std::fs::create_dir_all(d.join(sub)).unwrap();
        }
        for f in ["poses/wave.png", "expressions/happy.png", "masters/coat.png"] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        assert_eq!(image_for(&d, "Wave", "happy"), Some(d.join("poses/wave.png")));
        assert_eq!(image_for(&d, "Idle", "happy"), Some(d.join("expressions/happy.png")));
        assert_eq!(image_for(&d, "Idle", "neutral"), Some(d.join("masters/coat.png")));
        let map = d.join("map.toml");
        std::fs::write(&map, "height_dip = 320\n[moods]\nidle = { motion = \"Idle\", expression = \"neutral\" }\nhappy = { motion = \"Happy\", expression = \"happy\" }\n").unwrap();
        assert_eq!(read_moods(&map), vec![("idle".into(), "Idle".into(), "neutral".into()), ("happy".into(), "Happy".into(), "happy".into())]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn state_and_patches() {
        let mut c = CharacterTab::default();
        c.on_message(&json!({"t": "studio_character", "outfits": {"chibi": {"chibi": {"kind": "sprites", "path": "P", "map": "M"}, "serious": {"kind": "godot", "path": "V", "map": "M3"}}}}));
        c.on_message(&json!({"t": "outfit_state", "outfit": "chibi", "outfits": ["chibi", "raphael"], "ok": true, "error": "", "body": "2d", "form": "chibi", "kinds": {"chibi": "2d", "raphael": "3d"}}));
        assert_eq!((c.selected.as_str(), c.form.as_str()), ("chibi", "chibi"));
        assert_eq!(c.rig().unwrap().kind, "sprites");
        c.form = "serious".into();
        assert_eq!(c.rig().unwrap().kind, "godot");
        c.on_message(&json!({"t": "character_state", "ok": true, "character": {"outfits": {"chibi": {"height_dip": 360, "sword": true}}, "behaviour": {"panel_font_size": 11.5}}}));
        assert_eq!(c.tweak("height_dip"), Some(json!(360)));
        assert_eq!(c.patch_outfit("height_dip", json!(400)), json!({"t": "character_patch", "patch": {"outfits": {"chibi": {"height_dip": 400}}}}));
        c.sync_edit();
        assert!(c.changes().is_empty());
        c.edit.as_mut().unwrap().height = 400;
        c.edit.as_mut().unwrap().font_size = 12.0;
        assert_eq!(c.changes(), vec![c.patch_outfit("height_dip", json!(400)), c.patch_behaviour("panel_font_size", json!(12.0))]);
        assert!(c.changes().is_empty());
        c.on_message(&json!({"t": "outfit_state", "outfit": "chibi", "ok": false, "error": "no outfit for the other body"}));
        assert!(c.note.contains("other body"));
    }
}
