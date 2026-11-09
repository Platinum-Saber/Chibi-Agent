//! briefing.py: the briefing composer. It ranks what needs Saber's attention and words it in her
//! voice ("Notice. ... End of report."). Pure: no clock, network or model. Ported from the Rust
//! composer that matched Python on 2,000 random briefings (git ab1f46d, native/src/agent.rs).
//! Times are local wall-clock times, like Python's naive datetimes. Not like Python: the opener is
//! picked from the seed with a plain modulo, not Python's Mersenne Twister.

use std::collections::HashMap;
use std::sync::OnceLock;

use chrono::{Datelike, NaiveDateTime};
use regex::Regex;

pub const MAX_WORDS: usize = 50;
pub const SPOKEN_FACTS: usize = 4;
pub const DEADLINE_WINDOW_H: i64 = 72;
const OPENERS: [&str; 2] = ["Notice.", "Report."];
pub const CLOSER: &str = "End of report.";
pub const ALL_QUIET: &str = "There are no pending matters, Saber.";
const NUMBERS: [&str; 9] = ["Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten"];

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("valid regex"))
}
static CODE: OnceLock<Regex> = OnceLock::new();
static DEADLINE: OnceLock<Regex> = OnceLock::new();
static PREFIX: OnceLock<Regex> = OnceLock::new();
static SPACES: OnceLock<Regex> = OnceLock::new();

fn deadline_re() -> &'static Regex {
    re(&DEADLINE, r"(?i)\b(exam|quiz|deadline|due|submission|viva|presentation)\b")
}

pub struct Event { pub key: String, pub title: String, pub start: NaiveDateTime, pub all_day: bool }
pub struct Mail { pub key: String, pub sender: String, pub subject: String, pub label: String, pub at: NaiveDateTime }
pub struct Notice { pub key: String, pub app: String, pub title: String, pub label: String, pub at: NaiveDateTime }
pub struct Reminder { pub key: String, pub text: String, pub due: NaiveDateTime }

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub key: String,
    pub kind: &'static str, // deadline | mail | notice | event | reminder
    pub title: String,      // for the HUD
    pub urgency: u8,        // NOW 0, TODAY 1, SOON 2, LATER 3
    pub at: Option<NaiveDateTime>,
    pub speech: String,
}

pub struct Briefing {
    pub items: Vec<Item>,
    pub sentences: Vec<String>, // marker first: it plays from a clip
    pub mail_keys: Vec<String>,
    pub notice_keys: Vec<String>,
}

fn strip_set(s: &str) -> &str {
    s.trim_matches(|c| c == ' ' || c == '-' || c == ':' || c == '–')
}

/// 'EXAM: EN4554 Deep Learning for Vision' -> 'EXAM: Deep Learning for Vision'.
pub fn strip_codes(s: &str) -> String {
    let a = re(&CODE, r"\b[A-Z]{2,4} ?\d{4}[A-Z]?\b\s*[-:–]?\s*").replace_all(s, "");
    let b = re(&SPACES, r"\s{2,}").replace_all(&a, " ");
    strip_set(&b).to_string()
}

/// Names only: an address that slipped through becomes its domain's name.
pub fn speak_name(sender: &str) -> String {
    if !sender.contains('@') {
        let t = sender.trim();
        return if t.is_empty() { "someone".into() } else { t.into() };
    }
    let last = sender.rsplit('<').next().unwrap_or("");
    let name = last.splitn(2, '@').nth(1).unwrap_or("").split('.').next().unwrap_or("");
    if name.is_empty() { "someone".into() } else { name.into() }
}

pub fn clock(t: &NaiveDateTime) -> String {
    t.format("%I:%M %p").to_string().trim_start_matches('0').replace(":00", "")
}

pub fn when(t: &NaiveDateTime, now: &NaiveDateTime) -> String {
    match (t.date() - now.date()).num_days() {
        0 => format!("today at {}", clock(t)),
        1 => format!("tomorrow at {}", clock(t)),
        2..=6 => format!("on {} at {}", t.format("%A"), clock(t)),
        _ => format!("on {} {}", t.day(), t.format("%B")),
    }
}

