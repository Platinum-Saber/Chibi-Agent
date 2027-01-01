//! The names the studio shows for her outfits: whose they are, what the variant is called and the
//! picture on the card. An outfit is `<character>` (her 3D body) or `<character>-<variant>`; the
//! outfit `chibi` is Raphael's own drawings.

use std::path::{Path, PathBuf};

use crate::character::Rig;

/// Characters whose outfit id isn't simply their name (packaging/characters.json).
const FULL: [(&str, &str); 2] = [("victoria", "Victoria Rubin"), ("shibu", "Darkness Shibu")];
const VARIANTS: [(&str, &str); 2] = [("shortsleevs", "Short sleeves"), ("chibi", "Chibi")];

pub fn title(id: &str) -> String {
    let words = id.replace(['-', '_'], " ");
    let mut c = words.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// The character an outfit belongs to ("raphael", "kit", ...); an avatar is its own.
pub fn character_of(outfit: &str) -> &str {
    if outfit == "chibi" {
        return "raphael";
    }
    if outfit.starts_with(crate::avatars::OUTFIT_PREFIX) {
        return outfit;
    }
    outfit.split('-').next().unwrap_or(outfit)
}

pub fn character_name(character: &str) -> String {
    FULL.iter().find(|f| f.0 == character).map(|f| f.1.to_string())
        .unwrap_or_else(|| title(character.strip_prefix(crate::avatars::OUTFIT_PREFIX).unwrap_or(character)))
}

/// "Chibi", "3D", "Casual", "Short sleeves"
pub fn variant_name(outfit: &str) -> String {
    if outfit == "chibi" {
        return "Chibi".into();
    }
    match outfit.split_once('-') {
        Some((_, v)) if !outfit.starts_with(crate::avatars::OUTFIT_PREFIX) => {
            VARIANTS.iter().find(|x| x.0 == v).map(|x| x.1.to_string()).unwrap_or_else(|| title(v))
        }
        _ => "3D".into(),
    }
}

/// An outfit's picture: the neutral drawing of a sprite pack, or the `<model>.png` beside a VRM.
pub fn picture(rig: &Rig) -> Option<PathBuf> {
    match rig.kind.as_str() {
        "sprites" => Some(Path::new(&rig.path).join("expressions").join("neutral.png")),
        "godot" => Some(Path::new(&rig.path).with_extension("png")),
        _ => None,
    }
    .filter(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outfits_read_as_names() {
        let n = |o: &str| (character_name(character_of(o)), variant_name(o));
        assert_eq!(n("chibi"), ("Raphael".into(), "Chibi".into()));
        assert_eq!(n("raphael"), ("Raphael".into(), "3D".into()));
        assert_eq!(n("raphael-casual"), ("Raphael".into(), "Casual".into()));
        assert_eq!(n("rimuru-shortsleevs"), ("Rimuru".into(), "Short sleeves".into()));
        assert_eq!(n("victoria-chibi"), ("Victoria Rubin".into(), "Chibi".into()));
        assert_eq!(n("kit"), ("Kit".into(), "3D".into()));
        assert_eq!(n("avatar-pc_a01_hd"), ("Pc a01 hd".into(), "3D".into()));
    }
}
