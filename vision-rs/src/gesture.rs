//! Per-hand gesture state from the tracked landmarks: the sign (rules, or a trained class), pinch
//! with hysteresis, a cursor point, and motion events. What a gesture *does* is decided by the
//! agent (agent-rs/src/gestures.rs); this side only says what the hands are doing.

use std::collections::{HashMap, VecDeque};

use serde::Serialize;

use crate::classify::{keypoint_features, pinch_ratio, rules, Mlp, SIGNS};
use crate::landmark::Hand;
use crate::motion::{point_history_features, MotionDetector, HISTORY};

const PINCH_ON: f32 = 0.33;
const PINCH_OFF: f32 = 0.5;
/// a trained class wins over the rules only this sure
const CUSTOM_MIN: f32 = 0.9;

#[derive(Clone, Debug, Serialize)]
pub struct HandState {
    pub id: u32,
    pub right: bool,
    pub sign: String,
    pub sign_p: f32,
    pub pinch: bool,
    pub pinch_ratio: f32,
    /// 0..1 across the (mirrored) frame: pinch midpoint while pinching, else the index base
    pub cursor: [f32; 2],
    pub palm_len: f32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Event {
    pub hand: u32,
    pub kind: String,
    /// the sign held when it happened (swipe with an open hand vs two fingers)
    pub sign: String,
}

#[derive(Default)]
struct PerHand {
    pinch: bool,
    signs: VecDeque<String>,
    motion: MotionDetector,
    tips: VecDeque<[f32; 2]>,
    drawn: VecDeque<usize>,
    last_drawn: Option<usize>,
}

#[derive(Default)]
pub struct Gestures {
    per: HashMap<u32, PerHand>,
    pub sign_mlp: Option<Mlp>,
    pub motion_mlp: Option<Mlp>,
    /// the last trained-sign and drawn-shape probabilities of the first hand (Studio bars)
    pub sign_probs: Vec<(String, f32)>,
    pub motion_probs: Vec<(String, f32)>,
}

fn majority(v: &VecDeque<String>) -> (String, f32) {
    let mut c: HashMap<&str, usize> = HashMap::new();
    for s in v {
        *c.entry(s).or_default() += 1;
    }
    let (s, n) = c.into_iter().max_by_key(|e| e.1).unwrap_or(("none", 0));
    (s.to_string(), n as f32 / v.len().max(1) as f32)
}

impl Gestures {
    pub fn step(&mut self, t: f32, hands: &[Hand], fw: f32, fh: f32) -> (Vec<HandState>, Vec<Event>) {
        self.per.retain(|id, _| hands.iter().any(|h| h.id == *id));
        let (mut states, mut events) = (Vec::new(), Vec::new());
        for (n, h) in hands.iter().enumerate() {
            let ph = self.per.entry(h.id).or_default();
            // sign: the rules, unless a trained class is very sure
            let mut sign = rules(h).to_string();
            if let Some(m) = &self.sign_mlp {
                let p = m.predict(&keypoint_features(h));
                if n == 0 {
                    self.sign_probs = m.labels.iter().cloned().zip(p.iter().cloned()).collect();
                }
                let (i, pr) = p.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, p)| (i, *p)).unwrap();
                // built-in names in the training set only teach the MLP what isn't custom
                if pr >= CUSTOM_MIN && !SIGNS.contains(&m.labels[i].as_str()) {
                    sign = m.labels[i].clone();
                }
            }
            ph.signs.push_back(sign);
            if ph.signs.len() > 5 {
                ph.signs.pop_front();
            }
            let (sign, sign_p) = majority(&ph.signs);
            // pinch with hysteresis
            let r = pinch_ratio(h);
            ph.pinch = if ph.pinch { r < PINCH_OFF } else { r < PINCH_ON };
            let cursor = if ph.pinch {
                [(h.pts[4][0] + h.pts[8][0]) / 2.0, (h.pts[4][1] + h.pts[8][1]) / 2.0]
            } else {
                [h.pts[5][0], h.pts[5][1]]
            };
            // swipes and waves follow the palm centre (not while pinching: that's dragging)
            let pc = [0, 5, 9, 13, 17].iter().fold([0.0, 0.0], |a, &i| [a[0] + h.pts[i][0] / 5.0, a[1] + h.pts[i][1] / 5.0]);
            if ph.pinch {
                ph.motion.reset();
            } else if let Some(m) = ph.motion.push(t, pc[0], pc[1], h.palm_len()) {
                events.push(Event { hand: h.id, kind: m.name().into(), sign: sign.clone() });
            }
            // drawn shapes: index tip while pointing (Kazuhito00 feeds [0, 0] otherwise)
            ph.tips.push_back(if sign == "point" { [h.pts[8][0], h.pts[8][1]] } else { [0.0, 0.0] });
            if ph.tips.len() > HISTORY {
                ph.tips.pop_front();
            }
            if let (Some(m), Some(f)) = (&self.motion_mlp, point_history_features(&ph.tips, fw, fh)) {
                let p = m.predict(&f);
                if n == 0 {
                    self.motion_probs = m.labels.iter().cloned().zip(p.iter().cloned()).collect();
                }
                let i = p.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i).unwrap();
                ph.drawn.push_back(i);
                if ph.drawn.len() > HISTORY {
                    ph.drawn.pop_front();
                }
                let mut c = vec![0usize; m.labels.len()];
                ph.drawn.iter().for_each(|&i| c[i] += 1);
                let best = (0..c.len()).max_by_key(|&i| c[i]).unwrap();
                let label = m.labels[best].to_lowercase();
                let idle = matches!(label.as_str(), "stop" | "move" | "none");
                if c[best] * 4 >= ph.drawn.len() * 3 && !idle && ph.last_drawn != Some(best) && sign == "point" {
                    events.push(Event { hand: h.id, kind: label.replace(' ', "_"), sign: sign.clone() });
                    ph.last_drawn = Some(best);
                } else if idle {
                    ph.last_drawn = None;
                }
            }
            states.push(HandState {
                id: h.id,
                right: h.right > 0.5,
                sign,
                sign_p,
                pinch: ph.pinch,
                pinch_ratio: r,
                cursor: [cursor[0] / fw, cursor[1] / fh],
                palm_len: h.palm_len() / fw,
            });
        }
        (states, events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::tests::hand;

    #[test]
    fn pinch_has_hysteresis_and_sign_votes() {
        let mut g = Gestures::default();
        let mut h = hand([true; 5], 0.0);
        let (s, _) = g.step(0.0, &[h.clone()], 640.0, 480.0);
        assert_eq!(s[0].sign, "open");
        assert!(!s[0].pinch);
        // bring the thumb tip onto the index tip
        h.pts[4] = [h.pts[8][0] + 5.0, h.pts[8][1], 0.0];
        let (s, _) = g.step(0.03, &[h.clone()], 640.0, 480.0);
        assert!(s[0].pinch);
        // slightly apart (ratio between on and off): still pinching
        let pl = h.palm_len();
        h.pts[4] = [h.pts[8][0] + 0.4 * pl, h.pts[8][1], 0.0];
        let (s, _) = g.step(0.06, &[h], 640.0, 480.0);
        assert!(s[0].pinch);
    }

    #[test]
    fn lost_hands_are_forgotten() {
        let mut g = Gestures::default();
        g.step(0.0, &[hand([true; 5], 0.0)], 640.0, 480.0);
        g.step(0.03, &[], 640.0, 480.0);
        assert!(g.per.is_empty());
    }
}
