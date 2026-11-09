//! tools/calendar.py and tools/gmail.py: Google Calendar and Gmail, read-only. Code turns
//! Saber's words into a time range or a query and writes the lines; the model only reads them.
//! Senders are named, never shown by address; everything from a mail or an invite is untrusted.
//! The mail list is numbered so "read the second one" works (read_mail resolves the number
//! against the last list). Mail stays unread: the scope is read-only.

use std::sync::Mutex;

use base64::Engine;
use chrono::{DateTime, Datelike, Local, NaiveDate, NaiveDateTime, TimeDelta};
use futures_util::future::join_all;
use regex::Regex;
use serde_json::Value;

use super::{data, fail, ok, Outcome};
use crate::google::{self, each_account, get_json, not_connected, short, GErr};

const CAL_API: &str = "https://www.googleapis.com/calendar/v3";
const MAIL_API: &str = "https://gmail.googleapis.com/gmail/v1/users/me";
const CAL_MAX_LINES: usize = 25;
const PER_ACCOUNT: usize = 10;
const MAIL_MAX_LINES: usize = 12;
const BODY_CHARS: usize = 1500;
const NEW_MAIL: &str = "is:unread in:inbox -category:promotions -category:social -category:updates -category:forums newer_than:3d";

// --- calendar ----------------------------------------------------------------------------------
fn n_words(w: &str) -> Option<i64> {
    Some(match w { "two" => 2, "three" => 3, "four" => 4, "five" => 5, "six" => 6, "seven" => 7, "ten" => 10, "fourteen" => 14, _ => return None })
}

const MONTHS: [&str; 12] = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"];

/// 'October 21', '21 Oct', 'Oct 21st', '21/10', '2026-10-21': a date, the next one to come
/// (dateparser's PREFER_DATES_FROM future); else her reminder phrases (when.rs).
fn date_of(w: &str, now: NaiveDateTime) -> Option<NaiveDate> {
    let month = |s: &str| MONTHS.iter().position(|m| s.starts_with(m)).map(|i| i as u32 + 1);
    let future = |m: u32, d: u32| {
        let this = NaiveDate::from_ymd_opt(now.year(), m, d)?;
        if this < now.date() { NaiveDate::from_ymd_opt(now.year() + 1, m, d) } else { Some(this) }
    };
    if let Ok(d) = NaiveDate::parse_from_str(w, "%Y-%m-%d") {
        return Some(d);
    }
    let re = Regex::new(r"^(?:on\s+)?(?:the\s+)?(?:(\d{1,2})(?:st|nd|rd|th)?\s+(?:of\s+)?([a-z]+)|([a-z]+)\s+(\d{1,2})(?:st|nd|rd|th)?|(\d{1,2})/(\d{1,2}))$").unwrap();
    if let Some(c) = re.captures(w) {
        if let (Some(d), Some(m)) = (c.get(1), c.get(2)) {
            return future(month(m.as_str())?, d.as_str().parse().ok()?);
        }
        if let (Some(m), Some(d)) = (c.get(3), c.get(4)) {
            return future(month(m.as_str())?, d.as_str().parse().ok()?);
        }
        if let (Some(d), Some(m)) = (c.get(5), c.get(6)) {
            return future(m.as_str().parse().ok()?, d.as_str().parse().ok()?);
        }
    }
    let (known, t) = super::reminders::when_parse(w, now);
    if known { t.map(|t| t.date()) } else { None }
}

