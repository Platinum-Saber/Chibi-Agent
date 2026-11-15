//! What the cat does, as a pure state machine over a millisecond clock (no timers in here).
//! `update(now)` returns the frame to show and when to call again. Between clips nothing runs,
//! apart from a breath every 2.5 s.

pub const SLEEP_AFTER_MS: u64 = 5 * 60_000; // no cursor near this long: yawn, then sleep
pub const BREATHE_EVERY_MS: u64 = 2_500;
pub const IDLE_GAP_MS: (u64, u64) = (8_000, 20_000); // between idle clips

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Clip {
    Breathe,
    Blink,
    Tail,
    Ear,
    Yawn,
    Groom,
    Sleep,
    Wake,
}

impl Clip {
    /// Sheet row (assets/cat/README.md).
    pub fn row(self) -> usize {
        match self {
            Clip::Breathe => 0,
            Clip::Blink | Clip::Wake => 1,
            Clip::Tail => 2,
            Clip::Ear => 3,
            Clip::Yawn => 4,
            Clip::Groom => 5,
            Clip::Sleep => 6,
        }
    }

    /// (frame in the row, ms on screen)
    pub fn frames(self) -> &'static [(usize, u64)] {
        match self {
            Clip::Breathe => &[(1, 700)],
            Clip::Blink => &[(1, 130)],
            Clip::Wake => &[(1, 400)],
            Clip::Tail => &[(1, 140), (0, 110), (2, 160), (0, 110), (1, 140)],
            Clip::Ear => &[(1, 110), (0, 150), (1, 110)],
            Clip::Yawn => &[(0, 220), (1, 900), (0, 260)],
            Clip::Groom => &[(0, 320), (1, 200), (0, 200), (1, 200), (0, 200), (1, 200), (0, 320)],
            Clip::Sleep => &[(0, 1_600), (1, 1_600)],
        }
    }
}

/// Idle clips and their weights.
const IDLES: [(Clip, u32); 5] = [(Clip::Blink, 40), (Clip::Tail, 20), (Clip::Ear, 15), (Clip::Yawn, 10), (Clip::Groom, 15)];
pub const SIT: (usize, usize) = (0, 0);

pub struct Brain {
    asleep: bool,
    to_sleep: bool,                  // the current yawn ends in sleep
    clip: Option<(Clip, usize, u64)>, // clip, frame index, when that frame ends
    next_idle: u64,
    next_breathe: u64,
    last_near: u64,
    rng: u64,
}

impl Brain {
    pub fn new(now: u64, seed: u64) -> Brain {
        let mut b = Brain { asleep: false, to_sleep: false, clip: None, next_idle: 0, next_breathe: now + BREATHE_EVERY_MS, last_near: now, rng: seed | 1 };
        b.next_idle = now + b.gap();
        b
    }

    pub fn asleep(&self) -> bool {
        self.asleep
    }

    pub fn clip(&self) -> Option<Clip> {
        self.clip.map(|c| c.0)
    }

