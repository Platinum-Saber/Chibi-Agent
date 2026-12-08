//! Static hand signs: finger-state rules for the built-in signs (after opencv_zoo's handpose
//! demo GestureClassification) and Kazuhito00's landmark MLP for signs Saber trains
//! (hand-gesture-recognition-using-mediapipe, Apache-2.0): wrist-relative, max-abs-normalised
//! x, y of the 21 points → 42 → 20 → 10 → N.

use serde::{Deserialize, Serialize};

use crate::landmark::Hand;

/// Built-in signs. `None` when no rule matches.
pub const SIGNS: [&str; 8] = ["none", "open", "fist", "point", "victory", "thumbs_up", "thumbs_down", "ok"];

fn angle_deg(v1: [f32; 2], v2: [f32; 2]) -> f32 {
    let n = (v1[0].hypot(v1[1]) * v2[0].hypot(v2[1])).max(1e-6);
    ((v1[0] * v2[0] + v1[1] * v2[1]) / n).clamp(-1.0, 1.0).acos().to_degrees()
}

/// Per finger (thumb … pinky): bend angle between wrist→middle joint and the last segment
/// (0° straight), and whether the tip is farther from the wrist than the joint.
pub fn fingers(h: &Hand) -> ([f32; 5], [bool; 5]) {
    let p = |i: usize| h.xy(i);
    let v = |a: usize, b: usize| [p(a)[0] - p(b)[0], p(a)[1] - p(b)[1]];
    let bends = [
        angle_deg(v(0, 2), v(3, 4)),
        angle_deg(v(0, 6), v(7, 8)),
        angle_deg(v(0, 10), v(11, 12)),
        angle_deg(v(0, 14), v(15, 16)),
        angle_deg(v(0, 18), v(19, 20)),
    ];
    let d = |i: usize| (p(i)[0] - p(0)[0]).hypot(p(i)[1] - p(0)[1]);
    let open = [d(4) > d(5), d(8) > d(6), d(12) > d(10), d(16) > d(14), d(20) > d(18)];
    (bends, open)
}

/// Thumb tip to index tip over palm length: < ~0.35 is a pinch.
pub fn pinch_ratio(h: &Hand) -> f32 {
    let (a, b) = (h.xy(4), h.xy(8));
    (a[0] - b[0]).hypot(a[1] - b[1]) / h.palm_len()
}

pub fn rules(h: &Hand) -> &'static str {
    let (b, o) = fingers(h);
    const STRAIGHT: f32 = 49.0;
    const BENT: f32 = 65.0;
    let straight = |i: usize| b[i] < STRAIGHT && o[i];
    let curled = |i: usize| b[i] > BENT && !o[i];
    let others_curled = (1..5).all(curled);
    let thumb_out = b[0] < STRAIGHT && o[0];
    if pinch_ratio(h) < 0.35 && straight(2) && straight(3) && straight(4) {
        return "ok";
    }
    if (0..5).all(straight) {
        return "open";
    }
    if thumb_out && others_curled {
        // thumb pointing up or down in the frame (its tip vs its base, against palm size)
        let dy = (h.xy(4)[1] - h.xy(2)[1]) / h.palm_len();
        if dy < -0.4 {
            return "thumbs_up";
        }
        if dy > 0.4 {
            return "thumbs_down";
        }
    }
    if (1..5).all(curled) && b[0] > 30.0 {
        return "fist";
    }
    if straight(1) && curled(2) && curled(3) && curled(4) {
        return "point";
    }
    if straight(1) && straight(2) && curled(3) && curled(4) {
        return "victory";
    }
    "none"
}

/// Kazuhito00's `pre_process_landmark`.
pub fn keypoint_features(h: &Hand) -> Vec<f32> {
    let (x0, y0) = (h.pts[0][0], h.pts[0][1]);
    let mut v: Vec<f32> = h.pts.iter().flat_map(|p| [p[0] - x0, p[1] - y0]).collect();
    let m = v.iter().fold(0.0f32, |a, x| a.max(x.abs())).max(1e-6);
    v.iter_mut().for_each(|x| *x /= m);
    v
}

/// A small dense ReLU network with a softmax head; weights row-major `[out][in]`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Mlp {
    pub labels: Vec<String>,
    pub layers: Vec<Layer>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Layer {
    pub inputs: usize,
    pub outputs: usize,
    pub w: Vec<f32>,
    pub b: Vec<f32>,
}

impl Layer {
    pub fn forward(&self, x: &[f32], out: &mut Vec<f32>) {
        out.clear();
        for o in 0..self.outputs {
            let row = &self.w[o * self.inputs..(o + 1) * self.inputs];
            out.push(self.b[o] + row.iter().zip(x).map(|(w, x)| w * x).sum::<f32>());
        }
    }
}

