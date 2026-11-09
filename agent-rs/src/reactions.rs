//! agent/chibi_agent/reactions.py: her short voice reactions. The overlay reports a body event
//! (`react`); this decides whether she says something and which line. The line plays from the
//! voice process's clip cache (`only_cached`): a reaction never synthesises.
//! The lines are shared/chibi_shared/reactions.py's (a test checks they match).

use std::collections::HashMap;
use std::time::Instant;

use rand::seq::SliceRandom;
use rand::Rng;

const GLOBAL_COOLDOWN_S: f64 = 1.5;
const EVENT_COOLDOWN_S: f64 = 4.0;
const IDLE_CHANCE: f64 = 0.25;
const IDLE_COOLDOWN_S: f64 = 30.0;
/// utt_id prefix: the orchestrator ignores these speak_states
pub const PREFIX: &str = "react-";

pub const REACTIONS: &[(&str, &[&str])] = &[
    ("poke", &["Hm?", "Yes, Saber? What is it?", "Is something needed?"]),
    ("pout", &["Saber, please stop.", "That is enough poking."]),
    ("cry", &["That was uncalled for.", "Please be gentle, Saber."]),
    ("giggle", &["Hee hee.", "He he, that tickles."]),
    ("held", &["Oh.", "Where are we going?"]),
    ("drop", &["Ah."]),
    ("soft_landing", &["Landed."]),
    ("dizzy", &["Everything is spinning.", "Recalibrating balance."]),
    ("hard_landing", &["Ow.", "That was unnecessary."]),
    ("sleep", &["Entering standby.", "Resting for a moment."]),
    ("wake", &["I'm awake.", "Resuming."]),
    ("stretch", &["Mmh. Stretching."]),
    ("wave", &["Hello, Saber."]),
    ("cheer", &["Wonderful."]),
    ("dance", &["Let's dance."]),
    ("sit", &["I will sit for a while."]),
    ("look_around", &["Let me see."]),
    ("think", &["Let me think."]),
];

/// Events her idle life also starts by itself: unless Saber picked them, they speak only sometimes.
const IDLE_EVENTS: &[&str] = &["stretch", "wave", "sit", "look_around", "sleep", "dance"];

pub struct Reactor {
    start: Instant,
    last: f64,
    last_event: HashMap<String, f64>,
    last_idle: f64,
    last_line: HashMap<String, &'static str>,
}

impl Default for Reactor {
    fn default() -> Self {
        Reactor { start: Instant::now(), last: -1e9, last_event: HashMap::new(), last_idle: -1e9, last_line: HashMap::new() }
    }
}

impl Reactor {
    /// The line to say now, or None to stay quiet. `quiet`: muted or busy (Saber talking to
    /// her, her answering, a confirm open).
    pub fn line_for(&mut self, event: &str, picked: bool, quiet: bool, rng: &mut impl Rng) -> Option<&'static str> {
        let now = self.start.elapsed().as_secs_f64();
        self.line_at(event, picked, quiet, now, rng)
    }

    fn line_at(&mut self, event: &str, picked: bool, quiet: bool, now: f64, rng: &mut impl Rng) -> Option<&'static str> {
        let lines = REACTIONS.iter().find(|(e, _)| *e == event)?.1;
        if quiet {
            return None;
        }
        if now - self.last < GLOBAL_COOLDOWN_S || now - self.last_event.get(event).copied().unwrap_or(-1e9) < EVENT_COOLDOWN_S {
            return None;
        }
        if IDLE_EVENTS.contains(&event) && !picked {
            if now - self.last_idle < IDLE_COOLDOWN_S || rng.gen::<f64>() >= IDLE_CHANCE {
                return None;
            }
            self.last_idle = now;
        }
        let prev = self.last_line.get(event).copied();
        let fresh: Vec<&'static str> = lines.iter().copied().filter(|l| Some(*l) != prev).collect();
        let line = *if fresh.is_empty() { lines.choose(rng) } else { fresh.choose(rng) }?;
        self.last = now;
        self.last_event.insert(event.to_string(), now);
        self.last_line.insert(event.to_string(), line);
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_match_the_shared_python_list() {
        let py = include_str!("../../shared/chibi_shared/reactions.py");
        for (event, lines) in REACTIONS {
            assert!(py.contains(&format!("\"{event}\": [")), "{event}");
            for l in *lines {
                assert!(py.contains(&format!("\"{l}\"")), "{l}");
            }
        }
        assert_eq!(py.matches("\": [").count(), REACTIONS.len());
    }

    #[test]
    fn cooldowns_and_quiet() {
        let mut r = Reactor::default();
        let mut rng = rand::thread_rng();
        assert!(r.line_at("poke", false, true, 10.0, &mut rng).is_none()); // muted or busy
        let first = r.line_at("poke", false, false, 10.0, &mut rng).unwrap();
        assert!(r.line_at("held", false, false, 11.0, &mut rng).is_none()); // global 1.5 s
        assert!(r.line_at("poke", false, false, 13.0, &mut rng).is_none()); // per event 4 s
        let second = r.line_at("poke", false, false, 15.0, &mut rng).unwrap();
        assert_ne!(first, second); // never the same line twice in a row
        assert_eq!(r.line_at("drop", false, false, 17.0, &mut rng), Some("Ah."));
        assert!(r.line_at("unknown", true, false, 30.0, &mut rng).is_none());
        assert_eq!(r.line_at("wave", true, false, 40.0, &mut rng), Some("Hello, Saber.")); // picked: always
    }
}
