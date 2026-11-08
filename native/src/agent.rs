//! Agent logic in Rust (branch rust/everything, 2026-11-08): mail label rules and reminder-time
//! parsing. (The briefing composer was ported too and measured 3x slower than Python because of
//! the datetime conversions across the boundary, so it went back to Python.) Each mirrors a Python function exactly; the Python
//! wrappers fall back to their own code without this module.

use std::sync::OnceLock;

use chrono::NaiveDate;

use crate::when::{when_of, Dt};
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
