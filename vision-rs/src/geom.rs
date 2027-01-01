//! Images, rotated crops and the warps between frame pixels and model inputs.
//!
//! opencv_zoo's handpose crops twice (an enlarged, padded square around the palm, rotated with
//! cv.warpAffine, then cropped and resized again). Here a crop is one rotated square, [`Roi`], and
//! the model input is sampled from the frame in one pass: the same pixels, without the two
//! intermediate images.

/// An 8-bit RGB frame, rows top to bottom.
#[derive(Clone)]
pub struct Rgb {
    pub w: usize,
    pub h: usize,
    pub data: Vec<u8>,
}

impl Rgb {
    pub fn new(w: usize, h: usize, data: Vec<u8>) -> Rgb {
        assert_eq!(data.len(), w * h * 3, "RGB buffer size");
        Rgb { w, h, data }
    }

    /// Average `k`×`k` blocks (k ≥ 2): a cheap area filter before a big downscale, which plain
    /// bilinear sampling would alias (cv.resize INTER_AREA in the Python reference).
    pub fn shrink(&self, k: usize) -> Rgb {
        let (w, h) = (self.w / k, self.h / k);
        let mut out = vec![0u8; w * h * 3];
        let n = (k * k) as u32;
        for y in 0..h {
            for x in 0..w {
                let mut s = [0u32; 3];
                for dy in 0..k {
                    let row = ((y * k + dy) * self.w + x * k) * 3;
                    for dx in 0..k {
                        let p = row + dx * 3;
                        s[0] += self.data[p] as u32;
                        s[1] += self.data[p + 1] as u32;
                        s[2] += self.data[p + 2] as u32;
                    }
                }
                let o = (y * w + x) * 3;
                out[o] = (s[0] / n) as u8;
                out[o + 1] = (s[1] / n) as u8;
                out[o + 2] = (s[2] / n) as u8;
            }
        }
        Rgb { w, h, data: out }
    }

    /// Mirror left-right (a selfie view), in place.
    pub fn mirror(&mut self) {
        let w = self.w;
        for row in self.data.chunks_exact_mut(w * 3) {
            for x in 0..w / 2 {
                for c in 0..3 {
                    row.swap(x * 3 + c, (w - 1 - x) * 3 + c);
                }
            }
        }
    }
}

/// `dst = A·(x, y, 1)`: a 2×3 affine map.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine(pub [f32; 6]);

impl Affine {
    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        let a = &self.0;
        (a[0] * x + a[1] * y + a[2], a[3] * x + a[4] * y + a[5])
    }
}

/// Sample an `ow`×`oh` model input from `src`: output pixel centre (u+½, v+½) maps through `to_src`
/// to frame coordinates (pixel centres at +½). Bilinear, black outside, RGB scaled to 0..1, NHWC.
pub fn warp(src: &Rgb, to_src: Affine, ow: usize, oh: usize, out: &mut Vec<f32>) {
    out.clear();
    out.resize(ow * oh * 3, 0.0);
    let (w, h) = (src.w as isize, src.h as isize);
    let px = |x: isize, y: isize, c: usize| -> f32 {
        if x < 0 || y < 0 || x >= w || y >= h {
            0.0
        } else {
            src.data[((y * w + x) as usize) * 3 + c] as f32
        }
    };
    const K: f32 = 1.0 / 255.0;
    for v in 0..oh {
        for u in 0..ow {
            let (sx, sy) = to_src.apply(u as f32 + 0.5, v as f32 + 0.5);
            let (fx, fy) = (sx - 0.5, sy - 0.5);
            let (x0, y0) = (fx.floor(), fy.floor());
            let (tx, ty) = (fx - x0, fy - y0);
            let (x0, y0) = (x0 as isize, y0 as isize);
            let o = (v * ow + u) * 3;
            for c in 0..3 {
                let top = px(x0, y0, c) * (1.0 - tx) + px(x0 + 1, y0, c) * tx;
                let bot = px(x0, y0 + 1, c) * (1.0 - tx) + px(x0 + 1, y0 + 1, c) * tx;
                out[o + c] = (top * (1.0 - ty) + bot * ty) * K;
            }
        }
    }
}

/// A rotated square in frame pixels: the hand-landmark model's crop.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Roi {
    pub cx: f32,
    pub cy: f32,
    /// cv.getRotationMatrix2D's angle in radians: rotating the frame by it stands the hand upright.
    pub angle: f32,
    pub side: f32,
}

/// `π/2 − atan2(−dy, dx)` folded into [−π, π): the turn that puts `to` straight above `from`.
pub fn upright_angle(from: [f32; 2], to: [f32; 2]) -> f32 {
    use std::f32::consts::PI;
    let r = PI / 2.0 - (-(to[1] - from[1])).atan2(to[0] - from[0]);
    r - 2.0 * PI * ((r + PI) / (2.0 * PI)).floor()
}

/// cv.getRotationMatrix2D(c, angle, 1) applied to `p`.
pub fn rotate(p: [f32; 2], c: [f32; 2], angle: f32) -> [f32; 2] {
    let (b, a) = angle.sin_cos();
    let (dx, dy) = (p[0] - c[0], p[1] - c[1]);
    [a * dx + b * dy + c[0], -b * dx + a * dy + c[1]]
}

