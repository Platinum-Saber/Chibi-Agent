//! The sprite sheet: an indexed PNG of 16 x 16 frames, one row per animation (assets/cat/README.md).
//! Pixels are palette indices: 0 transparent, 1 outline, 2 body, 3 eyes, 4 nose/ears.

pub const SIZE: usize = 16;
pub const INDICES: u8 = 5;
/// The sheet built into the exe, used when assets\cat\cat.png isn't beside it.
pub const EMBEDDED: &[u8] = include_bytes!("../../assets/cat/cat.png");

pub type Frame = [u8; SIZE * SIZE];

pub struct Sheet {
    /// rows[animation][frame]; empty columns (all transparent) are dropped
    pub rows: Vec<Vec<Frame>>,
}

impl Sheet {
    pub fn decode(bytes: &[u8]) -> Result<Sheet, String> {
        let mut dec = png::Decoder::new(bytes);
        dec.set_transformations(png::Transformations::IDENTITY);
        let mut rd = dec.read_info().map_err(|e| format!("cat sheet: {e}"))?;
        let info = rd.info();
        if info.color_type != png::ColorType::Indexed || info.bit_depth != png::BitDepth::Eight {
            return Err(format!("cat sheet: needs 8-bit indexed colour, got {:?} {:?}", info.color_type, info.bit_depth));
        }
        let (w, h) = (info.width as usize, info.height as usize);
        if w % SIZE != 0 || h % SIZE != 0 || w == 0 || h == 0 {
            return Err(format!("cat sheet: {w} x {h} isn't a grid of {SIZE} px frames"));
        }
        let mut buf = vec![0u8; rd.output_buffer_size()];
        let fi = rd.next_frame(&mut buf).map_err(|e| format!("cat sheet: {e}"))?;
        let stride = fi.line_size;
        let mut rows = Vec::new();
        for r in 0..h / SIZE {
            let mut frames = Vec::new();
            for c in 0..w / SIZE {
                let mut f = [0u8; SIZE * SIZE];
                for y in 0..SIZE {
                    for x in 0..SIZE {
                        let v = buf[(r * SIZE + y) * stride + c * SIZE + x];
                        if v >= INDICES {
                            return Err(format!("cat sheet: palette index {v} at row {r} frame {c} (only 0-4 are used)"));
                        }
                        f[y * SIZE + x] = v;
                    }
                }
                if f.iter().any(|&v| v != 0) {
                    frames.push(f);
                }
            }
            rows.push(frames);
        }
        Ok(Sheet { rows })
    }

    /// The sheet beside the exe (assets\cat\cat.png, or ..\assets\cat\cat.png from bin\), else the built-in one.
    pub fn load() -> Sheet {
        let exe = std::env::current_exe().ok();
        let dirs = exe.as_ref().and_then(|e| e.parent()).map(|d| vec![d.join("assets/cat/cat.png"), d.join("../assets/cat/cat.png")]);
        for p in dirs.unwrap_or_default() {
            if let Ok(b) = std::fs::read(&p) {
                match Sheet::decode(&b) {
                    Ok(s) => return s,
                    Err(e) => eprintln!("{e} ({}); using the built-in sheet", p.display()),
                }
            }
        }
        Sheet::decode(EMBEDDED).expect("built-in cat sheet")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_sheet_has_every_animation() {
        let s = Sheet::decode(EMBEDDED).unwrap();
        let counts: Vec<usize> = s.rows.iter().map(|r| r.len()).collect();
        assert_eq!(counts, vec![2, 2, 3, 2, 2, 2, 2]);
        for (r, row) in s.rows.iter().enumerate() {
            for f in row {
                assert!(f.iter().all(|&v| v < INDICES));
                assert!(f.iter().any(|&v| v == 1), "row {r}: no outline");
            }
        }
        // eyes open in the sit frame, closed in the blink frame
        assert!(s.rows[0][0].contains(&3));
        assert!(!s.rows[1][1].contains(&3));
    }

    #[test]
    fn rejects_non_indexed() {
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
