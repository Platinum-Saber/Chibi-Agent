//! The sprite sheet: an RGBA PNG of 22 x 22 frames. Coat blocks top to bottom (`COATS` order), each
//! `ANIMS` rows (animations) of up to 4 frames (assets/cat/README.md).

pub const SIZE: usize = 22;
pub const ANIMS: usize = 7;
/// The coats, in sheet order (the names are for logs and --coat).
pub const COATS: [&str; 12] = [
    "white", "grey", "ginger", "orange", "grey & white", "silver tabby",
    "black", "calico", "brown tabby", "siamese", "pink", "tuxedo",
];
/// The sheet built into the exe, used when assets\cat\cat.png isn't beside it.
pub const EMBEDDED: &[u8] = include_bytes!("../../assets/cat/cat.png");

/// Premultiplied BGRA (0xAARRGGBB), row-major.
pub type Frame = [u32; SIZE * SIZE];

pub struct Sheet {
    /// coats[coat][animation][frame]; empty (all transparent) frames are dropped
    pub coats: Vec<Vec<Vec<Frame>>>,
}

impl Sheet {
    pub fn decode(bytes: &[u8]) -> Result<Sheet, String> {
        let mut dec = png::Decoder::new(bytes);
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut rd = dec.read_info().map_err(|e| format!("cat sheet: {e}"))?;
        let mut buf = vec![0u8; rd.output_buffer_size()];
        let fi = rd.next_frame(&mut buf).map_err(|e| format!("cat sheet: {e}"))?;
        let ch = match fi.color_type {
            png::ColorType::Rgba => 4,
            png::ColorType::Rgb => 3,
            png::ColorType::GrayscaleAlpha => 2,
            png::ColorType::Grayscale => 1,
            other => return Err(format!("cat sheet: unexpected colour type {other:?}")),
        };
        let (w, h, stride) = (fi.width as usize, fi.height as usize, fi.line_size);
        let block = SIZE * ANIMS;
        if w % SIZE != 0 || w == 0 || h % block != 0 || h == 0 {
            return Err(format!("cat sheet: {w} x {h} isn't {SIZE} px frames in blocks of {ANIMS} rows"));
        }
        let px = |x: usize, y: usize| -> u32 {
            let i = y * stride + x * ch;
            let (r, g, b, a) = match ch {
                4 => (buf[i], buf[i + 1], buf[i + 2], buf[i + 3]),
                3 => (buf[i], buf[i + 1], buf[i + 2], 255),
                2 => (buf[i], buf[i], buf[i], buf[i + 1]),
                _ => (buf[i], buf[i], buf[i], 255),
            };
            let pm = |c: u8| (c as u32 * a as u32 + 127) / 255;
            (a as u32) << 24 | pm(r) << 16 | pm(g) << 8 | pm(b)
        };
        let mut coats = Vec::new();
        for c in 0..h / block {
            let mut rows = Vec::new();
            for r in 0..ANIMS {
                let mut frames = Vec::new();
                for f in 0..w / SIZE {
                    let mut fr = [0u32; SIZE * SIZE];
                    for y in 0..SIZE {
                        for x in 0..SIZE {
                            fr[y * SIZE + x] = px(f * SIZE + x, (c * ANIMS + r) * SIZE + y);
                        }
                    }
                    if fr.iter().any(|&p| p >> 24 != 0) {
                        frames.push(fr);
                    }
                }
                if frames.is_empty() {
                    return Err(format!("cat sheet: coat {c} animation {r} has no frames"));
                }
                rows.push(frames);
            }
            coats.push(rows);
        }
        Ok(Sheet { coats })
    }

    /// The sheet beside the exe (assets\cat\cat.png, or ..\assets\cat\cat.png from bin\), else the built-in one.
    pub fn load() -> (Sheet, Option<String>) {
        let exe = std::env::current_exe().ok();
        let dirs = exe.as_ref().and_then(|e| e.parent()).map(|d| vec![d.join("assets/cat/cat.png"), d.join("../assets/cat/cat.png")]);
        let mut note = None;
        for p in dirs.unwrap_or_default() {
            if let Ok(b) = std::fs::read(&p) {
                match Sheet::decode(&b) {
                    Ok(s) => return (s, Some(format!("sheet: {}", p.display()))),
                    Err(e) => note = Some(format!("{e} ({}); using the built-in sheet", p.display())),
                }
            }
        }
        (Sheet::decode(EMBEDDED).expect("built-in cat sheet"), note)
    }

    pub fn name(coat: usize) -> String {
        COATS.get(coat).map(|s| s.to_string()).unwrap_or_else(|| format!("coat {coat}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_sheet_has_every_coat_and_animation() {
        let s = Sheet::decode(EMBEDDED).unwrap();
        assert_eq!(s.coats.len(), COATS.len());
        for (c, coat) in s.coats.iter().enumerate() {
            let counts: Vec<usize> = coat.iter().map(|r| r.len()).collect();
            assert_eq!(counts, vec![2, 2, 3, 2, 2, 2, 2], "coat {c}");
            for row in coat {
                for f in row {
                    assert!(f.iter().filter(|&&p| p >> 24 == 255).count() > 150, "coat {c}: too few opaque pixels");
                    assert!(f.iter().any(|&p| p >> 24 > 0 && p >> 24 < 255), "coat {c}: no drop shadow");
                }
            }
        }
    }

    #[test]
    fn coats_differ() {
        let s = Sheet::decode(EMBEDDED).unwrap();
        for a in 0..s.coats.len() {
            for b in a + 1..s.coats.len() {
                assert_ne!(s.coats[a][0][0], s.coats[b][0][0], "{} and {} look the same", COATS[a], COATS[b]);
            }
        }
    }

    #[test]
    fn rejects_a_bad_grid() {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 16, 16);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.write_header().unwrap().write_image_data(&[0u8; 16 * 16 * 4]).unwrap();
        }
        assert!(Sheet::decode(&out).is_err());
    }
}
