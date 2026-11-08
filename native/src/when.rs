//! Reminder-time parsing in plain Rust (no Python): dateparser's answers for the phrases she
//! uses (agent/chibi_agent/schedulers.py). Shared by the PyO3 module (native/src/agent.rs) and
//! the Rust agent (agent-rs/, which includes this file by path).

use std::sync::OnceLock;

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Weekday};
use regex::Regex;

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("valid regex"))
}

// ---------------------------------------------------------------------------------------------
// schedulers.py: dateparser's answer for the phrases she uses. Some((y,m,d,h,mi,s,us)) is its
// time, Ok(None) is a phrase dateparser answers None for, Err(()) is "not mine: ask dateparser".
static IN_REL: OnceLock<Regex> = OnceLock::new();
static TIME12: OnceLock<Regex> = OnceLock::new();
static TIME24: OnceLock<Regex> = OnceLock::new();

pub type Dt = (i32, u32, u32, u32, u32, u32, u32);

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

pub fn when_of(text: &str, now: NaiveDateTime) -> Result<Option<Dt>, ()> {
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


/// (known, result) for `text` said at `now`: known=false means "ask dateparser".
#[allow(dead_code)] // used by agent-rs, which includes this file
pub fn parse(text: &str, now: NaiveDateTime) -> (bool, Option<NaiveDateTime>) {
    match when_of(text, now) {
        Ok(Some(t)) => (true, NaiveDate::from_ymd_opt(t.0, t.1, t.2).and_then(|d| d.and_hms_micro_opt(t.3, t.4, t.5, t.6))),
        Ok(None) => (true, None),
        Err(()) => (false, None),
    }
}
