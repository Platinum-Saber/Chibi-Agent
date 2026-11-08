//! Agent logic in Rust (branch rust/everything, 2026-11-08): mail label rules and reminder-time
//! parsing. (The briefing composer was ported too and measured 3x slower than Python because of
//! the datetime conversions across the boundary, so it went back to Python.) Each mirrors a Python function exactly; the Python
//! wrappers fall back to their own code without this module.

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
    m.add_function(wrap_pyfunction!(when_parse, m)?)?;
    Ok(())
}