pub fn softmax(v: &mut [f32]) {
    let m = v.iter().cloned().fold(f32::MIN, f32::max);
    let mut s = 0.0;
    for x in v.iter_mut() {
        *x = (*x - m).exp();
        s += *x;
    }
    v.iter_mut().for_each(|x| *x /= s);
}

impl Mlp {
    pub fn inputs(&self) -> usize {
        self.layers.first().map(|l| l.inputs).unwrap_or(0)
    }

    /// Class probabilities.
    pub fn predict(&self, x: &[f32]) -> Vec<f32> {
        let (mut a, mut b) = (x.to_vec(), Vec::new());
        for (i, l) in self.layers.iter().enumerate() {
            l.forward(&a, &mut b);
            if i + 1 < self.layers.len() {
                b.iter_mut().for_each(|v| *v = v.max(0.0));
            }
            std::mem::swap(&mut a, &mut b);
        }
        softmax(&mut a);
        a
    }

    pub fn best(&self, x: &[f32]) -> (usize, f32) {
        let p = self.predict(x);
        let (i, &pr) = p.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
        (i, pr)
    }

    pub fn load(path: &std::path::Path) -> anyhow::Result<Mlp> {
        Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
    }

    pub fn save(&self, path: &std::path::Path) -> anyhow::Result<()> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_string(self)?)?;
        std::fs::rename(tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::geom::Roi;

    /// A synthetic upright right hand (y down): fingers listed as open (straight up) or curled.
    pub fn hand(open: [bool; 5], thumb_dir: f32) -> Hand {
        let mut pts = [[0.0f32; 3]; 21];
        pts[0] = [100.0, 200.0, 0.0];
        // finger bases spread across the palm, 60 px above the wrist
        let bases = [(80.0, 180.0), (85.0, 140.0), (100.0, 138.0), (115.0, 140.0), (128.0, 145.0)];
        for f in 0..5 {
            let (bx, by) = bases[f];
            let first = 1 + f * 4;
            if f == 0 {
                // thumb: CMC near the wrist, then out to the left, or up/down by thumb_dir
                pts[1] = [90.0, 190.0, 0.0];
                pts[2] = [bx, by, 0.0];
                if open[0] {
                    pts[3] = [bx - 20.0, by + thumb_dir * 15.0 - 8.0, 0.0];
                    pts[4] = [bx - 45.0, by + thumb_dir * 30.0 - 16.0, 0.0];
                } else {
                    pts[3] = [bx + 8.0, by - 8.0, 0.0];
                    pts[4] = [bx + 16.0, by - 4.0, 0.0];
                }
                continue;
            }
            pts[first] = [bx, by, 0.0];
            if open[f] {
                for k in 1..4 {
                    pts[first + k] = [bx, by - 20.0 * k as f32, 0.0];
                }
            } else {
                // up, then folded back down towards the palm
                pts[first + 1] = [bx, by - 20.0, 0.0];
                pts[first + 2] = [bx, by - 5.0, 0.0];
                pts[first + 3] = [bx, by + 8.0, 0.0];
            }
        }
        Hand { id: 0, pts, right: 1.0, score: 1.0, roi: Roi { cx: 100.0, cy: 150.0, angle: 0.0, side: 200.0 } }
    }

    #[test]
    fn rules_name_the_basic_signs() {
        assert_eq!(rules(&hand([true; 5], 0.0)), "open");
        assert_eq!(rules(&hand([false; 5], 0.0)), "fist");
        assert_eq!(rules(&hand([false, true, false, false, false], 0.0)), "point");
        assert_eq!(rules(&hand([false, true, true, false, false], 0.0)), "victory");
        assert_eq!(rules(&hand([true, false, false, false, false], -3.0)), "thumbs_up");
        // thumbs down: the thumbs-up hand turned over
        let mut down = hand([true, false, false, false, false], -3.0);
        for p in down.pts.iter_mut() {
            *p = [200.0 - p[0], 300.0 - p[1], p[2]];
        }
        assert_eq!(rules(&down), "thumbs_down");
    }

    #[test]
    fn features_are_wrist_relative_and_unit() {
        let f = keypoint_features(&hand([true; 5], 0.0));
        assert_eq!(f.len(), 42);
        assert_eq!((f[0], f[1]), (0.0, 0.0));
        assert!((f.iter().fold(0.0f32, |a, x| a.max(x.abs())) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn mlp_forward_and_softmax() {
        let m = Mlp {
            labels: vec!["a".into(), "b".into()],
            layers: vec![Layer { inputs: 2, outputs: 2, w: vec![1.0, 0.0, 0.0, 1.0], b: vec![0.0, 0.0] }],
        };
        let (i, p) = m.best(&[3.0, 1.0]);
        assert_eq!(i, 0);
        assert!(p > 0.85);
    }
}
