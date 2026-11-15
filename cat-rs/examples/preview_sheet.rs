//! Draws every coat (rows) and every frame (columns: all animations in order) scaled up on a flat
//! background, to check art edits: `cargo run --example preview_sheet -- out.png [RRGGBB] [sit]`.
//! With `sit`: only the sitting frame, 3 coats a row (like the reference sheet).
//! Not shipped.
use cat::sheet::{Sheet, EMBEDDED, SIZE};

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().expect("out path");
    let bg = args.next().and_then(|s| u32::from_str_radix(&s, 16).ok()).unwrap_or(0xa3a878);
    let s = Sheet::decode(EMBEDDED).unwrap();
    let sit = args.next().as_deref() == Some("sit");
    let k = if sit { 10 } else { 5 };
    let gap = if sit { 8 * k } else { 4 * k };
    let frames: Vec<Vec<_>> = if sit {
        s.coats.chunks(3).map(|cs| cs.iter().map(|c| c[0][0]).collect()).collect()
    } else {
        s.coats.iter().map(|c| c.iter().flatten().copied().collect()).collect()
    };
    let cols = frames[0].len();
    let cell = SIZE * k + gap;
    let (w, h) = (cols * cell + gap, frames.len() * cell + gap);
    let mut px = vec![0u8; w * h * 4];
    for i in 0..w * h {
        px[i * 4..i * 4 + 4].copy_from_slice(&[(bg >> 16) as u8, (bg >> 8) as u8, bg as u8, 255]);
    }
    for (ci, coat) in frames.iter().enumerate() {
        for (fi, f) in coat.iter().enumerate() {
            for y in 0..SIZE * k {
                for x in 0..SIZE * k {
                    let p = f[(y / k) * SIZE + x / k];
                    let a = p >> 24;
                    let (gx, gy) = (gap + fi * cell + x, gap + ci * cell + y);
                    let i = (gy * w + gx) * 4;
                    for (j, sh) in [16u32, 8, 0].iter().enumerate() {
                        // premultiplied over the background
                        let src = (p >> sh) & 0xff;
                        let dst = px[i + j] as u32;
                        px[i + j] = (src + dst * (255 - a) / 255).min(255) as u8;
                    }
                }
            }
        }
    }
    let f = std::io::BufWriter::new(std::fs::File::create(&out).unwrap());
    let mut e = png::Encoder::new(f, w as u32, h as u32);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&px).unwrap();
}