/// The inverse of [`rotate`].
pub fn unrotate(p: [f32; 2], c: [f32; 2], angle: f32) -> [f32; 2] {
    let (b, a) = angle.sin_cos();
    let (dx, dy) = (p[0] - c[0], p[1] - c[1]);
    [a * dx - b * dy + c[0], b * dx + a * dy + c[1]]
}

impl Roi {
    /// Points rotated upright about `c`, boxed, shifted by `shift`×(w, h) in the upright frame,
    /// squared to `scale`×the longer side, and the centre turned back: MediaPipe's
    /// rect-from-points + RectTransformation (square_long).
    pub fn around(points: &[[f32; 2]], c: [f32; 2], angle: f32, shift: [f32; 2], scale: f32) -> Roi {
        let (mut lo, mut hi) = ([f32::MAX; 2], [f32::MIN; 2]);
        for &p in points {
            let r = rotate(p, c, angle);
            for i in 0..2 {
                lo[i] = lo[i].min(r[i]);
                hi[i] = hi[i].max(r[i]);
            }
        }
        let (w, h) = (hi[0] - lo[0], hi[1] - lo[1]);
        let centre = [(lo[0] + hi[0]) / 2.0 + shift[0] * w, (lo[1] + hi[1]) / 2.0 + shift[1] * h];
        let o = unrotate(centre, c, angle);
        Roi { cx: o[0], cy: o[1], angle, side: scale * w.max(h) }
    }

    /// Model-input pixels (size `n`) → frame pixels.
    pub fn to_frame(&self, n: usize) -> Affine {
        let k = self.side / n as f32;
        let (b, a) = self.angle.sin_cos();
        // offset d = (u − n/2)·k in the upright frame; frame = centre + unrotate-vector(d)
        let half = n as f32 / 2.0;
        Affine([
            a * k,
            -b * k,
            self.cx - a * k * half + b * k * half,
            b * k,
            a * k,
            self.cy - b * k * half - a * k * half,
        ])
    }

    /// Frame corners (for drawing), clockwise from top-left of the upright square.
    pub fn corners(&self) -> [[f32; 2]; 4] {
        let m = self.to_frame(1);
        [m.apply(0.0, 0.0), m.apply(1.0, 0.0), m.apply(1.0, 1.0), m.apply(0.0, 1.0)].map(|(x, y)| [x, y])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotate_round_trips() {
        let p = rotate([10.0, 3.0], [4.0, 5.0], 0.7);
        let q = unrotate(p, [4.0, 5.0], 0.7);
        assert!((q[0] - 10.0).abs() < 1e-4 && (q[1] - 3.0).abs() < 1e-4);
    }

    #[test]
    fn upright_hand_needs_no_turn() {
        // fingers straight up (smaller y) from the wrist
        assert!(upright_angle([100.0, 200.0], [100.0, 100.0]).abs() < 1e-6);
        // fingers to the right: a quarter turn
        assert!((upright_angle([100.0, 100.0], [200.0, 100.0]) - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    }

    #[test]
    fn roi_map_hits_centre_and_rotates() {
        let r = Roi { cx: 50.0, cy: 60.0, angle: 0.0, side: 20.0 };
        let m = r.to_frame(224);
        let (x, y) = m.apply(112.0, 112.0);
        assert!((x - 50.0).abs() < 1e-4 && (y - 60.0).abs() < 1e-4);
        let (x, y) = m.apply(0.0, 0.0);
        assert!((x - 40.0).abs() < 1e-4 && (y - 50.0).abs() < 1e-4);
        // the upright frame's "up" must land on the hand's finger direction
        let r = Roi { angle: upright_angle([0.0, 0.0], [1.0, 0.0]), ..r };
        let (x, y) = r.to_frame(224).apply(112.0, 0.0); // top-centre of the crop
        assert!((x - 60.0).abs() < 1e-3 && (y - 60.0).abs() < 1e-3, "{x},{y}");
    }

    #[test]
    fn around_squares_the_long_side() {
        let pts = [[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [0.0, 4.0]];
        let r = Roi::around(&pts, [5.0, 2.0], 0.0, [0.0, 0.0], 2.0);
        assert_eq!((r.cx, r.cy, r.side), (5.0, 2.0, 20.0));
    }

    #[test]
    fn warp_identity_copies() {
        let src = Rgb::new(2, 1, vec![255, 0, 0, 0, 255, 0]);
        let mut out = Vec::new();
        warp(&src, Affine([1.0, 0.0, 0.0, 0.0, 1.0, 0.0]), 2, 1, &mut out);
        assert_eq!(out, vec![1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn shrink_and_mirror() {
        let mut src = Rgb::new(2, 2, vec![0, 0, 0, 100, 100, 100, 200, 200, 200, 100, 100, 100]);
        assert_eq!(src.shrink(2).data, vec![100, 100, 100]);
        src.mirror();
        assert_eq!(&src.data[0..6], &[100, 100, 100, 0, 0, 0]);
    }
}