/// calendar.day_range: 'today', 'tomorrow', 'this week', 'next week', 'the weekend', 'next 3 days'
/// or a date -> (start, end, label) in local time; None if it can't be read.
pub fn day_range(when: &str, now: NaiveDateTime) -> Option<(NaiveDateTime, NaiveDateTime, String)> {
    let w = when.trim().to_lowercase();
    let w = w.trim_end_matches(['?', '.']);
    let w = if w.is_empty() { "today" } else { w };
    let day0 = now.date().and_hms_opt(0, 0, 0)?;
    let day = TimeDelta::days(1);
    let wd = now.weekday().num_days_from_monday() as i64;
    let monday_next = day0 + TimeDelta::days(7 - wd);
    match w {
        "today" | "now" => return Some((day0, day0 + day, "today".into())),
        "tonight" | "rest of today" | "later today" | "later" => return Some((now, day0 + day, "for the rest of today".into())),
        "tomorrow" => return Some((day0 + day, day0 + day * 2, "tomorrow".into())),
        "this week" | "week" | "the week" => return Some((day0, monday_next, "this week".into())),
        "next week" => return Some((monday_next, monday_next + day * 7, "next week".into())),
        _ => {}
    }
    if w.contains("weekend") {
        let mut sat = if wd != 6 { day0 + TimeDelta::days((5 - wd).rem_euclid(7)) } else { day0 - day };
        let next = w.starts_with("next");
        if next { sat += day * 7; }
        return Some((sat.max(day0), sat + day * 2, if next { "next weekend" } else { "this weekend" }.into()));
    }
    let n_days = Regex::new(r"^(?:next|coming)?\s*(\d+|two|three|four|five|six|seven|ten|fourteen)\s+days?$").unwrap();
    if let Some(c) = n_days.captures(w) {
        let n = c[1].parse().ok().or_else(|| n_words(&c[1]))?;
        return Some((day0, day0 + day * n as i32, format!("in the next {n} days")));
    }
    let d = date_of(w, now)?;
    let start = d.and_hms_opt(0, 0, 0)?;
    Some((start, start + day, format!("on {}", start.format("%A %d %B"))))
}

fn local_of(v: &Value) -> Option<DateTime<Local>> {
    if let Some(t) = v["dateTime"].as_str() {
        return DateTime::parse_from_rfc3339(t).ok().map(|t| t.with_timezone(&Local));
    }
    let d = NaiveDate::parse_from_str(v["date"].as_str().unwrap_or("1970-01-01"), "%Y-%m-%d").ok()?;
    d.and_hms_opt(0, 0, 0)?.and_local_timezone(Local).single()
}

/// calendar._when: (sort key, 'Sat 18 Oct 09:00–10:00' or 'Sat 18 Oct all day').
fn ev_when(ev: &Value) -> Option<(DateTime<Local>, String)> {
    let a = local_of(&ev["start"])?;
    if ev["start"].get("dateTime").is_some() {
        let b = ev["end"].get("dateTime").and_then(|_| local_of(&ev["end"])).unwrap_or(a);
        return Some((a, format!("{} {}–{}", a.format("%a %d %b"), a.format("%H:%M"), b.format("%H:%M"))));
    }
    Some((a, format!("{} all day", a.format("%a %d %b"))))
}

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// calendar.format_events: [(calendar name, event)] -> the lines she reads.
pub fn format_events(events: &[(String, Value)], label: &str, many_calendars: bool) -> String {
    let (mut rows, mut seen) = (Vec::new(), std::collections::HashSet::new());
    for (cal, ev) in events {
        let uid = ev["iCalUID"].as_str().or(ev["id"].as_str()).map(String::from);
        if ev["status"] == "cancelled" || uid.as_ref().is_some_and(|u| seen.contains(u)) {
            continue; // an invite in two of Saber's accounts shows once
        }
        if let Some(u) = uid { seen.insert(u); }
        let Some((key, when)) = ev_when(ev) else { continue };
        let mut line = format!("{when}  {}", cut(ev["summary"].as_str().filter(|s| !s.is_empty()).unwrap_or("(no title)"), 80));
        if let Some(loc) = ev["location"].as_str().filter(|s| !s.is_empty()) {
            line += &format!("  at {}", cut(loc, 60));
        }
        if many_calendars {
            line += &format!("  ({cal})");
        }
        rows.push((key, line));
    }
    if rows.is_empty() {
        return format!("No events {label}.");
    }
    rows.sort_by_key(|r| r.0);
    let mut lines: Vec<String> = rows.iter().take(CAL_MAX_LINES).map(|r| r.1.clone()).collect();
    if rows.len() > CAL_MAX_LINES {
        lines.push(format!("…and {} more.", rows.len() - CAL_MAX_LINES));
    }
    format!("Events {label}:\n{}", lines.join("\n"))
}

fn rfc3339(t: NaiveDateTime) -> String {
    t.and_local_timezone(Local).single().map(|t| t.to_rfc3339()).unwrap_or_default()
}

