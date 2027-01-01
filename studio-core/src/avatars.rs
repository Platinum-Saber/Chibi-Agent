//! The Avatars tab ("Avatar selection"): the extra 3D bodies in `<overlay3d>/models/avatars/`
//! (avatars.json, written by overlay3d/tools/import_avatars.ps1). Each one is an outfit
//! `avatar-<id>` on the overlay's side (outfits.py), so wearing one is the usual `outfit` message.
//! They play Raphael's clip slots, except Idle: their own idle clips in anims/mixamo/avatars/<id>/.
//! Her own 3D bodies (the 3D outfits without a `-variant` suffix) head the list: Raphael and Rimuru as
//! the family "Raphael", the characters that ship with her (Vita, Kit, ...) as "Characters". Wearing one
//! sends its outfit name, and its variants stay in the Character tab.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const OUTFIT_PREFIX: &str = "avatar-";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Avatar {
    pub id: String,
    pub family: String,
    pub character: String,
    pub persona: String,
    pub vrm: PathBuf,
    pub portrait: Option<PathBuf>,
    /// The game's roster icon (icon.png), shown on the cards
    pub icon: Option<PathBuf>,
    pub height_m: Option<f64>,
    /// One of her own bodies: the outfit is `id` itself and it plays her takes as they are
    pub own: bool,
}

impl Avatar {
    pub fn outfit(&self) -> String { if self.own { self.id.clone() } else { format!("{OUTFIT_PREFIX}{}", self.id) } }
}

pub const OWN_FAMILY: &str = "raphael";
pub const CHARACTER_FAMILY: &str = "characters";

/// Her own 3D bodies from her outfits (name, VRM path), in config order: the base ones only
/// (`raphael`, `rimuru`), not `raphael-casual` style variants or `avatar-*`. A `<model>.png` beside
/// the VRM is the card's icon.
pub fn own_bodies(outfits: &[(String, PathBuf)]) -> Vec<Avatar> {
    outfits.iter().filter(|(n, _)| !n.contains('-')).map(|(n, vrm)| {
        let icon = Some(vrm.with_extension("png")).filter(|p| p.is_file());
        let hers = n == "raphael" || n == "rimuru";
        let (family, character) = if hers { (OWN_FAMILY, "Raphael") } else { (CHARACTER_FAMILY, "Characters") };
        Avatar { id: n.clone(), family: family.into(), character: character.into(), persona: crate::names::character_name(n), vrm: vrm.clone(),
                 portrait: icon.clone(), icon, height_m: None, own: true }
    }).collect()
}

/// The 3D project's avatars, in manifest order (families, then each family's personas).
pub fn load(project: &Path) -> Vec<Avatar> {
    let dir = project.join("models").join("avatars");
    let Ok(text) = std::fs::read_to_string(dir.join("avatars.json")) else { return Vec::new() };
    let Ok(v) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else { return Vec::new() };
    let s = |a: &Value, k: &str| a[k].as_str().unwrap_or("").to_string();
    v["avatars"].as_array().into_iter().flatten().filter_map(|a| {
        let id = s(a, "id");
        if id.is_empty() { return None; }
        let vrm = dir.join(a["vrm"].as_str().map(String::from).unwrap_or_else(|| format!("{id}.vrm")));
        let portrait = a["portrait"].as_str().map(|p| dir.join(p)).filter(|p| p.is_file());
        let icon = a["icon"].as_str().map(|p| dir.join(p)).filter(|p| p.is_file());
        Some(Avatar { family: s(a, "family"), character: s(a, "character"), persona: s(a, "persona"), vrm, portrait, icon,
                      height_m: a["height_m"].as_f64(), id, own: false })
    }).collect()
}

/// An avatar's own idle takes (Mixamo-named GLB files), as anims::slot_takes lists takes.
pub fn idle_takes(project: &Path, id: &str) -> Vec<Value> {
    let dir = project.join("anims").join("mixamo").join("avatars").join(id);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|x| x.eq_ignore_ascii_case("glb")).unwrap_or(false)).collect();
    files.sort();
    files.iter().map(|p| {
        let name = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        json!({"file": format!("avatars/{id}/{}", p.file_name().unwrap().to_string_lossy()), "path": p.display().to_string(), "name": name})
    }).collect()
}

/// The takes an avatar plays in `slot`: its own idles for Idle (when it has some), else Raphael's.
pub fn takes(project: &Path, id: &str, slot: &str, loops_by_default: bool) -> Value {
    let own = if slot == "Idle" { idle_takes(project, id) } else { Vec::new() };
    if own.is_empty() {
        let mut v = crate::anims::slot_takes(project, slot, loops_by_default);
        v["own"] = json!(false);
        return v;
    }
    json!({"takes": own, "loop": true, "vary": true, "own": true})
}

#[derive(Default)]
pub struct AvatarTab {
    pub project: Option<PathBuf>,
    pub avatars: Vec<Avatar>,
    pub selected: String,
    pub slot: String,
    pub filter: String,
    /// Her own bodies (own_bodies), listed first; refreshed with every view
    pub own: Vec<Avatar>,
}

impl AvatarTab {
    pub fn load(&mut self, project: &Path) {
        self.project = Some(project.to_path_buf());
        self.avatars = load(project);
        self.fix_selection();
        if self.slot.is_empty() { self.slot = "Idle".into(); }
    }

    pub fn all(&self) -> impl Iterator<Item = &Avatar> { self.own.iter().chain(self.avatars.iter()) }

