//! The three coats (assets/cat/README.md). Colours are 0xRRGGBB per sheet index 0-4.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Coat {
    White,
    Black,
    Orange,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Palette {
    pub rgb: [u32; 5],
}

impl Coat {
    pub const ALL: [Coat; 3] = [Coat::White, Coat::Black, Coat::Orange];

    pub fn palette(self) -> Palette {
        Palette {
            rgb: match self {
                Coat::White => [0, 0x2a2a33, 0xf4f1ea, 0x3a7d44, 0xe89aa6],
                Coat::Black => [0, 0xcfc8bd, 0x17161b, 0xf2c14e, 0xb56576],
                Coat::Orange => [0, 0x2a1608, 0xb5531c, 0x6fbf73, 0xf0a07a],
            },
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Coat::White => "white",
            Coat::Black => "black",
            Coat::Orange => "dark orange",
        }
    }
}

/// `a` towards `b` by `t` (0..=1), channel by channel: the cross-fade between coats.
pub fn lerp(a: &Palette, b: &Palette, t: f32) -> Palette {
    let t = t.clamp(0.0, 1.0);
    let mut rgb = [0u32; 5];
    for i in 0..5 {
        let mut c = 0u32;
        for sh in [16, 8, 0] {
            let (x, y) = (((a.rgb[i] >> sh) & 0xff) as f32, ((b.rgb[i] >> sh) & 0xff) as f32);
            c |= ((x + (y - x) * t).round() as u32) << sh;
        }
        rgb[i] = c;
    }
    Palette { rgb }
}

// --- choosing a coat for the background ---------------------------------------------------------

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

/// What's behind her: the median luminance, and the hue (degrees) / saturation (0-1) of the mean colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Backdrop {
    pub lum: f32,
    pub hue: f32,
    pub sat: f32,
}

/// Stats of a BGRA (0xAARRGGBB) sample; alpha is ignored (screen pixels).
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
    let n = px.len() as f32;
    let (r, g, b) = (r as f32 / n / 255.0, g as f32 / n / 255.0, b as f32 / n / 255.0);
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
    Backdrop { lum: med as f32 / 255.0, hue: (hue + 360.0) % 360.0, sat }
}

pub const SWITCH_RATIO: f32 = 1.25; // white <-> black only when the other is this much better
pub const ORANGE_IN: f32 = 4.5; // orange when neither white nor black reaches this contrast...
pub const ORANGE_OUT: f32 = 5.0; // ...and back to them only once one reaches this
pub const CONFIRM: u8 = 2; // samples in a row before a switch

/// The coat this backdrop asks for, given the current one (hysteresis built in).
pub fn wanted(bg: &Backdrop, current: Coat) -> Coat {
    let body = |c: Coat| contrast(luminance(c.palette().rgb[2]), bg.lum);
    let (w, b) = (body(Coat::White), body(Coat::Black));
    let best = w.max(b);
    // blue / teal / violet and not grey: where white and black both look weak, orange (its complement) pops
    let bluish = bg.sat >= 0.15 && (170.0..=290.0).contains(&bg.hue);
    let limit = if current == Coat::Orange { ORANGE_OUT } else { ORANGE_IN };
    if bluish && best < limit {
        return Coat::Orange;
    }
    match current {
        Coat::White if b > w * SWITCH_RATIO => Coat::Black,
        Coat::Black if w > b * SWITCH_RATIO => Coat::White,
        Coat::White | Coat::Black => current,
        Coat::Orange => if w >= b { Coat::White } else { Coat::Black },
    }
}

/// Switches only after `CONFIRM` samples in a row ask for the same new coat.
pub struct Picker {
    pub coat: Coat,
    pending: Option<(Coat, u8)>,
}

impl Picker {
    pub fn new(coat: Coat) -> Picker {
        Picker { coat, pending: None }
    }

    /// Feed one sample; returns the new coat when it changes.
    pub fn offer(&mut self, bg: &Backdrop) -> Option<Coat> {
        let w = wanted(bg, self.coat);
        if w == self.coat {
            self.pending = None;
            return None;
        }
        let n = match self.pending {
            Some((c, n)) if c == w => n + 1,
            _ => 1,
        };
        if n >= CONFIRM {
            self.coat = w;
            self.pending = None;
            Some(w)
        } else {
            self.pending = Some((w, n));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(rgb: u32) -> Backdrop {
        backdrop(&vec![0xff00_0000 | rgb; 64])
    }

    #[test]
    fn luminance_and_contrast_match_wcag() {
        assert!((luminance(0xffffff) - 1.0).abs() < 1e-4);
        assert!(luminance(0x000000).abs() < 1e-6);
        assert!((contrast(1.0, 0.0) - 21.0).abs() < 1e-3);
    }

    #[test]
    fn backdrop_median_ignores_a_few_bright_pixels() {
        let mut px = vec![0xff1d2836u32; 90];
        px.extend(vec![0xffffffffu32; 10]); // an icon
        let b = backdrop(&px);
        assert!(b.lum < 0.05, "{b:?}");
    }

    #[test]
    fn picks_the_coat_from_the_board() {
        // Figma board 06: dark wallpaper -> white, light window -> black, mid blue -> dark orange
        assert_eq!(wanted(&flat(0x1d2836), Coat::Black), Coat::White);
        assert_eq!(wanted(&flat(0xe9edf2), Coat::White), Coat::Black);
        assert_eq!(wanted(&flat(0x5d7fa8), Coat::White), Coat::Orange);
        // mid grey (no hue): stays white or black, never orange
        assert_ne!(wanted(&flat(0x7a7a7a), Coat::White), Coat::Orange);
    }

    #[test]
    fn hysteresis_and_confirmation() {
        let mut p = Picker::new(Coat::White);
        let light = flat(0xf0f0f0);
        assert_eq!(p.offer(&light), None); // first sample only arms it
        assert_eq!(p.offer(&light), Some(Coat::Black));
        // a single dark sample between light ones doesn't flip it back
        assert_eq!(p.offer(&flat(0x101010)), None);
        assert_eq!(p.offer(&light), None);
        assert_eq!(p.coat, Coat::Black);
        // near the white/black crossover nothing flips
        let mid = flat(0x767676);
        let mut q = Picker::new(Coat::White);
        for _ in 0..5 {
            assert_eq!(q.offer(&mid), None);
        }
    }

    #[test]
    fn lerp_ends_and_middle() {
        let (w, b) = (Coat::White.palette(), Coat::Black.palette());
        assert_eq!(lerp(&w, &b, 0.0), w);
        assert_eq!(lerp(&w, &b, 1.0), b);
        let m = lerp(&w, &b, 0.5);
        assert_eq!(m.rgb[2] >> 16, (0xf4 + 0x17 + 1) / 2);
    }
}
