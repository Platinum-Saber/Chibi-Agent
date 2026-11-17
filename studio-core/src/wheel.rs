//! The Wheel tab (plan B step 8): the pose wheel's 8 fixed slots (character.toml [wheel] slots, read by
//! the overlay's wheel.py / stage.py). A slot plays a built-in pose (`perform:<key>`), a clips.gd slot
//! (`clip:<slot>`) or one Mixamo take (`take:<file>`, played through the `[Wheel<n>]` section the
//! studio writes into its copy of clip_sources.cfg); on the 2D art a clip or take slot plays its
//! fallback mood. Icons are her silhouette rendered from the 3D body (Godot preview mode
//! `--offscreen --screenshot`), made white and cropped like overlay/icons/wheel.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::Instant;

use serde_json::{json, Value};

pub const SLOTS: usize = 8;
pub const PERFORM: [(&str, &str); 8] = [("wave", "Wave"), ("cheer", "Cheer"), ("think", "Think"), ("look_around", "Look around"), ("stretch", "Stretch"), ("dance", "Dance"), ("sit", "Sit"), ("sleep", "Sleep")];
pub const ICON_PX: u32 = 128;

#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub label: String,
    pub plays: String,
    pub hold_s: Option<f64>,
    pub fallback_2d: String,
    pub icon: String,
}

pub fn defaults() -> Vec<Slot> {
    PERFORM.iter().map(|(k, l)| Slot { label: l.to_string(), plays: format!("perform:{k}"), hold_s: None, fallback_2d: String::new(), icon: String::new() }).collect()
}

/// (kind, argument) of a plays string
pub fn kind(plays: &str) -> (&str, &str) {
    plays.split_once(':').unwrap_or(("perform", plays))
}

/// The slots in a character_state's character (its [wheel] table), or the default eight.
pub fn from_character(ch: &Value) -> Vec<Slot> {
    let Some(arr) = ch.get("wheel").and_then(|w| w.get("slots")).and_then(|s| s.as_array()) else { return defaults() };
    if arr.len() != SLOTS {
        return defaults();
    }
    arr.iter()
        .map(|s| Slot {
            label: s["label"].as_str().unwrap_or("?").into(),
            plays: s["plays"].as_str().unwrap_or("perform:wave").into(),
            hold_s: s["hold_s"].as_f64(),
            fallback_2d: s["fallback_2d"].as_str().unwrap_or("").into(),
            icon: s["icon"].as_str().unwrap_or("").into(),
        })
        .collect()
}

pub fn patch(slots: &[Slot]) -> Value {
    let list: Vec<Value> = slots
        .iter()
        .map(|s| {
            let mut o = serde_json::Map::new();
            o.insert("label".into(), json!(s.label));
            o.insert("plays".into(), json!(s.plays));
            if let (Some(h), false) = (s.hold_s, kind(&s.plays).0 == "perform") {
                o.insert("hold_s".into(), json!(h));
            }
            if !s.fallback_2d.is_empty() && kind(&s.plays).0 != "perform" {
                o.insert("fallback_2d".into(), json!(s.fallback_2d));
            }
            if !s.icon.is_empty() {
                o.insert("icon".into(), json!(s.icon));
            }
            Value::Object(o)
        })
        .collect();
    json!({"t": "character_patch", "patch": {"wheel": {"slots": list}}})
}

pub fn icon_dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("APPDATA")?).join("ChibiAgent").join("wheel-icons"))
}

/// A Godot screenshot (RGBA, her on transparent) -> her white silhouette, cropped to her and fitted
/// into ICON_PX, as the built-in icons are.
pub fn silhouette(w: usize, h: usize, rgba: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if rgba[(y * w + x) * 4 + 3] > 24 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let (cw, ch) = (x1 - x0, y1 - y0);
    let k = ICON_PX as f64 / cw.max(ch) as f64;
    let (tw, th) = (((cw as f64 * k).round() as usize).max(1), ((ch as f64 * k).round() as usize).max(1));
    let mut out = vec![0u8; tw * th * 4];
    for ty in 0..th {
        let (sy0, sy1) = (y0 + ty * ch / th, (y0 + (ty + 1) * ch / th).max(y0 + ty * ch / th + 1));
        for tx in 0..tw {
            let (sx0, sx1) = (x0 + tx * cw / tw, (x0 + (tx + 1) * cw / tw).max(x0 + tx * cw / tw + 1));
            let (mut a, mut n) = (0u32, 0u32);
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    a += rgba[(sy * w + sx) * 4 + 3] as u32;
                    n += 1;
                }
            }
            let o = (ty * tw + tx) * 4;
            out[o..o + 3].copy_from_slice(&[255, 255, 255]);
            out[o + 3] = (a / n.max(1)) as u8;
        }
    }
    Some((tw as u32, th as u32, out))
}

