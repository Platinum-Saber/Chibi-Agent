//! Motion gestures from a hand's path: swipes and waves by rule (palm centre, in palm lengths so
//! distance to the camera doesn't matter), and drawn shapes (circles, or what Saber trains) by
//! Kazuhito00's point-history MLP over the index fingertip's last 16 positions.

use std::collections::VecDeque;

pub const HISTORY: usize = 16;

/// Kazuhito00's `pre_process_point_history`: relative to the oldest point, over frame size.
pub fn point_history_features(pts: &VecDeque<[f32; 2]>, w: f32, h: f32) -> Option<Vec<f32>> {
    if pts.len() < HISTORY {
        return None;
    }
    let o = pts[0];
    Some(pts.iter().flat_map(|p| [(p[0] - o[0]) / w, (p[1] - o[1]) / h]).collect())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Motion {
    SwipeLeft,
    SwipeRight,
    SwipeUp,
    SwipeDown,
    Wave,
}

impl Motion {
    pub fn name(self) -> &'static str {
        match self {
            Motion::SwipeLeft => "swipe_left",
            Motion::SwipeRight => "swipe_right",
            Motion::SwipeUp => "swipe_up",
            Motion::SwipeDown => "swipe_down",
            Motion::Wave => "wave",
        }
    }
}

/// Swipe: the palm travels `swipe_len` palm lengths within `swipe_window` s, mostly along one
/// axis. Wave: ≥ `wave_turns` direction changes of 0.35–2 palm lengths each within 1.6 s,
/// without drifting away. One gesture, then `cooldown` s of nothing.
pub struct MotionDetector {
    pub swipe_len: f32,
    pub swipe_window: f32,
    pub wave_turns: usize,
    pub cooldown: f32,
    path: VecDeque<(f32, f32, f32)>, // t, x/palm, y/palm
    quiet_until: f32,
}

impl Default for MotionDetector {
    fn default() -> Self {
        MotionDetector { swipe_len: 2.2, swipe_window: 0.4, wave_turns: 3, cooldown: 0.8, path: VecDeque::new(), quiet_until: 0.0 }
    }
}

impl MotionDetector {
    pub fn reset(&mut self) {
        self.path.clear();
    }

    /// The palm centre at time `t` (s), in frame px, and the palm length in px.
    pub fn push(&mut self, t: f32, x: f32, y: f32, palm: f32) -> Option<Motion> {
        self.path.push_back((t, x / palm, y / palm));
        while self.path.front().is_some_and(|p| t - p.0 > 1.6) {
            self.path.pop_front();
        }
        if t < self.quiet_until {
            return None;
        }
        let m = self.swipe(t).or_else(|| self.wave());
        if m.is_some() {
            self.quiet_until = t + self.cooldown;
            self.path.clear();
        }
        m
    }

    fn swipe(&self, t: f32) -> Option<Motion> {
        let &(_, x1, y1) = self.path.back()?;
        let &(_, x0, y0) = self.path.iter().find(|p| t - p.0 <= self.swipe_window)?;
        let (dx, dy) = (x1 - x0, y1 - y0);
        if dx.abs() >= self.swipe_len && dx.abs() > 2.0 * dy.abs() {
            return Some(if dx > 0.0 { Motion::SwipeRight } else { Motion::SwipeLeft });
        }
        if dy.abs() >= self.swipe_len && dy.abs() > 2.0 * dx.abs() {
            return Some(if dy > 0.0 { Motion::SwipeDown } else { Motion::SwipeUp });
        }
        None
    }

    fn wave(&self) -> Option<Motion> {
        // turning points of x, keeping only swings of 0.35..2 palm lengths
        let xs: Vec<f32> = self.path.iter().map(|p| p.1).collect();
        if xs.len() < 6 {
            return None;
        }
        let (mut turns, mut ext, mut dir) = (0usize, xs[0], 0.0f32);
        let mut extremes = vec![xs[0]];
        for &x in &xs[1..] {
            let d = x - ext;
            if dir == 0.0 {
                if d.abs() > 0.35 {
                    dir = d.signum();
                    ext = x;
                }
                continue;
            }
            if d * dir > 0.0 {
                ext = x; // still going the same way
            } else if d.abs() > 0.35 {
                if (ext - extremes.last().copied().unwrap_or(ext)).abs() <= 2.0 {
                    turns += 1;
                }
                extremes.push(ext);
                dir = -dir;
                ext = x;
            }
        }
        let drift = (xs[xs.len() - 1] - xs[0]).abs();
        (turns >= self.wave_turns && drift < 1.5).then_some(Motion::Wave)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(d: &mut MotionDetector, path: impl Iterator<Item = (f32, f32, f32)>) -> Vec<Motion> {
        path.filter_map(|(t, x, y)| d.push(t, x, y, 100.0)).collect()
    }

    #[test]
    fn fast_horizontal_move_is_a_swipe() {
        let mut d = MotionDetector::default();
        // 300 px (3 palms) in 0.3 s
        let got = run(&mut d, (0..10).map(|i| (i as f32 / 30.0, 300.0 - i as f32 * 33.0, 200.0)));
        assert_eq!(got, vec![Motion::SwipeLeft]);
    }

    #[test]
    fn slow_drift_is_nothing() {
        let mut d = MotionDetector::default();
        let got = run(&mut d, (0..90).map(|i| (i as f32 / 30.0, 100.0 + i as f32 * 3.0, 200.0)));
        assert!(got.is_empty(), "{got:?}");
    }

    #[test]
    fn side_to_side_is_a_wave_not_swipes() {
        let mut d = MotionDetector::default();
        // ±70 px at 2 Hz for 1.5 s
        let got = run(&mut d, (0..45).map(|i| {
            let t = i as f32 / 30.0;
            (t, 300.0 + 70.0 * (t * 2.0 * std::f32::consts::TAU).sin(), 200.0)
        }));
        assert_eq!(got, vec![Motion::Wave]);
    }

    #[test]
    fn history_features_shape() {
        let q: VecDeque<[f32; 2]> = (0..HISTORY).map(|i| [i as f32 * 2.0, 10.0]).collect();
        let f = point_history_features(&q, 640.0, 480.0).unwrap();
        assert_eq!(f.len(), 32);
        assert_eq!((f[0], f[2]), (0.0, 2.0 / 640.0));
    }
}
