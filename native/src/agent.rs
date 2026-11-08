//! Agent logic in Rust (branch rust/everything, 2026-11-08): mail label rules, the briefing
//! composer and reminder-time parsing. Each mirrors a Python function exactly; the Python
//! wrappers fall back to their own code without this module.

use std::collections::HashMap;
use std::sync::OnceLock;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Weekday};
use pyo3::prelude::*;
use regex::Regex;

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("valid regex"))
}

// ---------------------------------------------------------------------------------------------
// mail_labels.py
static PROMO_SENDER: OnceLock<Regex> = OnceLock::new();
static INFO_SENDER: OnceLock<Regex> = OnceLock::new();
static URGENT: OnceLock<Regex> = OnceLock::new();
static STUDENT: OnceLock<Regex> = OnceLock::new();
static SOON: OnceLock<Regex> = OnceLock::new();
static REPLY: OnceLock<Regex> = OnceLock::new();
static BILL: OnceLock<Regex> = OnceLock::new();
static PROMO: OnceLock<Regex> = OnceLock::new();

/// mail_labels.rules_before
#[pyfunction]
pub fn rules_before(sender_addr: &str) -> Option<&'static str> {
    let addr = sender_addr.trim();
    if re(&PROMO_SENDER, r"(?i)^(newsletters?|promo|promotions|marketing|deals|offers|digest)[^@]*@").is_match(addr) {
        return Some("promo");
    }
    if re(&INFO_SENDER, r"(?i)@(github\.com|gitlab\.com|accounts\.google\.com)$|^(security|notifications?)@|^[^@]*(noreply|no-reply|donotreply)[^@]*@")
        .is_match(addr)
    {
        return Some("info");
    }
    None
}

/// mail_labels.rules_fallback(MailIn) on (sender_addr, subject, snippet)
#[pyfunction]
pub fn rules_fallback(sender_addr: &str, subject: &str, snippet: &str) -> (&'static str, &'static str) {
    if let Some(label) = rules_before(sender_addr) {
        return (label, "sender rule");
    }
    let text = format!("{subject} {snippet}");
    if re(&REPLY, r"(?i)\b(please (reply|confirm|respond|let (me|us) know)|reply with|rsvp)\b").is_match(&text) {
        return ("reply", "asks for an answer");
    }
    let urgent = re(&URGENT, r"(?i)\b(urgent|deadline|due (today|tomorrow|tonight)|closes? (today|tonight)|last chance to register)\b");
    let student = re(&STUDENT, r"(?i)\b(exam|quiz|submission|hall|rescheduled|cancelled)\b");
    let soon = re(&SOON, r"(?i)\b(today|tomorrow|tonight)\b");
    if urgent.is_match(&text) || (student.is_match(&text) && soon.is_match(&text)) {
        return ("urgent", "needs action soon");
    }
    if re(&BILL, r"(?i)\b(amount due|bill|invoice|payment due)\b").is_match(&text) {
        return ("bill", "money is due");
    }
    if re(&PROMO, r"(?i)\b(\d+% off|sale|discount|coupon|promo code|unsubscribe)\b").is_match(&text) {
        return ("promo", "advertising");
    }
    ("info", "no action found")
}

// ---------------------------------------------------------------------------------------------
// briefing.py. A time is (wall clock as naive microseconds since 1970, UTC offset in seconds): the
// wall clock gives dates and wording, wall - offset the instant for comparisons.
const MAX_WORDS: usize = 50;
const SPOKEN_FACTS: usize = 4;
const CLOSER: &str = "End of report.";
const ALL_QUIET: &str = "There are no pending matters, Saber.";
const NUMBERS: [&str; 9] = ["Two", "Three", "Four", "Five", "Six", "Seven", "Eight", "Nine", "Ten"];
static CODE: OnceLock<Regex> = OnceLock::new();
static DEADLINE: OnceLock<Regex> = OnceLock::new();
static PREFIX: OnceLock<Regex> = OnceLock::new();
static SPACES: OnceLock<Regex> = OnceLock::new();

#[derive(Clone, Copy)]
struct T {
    wall: NaiveDateTime,
    instant: i64, // microseconds
}