fn read_png(path: &Path) -> Result<(usize, usize, Vec<u8>), String> {
    let dec = png::Decoder::new(std::fs::File::open(path).map_err(|e| e.to_string())?);
    let mut r = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; r.output_buffer_size()];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let (w, h) = (info.width as usize, info.height as usize);
    let rgba = match info.color_type {
        png::ColorType::Rgba => buf[..w * h * 4].to_vec(),
        png::ColorType::Rgb => buf[..w * h * 3].chunks(3).flat_map(|c| [c[0], c[1], c[2], 255]).collect(),
        t => return Err(format!("unexpected PNG colour type {t:?}")),
    };
    Ok((w, h, rgba))
}

fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) -> Result<(), String> {
    let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().and_then(|mut w| w.write_image_data(rgba)).map_err(|e| e.to_string())
}

/// Render slot `n`'s icon (1-8) in a thread: Godot's preview mode plays `clip` (and `take`, a file
/// name without .fbx) off-screen for `at_s` seconds and saves the frame; that becomes the silhouette in
/// %APPDATA%\ChibiAgent\wheel-icons\slot<n>.png. Ok(path, ms).
pub fn render_icon(exe: &Path, project: &Path, model: &str, clip: &str, take: &str, at_s: f64, n: usize) -> Receiver<Result<(String, u128), String>> {
    let (tx, rx) = channel();
    let (exe, project, model, clip, take) = (exe.to_path_buf(), project.to_path_buf(), model.to_string(), clip.to_string(), take.to_string());
    std::thread::spawn(move || {
        let t = Instant::now();
        let r = (|| -> Result<String, String> {
            let dir = icon_dir().ok_or("no APPDATA")?;
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let shot = dir.join(format!("slot{n}-shot.png"));
            let mut cmd = std::process::Command::new(&exe);
            cmd.arg("--path").arg(&project).arg("--").arg(format!("--model=res://models/{model}")).arg(format!("--clip={clip}"))
                .arg("--offscreen").arg(format!("--seconds={at_s}")).arg(format!("--screenshot={}", shot.display()));
            if !take.is_empty() {
                cmd.arg(format!("--take={take}"));
            }
            use std::os::windows::process::CommandExt;
            let st = cmd.creation_flags(0x0800_0000).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().map_err(|e| format!("can't run Godot: {e}"))?;
            if !shot.is_file() {
                return Err(format!("Godot made no screenshot ({st})"));
            }
            let (w, h, rgba) = read_png(&shot)?;
            let _ = std::fs::remove_file(&shot); // our own temporary frame
            let (iw, ih, icon) = silhouette(w, h, &rgba).ok_or("the frame was empty")?;
            let out = dir.join(format!("slot{n}.png"));
            write_png(&out, iw, ih, &icon)?;
            Ok(out.display().to_string())
        })();
        let _ = tx.send(r.map(|p| (p, t.elapsed().as_millis())));
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_patch_and_back() {
        let mut s = defaults();
        assert_eq!(s.len(), 8);
        s[7] = Slot { label: "Bow".into(), plays: "take:emotes/Bow.fbx".into(), hold_s: Some(4.0), fallback_2d: "happy".into(), icon: "C:/i/slot8.png".into() };
        let p = patch(&s);
        let slots = &p["patch"]["wheel"]["slots"];
        assert_eq!(slots[0], json!({"label": "Wave", "plays": "perform:wave"}));
        assert_eq!(slots[7]["hold_s"], 4.0);
        assert_eq!(from_character(&json!({"wheel": {"slots": slots}})), s);
        assert_eq!(from_character(&json!({})), defaults());
        assert_eq!(kind("take:emotes/Bow.fbx"), ("take", "emotes/Bow.fbx"));
    }

    #[test]
    fn silhouette_crops_and_whitens() {
        let (w, h) = (10, 20);
        let mut px = vec![0u8; w * h * 4];
        for y in 5..15 {
            for x in 2..4 {
                px[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&[10, 20, 30, 255]);
            }
        }
        let (iw, ih, out) = silhouette(w, h, &px).unwrap();
        assert_eq!((iw, ih), (26, 128));
        assert_eq!(&out[0..4], &[255, 255, 255, 255]);
    }
}
