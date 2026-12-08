//! The per-frame pipeline: track hands by their last landmarks, run the palm detector only while
//! fewer than `max_hands` are tracked (every `redetect` frames at most), smooth with One-Euro.

use std::time::Instant;

use crate::geom::Rgb;
use crate::landmark::{Hand, HandLm};
use crate::palm::{iou, Palm, PalmDet};

/// The One-Euro filter (Casiez et al. 2012): smooth when still, follows fast moves.
#[derive(Clone, Debug)]
pub struct OneEuro {
    pub min_cutoff: f32,
    pub beta: f32,
    pub d_cutoff: f32,
    x: Option<f32>,
    dx: f32,
}

fn alpha(cutoff: f32, dt: f32) -> f32 {
    let tau = 1.0 / (2.0 * std::f32::consts::PI * cutoff);
    1.0 / (1.0 + tau / dt)
}

impl OneEuro {
    pub fn new(min_cutoff: f32, beta: f32) -> OneEuro {
        OneEuro { min_cutoff, beta, d_cutoff: 1.0, x: None, dx: 0.0 }
    }

    pub fn filter(&mut self, x: f32, dt: f32) -> f32 {
        let Some(prev) = self.x else {
            self.x = Some(x);
            return x;
        };
        let dt = dt.max(1e-3);
        let dx = (x - prev) / dt;
        let a_d = alpha(self.d_cutoff, dt);
        self.dx = a_d * dx + (1.0 - a_d) * self.dx;
        let cutoff = self.min_cutoff + self.beta * self.dx.abs();
        let a = alpha(cutoff, dt);
        let y = a * x + (1.0 - a) * prev;
        self.x = Some(y);
        y
    }
}

/// Stage timings of the last frame (ms), for the bench and the Studio tab.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Timings {
    pub palm: f32,
    pub landmarks: f32,
    pub total: f32,
    pub detected: bool,
}

struct Slot {
    hand: Hand,
    filt: Vec<OneEuro>,
}

pub struct Tracker {
    pub palm: PalmDet,
    pub lm: HandLm,
    pub max_hands: usize,
    pub redetect: u32,
    /// presence needed to start a hand from a palm, and to keep tracking one
    pub start_score: f32,
    pub keep_score: f32,
    pub min_cutoff: f32,
    pub beta: f32,
    slots: Vec<Slot>,
    /// hands whose track just broke, with frames since: a palm found near one takes its id back,
    /// so a one-frame dropout doesn't look like a new hand downstream
    lost: Vec<(Hand, u32)>,
    pub lost_frames: u32,
    /// counters for the stats line: tracks broken, and of those taken back by a palm
    pub losses: u64,
    pub regained: u64,
    since_detect: u32,
    next_id: u32,
    /// the last palm detections (for drawing)
    pub palms: Vec<Palm>,
}

impl Tracker {
    pub fn new(palm: PalmDet, lm: HandLm) -> Tracker {
        Tracker {
            palm,
            lm,
            max_hands: 2,
            redetect: 10,
            start_score: 0.8,
            keep_score: 0.5,
            min_cutoff: 1.5,
            beta: 0.02,
            slots: Vec::new(),
            lost: Vec::new(),
            lost_frames: 15,
            losses: 0,
            regained: 0,
            since_detect: u32::MAX,
            next_id: 1,
            palms: Vec::new(),
        }
    }