impl T {
    fn new(us: i64, offset_s: i64) -> T {
        let wall = chrono::DateTime::from_timestamp_micros(us).expect("time in range").naive_utc();
        T { wall, instant: us - offset_s * 1_000_000 }
    }
    fn date(&self) -> NaiveDate {
        self.wall.date()
    }
}

fn strip_set(s: &str) -> &str {
    s.trim_matches(|c| c == ' ' || c == '-' || c == ':' || c == '–')
}

fn strip_codes(s: &str) -> String {
    let a = re(&CODE, r"\b[A-Z]{2,4} ?\d{4}[A-Z]?\b\s*[-:–]?\s*").replace_all(s, "");
    let b = re(&SPACES, r"\s{2,}").replace_all(&a, " ");
    strip_set(&b).to_string()
}

fn speak_name(sender: &str) -> String {
    if !sender.contains('@') {
        let t = sender.trim();
        return if t.is_empty() { "someone".into() } else { t.into() };
    }
    let last = sender.rsplit('<').next().unwrap_or("");
    let dom = last.splitn(2, '@').nth(1).unwrap_or("");
    let name = dom.split('.').next().unwrap_or("");
    if name.is_empty() { "someone".into() } else { name.into() }
}

fn clock(t: &NaiveDateTime) -> String {
    let s = t.format("%I:%M %p").to_string();
    s.trim_start_matches('0').replace(":00", "")
}

fn days_between(a: NaiveDate, b: NaiveDate) -> i64 {
    (a - b).num_days()
}

fn when(t: &T, now: &T) -> String {
    let days = days_between(t.date(), now.date());
    match days {
        0 => format!("today at {}", clock(&t.wall)),
        1 => format!("tomorrow at {}", clock(&t.wall)),
        2..=6 => format!("on {} at {}", t.wall.format("%A"), clock(&t.wall)),
        _ => format!("on {} {}", t.wall.day(), t.wall.format("%B")),
    }
}

