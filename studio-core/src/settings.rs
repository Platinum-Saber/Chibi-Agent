//! The studio's Appearance settings (as Splat to Model's Appearance dialog):
//! %LOCALAPPDATA%\ChibiAgent\studio-settings.txt, `key=value` lines.
//! (Plan B moves the backdrop choice into character.toml once the studio talks to the overlay.)

use std::path::PathBuf;

/// How many glass tints the UI offers (glacier, iris, sea glass).
pub const TINT_COUNT: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub backdrop: Option<PathBuf>, // None: Windows' wallpaper
    pub dim: f32,                  // 0-0.9: darkens the background
    pub blur: usize,               // background blur radius (at backdrop::SOFT_WIDTH); 0 = sharp
    pub refraction: f32,           // 0-1: how much the glass bends what's behind it
    pub tint: usize,               // glass::TINTS
    pub opaque: bool,              // opaque panes for readability (no glass)
    pub reduce_motion: bool,
    pub msaa: u32,                 // the 3D preview MSAA: 0, 2, 4 or 8
}

impl Default for Settings {
    fn default() -> Self {
        Settings { backdrop: None, dim: 0.30, blur: 0, refraction: 0.6, tint: 0, opaque: false, reduce_motion: false, msaa: 4 }
    }
}

fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("ChibiAgent").join("studio-settings.txt"))
}

impl Settings {
    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for line in text.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "backdrop" => s.backdrop = (!v.is_empty()).then(|| PathBuf::from(v)),
                "dim" => s.dim = v.parse::<f32>().unwrap_or(s.dim).clamp(0.0, 0.9),
                "blur" => s.blur = v.parse().unwrap_or(s.blur).min(30),
                "refraction" => s.refraction = v.parse::<f32>().unwrap_or(s.refraction).clamp(0.0, 1.0),
                "tint" => s.tint = v.parse().unwrap_or(s.tint).min(TINT_COUNT - 1),
                "opaque" => s.opaque = v == "true",
                "reduce_motion" => s.reduce_motion = v == "true",
                "msaa" => s.msaa = v.parse().ok().filter(|m| [0, 2, 4, 8].contains(m)).unwrap_or(s.msaa),
                _ => {}
            }
        }
        s
    }

    pub fn text(&self) -> String {
        format!(
            "backdrop={}\ndim={:.2}\nblur={}\nrefraction={:.2}\ntint={}\nopaque={}\nreduce_motion={}\nmsaa={}\n",
            self.backdrop.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            self.dim,
            self.blur,
            self.refraction,
            self.tint,
            self.opaque,
            self.reduce_motion,
            self.msaa
        )
    }

    pub fn load() -> Settings {
        path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| Settings::parse(&t)).unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let p = path().ok_or_else(|| std::io::Error::other("no LOCALAPPDATA"))?;
        std::fs::create_dir_all(p.parent().unwrap())?;
        std::fs::write(p, self.text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_clamps() {
        let s = Settings { backdrop: Some("C:\\x\\wall.jpg".into()), dim: 0.35, blur: 4, refraction: 0.8, tint: 2, opaque: true, reduce_motion: true, msaa: 8 };
        assert_eq!(Settings::parse(&s.text()), s);
        let d = Settings::parse("blur=999\ndim=5\nrefraction=-1\ntint=9\nbackdrop=\njunk");
        assert_eq!((d.blur, d.dim, d.refraction, d.tint, d.backdrop), (30, 0.9, 0.0, 2, None));
        // a default background is sharp
        assert_eq!(Settings::default().blur, 0);
    }
}