    /// One frame; `dt` seconds since the last. Returns the smoothed hands and the timings.
    pub fn step(&mut self, frame: &Rgb, dt: f32) -> anyhow::Result<(Vec<Hand>, Timings)> {
        let t0 = Instant::now();
        let mut tm = Timings::default();
        // 1. follow every tracked hand into its next crop
        let mut kept = Vec::new();
        for s in std::mem::take(&mut self.slots) {
            if let Some(mut h) = self.lm.infer(frame, s.hand.next_roi(), self.keep_score)? {
                h.id = s.hand.id;
                kept.push(Slot { hand: h, filt: s.filt });
            } else {
                self.losses += 1;
                self.lost.push((s.hand, 0));
            }
        }
        for l in self.lost.iter_mut() {
            l.1 += 1;
        }
        let max_age = self.lost_frames;
        self.lost.retain(|l| l.1 <= max_age);
        tm.landmarks = t0.elapsed().as_secs_f32() * 1e3;
        // 2. look for new hands while short of max_hands
        self.since_detect = self.since_detect.saturating_add(1);
        // no hand: every frame; one of two: every `redetect` frames (the palm model is the cost)
        if kept.len() < self.max_hands && (kept.is_empty() || !self.lost.is_empty() || self.since_detect >= self.redetect) {
            self.since_detect = 0;
            tm.detected = true;
            let t1 = Instant::now();
            self.palms = self.palm.detect(frame)?;
            tm.palm = t1.elapsed().as_secs_f32() * 1e3;
            let t2 = Instant::now();
            for p in self.palms.clone() {
                if kept.len() >= self.max_hands {
                    break;
                }
                // a palm inside a tracked hand's box is that hand
                if kept.iter().any(|s| iou(&hand_box(&s.hand), &p.bbox) > 0.0 && contains(&hand_box(&s.hand), &p.bbox)) {
                    continue;
                }
                if let Some(mut h) = self.lm.infer(frame, p.roi(), self.start_score)? {
                    if kept.iter().all(|s| iou(&hand_box(&s.hand), &hand_box(&h)) < 0.5) {
                        let hb = hand_box(&h);
                        let back = self.lost.iter().position(|(l, _)| {
                            let lb = hand_box(l);
                            iou(&lb, &hb) > 0.1 || contains(&lb, &hb)
                        });
                        if let Some(i) = back {
                            h.id = self.lost.swap_remove(i).0.id;
                            self.regained += 1;
                        } else {
                            h.id = self.next_id;
                            self.next_id += 1;
                        }
                        let filt = vec![OneEuro::new(self.min_cutoff, self.beta); 63];
                        kept.push(Slot { hand: h, filt });
                    }
                }
            }
            tm.landmarks += t2.elapsed().as_secs_f32() * 1e3;
        }
        // 3. smooth
        let mut out = Vec::with_capacity(kept.len());
        for s in kept.iter_mut() {
            let mut h = s.hand.clone();
            for (i, p) in h.pts.iter_mut().enumerate() {
                for c in 0..3 {
                    p[c] = s.filt[i * 3 + c].filter(p[c], dt);
                }
            }
            out.push(h);
        }
        self.slots = kept;
        tm.total = t0.elapsed().as_secs_f32() * 1e3;
        Ok((out, tm))
    }

}

pub fn hand_box(h: &Hand) -> [f32; 4] {
    let (mut b0, mut b1) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in &h.pts {
        b0 = [b0[0].min(p[0]), b0[1].min(p[1])];
        b1 = [b1[0].max(p[0]), b1[1].max(p[1])];
    }
    [b0[0], b0[1], b1[0], b1[1]]
}

/// Whether the centre of `inner` lies in `outer`.
fn contains(outer: &[f32; 4], inner: &[f32; 4]) -> bool {
    let (cx, cy) = ((inner[0] + inner[2]) / 2.0, (inner[1] + inner[3]) / 2.0);
    cx >= outer[0] && cx <= outer[2] && cy >= outer[1] && cy <= outer[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_euro_smooths_jitter_and_follows_moves() {
        let mut f = OneEuro::new(1.0, 0.0);
        f.filter(0.0, 1.0 / 30.0);
        let y = f.filter(10.0, 1.0 / 30.0);
        assert!(y > 0.0 && y < 10.0, "{y}");
        let mut f = OneEuro::new(1.0, 1.0);
        let mut y = 0.0;
        for i in 0..30 {
            y = f.filter(i as f32 * 20.0, 1.0 / 30.0);
        }
        assert!(y > 29.0 * 20.0 - 60.0, "fast moves lag little: {y}");
    }
}