fn in_hours(delta_us: i64) -> String {
    let hours = (delta_us as f64 / 1e6 / 3600.0).round_ties_even() as i64;
    if hours < 1 {
        "within the hour".into()
    } else if hours == 1 {
        "in one hour".into()
    } else {
        format!("in {hours} hours")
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

const H: i64 = 3_600_000_000;

/// (kind, title, urgency, source, index, speech); source: 'e' event, 'm' mail, 'n' notice, 'r' reminder
type Item = (String, String, String, u8, char, usize, String);

fn deadline(key: &str, title: &str, start: &T, now: &T, idx: usize) -> Option<Item> {
    let left = start.instant - now.instant;
    if left <= 0 || left > 72 * H {
        return None;
    }
    let kind = re(&DEADLINE, r"(?i)\b(exam|quiz|deadline|due|submission|viva|presentation)\b")
        .captures(title)?.get(1)?.as_str().to_lowercase();
    let unprefixed = re(&PREFIX, r"(?i)^\s*(exam|quiz|deadline|due|submission|viva|presentation)\s*[:\-–]\s*").replace(title, "");
    let name0 = strip_codes(&unprefixed);
    let kind_re = Regex::new(&format!(r"(?i)\b{}\b", regex::escape(&kind))).expect("valid");
    let stripped = kind_re.replace_all(&name0, "");
    let name = { let s = strip_set(&stripped); if s.is_empty() { name0.clone() } else { s.to_string() } };
    let due = if left < 6 * H { in_hours(left) } else { when(start, now) };
    let speech = if ["deadline", "due", "submission"].contains(&kind.as_str()) {
        format!("{name} is due {due}")
    } else {
        format!("your {name} {kind} is {due}")
    };
    let urgency = if left < 24 * H { 0 } else { 2 };
    Some((key.into(), "deadline".into(), format!("{} · {}", strip_codes(title), when(start, now)), urgency, 'e', idx, speech))
}

fn event(key: &str, title_raw: &str, start: &T, all_day: bool, now: &T, idx: usize) -> Option<Item> {
    let days = days_between(start.date(), now.date());
    let title = strip_codes(title_raw);
    if all_day {
        return match days {
            0 => Some((key.into(), "event".into(), format!("{title} · all day"), 2, 'e', idx, format!("{title} is today"))),
            1 => Some((key.into(), "event".into(), format!("{title} · tomorrow"), 3, 'e', idx, format!("{title} is tomorrow"))),
            _ => None,
        };
    }
    if start.instant < now.instant || days > 1 {
        return None;
    }
    let urgency = if start.instant - now.instant <= 2 * H { 1 } else if days == 0 { 2 } else { 3 };
    let c = clock(&start.wall);
    let speech = if days == 0 { format!("{title} begins at {c}") } else { format!("{title} is tomorrow at {c}") };
    Some((key.into(), "event".into(), format!("{title} · {c}"), urgency, 'e', idx, speech))
}

fn mail(key: &str, sender: &str, subject: &str, label: &str, idx: usize) -> Option<Item> {
    let sender = speak_name(sender);
    let s = strip_codes(subject);
    let subject = if s.is_empty() { "no subject".to_string() } else { s };
    let (u, speech) = match label {
        "urgent" => (1, format!("urgent mail from {sender}: {subject}")),
        "reply" => (1, format!("{sender} awaits your reply regarding {subject}")),
        "bill" => (2, format!("a bill from {sender}: {subject}")),
        _ => return None,
    };
    Some((key.into(), "mail".into(), format!("{sender}: {subject}"), u, 'm', idx, speech))
}

fn notice(key: &str, app_raw: &str, title_raw: &str, label: &str, idx: usize) -> Option<Item> {
    let app = speak_name(app_raw);
    let title = strip_codes(title_raw);
    let speech = match label {
        "urgent" => if title.is_empty() { format!("an urgent notice from {app}") } else { format!("urgent notice from {app}: {title}") },
        "reply" => if title.is_empty() { format!("a message on {app} awaits your reply") } else { format!("{title} awaits your reply on {app}") },
        _ => return None,
    };
    let hud = if title.is_empty() { app.clone() } else { format!("{app}: {title}") };
    Some((key.into(), "notice".into(), hud, 1, 'n', idx, speech))
}

fn reminder(key: &str, text: &str, due: &T, now: &T, idx: usize) -> Option<Item> {
    if due.date() != now.date() || due.instant < now.instant {
        return None;
    }
    let c = clock(&due.wall);
    Some((key.into(), "reminder".into(), format!("{text} · {c}"), 1, 'r', idx, format!("a reminder at {c}: {text}")))
}

type Ev = (String, String, i64, i64, bool);
type Ml = (String, String, String, String, i64, i64);
type Nt = (String, String, String, String, i64, i64);
type Rm = (String, String, i64, i64);

/// briefing.compose: (items, sentences, mail_keys, notice_keys); `opener` is picked in Python.
#[pyfunction]
#[pyo3(signature = (now, events, mails, reminders, notices, opener))]
pub fn compose(now: (i64, i64), events: Vec<Ev>, mails: Vec<Ml>, reminders: Vec<Rm>, notices: Vec<Nt>,
               opener: String) -> (Vec<Item>, Vec<String>, Vec<String>, Vec<String>) {
    let now = T::new(now.0, now.1);
    let dl = re(&DEADLINE, r"(?i)\b(exam|quiz|deadline|due|submission|viva|presentation)\b");
    let mut items: Vec<(Item, Option<i64>)> = Vec::new();
    for (i, (key, title, w, o, all_day)) in events.iter().enumerate() {
        let start = T::new(*w, *o);
        let it = if dl.is_match(title) { deadline(key, title, &start, &now, i) } else { event(key, title, &start, *all_day, &now, i) };
        if let Some(it) = it { items.push((it, Some(start.instant))); }
    }
    for (i, (key, sender, subject, label, w, o)) in mails.iter().enumerate() {
        if let Some(it) = mail(key, sender, subject, label, i) { items.push((it, Some(T::new(*w, *o).instant))); }
    }
    let mut order: Vec<usize> = (0..notices.len()).collect();
    order.sort_by_key(|&i| T::new(notices[i].4, notices[i].5).instant);
    let mut notice_keys = Vec::new();
    let mut by_title: Vec<(Item, Option<i64>)> = Vec::new();
    let mut slot: HashMap<(String, String), usize> = HashMap::new();
    for i in order {
        let (key, app, title, label, w, o) = &notices[i];
        if let Some(it) = notice(key, app, title, label, i) {
            notice_keys.push(key.clone());
            let k = (app.clone(), it.2.clone());
            let entry = (it, Some(T::new(*w, *o).instant));
            match slot.get(&k) { Some(&j) => by_title[j] = entry, None => { slot.insert(k, by_title.len()); by_title.push(entry); } }
        }
    }
    items.extend(by_title);
    for (i, (key, text, w, o)) in reminders.iter().enumerate() {
        let due = T::new(*w, *o);
        if let Some(it) = reminder(key, text, &due, &now, i) { items.push((it, Some(due.instant))); }
    }
    items.sort_by_key(|(it, at)| (it.3, at.unwrap_or(i64::MAX)));
    let items: Vec<Item> = items.into_iter().map(|(it, _)| it).collect();
    let mail_keys = items.iter().filter(|i| i.1 == "mail").map(|i| i.0.clone()).collect();
    if items.is_empty() {
        return (items, vec!["Report.".into(), ALL_QUIET.into()], mail_keys, notice_keys);
    }
    let n = items.len();
    let count = if n == 1 {
        "One matter requires your attention, Saber.".to_string()
    } else if n - 2 < NUMBERS.len() {
        format!("{} matters require your attention, Saber.", NUMBERS[n - 2])
    } else {
        format!("{n} matters require your attention, Saber.")
    };
    let mut total = words(&opener) + words(&count) + words(CLOSER);
    let mut sentences = vec![opener, count];
    for it in items.iter().take(SPOKEN_FACTS) {
        let fact = cap(&it.6) + ".";
        if total + words(&fact) > MAX_WORDS { break; }
        total += words(&fact);
        sentences.push(fact);
    }
    sentences.push(CLOSER.into());
    (items, sentences, mail_keys, notice_keys)
}

/// briefing.urgent_sentences on (key, sender, subject, label) tuples
#[pyfunction]
pub fn urgent_sentences(mails: Vec<(String, String, String, String)>) -> Vec<String> {
    let mut sentences = vec!["Warning.".to_string()];
    let mut total = 1;
    for (i, (key, sender, subject, label)) in mails.iter().take(SPOKEN_FACTS).enumerate() {
        let Some(it) = mail(key, sender, subject, label, i) else { continue };
        let fact = cap(&it.6) + ".";
        if total + words(&fact) > MAX_WORDS { break; }
        total += words(&fact);
        sentences.push(fact);
    }
    if sentences.len() > 1 { sentences } else { Vec::new() }
}

// ---------------------------------------------------------------------------------------------
// schedulers.py: dateparser's answer for the phrases she uses. Some((y,m,d,h,mi,s,us)) is its
// time, Ok(None) is a phrase dateparser answers None for, Err(()) is "not mine: ask dateparser".
static IN_REL: OnceLock<Regex> = OnceLock::new();
static TIME12: OnceLock<Regex> = OnceLock::new();
static TIME24: OnceLock<Regex> = OnceLock::new();

type Dt = (i32, u32, u32, u32, u32, u32, u32);

fn out(t: NaiveDateTime) -> Dt {
    (t.year(), t.month(), t.day(), t.hour(), t.minute(), t.second(), t.nanosecond() / 1000)
}

fn parse_time(s: &str) -> Option<NaiveTime> {
    match s {
        "noon" => return NaiveTime::from_hms_opt(12, 0, 0),
        "midnight" => return NaiveTime::from_hms_opt(0, 0, 0),
        _ => {}
    }
    if let Some(c) = re(&TIME12, r"^(\d{1,2})(?::(\d{2}))?\s*(am|pm|a\.m\.|p\.m\.)$").captures(s) {
        let h: u32 = c[1].parse().ok()?;
        let m: u32 = c.get(2).map_or(Some(0), |m| m.as_str().parse().ok())?;
        if !(1..=12).contains(&h) || m > 59 { return None; }
        let pm = c[3].starts_with('p');
        let h24 = match (h, pm) { (12, false) => 0, (12, true) => 12, (h, true) => h + 12, (h, false) => h };
        return NaiveTime::from_hms_opt(h24, m, 0);
    }
    if let Some(c) = re(&TIME24, r"^(\d{1,2}):(\d{2})$").captures(s) {
        let (h, m): (u32, u32) = (c[1].parse().ok()?, c[2].parse().ok()?);
        return NaiveTime::from_hms_opt(h, m, 0);
    }
    None
}

fn weekday(s: &str) -> Option<Weekday> {
    Some(match s {
        "monday" => Weekday::Mon, "tuesday" => Weekday::Tue, "wednesday" => Weekday::Wed, "thursday" => Weekday::Thu,
        "friday" => Weekday::Fri, "saturday" => Weekday::Sat, "sunday" => Weekday::Sun, _ => return None,
    })
}

fn next_weekday(now: NaiveDateTime, wd: Weekday) -> NaiveDate {
    let ahead = (wd.num_days_from_monday() as i64 - now.weekday().num_days_from_monday() as i64).rem_euclid(7);
    now.date() + Duration::days(if ahead == 0 { 7 } else { ahead })
}

fn when_of(text: &str, now: NaiveDateTime) -> Result<Option<Dt>, ()> {
    let t = text.trim().to_lowercase();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() { return Err(()); }
    // phrases dateparser can't read (probed 2026-11-08): it answers None
    if t == "tonight" || t.ends_with(" tonight") || t.contains("half an hour") || t.contains("morning")
        || t.contains("evening") || t.contains("afternoon")
        || t.strip_prefix("next ").and_then(|r| r.split(' ').next()).and_then(weekday).is_some() {
        return Ok(None);
    }
    if let Some(c) = re(&IN_REL, r"^in (an?|\d+) (seconds?|secs?|minutes?|mins?|hours?|hrs?|days?)$").captures(&t) {
        let n: i64 = match &c[1] { "a" | "an" => 1, d => d.parse().map_err(|_| ())? };
        let unit = &c[2];
        let d = if unit.starts_with("sec") { Duration::seconds(n) } else if unit.starts_with("min") { Duration::minutes(n) }
            else if unit.starts_with('h') { Duration::hours(n) } else { Duration::days(n) };
        return Ok(Some(out(now + d)));
    }
    if t == "tomorrow" { return Ok(Some(out(now + Duration::days(1)))); }
    let words: Vec<&str> = t.split(' ').filter(|w| *w != "at" && *w != "on").collect();
    let (mut day, mut rest): (Option<&str>, Vec<&str>) = (None, Vec::new());
    for w in &words {
        if *w == "today" || *w == "tomorrow" || weekday(w).is_some() {
            if day.is_some() { return Err(()); }
            day = Some(w);
        } else {
            rest.push(w);
        }
    }
    let time_s = rest.join(" ").replace(' ', "");
    let time_s = time_s.replace("am", "am").replace("pm", "pm");
    let time = if time_s.is_empty() { None } else { Some(parse_time(&time_s).ok_or(())?) };
    match (day, time) {
        (None, Some(tm)) => {
            let today = now.date().and_time(tm);
            Ok(Some(out(if today > now { today } else { today + Duration::days(1) })))
        }
        (Some("today"), Some(tm)) => Ok(Some(out(now.date().and_time(tm)))),
        (Some("tomorrow"), Some(tm)) => Ok(Some(out((now.date() + Duration::days(1)).and_time(tm)))),
        (Some(d), tm) if weekday(d).is_some() => {
            let date = next_weekday(now, weekday(d).unwrap());
            Ok(Some(out(date.and_time(tm.unwrap_or(NaiveTime::MIN)))))
        }
        _ => Err(()),
    }
}

/// schedulers.parse_when's dateparser.parse(candidate) for her phrases. now = (y,m,d,h,mi,s,us).
/// Returns (known, result): known=False means "ask dateparser".
#[pyfunction]
pub fn when_parse(text: &str, now: Dt) -> (bool, Option<Dt>) {
    let Some(now) = NaiveDate::from_ymd_opt(now.0, now.1, now.2)
        .and_then(|d| d.and_hms_micro_opt(now.3, now.4, now.5, now.6)) else { return (false, None) };
    match when_of(text, now) {
        Ok(r) => (true, r),
        Err(()) => (false, None),
    }
}

pub fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(rules_before, m)?)?;
    m.add_function(wrap_pyfunction!(rules_fallback, m)?)?;
    m.add_function(wrap_pyfunction!(compose, m)?)?;
    m.add_function(wrap_pyfunction!(urgent_sentences, m)?)?;
    m.add_function(wrap_pyfunction!(when_parse, m)?)?;
    Ok(())
}
