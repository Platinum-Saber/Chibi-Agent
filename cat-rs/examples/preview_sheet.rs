//! Writes a scaled RGBA preview of the sheet in all three palettes (a tool for checking art edits, not shipped):
//! `cargo run --example preview_sheet -- <out.png>`
fn main() {
    let out = std::env::args().nth(1).expect("out path");
    let s = cat::sheet::Sheet::decode(cat::sheet::EMBEDDED).unwrap();
    let pals: [[u32; 5]; 3] = [[0, 0x2a2a33, 0xf4f1ea, 0x3a7d44, 0xe89aa6], [0, 0xcfc8bd, 0x17161b, 0xf2c14e, 0xb56576], [0, 0x2a1608, 0xb5531c, 0x6fbf73, 0xf0a07a]];
    let bgs = [0x1d2836u32, 0xe9edf2, 0x5d7fa8];
    let k = 8; let cols = 4; let rows = s.rows.len();
    let (w, h) = (cols * 16 * k * 3 + 40, rows * 16 * k);
    let mut px = vec![0u8; w * h * 4];
    for p in 0..3 { for (r, row) in s.rows.iter().enumerate() { for c in 0..cols {
        for y in 0..16 * k { for x in 0..16 * k {
            let v = row.get(c).map(|f| f[(y / k) * 16 + x / k]).unwrap_or(0);
            let col = if v == 0 { bgs[p] } else { pals[p][v as usize] };
            let (gx, gy) = (p * (cols * 16 * k + 20) + c * 16 * k + x, r * 16 * k + y);
            let i = (gy * w + gx) * 4;
            px[i] = (col >> 16) as u8; px[i + 1] = (col >> 8) as u8; px[i + 2] = col as u8; px[i + 3] = 255;
        }}
    }}}
    let f = std::io::BufWriter::new(std::fs::File::create(&out).unwrap());
    let mut e = png::Encoder::new(f, w as u32, h as u32);
    e.set_color(png::ColorType::Rgba); e.set_depth(png::BitDepth::Eight);
    e.write_header().unwrap().write_image_data(&px).unwrap();
}
