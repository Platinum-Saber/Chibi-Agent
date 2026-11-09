//! schedulers.parse_when / say_when: reminder times from her usual phrases.

use chrono::{Local, NaiveDateTime, TimeZone};

#[path = "../../../native/src/when.rs"]
mod when;

/// Wakes the reminders loop (orch.rs) when one is added or cancelled.
pub static REMINDERS_CHANGED: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// when.rs as it is: (known phrase, its time) (calendar dates use it too).
pub fn when_parse(text: &str, now: NaiveDateTime) -> (bool, Option<NaiveDateTime>) {
    when::parse(text, now)
}

pub fn parse_when(text: &str, now: NaiveDateTime) -> Option<NaiveDateTime> {
    let without_next = regex::Regex::new(r"(?i)\bnext\s+").unwrap().replace_all(text, "").to_string();
    for cand in [text.to_string(), without_next] {
        let (known, t) = when::parse(&cand, now);
        if !known {
            continue; // Python asks dateparser here; this port only knows her usual phrases
        }
        if let Some(mut w) = t {
            if w <= now && w.date() == now.date() && cand.chars().any(|c| c.is_ascii_digit()) {
                w += chrono::Duration::days(1); // "at 6 am" said at 7 am means tomorrow
            }
            return (w > now).then_some(w);
        }
        // no time in this candidate (dateparser's None): try the next, as parse_when does
    }
    None
}

fn clock(d: &chrono::DateTime<Local>) -> String {
    d.format("%I:%M %p").to_string().trim_start_matches('0').to_string()
}

pub fn say_when(t: f64, now: Option<f64>) -> String {
    let d = Local.timestamp_millis_opt((t * 1000.0) as i64).single().unwrap_or_else(Local::now);
    let n = now.and_then(|n| Local.timestamp_millis_opt((n * 1000.0) as i64).single()).unwrap_or_else(Local::now);
    if d.date_naive() == n.date_naive() {
        format!("today at {}", clock(&d))
    } else if d.date_naive() == (n + chrono::Duration::days(1)).date_naive() {
        format!("tomorrow at {}", clock(&d))
    } else {
        format!("{}{}", d.format("%A %d %B at "), clock(&d))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_when_future_only() {
        let now = NaiveDateTime::parse_from_str("2026-11-09 19:30:00", "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(parse_when("at 6 pm", now).unwrap().to_string(), "2026-11-10 18:00:00");
        assert_eq!(parse_when("in 20 minutes", now).unwrap().to_string(), "2026-11-09 19:50:00");
        assert_eq!(parse_when("next monday 10am", now).unwrap().to_string(), "2026-11-16 10:00:00");
        assert!(parse_when("whenever", now).is_none());
    }
}
