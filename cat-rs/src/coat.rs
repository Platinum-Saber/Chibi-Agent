//! Which of the 12 cats stands out on what's behind her.
//!
//! Each coat is scored against the backdrop by the share of its pixels with at least 3:1 WCAG contrast,
//! their mean contrast, and a small bonus for opposite hues (an orange cat on blue). She keeps her coat
//! while it scores within `KEEP` of the best; otherwise, after `CONFIRM` samples in a row, a random coat
//! from those within `CHOOSE` of the best takes over, so a dark desktop can bring the white, pink or
//! siamese cat, not always the same one.

use crate::sheet::Frame;

pub const KEEP: f32 = 0.70;
pub const CHOOSE: f32 = 0.80;
pub const CONFIRM: u8 = 2;
pub const GOOD_CONTRAST: f32 = 3.0;

/// WCAG relative luminance of 0xRRGGBB.
pub fn luminance(rgb: u32) -> f32 {
    let ch = |sh: u32| {
        let c = ((rgb >> sh) & 0xff) as f32 / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
}

pub fn contrast(l1: f32, l2: f32) -> f32 {
    let (hi, lo) = if l1 > l2 { (l1, l2) } else { (l2, l1) };
    (hi + 0.05) / (lo + 0.05)
}

/// Hue in degrees and saturation (0-1) of 0xRRGGBB.
pub fn hue_sat(rgb: u32) -> (f32, f32) {
    let (r, g, b) = (((rgb >> 16) & 0xff) as f32 / 255.0, ((rgb >> 8) & 0xff) as f32 / 255.0, (rgb & 0xff) as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let sat = if max > 0.0 { d / max } else { 0.0 };
    let hue = if d == 0.0 {
        0.0
    } else if max == r {
        60.0 * (((g - b) / d) % 6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    ((hue + 360.0) % 360.0, sat)
}

/// What's behind her: the median luminance, and the hue / saturation of the mean colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Backdrop {
    pub lum: f32,
    pub hue: f32,
    pub sat: f32,
}

/// Stats of a screen sample (0x..RRGGBB; alpha ignored).
pub fn backdrop(px: &[u32]) -> Backdrop {
    if px.is_empty() {
        return Backdrop { lum: 0.0, hue: 0.0, sat: 0.0 };
    }
    let mut hist = [0u32; 256];
    let (mut r, mut g, mut b) = (0u64, 0u64, 0u64);
    for &p in px {
        let p = p & 0xff_ffff;
        hist[(luminance(p) * 255.0).round().min(255.0) as usize] += 1;
        r += ((p >> 16) & 0xff) as u64;
        g += ((p >> 8) & 0xff) as u64;
        b += (p & 0xff) as u64;
    }
    let half = px.len() as u32 / 2;
    let (mut acc, mut med) = (0u32, 0usize);
    for (i, &n) in hist.iter().enumerate() {
        acc += n;
        if acc > half {
            med = i;
            break;
        }
    }
    let n = px.len() as u64;
    let mean = ((r / n) << 16 | (g / n) << 8 | (b / n)) as u32;
    let (hue, sat) = hue_sat(mean);
    Backdrop { lum: med as f32 / 255.0, hue, sat }
}

/// A coat's opaque pixels (from its sitting frame): luminance, hue, saturation.
pub struct Look {
    px: Vec<(f32, f32, f32)>,
}

impl Look {
    pub fn of(frame: &Frame) -> Look {
        let px = frame
            .iter()
            .filter(|&&p| p >> 24 == 255)
            .map(|&p| {
                let rgb = p & 0xff_ffff;
                let (h, s) = hue_sat(rgb);
                (luminance(rgb), h, s)
            })
            .collect();
        Look { px }
    }

    /// How well this coat stands out on `bg` (0 to ~1.15).
    pub fn score(&self, bg: &Backdrop) -> f32 {
        if self.px.is_empty() {
            return 0.0;
        }
        let n = self.px.len() as f32;
        let (mut good, mut sum, mut opp, mut coloured) = (0f32, 0f32, 0f32, 0f32);
        for &(l, h, s) in &self.px {
            let c = contrast(l, bg.lum);
            if c >= GOOD_CONTRAST {
                good += 1.0;
            }
            sum += c.min(10.0);
            if s >= 0.2 {
                let d = (h - bg.hue).abs() % 360.0;
                opp += d.min(360.0 - d) / 180.0;
                coloured += 1.0;
            }
        }
        let hue_bonus = if bg.sat >= 0.15 && coloured > 0.0 { 0.15 * (opp / coloured) * (coloured / n) } else { 0.0 };
        0.6 * good / n + 0.4 * sum / (10.0 * n) + hue_bonus
    }
}

pub struct Picker {
    pub coat: usize,
    pending: u8,
    rng: u64,
}

impl Picker {
    pub fn new(coat: usize, seed: u64) -> Picker {
        Picker { coat, pending: 0, rng: seed | 1 }
    }

    fn rand(&mut self) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    /// Does the current coat fall short on these scores?
    pub fn unhappy(&self, scores: &[f32]) -> bool {
        let best = scores.iter().cloned().fold(0.0, f32::max);
        scores.get(self.coat).map(|&s| s < KEEP * best).unwrap_or(true)
    }

    /// A random coat among the near-best (for the first coat, and for switches).
    pub fn choose(&mut self, scores: &[f32]) -> usize {
        let best = scores.iter().cloned().fold(0.0, f32::max);
        let near: Vec<usize> = (0..scores.len()).filter(|&i| scores[i] >= CHOOSE * best).collect();
        near[(self.rand() % near.len() as u64) as usize]
    }

    /// Feed one sample's scores; returns the new coat when it changes.
    pub fn offer(&mut self, scores: &[f32]) -> Option<usize> {
        if !self.unhappy(scores) {
            self.pending = 0;
            return None;
        }
        self.pending += 1;
        if self.pending < CONFIRM {
            return None;
        }
        self.pending = 0;
        let c = self.choose(scores);
        self.coat = c;
        Some(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheet::{Sheet, COATS, EMBEDDED};

    fn flat(rgb: u32) -> Backdrop {
        backdrop(&vec![rgb; 64])
    }
    fn looks() -> Vec<Look> {
        let s = Sheet::decode(EMBEDDED).unwrap();
        s.coats.iter().map(|c| Look::of(&c[0][0])).collect()
    }
    fn scores(bg: &Backdrop) -> Vec<f32> {
        looks().iter().map(|l| l.score(bg)).collect()
    }
    fn near_best(bg: &Backdrop) -> Vec<&'static str> {
        let s = scores(bg);
        let best = s.iter().cloned().fold(0.0, f32::max);
        (0..s.len()).filter(|&i| s[i] >= CHOOSE * best).map(|i| COATS[i]).collect()
    }

    #[test]
    fn wcag() {
        assert!((luminance(0xffffff) - 1.0).abs() < 1e-4);
        assert!((contrast(1.0, 0.0) - 21.0).abs() < 1e-3);
    }

    #[test]
    fn backdrop_median_ignores_an_icon() {
        let mut px = vec![0x1d2836u32; 90];
        px.extend(vec![0xffffffu32; 10]);
        assert!(backdrop(&px).lum < 0.05);
    }

    #[test]
    fn dark_desktop_brings_light_cats() {
        let near = near_best(&flat(0x1d2836));
        assert!(near.contains(&"white"), "{near:?}");
        assert!(near.len() >= 2, "only {near:?}: no variety");
        for c in ["black", "tuxedo", "grey"] {
            assert!(!near.contains(&c), "{c} on a dark desktop: {near:?}");
        }
    }

    #[test]
    fn light_window_brings_dark_cats() {
        let near = near_best(&flat(0xeceff3));
        assert!(near.contains(&"black"), "{near:?}");
        for c in ["white", "pink", "siamese", "silver tabby"] {
            assert!(!near.contains(&c), "{c} on a light window: {near:?}");
        }
    }

    #[test]
    fn mid_blue_never_brings_a_low_contrast_cat() {
        let bg = flat(0x5d7fa8);
        let s = scores(&bg);
        let best = s.iter().cloned().fold(0.0, f32::max);
        let grey = COATS.iter().position(|&c| c == "grey").unwrap();
        assert!(s[grey] < CHOOSE * best, "grey on mid blue: {s:?}");
    }

    #[test]
    fn keeps_a_good_coat_and_confirms_switches() {
        let dark = scores(&flat(0x1d2836));
        let light = scores(&flat(0xeceff3));
        let white = COATS.iter().position(|&c| c == "white").unwrap();
        let mut p = Picker::new(white, 42);
        for _ in 0..5 {
            assert_eq!(p.offer(&dark), None);
        }
        assert_eq!(p.offer(&light), None); // arms
        let c = p.offer(&light).expect("switch on the second light sample");
        assert!(light[c] >= CHOOSE * light.iter().cloned().fold(0.0, f32::max));
        // one dark sample between light ones doesn't flip it back
        assert_eq!(p.offer(&dark), None);
        assert_eq!(p.offer(&light), None);
        assert_eq!(p.coat, c);
    }
}

#[cfg(test)]
mod print_scores {
    #[test]
    #[ignore]
    fn print() {
        use super::*;
        use crate::sheet::{Sheet, COATS, EMBEDDED};
        let s = Sheet::decode(EMBEDDED).unwrap();
        let looks: Vec<Look> = s.coats.iter().map(|c| Look::of(&c[0][0])).collect();
        for bg in [0x1d2836u32, 0x101010, 0x2b2b2b, 0xeceff3, 0x5d7fa8, 0x767676, 0x3a6e3a, 0xc04040] {
            let b = backdrop(&vec![bg; 16]);
            let sc: Vec<String> = looks.iter().zip(COATS).map(|(l, n)| format!("{n} {:.2}", l.score(&b))).collect();
            println!("{bg:06x}: {}", sc.join(", "));
        }
    }
}