fn in_hours(delta: chrono::TimeDelta) -> String {
    let hours = (delta.num_microseconds().unwrap_or(0) as f64 / 3.6e9).round_ties_even() as i64;
    match hours {
        h if h < 1 => "within the hour".into(),
        1 => "in one hour".into(),
        h => format!("in {h} hours"),
    }
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn words(s: &str) -> usize {
    s.split_whitespace().count()
}

fn hours(h: i64) -> chrono::TimeDelta {
    chrono::TimeDelta::hours(h)
}

fn deadline(e: &Event, now: &NaiveDateTime) -> Option<Item> {
    let left = e.start - *now;
    if left <= chrono::TimeDelta::zero() || left > hours(DEADLINE_WINDOW_H) {
        return None;
    }
    let kind = deadline_re().captures(&e.title)?.get(1)?.as_str().to_lowercase();
    let unprefixed = re(&PREFIX, r"(?i)^\s*(exam|quiz|deadline|due|submission|viva|presentation)\s*[:\-–]\s*").replace(&e.title, "");
    let name0 = strip_codes(&unprefixed);
    let kind_re = Regex::new(&format!(r"(?i)\b{}\b", regex::escape(&kind))).expect("valid");
    let stripped = kind_re.replace_all(&name0, "");
    let name = match strip_set(&stripped) { "" => name0.clone(), s => s.to_string() };
    let due = if left < hours(6) { in_hours(left) } else { when(&e.start, now) };
    let speech = if ["deadline", "due", "submission"].contains(&kind.as_str()) {
        format!("{name} is due {due}")
    } else {
        format!("your {name} {kind} is {due}")
    };
    let urgency = if left < hours(24) { 0 } else { 2 };
    Some(Item { key: e.key.clone(), kind: "deadline", title: format!("{} · {}", strip_codes(&e.title), when(&e.start, now)),
                urgency, at: Some(e.start), speech })
}

fn event(e: &Event, now: &NaiveDateTime) -> Option<Item> {
    let days = (e.start.date() - now.date()).num_days();
    let title = strip_codes(&e.title);
    let item = |t: String, u: u8, s: String| Some(Item { key: e.key.clone(), kind: "event", title: t, urgency: u, at: Some(e.start), speech: s });
    if e.all_day {
        return match days {
            0 => item(format!("{title} · all day"), 2, format!("{title} is today")),
            1 => item(format!("{title} · tomorrow"), 3, format!("{title} is tomorrow")),
            _ => None,
        };
    }
    if e.start < *now || days > 1 {
        return None;
    }
    let urgency = if e.start - *now <= hours(2) { 1 } else if days == 0 { 2 } else { 3 };
    let c = clock(&e.start);
    let speech = if days == 0 { format!("{title} begins at {c}") } else { format!("{title} is tomorrow at {c}") };
    item(format!("{title} · {c}"), urgency, speech)
}

fn mail(m: &Mail) -> Option<Item> {
    let sender = speak_name(&m.sender);
    let subject = match strip_codes(&m.subject) { s if s.is_empty() => "no subject".to_string(), s => s };
    let (urgency, speech) = match m.label.as_str() {
        "urgent" => (1, format!("urgent mail from {sender}: {subject}")),
        "reply" => (1, format!("{sender} awaits your reply regarding {subject}")),
        "bill" => (2, format!("a bill from {sender}: {subject}")),
        _ => return None, // info and promo never surface
    };
    Some(Item { key: m.key.clone(), kind: "mail", title: format!("{sender}: {subject}"), urgency, at: Some(m.at), speech })
}

fn notice(n: &Notice) -> Option<Item> {
    let app = speak_name(&n.app);
    let title = strip_codes(&n.title);
    let speech = match n.label.as_str() {
        "urgent" if title.is_empty() => format!("an urgent notice from {app}"),
        "urgent" => format!("urgent notice from {app}: {title}"),
        "reply" if title.is_empty() => format!("a message on {app} awaits your reply"),
        "reply" => format!("{title} awaits your reply on {app}"),
        _ => return None, // toasts only surface when they need Saber
    };
    let hud = if title.is_empty() { app.clone() } else { format!("{app}: {title}") };
    Some(Item { key: n.key.clone(), kind: "notice", title: hud, urgency: 1, at: Some(n.at), speech })
}

fn reminder(r: &Reminder, now: &NaiveDateTime) -> Option<Item> {
    if r.due.date() != now.date() || r.due < *now {
        return None;
    }
    let c = clock(&r.due);
    Some(Item { key: r.key.clone(), kind: "reminder", title: format!("{} · {c}", r.text), urgency: 1, at: Some(r.due),
                speech: format!("a reminder at {c}: {}", r.text) })
}

pub fn compose(now: NaiveDateTime, events: &[Event], mails: &[Mail], reminders: &[Reminder], seed: i64,
               notices: &[Notice]) -> Briefing {
    let mut items: Vec<Item> = Vec::new();
    for e in events { // an exam or due date is a deadline (72 h window), never also an event
        let it = if deadline_re().is_match(&e.title) { deadline(e, &now) } else { event(e, &now) };
        items.extend(it);
    }
    items.extend(mails.iter().filter_map(mail));
    let mut order: Vec<&Notice> = notices.iter().collect();
    order.sort_by_key(|n| n.at); // a chat sends a toast per message: one line per sender, the newest wins
    let (mut notice_keys, mut by_title, mut slot) = (Vec::new(), Vec::<Item>::new(), HashMap::<(String, String), usize>::new());
    for n in order {
        if let Some(it) = notice(n) {
            notice_keys.push(n.key.clone());
            let k = (n.app.clone(), it.title.clone());
            match slot.get(&k) {
                Some(&j) => by_title[j] = it,
                None => { slot.insert(k, by_title.len()); by_title.push(it); }
            }
        }
    }
    items.extend(by_title);
    items.extend(reminders.iter().filter_map(|r| reminder(r, &now)));
    items.sort_by_key(|i| (i.urgency, i.at.unwrap_or(NaiveDateTime::MAX)));
    let mail_keys = items.iter().filter(|i| i.kind == "mail").map(|i| i.key.clone()).collect();
    if items.is_empty() {
        return Briefing { items, sentences: vec!["Report.".into(), ALL_QUIET.into()], mail_keys, notice_keys };
    }
    let opener = OPENERS[seed.rem_euclid(OPENERS.len() as i64) as usize].to_string();
    let n = items.len();
    let count = match n {
        1 => "One matter requires your attention, Saber.".to_string(),
        n if n - 2 < NUMBERS.len() => format!("{} matters require your attention, Saber.", NUMBERS[n - 2]),
        n => format!("{n} matters require your attention, Saber."),
    };
    let mut total = words(&opener) + words(&count) + words(CLOSER);
    let mut sentences = vec![opener, count];
    for it in items.iter().take(SPOKEN_FACTS) {
        let fact = cap(&it.speech) + ".";
        if total + words(&fact) > MAX_WORDS {
            break;
        }
        total += words(&fact);
        sentences.push(fact);
    }
    sentences.push(CLOSER.into());
    Briefing { items, sentences, mail_keys, notice_keys }
}

/// Unasked, so short: the alarm word, then the pressing mails.
pub fn urgent_sentences(mails: &[Mail]) -> Vec<String> {
    let mut sentences = vec!["Warning.".to_string()];
    let mut total = 1;
    for m in mails.iter().take(SPOKEN_FACTS) {
        let Some(it) = mail(m) else { continue };
        let fact = cap(&it.speech) + ".";
        if total + words(&fact) > MAX_WORDS {
            break;
        }
        total += words(&fact);
        sentences.push(fact);
    }
    if sentences.len() > 1 { sentences } else { Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDate, TimeDelta};

    // agent/tests/test_briefing.py
    fn now() -> NaiveDateTime { NaiveDate::from_ymd_opt(2026, 10, 31).unwrap().and_hms_opt(8, 0, 0).unwrap() } // Saturday
    fn h(n: i64) -> TimeDelta { TimeDelta::hours(n) }
    fn ev(key: &str, title: &str, start: NaiveDateTime, all_day: bool) -> Event {
        Event { key: key.into(), title: title.into(), start, all_day }
    }
    fn ml(key: &str, sender: &str, subject: &str, label: &str, at: NaiveDateTime) -> Mail {
        Mail { key: key.into(), sender: sender.into(), subject: subject.into(), label: label.into(), at }
    }
    fn keys(b: &Briefing) -> Vec<String> { b.items.iter().map(|i| i.key.clone()).collect() }
    fn text(b: &Briefing) -> String { b.sentences.join(" ") }

    #[test]
    fn all_quiet() {
        let b = compose(now(), &[], &[], &[], 0, &[]);
        assert_eq!(b.sentences, vec!["Report.", ALL_QUIET]);
        assert!(b.items.is_empty());
    }

    #[test]
    fn exam_reads_without_module_code() {
        let at = NaiveDate::from_ymd_opt(2026, 11, 2).unwrap().and_hms_opt(9, 0, 0).unwrap();
        let b = compose(now(), &[ev("e", "EXAM: EN4554 Deep Learning for Vision", at, false)], &[], &[], 0, &[]);
        assert!(b.sentences.contains(&"Your Deep Learning for Vision exam is on Monday at 9 AM.".to_string()), "{:?}", b.sentences);
        assert!(!text(&b).contains("EN4554") && b.items[0].urgency == 2);
        assert!(OPENERS.contains(&b.sentences[0].as_str()) && b.sentences.last().unwrap() == CLOSER);
        assert_eq!(b.sentences[1], "One matter requires your attention, Saber.");
    }

    #[test]
    fn deadline_window_and_urgency() {
        let b = compose(now(), &[ev("far", "EXAM: CS4363 Hardware Description Languages", now() + h(80), false),
                                 ev("near", "Lab report due", now() + h(3), false), ev("past", "Quiz 2", now() - h(1), false)],
                        &[], &[], 0, &[]);
        assert_eq!(keys(&b), vec!["near"]);
        assert!(b.items[0].urgency == 0 && b.sentences.contains(&"Lab report is due in 3 hours.".to_string()));
    }

    #[test]
    fn events_today_and_tomorrow() {
        let midnight = now().date().and_hms_opt(0, 0, 0).unwrap();
        let b = compose(now(), &[ev("c", "Dentist", now() + h(26), false), ev("b", "Gym", now() + h(9), false),
                                 ev("d", "Breakfast", now() - h(1), false), ev("a", "Project meeting", now() + h(1), false),
                                 ev("e", "Poya day", midnight, true)], &[], &[], 0, &[]);
        assert_eq!(keys(&b), vec!["a", "e", "b", "c"]);
        assert!(b.sentences.contains(&"Project meeting begins at 9 AM.".to_string()) && b.sentences.contains(&"Poya day is today.".to_string()));
    }

    #[test]
    fn mail_labels_and_names() {
        let n = now();
        let b = compose(n, &[], &[ml("m1", "Dr Perera", "EN4554 exam hall changed", "urgent", n - h(1)),
                                  ml("m2", "Registrar", "Fees", "bill", n - h(2)), ml("m3", "GitHub", "CI failed", "info", n),
                                  ml("m4", "no-reply@daraz.lk", "Sale", "promo", n), ml("m5", "Nimal <nimal@gmail.com>", "Group project", "reply", n)],
                        &[], 0, &[]);
        let mut k = keys(&b);
        k.sort();
        assert_eq!(k, vec!["m1", "m2", "m5"]);
        assert!(b.sentences.contains(&"Urgent mail from Dr Perera: exam hall changed.".to_string()));
        assert!(!text(&b).contains('@'));
    }

    #[test]
    fn reminders_today_only() {
        let r = [Reminder { key: "r1".into(), text: "call the bank".into(), due: now() + h(4) },
                 Reminder { key: "r2".into(), text: "tomorrow thing".into(), due: now() + h(30) }];
        let b = compose(now(), &[], &[], &r, 0, &[]);
        assert_eq!(keys(&b), vec!["r1"]);
        assert!(b.sentences.contains(&"A reminder at 12 PM: call the bank.".to_string()));
    }

    #[test]
    fn word_and_fact_limits() {
        let mails: Vec<Mail> = (0..8).map(|i| ml(&format!("m{i}"), &format!("Sender {i}"), "a fairly long subject line about something important", "urgent", now())).collect();
        let b = compose(now(), &[], &mails, &[], 0, &[]);
        assert_eq!(b.items.len(), 8);
        assert_eq!(b.sentences[1], "Eight matters require your attention, Saber.");
        let facts = b.sentences.len() - 3;
        assert!((1..=4).contains(&facts) && text(&b).split_whitespace().count() <= MAX_WORDS);
    }

    #[test]
    fn urgent_sentences_like_python() {
        let m = [ml("m1", "Dr Perera", "EN4554 exam hall changed", "urgent", now())];
        assert_eq!(urgent_sentences(&m), vec!["Warning.", "Urgent mail from Dr Perera: exam hall changed."]);
        assert!(urgent_sentences(&[ml("x", "a", "b", "info", now())]).is_empty());
    }

    #[test]
    fn helpers() {
        assert_eq!(strip_codes("CS4363 - Hardware Description Languages"), "Hardware Description Languages");
        assert_eq!(when(&NaiveDate::from_ymd_opt(2026, 11, 20).unwrap().and_hms_opt(9, 0, 0).unwrap(), &now()), "on 20 November");
        assert_eq!(when(&(now() + h(26)), &now()), "tomorrow at 10 AM");
    }

    #[test]
    fn seed_picks_the_opener() {
        let e = [ev("q", "Quiz 3", now() + h(5), false)];
        let openers: std::collections::HashSet<String> = (0..10).map(|s| compose(now(), &e, &[], &[], s, &[]).sentences[0].clone()).collect();
        assert_eq!(openers.len(), 2);
    }

    #[test]
    fn a_chat_is_one_line_per_sender() {
        let n = now();
        let nt = |k: &str, t: &str, at| Notice { key: k.into(), app: "WhatsApp".into(), title: t.into(), label: "reply".into(), at };
        let b = compose(n, &[], &[], &[], 0, &[nt("1", "Nimal", n - h(2)), nt("2", "Nimal", n - h(1)), nt("3", "Kasun", n)]);
        assert_eq!(b.items.len(), 2);
        assert_eq!(b.notice_keys.len(), 3);
        assert!(b.sentences.contains(&"Nimal awaits your reply on WhatsApp.".to_string()));
    }
}
