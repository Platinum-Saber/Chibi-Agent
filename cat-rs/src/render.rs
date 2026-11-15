//! A frame -> the window's pixels: premultiplied BGRA, top-down, nearest-neighbour at an integer scale.

use crate::sheet::{Frame, SIZE};

pub fn side(scale: usize) -> usize {
    SIZE * scale
}

/// `a` towards `b` by `t` (0..=1), channel by channel (premultiplied, so alpha blends too): the
/// cross-fade between coats.
pub fn blend(a: &Frame, b: &Frame, t: f32) -> Frame {
    let t = (t.clamp(0.0, 1.0) * 256.0) as u32;
    let mut out = [0u32; SIZE * SIZE];
    for i in 0..out.len() {
        let mut p = 0u32;
        for sh in [24, 16, 8, 0] {
            let (x, y) = ((a[i] >> sh) & 0xff, (b[i] >> sh) & 0xff);
            p |= ((x * (256 - t) + y * t) >> 8) << sh;
        }
        out[i] = p;
    }
    out
}

pub fn draw(frame: &Frame, scale: usize, out: &mut [u32]) {
    let w = side(scale);
    assert_eq!(out.len(), w * w);
    for y in 0..w {
        let row = &frame[(y / scale) * SIZE..(y / scale + 1) * SIZE];
        for x in 0..w {
            out[y * w + x] = row[x / scale];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scales() {
        let mut f = [0u32; SIZE * SIZE];
        f[0] = 0xfff4f1ea;
        let mut out = vec![7u32; side(3) * side(3)];
        draw(&f, 3, &mut out);
        assert_eq!(out[0], 0xfff4f1ea);
        assert_eq!(out[2 * side(3) + 2], 0xfff4f1ea);
        assert_eq!(out[3], 0);
    }

    #[test]
    fn blend_ends() {
        let (mut a, mut b) = ([0u32; SIZE * SIZE], [0u32; SIZE * SIZE]);
        a[0] = 0xff000000;
        b[0] = 0xffffffff;
        assert_eq!(blend(&a, &b, 0.0)[0], 0xff000000);
        assert_eq!(blend(&a, &b, 1.0)[0], 0xffffffff);
        let m = blend(&a, &b, 0.5)[0];
        assert_eq!(m >> 24, 0xff);
        assert!(((m >> 16) & 0xff).abs_diff(0x80) <= 1);
    }
}