/// calendar.fetch_events: every calendar this account shows, read at the same time; (events, calendars).
pub async fn fetch_events(email: String, start: NaiveDateTime, end: NaiveDateTime) -> Result<(Vec<(String, Value)>, usize), GErr> {
    let list = get_json(&email, &format!("{CAL_API}/users/me/calendarList"), &[("minAccessRole", "reader")]).await?;
    let cals: Vec<Value> = list["items"].as_array().cloned().unwrap_or_default().into_iter()
        .filter(|c| c["selected"].as_bool().unwrap_or(false) || c["primary"].as_bool().unwrap_or(false)).collect();
    let (t0, t1) = (rfc3339(start), rfc3339(end));
    let reads = cals.iter().map(|cal| {
        let (email, t0, t1) = (email.clone(), t0.clone(), t1.clone());
        async move {
            let id = cal["id"].as_str().unwrap_or("");
            let url = format!("{CAL_API}/calendars/{}/events", crate::tools::web_quote(id));
            let v = get_json(&email, &url, &[("timeMin", &t0), ("timeMax", &t1), ("singleEvents", "true"),
                                              ("orderBy", "startTime"), ("maxResults", "100")]).await?;
            let mut name = cal["summaryOverride"].as_str().or(cal["summary"].as_str()).unwrap_or(id).to_string();
            if name == id && name.contains('@') { // a primary calendar is named after its address
                name = short(&name);
            }
            Ok::<_, GErr>(v["items"].as_array().cloned().unwrap_or_default().into_iter().map(|e| (name.clone(), e)).collect::<Vec<_>>())
        }
    });
    let mut out = Vec::new();
    for r in join_all(reads).await {
        out.extend(r?);
    }
    Ok((out, cals.len()))
}

pub async fn calendar_events(when: &str) -> Outcome {
    let emails = google::accounts();
    if emails.is_empty() {
        return ok(not_connected("Calendar"));
    }
    let when = if when.trim().is_empty() { "today" } else { when };
    let Some((start, end, label)) = day_range(when, Local::now().naive_local()) else {
        return ok(format!("I could not understand '{when}' as a day. Ask Saber which day."));
    };
    let (done, problems) = each_account(&emails, |e| fetch_events(e, start, end)).await;
    if done.is_empty() {
        return fail(problems.join("\n"));
    }
    let n_cals: usize = done.iter().map(|(_, (_, n))| n).sum();
    let events: Vec<(String, Value)> = done.into_iter().flat_map(|(_, (evs, _))| evs).collect();
    let text = format_events(&events, &label, n_cals > 1);
    data(std::iter::once(text).chain(problems).collect::<Vec<_>>().join("\n"))
}

/// mailwatch.Briefer.events: the next 72 h as briefing events (local wall time).
pub async fn briefing_events(now: NaiveDateTime) -> Vec<crate::briefing::Event> {
    let emails = google::accounts();
    if emails.is_empty() {
        return Vec::new();
    }
    let start = now.date().and_hms_opt(0, 0, 0).unwrap_or(now);
    let end = now + TimeDelta::hours(crate::briefing::DEADLINE_WINDOW_H);
    let (done, problems) = each_account(&emails, |e| fetch_events(e, start, end)).await;
    for p in problems {
        crate::warn!("briefing", "briefing calendar: {}", p.split(':').next().unwrap_or(""));
    }
    let (mut out, mut seen) = (Vec::new(), std::collections::HashSet::new());
    for (_, (evs, _)) in done {
        for (_, ev) in evs {
            let uid = ev["iCalUID"].as_str().or(ev["id"].as_str()).unwrap_or("").to_string();
            if ev["status"] == "cancelled" || !seen.insert(uid.clone()) {
                continue;
            }
            let all_day = ev["start"].get("dateTime").is_none();
            let Some(t) = local_of(&ev["start"]) else { continue };
            out.push(crate::briefing::Event { key: uid, title: ev["summary"].as_str().unwrap_or("an event").to_string(),
                                              start: t.naive_local(), all_day });
        }
    }
    out
}

// --- mail --------------------------------------------------------------------------------------
static LAST: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new()); // the last list's [n] -> (account, id)

/// email.utils.parseaddr, enough for From headers: (display name, address).
fn parse_addr(h: &str) -> (String, String) {
    let h = h.trim();
    if let (Some(a), Some(b)) = (h.rfind('<'), h.rfind('>')) {
        if a < b {
            let name = h[..a].trim().trim_matches('"').trim().to_string();
            return (name, h[a + 1..b].trim().to_string());
        }
    }
    if h.contains('@') { (String::new(), h.to_string()) } else { (h.to_string(), String::new()) }
}

