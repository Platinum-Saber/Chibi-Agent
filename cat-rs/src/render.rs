//! A frame + palette -> the window's pixels: 32-bit BGRA (premultiplied; every drawn pixel is opaque),
//! top-down, nearest-neighbour at an integer scale.

use crate::palette::Palette;
use crate::sheet::{Frame, SIZE};

pub fn side(scale: usize) -> usize {
    SIZE * scale
}

pub fn draw(frame: &Frame, pal: &Palette, scale: usize, out: &mut [u32]) {
    let w = side(scale);
    assert_eq!(out.len(), w * w);
    for y in 0..w {
        let row = &frame[(y / scale) * SIZE..(y / scale + 1) * SIZE];
        for x in 0..w {
            let v = row[x / scale];
            out[y * w + x] = if v == 0 { 0 } else { 0xff00_0000 | pal.rgb[v as usize] };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::Coat;

    #[test]
    fn scales_and_keeps_transparency() {
        let mut f = [0u8; SIZE * SIZE];
        f[0] = 2; // top-left pixel: body
        let mut out = vec![7u32; side(3) * side(3)];
        draw(&f, &Coat::White.palette(), 3, &mut out);
        assert_eq!(out[0], 0xfff4f1ea);
        assert_eq!(out[2 * side(3) + 2], 0xfff4f1ea); // still inside the 3x3 block
        assert_eq!(out[3], 0); // next sprite pixel: transparent
    }
}
