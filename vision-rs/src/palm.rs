//! Palm detection: opencv_zoo's `palm_detection_mediapipe_2023feb.onnx` (MediaPipe's BlazePalm),
//! pre/post-processing ported from its `mp_palmdet.py` (Apache-2.0).

use ort::session::Session;
use ort::value::Tensor;

use crate::geom::{upright_angle, warp, Affine, Rgb, Roi};

pub const SIZE: usize = 192;

#[derive(Clone, Debug, serde::Serialize)]
pub struct Palm {
    pub score: f32,
    /// x1, y1, x2, y2 in frame pixels
    pub bbox: [f32; 4],
    /// wrist centre, index/middle/ring/pinky bases, two thumb points (MediaPipe's order)
    pub kps: [[f32; 2]; 7],
}

impl Palm {
    /// The hand-landmark crop for this palm (mp_handpose.py `_preprocess`): turned upright on
    /// wrist → middle-finger base, boxed on the 7 points, shifted 0.4 up, 3× the longer side.
    pub fn roi(&self) -> Roi {
        let angle = upright_angle(self.kps[0], self.kps[2]);
        let c = [(self.bbox[0] + self.bbox[2]) / 2.0, (self.bbox[1] + self.bbox[3]) / 2.0];
        Roi::around(&self.kps, c, angle, [0.0, -0.4], 3.0)
    }
}

/// MediaPipe's SSD anchors for the 192 palm model: stride 8 with 2 per cell, then the three
/// stride-16 layers merged (6 per cell); centres only (fixed anchor size 1). 2016 in all.
pub fn anchors() -> Vec<[f32; 2]> {
    let mut a = Vec::with_capacity(2016);
    for (stride, per) in [(8usize, 2usize), (16, 6)] {
        let n = SIZE / stride;
        for y in 0..n {
            for x in 0..n {
                for _ in 0..per {
                    a.push([(x as f32 + 0.5) / n as f32, (y as f32 + 0.5) / n as f32]);
                }
            }
        }
    }
    a
}

pub struct PalmDet {
    session: Session,
    input: String,
    anchors: Vec<[f32; 2]>,
    buf: Vec<f32>,
    pub score_threshold: f32,
    pub nms_threshold: f32,
}

/// Letterbox: frame → centred in 192×192 keeping aspect. Returns (scale r, pad x, pad y) so that
/// model px = frame px · r + pad.
pub fn letterbox(w: usize, h: usize) -> (f32, f32, f32) {
    let r = (SIZE as f32 / w as f32).min(SIZE as f32 / h as f32);
    let (rw, rh) = ((w as f32 * r) as usize, (h as f32 * r) as usize);
    (r, ((SIZE - rw) / 2) as f32, ((SIZE - rh) / 2) as f32)
}

impl PalmDet {
    pub fn new(session: Session) -> PalmDet {
        let input = session.inputs()[0].name().to_string();
        PalmDet { session, input, anchors: anchors(), buf: Vec::new(), score_threshold: 0.5, nms_threshold: 0.3 }
    }

    pub fn detect(&mut self, frame: &Rgb) -> anyhow::Result<Vec<Palm>> {
        let (r, px, py) = letterbox(frame.w, frame.h);
        // big downscales go through an area filter first (INTER_AREA in the reference)
        let k = ((1.0 / r) as usize).max(1);
        let small;
        let (src, rs) = if k >= 2 {
            small = frame.shrink(k);
            (&small, r * k as f32)
        } else {
            (frame, r)
        };
        warp(src, Affine([1.0 / rs, 0.0, -px / rs, 0.0, 1.0 / rs, -py / rs]), SIZE, SIZE, &mut self.buf);
        let input = Tensor::from_array((vec![1i64, SIZE as i64, SIZE as i64, 3], std::mem::take(&mut self.buf)))?;
        let out = self.session.run(ort::inputs![self.input.as_str() => input])?;
        let (s0, d0) = out[0].try_extract_tensor::<f32>()?;
        let (_, d1) = out[1].try_extract_tensor::<f32>()?;
        // regressors are [1, 2016, 18], scores [1, 2016, 1]; tolerate either order
        let (reg, sc) = if s0.last() == Some(&18) { (d0, d1) } else { (d1, d0) };
        let to_frame = |mx: f32, my: f32| [(mx - px) / r, (my - py) / r];
        let mut found = Vec::new();
        for (i, a) in self.anchors.iter().enumerate() {
            let score = 1.0 / (1.0 + (-sc[i]).exp());
            if score < self.score_threshold {
                continue;
            }
            let d = &reg[i * 18..i * 18 + 18];
            let (cx, cy) = (d[0] + a[0] * SIZE as f32, d[1] + a[1] * SIZE as f32);
            let p1 = to_frame(cx - d[2] / 2.0, cy - d[3] / 2.0);
            let p2 = to_frame(cx + d[2] / 2.0, cy + d[3] / 2.0);
            let mut kps = [[0.0; 2]; 7];
            for (k, kp) in kps.iter_mut().enumerate() {
                *kp = to_frame(d[4 + 2 * k] + a[0] * SIZE as f32, d[5 + 2 * k] + a[1] * SIZE as f32);
            }
            found.push(Palm { score, bbox: [p1[0], p1[1], p2[0], p2[1]], kps });
        }
        Ok(nms(found, self.nms_threshold))
    }
}

pub fn iou(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let iw = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
    let ih = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
    let inter = iw * ih;
    let area = |r: &[f32; 4]| (r[2] - r[0]) * (r[3] - r[1]);
    inter / (area(a) + area(b) - inter).max(1e-6)
}

/// Highest score first, dropping any box overlapping a kept one by more than `thr`.
pub fn nms(mut v: Vec<Palm>, thr: f32) -> Vec<Palm> {
    v.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut keep: Vec<Palm> = Vec::new();
    for p in v {
        if keep.iter().all(|k| iou(&k.bbox, &p.bbox) <= thr) {
            keep.push(p);
        }
    }
    keep
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anchors_match_the_reference_table() {
        let a = anchors();
        assert_eq!(a.len(), 2016);
        // first, the second cell, the first stride-16 one and the last (mp_palmdet.py's table)
        // (all 2016 were also checked against the table once, 0 mismatches above 1e-5)
        assert_eq!(a[0], [0.5 / 24.0, 0.5 / 24.0]);
        assert_eq!(a[1], a[0]);
        assert!((a[2][0] - 0.0625).abs() < 1e-6);
        assert!((a[1152][0] - 1.0 / 24.0).abs() < 1e-6);
        assert!((a[2015][0] - 0.9583333).abs() < 1e-6 && (a[2015][1] - 0.9583333).abs() < 1e-6);
    }

    #[test]
    fn letterbox_640x480() {
        let (r, px, py) = letterbox(640, 480);
        assert!((r - 0.3).abs() < 1e-6);
        assert_eq!((px, py), (0.0, 24.0));
    }

    #[test]
    fn nms_keeps_best_of_overlaps() {
        let p = |s: f32, x: f32| Palm { score: s, bbox: [x, 0.0, x + 10.0, 10.0], kps: [[0.0; 2]; 7] };
        let kept = nms(vec![p(0.6, 0.0), p(0.9, 1.0), p(0.8, 50.0)], 0.3);
        assert_eq!(kept.iter().map(|k| k.score).collect::<Vec<_>>(), vec![0.9, 0.8]);
    }
}