/// gmail.sender_name: 'Dr Perera <perera@uni.lk>' -> 'Dr Perera'; a bare address -> its local
/// part, or its domain's name for automated senders ('noreply@github.com' -> 'github').
pub fn sender_name(from: &str) -> String {
    let (name, addr) = parse_addr(from);
    if !name.is_empty() && !name.contains('@') {
        return name;
    }
    let a = if addr.is_empty() { from.to_string() } else { addr };
    let (local, domain) = a.split_once('@').unwrap_or((&a, ""));
    let automated = Regex::new(r"(?i)^(no-?reply|do-?not-?reply|notifications?|info|mailer|support|alerts?)\b").unwrap();
    if automated.is_match(local) && !domain.is_empty() {
        return domain.split('.').next().unwrap_or("").to_string();
    }
    if local.is_empty() { "someone".into() } else { local.to_string() }
}

/// For the label rules only; never shown or spoken.
pub fn sender_addr(from: &str) -> String {
    parse_addr(from).1.to_lowercase()
}

pub fn headers(msg: &Value) -> std::collections::HashMap<String, String> {
    msg["payload"]["headers"].as_array().cloned().unwrap_or_default().iter()
        .filter_map(|h| Some((h["name"].as_str()?.to_lowercase(), h["value"].as_str()?.to_string()))).collect()
}

fn msg_when(msg: &Value) -> DateTime<Local> {
    let ms: i64 = msg["internalDate"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0);
    DateTime::from_timestamp_millis(ms).unwrap_or_default().with_timezone(&Local)
}

pub fn received(msg: &Value) -> f64 {
    msg["internalDate"].as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0) / 1000.0
}

/// gmail.format_line
pub fn format_line(n: usize, account: &str, msg: &Value) -> String {
    let h = headers(msg);
    let important = msg["labelIds"].as_array().is_some_and(|l| l.iter().any(|x| x == "IMPORTANT"));
    let tags = short(account) + if important { ", important" } else { "" };
    let subject = h.get("subject").filter(|s| !s.is_empty()).cloned().unwrap_or_else(|| "(no subject)".into());
    let line = format!("[{n}] {}  {}: {subject}", msg_when(msg).format("%a %d %b %H:%M"), sender_name(h.get("from").map(|s| s.as_str()).unwrap_or("")));
    let snippet = super::web_unescape(msg["snippet"].as_str().unwrap_or("")).trim().to_string();
    format!("{line}  ({tags})") + &if snippet.is_empty() { String::new() } else { format!(" · {}", cut(&snippet, 100)) }
}

/// One account's messages for a query, with their From/Subject/Date headers, read at the same time.
pub async fn list_account(email: String, query: String) -> Result<Vec<Value>, GErr> {
    let v = get_json(&email, &format!("{MAIL_API}/messages"), &[("q", &query), ("maxResults", &PER_ACCOUNT.to_string())]).await?;
    let ids: Vec<String> = v["messages"].as_array().cloned().unwrap_or_default().iter().filter_map(|m| m["id"].as_str().map(String::from)).collect();
    let metas = ids.iter().map(|id| {
        let email = email.clone();
        let url = format!("{MAIL_API}/messages/{id}");
        async move {
            get_json(&email, &url, &[("format", "metadata"), ("metadataHeaders", "From"), ("metadataHeaders", "Subject"),
                                     ("metadataHeaders", "Date")]).await
        }
    });
    join_all(metas).await.into_iter().collect()
}