    /// Raphael and Rimuru before the characters that ship with her (the message's order is by name).
    pub fn set_own(&mut self, mut own: Vec<Avatar>) {
        own.sort_by_key(|a| a.family != OWN_FAMILY);
        self.own = own;
        self.fix_selection();
    }

    fn fix_selection(&mut self) {
        if !self.all().any(|a| a.id == self.selected) {
            let first = self.all().next().map(|a| a.id.clone()).unwrap_or_default();
            self.selected = first;
        }
    }

    pub fn selected(&self) -> Option<&Avatar> { self.all().find(|a| a.id == self.selected) }

    /// Everything the tab shows. `worn` is the outfit she wears, `slots` the clip slots to offer.
    pub fn view(&self, worn: &str, slots: &[String]) -> Value {
        // an avatar-<id> outfit, or one of her own bodies (also while she wears one of its variants)
        let wearing = worn.strip_prefix(OUTFIT_PREFIX).map(String::from).unwrap_or_else(|| {
            let base = worn.split('-').next().unwrap_or("");
            self.own.iter().find(|a| a.id == base).map(|a| a.id.clone()).unwrap_or_default()
        });
        let mut families: Vec<(String, String, Vec<Value>)> = Vec::new();
        for a in self.all() {
            let card = json!({"id": a.id, "persona": a.persona, "character": a.character, "outfit": a.outfit(),
                "vrm": a.vrm.display().to_string(), "portrait": a.portrait.as_ref().map(|p| p.display().to_string()), "icon": a.icon.as_ref().map(|p| p.display().to_string()),
                "height_m": a.height_m, "own": a.own, "wearing": a.id == wearing, "selected": a.id == self.selected});
            match families.iter_mut().find(|f| f.0 == a.family) {
                Some(f) => f.2.push(card),
                None => families.push((a.family.clone(), a.character.clone(), vec![card])),
            }
        }
        json!({
            "project": self.project.as_ref().map(|p| p.display().to_string()),
            "families": families.into_iter().map(|(f, c, a)| json!({"family": f, "character": c, "avatars": a})).collect::<Vec<_>>(),
            "count": self.own.len() + self.avatars.len(),
            "selected": self.selected, "slot": self.slot, "slots": slots, "filter": self.filter,
            "worn": worn, "wearing": wearing,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> PathBuf {
        let p = std::env::temp_dir().join(format!("studio-avatars-{}-{:?}", std::process::id(), std::thread::current().id()));
        let d = p.join("models").join("avatars");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("avatars.json"), "\u{feff}{\"avatars\": [{\"id\": \"pc_a01_hd\", \"family\": \"pc_a\", \"character\": \"Ines\", \"persona\": \"Scholar\", \"vrm\": \"pc_a01_hd.vrm\", \"height_m\": 1.7},
            {\"id\": \"pc_b01_hd\", \"family\": \"pc_b\", \"character\": \"Kartia\", \"persona\": \"Persona 1\"}]}").unwrap();
        let idles = p.join("anims").join("mixamo").join("avatars").join("pc_a01_hd");
        std::fs::create_dir_all(&idles).unwrap();
        std::fs::write(idles.join("idle_02.glb"), b"x").unwrap();
        p
    }

    #[test]
    fn her_own_bodies_come_first() {
        let p = project();
        let mut t = AvatarTab::default();
        t.load(&p);
        let m = p.join("models");
        t.set_own(own_bodies(&[("kit".into(), m.join("kit.vrm")), ("raphael".into(), m.join("raphael.vrm")), ("raphael-casual".into(), m.join("raphael-casual.vrm")),
                               ("rimuru".into(), m.join("rimuru.vrm")), ("shibu".into(), m.join("shibu.vrm"))]));
        assert_eq!(t.selected, "pc_a01_hd"); // kept: it's still listed
        let v = t.view("raphael-casual", &[]);
        assert_eq!(v["count"], 6);
        let own = &v["families"][0];
        assert_eq!(own["family"], OWN_FAMILY);
        assert_eq!(own["avatars"].as_array().unwrap().len(), 2);
        assert_eq!(own["avatars"][0]["outfit"], "raphael");
        assert_eq!(own["avatars"][0]["wearing"], true); // her casual variant is still Raphael
        assert_eq!(own["avatars"][1]["persona"], "Rimuru");
        assert_eq!(v["families"][1]["family"], CHARACTER_FAMILY);
        assert_eq!(v["families"][1]["avatars"][1]["persona"], "Darkness Shibu");
        assert_eq!(v["families"][2]["character"], "Ines");
        assert_eq!(t.view("shibu-chibi", &[])["wearing"], "shibu"); // her chibi is still Shibu
    }

    #[test]
    fn lists_families_and_marks_the_worn_one() {
        let p = project();
        let mut t = AvatarTab::default();
        t.load(&p);
        assert_eq!(t.selected, "pc_a01_hd");
        let v = t.view("avatar-pc_b01_hd", &["Idle".into(), "Talk".into()]);
        assert_eq!(v["count"], 2);
        assert_eq!(v["families"][0]["character"], "Ines");
        assert_eq!(v["families"][1]["avatars"][0]["wearing"], true);
        assert_eq!(v["families"][0]["avatars"][0]["outfit"], "avatar-pc_a01_hd");
    }

    #[test]
    fn idle_is_the_avatars_own() {
        let p = project();
        let v = takes(&p, "pc_a01_hd", "Idle", true);
        assert_eq!(v["own"], true);
        assert_eq!(v["takes"][0]["file"], "avatars/pc_a01_hd/idle_02.glb");
        assert_eq!(takes(&p, "pc_b01_hd", "Idle", true)["own"], false);
    }
}