    fn rand(&mut self) -> u64 {
        // xorshift64
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    fn gap(&mut self) -> u64 {
        IDLE_GAP_MS.0 + self.rand() % (IDLE_GAP_MS.1 - IDLE_GAP_MS.0)
    }

    fn pick(&mut self) -> Clip {
        let total: u32 = IDLES.iter().map(|i| i.1).sum();
        let mut r = (self.rand() % total as u64) as u32;
        for (c, w) in IDLES {
            if r < w {
                return c;
            }
            r -= w;
        }
        Clip::Blink
    }

    fn start(&mut self, c: Clip, now: u64) {
        self.clip = Some((c, 0, now + c.frames()[0].1));
    }

    /// The cursor came near (or touched her): stay awake, and wake up if asleep.
    pub fn near(&mut self, now: u64) {
        self.last_near = now;
        if self.asleep || self.to_sleep {
            self.asleep = false;
            self.to_sleep = false;
            self.start(Clip::Wake, now);
            self.next_idle = now + self.gap();
            self.next_breathe = now + BREATHE_EVERY_MS;
        }
    }

    /// The frame to show now (sheet row, frame) and the time to call again.
    pub fn update(&mut self, now: u64) -> ((usize, usize), u64) {
        loop {
            if let Some((c, i, end)) = self.clip {
                if now < end {
                    return ((c.row(), c.frames()[i].0), end);
                }
                // a long stall (the PC slept): restart timing from now instead of racing through frames
                let base = if now - end > 1_000 { now } else { end };
                let fr = c.frames();
                if i + 1 < fr.len() {
                    self.clip = Some((c, i + 1, base + fr[i + 1].1));
                } else if c == Clip::Sleep && self.asleep {
                    self.clip = Some((c, 0, base + fr[0].1));
                } else {
                    self.clip = None;
                    if c == Clip::Yawn && self.to_sleep {
                        self.to_sleep = false;
                        self.asleep = true;
                        self.start(Clip::Sleep, now);
                    }
                }
                continue;
            }
            if self.asleep {
                self.start(Clip::Sleep, now);
                continue;
            }
            if now >= self.last_near + SLEEP_AFTER_MS {
                self.to_sleep = true;
                self.start(Clip::Yawn, now);
                continue;
            }
            if now >= self.next_idle {
                let c = self.pick();
                self.start(c, now);
                self.next_idle = now + self.gap();
                self.next_breathe = now + BREATHE_EVERY_MS;
                continue;
            }
            if now >= self.next_breathe {
                self.start(Clip::Breathe, now);
                self.next_breathe = now + BREATHE_EVERY_MS;
                continue;
            }
            let next = self.next_idle.min(self.next_breathe).min(self.last_near + SLEEP_AFTER_MS);
            return (SIT, next);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run the brain from `from` to `to` the way the window does (call at each deadline).
    fn run(b: &mut Brain, from: u64, to: u64, mut each: impl FnMut(u64, (usize, usize))) -> u64 {
        let mut t = from;
        let mut calls = 0;
        while t < to {
            let (f, next) = b.update(t);
            each(t, f);
            assert!(next > t, "deadline {next} not after {t}");
            t = next;
            calls += 1;
        }
        calls
    }

    #[test]
    fn idles_within_the_gap_and_breathes() {
        let mut b = Brain::new(0, 42);
        let mut clips: Vec<(u64, Clip)> = Vec::new();
        let mut t = 0;
        while t < 120_000 {
            let (_, next) = b.update(t);
            if let Some(c) = b.clip() {
                // a clip's first frame only (the same clip again later counts again)
                if clips.last().map(|x| x.1 != c || t - x.0 > 3_000).unwrap_or(true) {
                    clips.push((t, c));
                }
            }
            t = next;
        }
        let idles: Vec<_> = clips.iter().filter(|c| c.1 != Clip::Breathe).collect();
        assert!(idles.len() >= 5 && idles.len() <= 16, "{idles:?}");
        assert!(clips.iter().any(|c| c.1 == Clip::Breathe));
        assert!(!b.asleep());
    }

    #[test]
    fn few_wakeups_between_idles() {
        // a calm minute: breaths (2 calls each) plus idle clips; no busy loop
        let mut b = Brain::new(0, 7);
        let calls = run(&mut b, 0, 60_000, |_, _| {});
        assert!(calls < 120, "{calls} calls in a minute");
    }

    #[test]
    fn sleeps_after_five_minutes_and_wakes_on_near() {
        let mut b = Brain::new(0, 3);
        run(&mut b, 0, SLEEP_AFTER_MS + 5_000, |_, _| {});
        assert!(b.asleep());
        let (f, _) = b.update(SLEEP_AFTER_MS + 5_000);
        assert_eq!(f.0, Clip::Sleep.row());
        b.near(SLEEP_AFTER_MS + 6_000);
        assert!(!b.asleep());
        assert_eq!(b.clip(), Some(Clip::Wake));
        let (f, _) = b.update(SLEEP_AFTER_MS + 6_000);
        assert_eq!(f, (1, 1));
    }

    #[test]
    fn cursor_near_keeps_her_awake() {
        let mut b = Brain::new(0, 9);
        let mut t = 0;
        while t < 20 * 60_000 {
            b.near(t);
            let (_, next) = b.update(t);
            t = next.min(t + 60_000);
        }
        assert!(!b.asleep());
    }

    #[test]
    fn survives_a_long_stall() {
        let mut b = Brain::new(0, 5);
        run(&mut b, 0, SLEEP_AFTER_MS + 2_000, |_, _| {});
        let (_, next) = b.update(SLEEP_AFTER_MS + 8 * 3_600_000); // eight hours later
        assert!(next > SLEEP_AFTER_MS + 8 * 3_600_000);
        assert!(b.asleep());
    }

    #[test]
    fn every_frame_exists_in_the_sheet() {
        let s = crate::sheet::Sheet::decode(crate::sheet::EMBEDDED).unwrap();
        for coat in &s.coats {
            for c in [Clip::Breathe, Clip::Blink, Clip::Tail, Clip::Ear, Clip::Yawn, Clip::Groom, Clip::Sleep, Clip::Wake] {
                for (f, _) in c.frames() {
                    assert!(coat[c.row()].get(*f).is_some(), "{c:?} frame {f}");
                }
            }
        }
    }
}