pub async fn mail_list(about: &str) -> Outcome {
    let emails = google::accounts();
    if emails.is_empty() {
        return ok(not_connected("Mail"));
    }
    let about = about.trim().to_string();
    let query = if about.is_empty() { NEW_MAIL.to_string() } else { format!("{about} newer_than:30d") };
    let (done, problems) = each_account(&emails, |e| list_account(e, query.clone())).await;
    if done.is_empty() {
        return fail(problems.join("\n"));
    }
    let mut mails: Vec<(String, Value)> = done.into_iter().flat_map(|(e, ms)| ms.into_iter().map(move |m| (e.clone(), m))).collect();
    mails.sort_by_key(|(_, m)| std::cmp::Reverse(msg_when(m)));
    *LAST.lock().unwrap() = mails.iter().take(MAIL_MAX_LINES).map(|(e, m)| (e.clone(), m["id"].as_str().unwrap_or("").to_string())).collect();
    let text = if mails.is_empty() {
        if about.is_empty() { "No new mail.".to_string() } else { format!("No mail about '{about}' in the last 30 days.") }
    } else {
        let mut lines: Vec<String> = mails.iter().take(MAIL_MAX_LINES).enumerate().map(|(i, (e, m))| format_line(i + 1, e, m)).collect();
        if mails.len() > MAIL_MAX_LINES {
            lines.push(format!("…and {} more.", mails.len() - MAIL_MAX_LINES));
        }
        (if about.is_empty() { "New mail:\n".to_string() } else { format!("Mail about '{about}':\n") }) + &lines.join("\n")
    };
    data(std::iter::once(text).chain(problems).collect::<Vec<_>>().join("\n"))
}

/// gmail.html_to_text: blocks become line breaks; script, style and head are dropped.
pub fn html_to_text(s: &str) -> String {
    let tag = Regex::new(r"(?is)<(/?)\s*([a-z0-9]+)[^>]*>|<!--.*?-->").unwrap();
    let block = ["br", "p", "div", "tr", "li", "h1", "h2", "h3", "h4", "table", "blockquote"];
    let (mut out, mut skip, mut last) = (String::new(), 0usize, 0usize);
    for c in tag.captures_iter(s) {
        let m = c.get(0).unwrap();
        if skip == 0 {
            out.push_str(&s[last..m.start()]);
        }
        last = m.end();
        let Some(name) = c.get(2).map(|n| n.as_str().to_lowercase()) else { continue };
        let closing = !c[1].is_empty();
        if ["script", "style", "head"].contains(&name.as_str()) {
            if closing { skip = skip.saturating_sub(1); } else { skip += 1; }
        } else if block.contains(&name.as_str()) {
            out.push('\n');
        }
    }
    if skip == 0 {
        out.push_str(&s[last..]);
    }
    super::web_unescape(&out)
}

fn decode(data: &str) -> String {
    let b = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(data.trim_end_matches('=')).unwrap_or_default();
    String::from_utf8_lossy(&b).into_owned()
}

fn walk(part: &Value, plain: &mut Vec<String>, htmls: &mut Vec<String>, files: &mut Vec<String>) {
    let (mime, body) = (part["mimeType"].as_str().unwrap_or(""), &part["body"]);
    if let Some(f) = part["filename"].as_str().filter(|f| !f.is_empty()) {
        files.push(f.to_string());
    } else if let Some(d) = body["data"].as_str().filter(|d| !d.is_empty()) {
        match mime {
            "text/plain" => plain.push(decode(d)),
            "text/html" => htmls.push(decode(d)),
            _ => {}
        }
    }
    for sub in part["parts"].as_array().cloned().unwrap_or_default() {
        walk(&sub, plain, htmls, files);
    }
}

/// gmail.clean_body: the quoted conversation and '>' lines go; spaces and blank runs shrink.
pub fn clean_body(text: &str) -> String {
    let wrote = Regex::new(r"(?m)^\s*On .{5,200}wrote:\s*$").unwrap();
    let text = match wrote.find(text) { Some(m) => &text[..m.start()], None => text };
    let ws = Regex::new(r"[ \t\u{a0}]+").unwrap();
    let lines: Vec<String> = text.lines().map(str::trim).filter(|l| !l.starts_with('>')).map(|l| ws.replace_all(l, " ").into_owned()).collect();
    Regex::new(r"\n{3,}").unwrap().replace_all(&lines.join("\n"), "\n\n").trim().to_string()
}

pub fn body_text(msg: &Value) -> (String, Vec<String>) {
    let (mut plain, mut htmls, mut files) = (Vec::new(), Vec::new(), Vec::new());
    walk(&msg["payload"], &mut plain, &mut htmls, &mut files);
    let text = if !plain.is_empty() { plain.join("\n") } else { htmls.iter().map(|h| html_to_text(h)).collect::<Vec<_>>().join("\n") };
    (clean_body(&text), files)
}

/// gmail._number: "2", "[2]", "2nd", "number 2", "second", "last" (-1).
pub fn mail_number(s: &str) -> Option<i64> {
    let s = s.trim().to_lowercase();
    if let Some(m) = Regex::new(r"\d+").unwrap().find(&s) {
        return m.as_str().parse().ok();
    }
    let words = ["one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve"];
    s.split_whitespace().find_map(|w| match w {
        "first" => Some(1), "second" => Some(2), "third" => Some(3), "fourth" => Some(4), "fifth" => Some(5), "last" => Some(-1),
        _ => words.iter().position(|x| *x == w).map(|i| i as i64 + 1),
    })
}

pub async fn read_mail(number: &str) -> Outcome {
    let last = LAST.lock().unwrap().clone();
    if last.is_empty() {
        return ok("There is no mail list yet. List the mail first with mail_list.");
    }
    let n = match mail_number(number) { Some(-1) => Some(last.len() as i64), n => n };
    let Some(n) = n.filter(|n| (1..=last.len() as i64).contains(n)) else {
        return ok(format!("The last list has mails 1 to {}. Ask Saber which one.", last.len()));
    };
    let (email, id) = last[n as usize - 1].clone();
    let url = format!("{MAIL_API}/messages/{id}");
    let (done, problems) = each_account(&[email], |e| { let url = url.clone(); async move { get_json(&e, &url, &[("format", "full")]).await } }).await;
    let Some((_, msg)) = done.into_iter().next() else { return fail(problems.join("\n")) };
    let h = headers(&msg);
    let (mut body, files) = body_text(&msg);
    if body.chars().count() > BODY_CHARS {
        body = cut(&body, BODY_CHARS).trim_end().to_string() + " (cut)";
    }
    let mut head = format!("From {}, {}, subject: {}", sender_name(h.get("from").map(|s| s.as_str()).unwrap_or("")),
                           msg_when(&msg).format("%a %d %b %H:%M"), h.get("subject").filter(|s| !s.is_empty()).map(|s| s.as_str()).unwrap_or("(no subject)"));
    if !files.is_empty() {
        head += &format!("\nAttachments: {}", files.iter().take(10).cloned().collect::<Vec<_>>().join(", "));
    }
    data(format!("{head}\n\n{}", if body.is_empty() { "(no text)" } else { &body }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // agent/tests/test_calendar.py
    fn now() -> NaiveDateTime { NaiveDate::from_ymd_opt(2026, 10, 17).unwrap().and_hms_opt(14, 30, 0).unwrap() } // a Saturday
    fn d(y: i32, m: u32, dd: u32) -> NaiveDateTime { NaiveDate::from_ymd_opt(y, m, dd).unwrap().and_hms_opt(0, 0, 0).unwrap() }

    #[test]
    fn day_range_like_python() {
        let d0 = d(2026, 10, 17);
        let day = TimeDelta::days(1);
        for (w, s, e) in [("", d0, d0 + day), ("today", d0, d0 + day), ("Tomorrow?", d0 + day, d0 + day * 2),
                          ("this week", d0, d(2026, 10, 19)), ("next week", d(2026, 10, 19), d(2026, 10, 26)),
                          ("the weekend", d0, d0 + day * 2), ("next 3 days", d0, d0 + day * 3), ("next three days", d0, d0 + day * 3)] {
            let (a, b, _) = day_range(w, now()).unwrap();
            assert_eq!((a, b), (s, e), "{w}");
        }
        assert_eq!(day_range("tonight", now()).unwrap().0, now());
        let (s, e, label) = day_range("October 21", now()).unwrap();
        assert!(s == d(2026, 10, 21) && e == s + day && label.contains("Wednesday"), "{label}");
        assert!(day_range("purple", now()).is_none());
        let (s, e, _) = day_range("this weekend", NaiveDate::from_ymd_opt(2026, 10, 18).unwrap().and_hms_opt(9, 0, 0).unwrap()).unwrap();
        assert_eq!((s, e), (d(2026, 10, 18), d(2026, 10, 19)));
        assert_eq!(day_range("21/10", now()).unwrap().0, d(2026, 10, 21));
        assert_eq!(day_range("3 Feb", now()).unwrap().0, d(2027, 2, 3)); // past this year: next year
    }

    #[test]
    fn events_merge_and_dedupe() {
        let shared = json!({"iCalUID": "meet-1", "summary": "Project sync", "start": {"dateTime": "2026-10-17T18:00:00+05:30"},
                            "end": {"dateTime": "2026-10-17T19:00:00+05:30"}});
        let evs = vec![
            ("Holidays".to_string(), json!({"iCalUID": "poya", "summary": "Poya day", "start": {"date": "2026-10-17"}, "end": {"date": "2026-10-18"}})),
            ("kryo".to_string(), json!({"iCalUID": "lab", "summary": "Lab report due", "location": "Room 4",
                                        "start": {"dateTime": "2026-10-17T16:00:00+05:30"}, "end": {"dateTime": "2026-10-17T17:00:00+05:30"}})),
            ("kryo".to_string(), json!({"iCalUID": "gone", "summary": "Gone", "status": "cancelled", "start": {"dateTime": "2026-10-17T10:00:00+05:30"}})),
            ("kryo".to_string(), shared.clone()), ("kryo.22".to_string(), shared),
        ];
        let text = format_events(&evs, "today", true);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "Events today:");
        assert!(lines[1].contains("all day  Poya day  (Holidays)"), "{text}");
        assert!(lines[2].contains("Lab report due  at Room 4  (kryo)"));
        assert!(lines[3].contains("Project sync  (kryo)") && lines.len() == 4);
        assert!(!text.contains("Gone"));
        assert_eq!(format_events(&[], "tomorrow", false), "No events tomorrow.");
    }

    // agent/tests/test_gmail.py
    #[test]
    fn senders_are_named_never_addressed() {
        assert_eq!(sender_name("Dr Perera <perera@uni.lk>"), "Dr Perera");
        assert_eq!(sender_name("\"Nimal\" <nimal@gmail.com>"), "Nimal");
        assert_eq!(sender_name("noreply@github.com"), "github");
        assert_eq!(sender_name("kasun@gmail.com"), "kasun");
        assert_eq!(sender_addr("Dr Perera <Perera@Uni.lk>"), "perera@uni.lk");
    }

    #[test]
    fn mail_numbers() {
        for (s, n) in [("2", 2), ("[3]", 3), ("2nd", 2), ("number 4", 4), ("the second one", 2), ("last", -1), ("five", 5)] {
            assert_eq!(mail_number(s), Some(n), "{s}");
        }
        assert_eq!(mail_number("that one"), Some(1)); // as Python: "one" is a number word
        assert_eq!(mail_number("the blue mail"), None);
    }

    #[test]
    fn bodies_read_plain_first_and_drop_quotes() {
        let b64 = |s: &str| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s);
        let msg = json!({"payload": {"mimeType": "multipart/alternative", "parts": [
            {"mimeType": "text/plain", "body": {"data": b64("Hi Saber,\n\nThe lab moves to  Room 4.\n\nOn Mon, 6 Oct 2026, Dr Perera wrote:\n> old text")}},
            {"mimeType": "text/html", "body": {"data": b64("<p>ignored</p>")}},
            {"mimeType": "application/pdf", "filename": "notes.pdf", "body": {"attachmentId": "x"}}]}});
        let (body, files) = body_text(&msg);
        assert_eq!(body, "Hi Saber,\n\nThe lab moves to Room 4.");
        assert_eq!(files, vec!["notes.pdf"]);
        let html = json!({"payload": {"mimeType": "text/html", "body": {"data": b64("<html><head><style>p{}</style></head><body><p>Fees &amp; dues</p><div>due Friday</div><script>x()</script></body></html>")}}});
        assert_eq!(body_text(&html).0, "Fees & dues\n\ndue Friday");
    }

    #[test]
    fn mail_lines() {
        let msg = json!({"id": "m1", "internalDate": "1792226400000", "labelIds": ["IMPORTANT"], "snippet": "Your exam &amp; hall",
                         "payload": {"headers": [{"name": "From", "value": "Dr Perera <perera@uni.lk>"}, {"name": "Subject", "value": "Exam hall"}]}});
        let line = format_line(1, "kryo@gmail.com", &msg);
        assert!(line.starts_with("[1] ") && line.contains("  Dr Perera: Exam hall  (kryo, important) · Your exam & hall"), "{line}");
        assert!(!line.contains('@'));
    }
}
