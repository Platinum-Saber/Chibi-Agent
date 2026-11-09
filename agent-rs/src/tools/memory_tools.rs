//! tools/memory_tools.py: remembering, recalling and forgetting facts; reminders.

use chrono::{Local, TimeZone};

use super::reminders::{parse_when, say_when, REMINDERS_CHANGED};
use super::{fail, ok, Args, Ctx, Outcome};

pub async fn run(name: &str, a: &Args<'_>, ctx: &Ctx<'_>) -> Outcome {
    match name {
        "remember" => {
            let Some(mem) = ctx.memory else { return ok("Memory is unavailable.") };
            let fact = a.s("fact");
            let text = format!("{}.", fact.trim().trim_end_matches('.'));
            match ctx.llm.embed(&[text.clone()], false).await {
                Ok(v) if !v.is_empty() => ok(format!("Remembered ({}): {fact}", mem.store_fact(&text, &v[0], "told"))),
                Ok(_) | Err(_) => fail("Memory is unavailable."),
            }
        }
        "recall_memory" => {
            let Some(mem) = ctx.memory else { return ok("Memory is unavailable.") };
            match ctx.llm.embed(&[a.s("topic")], true).await {
                Ok(v) if !v.is_empty() => {
                    let hits = mem.search_facts(&v[0], 8, 0.45);
                    ok(if hits.is_empty() { "Nothing remembered about that.".to_string() }
                       else { hits.iter().map(|h| format!("- {}", h.text)).collect::<Vec<_>>().join("\n") })
                }
                _ => ok("Memory is unavailable."),
            }
        }
        "forget_memory" => {
            let Some(mem) = ctx.memory else { return ok("Memory is unavailable.") };
            match ctx.llm.embed(&[a.s("topic")], true).await {
                Ok(v) if !v.is_empty() => {
                    let hits = mem.search_facts(&v[0], 8, 0.6);
                    if hits.is_empty() {
                        return ok("Nothing remembered about that.");
                    }
                    mem.delete_facts(&hits.iter().map(|h| h.id).collect::<Vec<_>>());
                    ok(format!("Forgot: {}", hits.iter().map(|h| h.text.as_str()).collect::<Vec<_>>().join("; ")))
                }
                _ => fail("Memory is unavailable."),
            }
        }
        "list_reminders" => {
            let Some(mem) = ctx.memory else { return ok("Reminders are unavailable.") };
            let items = mem.pending_reminders();
            if items.is_empty() {
                return ok("No pending reminders.");
            }
            let now = crate::memory::now();
            ok(items.iter().map(|r| format!("#{} {}: {}", r.id, say_when(r.due, Some(now)), r.text)).collect::<Vec<_>>().join("\n"))
        }
        "cancel_reminder" => {
            let Some(mem) = ctx.memory else { return ok("Reminders are unavailable.") };
            let items = mem.pending_reminders();
            let w = a.s("which");
            let w = w.trim().trim_start_matches('#').to_lowercase();
            let by_id: Vec<_> = items.iter().filter(|r| r.id.to_string() == w).collect();
            let matches = if by_id.is_empty() { items.iter().filter(|r| r.text.to_lowercase().contains(&w)).collect() } else { by_id };
            match matches.as_slice() {
                [r] => {
                    mem.set_reminder_state(r.id, "cancelled");
                    REMINDERS_CHANGED.notify_one();
                    ok(format!("Cancelled: {}", r.text))
                }
                m => ok(if !m.is_empty() || !items.is_empty() { "No single reminder matches that; list them first." } else { "No pending reminders." }),
            }
        }
        "set_reminder" => {
            let Some(mem) = ctx.memory else { return ok("Reminders are unavailable.") };
            let (text, phrase) = (a.s("text"), a.s("when"));
            match parse_when(&phrase, Local::now().naive_local()) {
                Some(due) => {
                    let ts = Local.from_local_datetime(&due).earliest().map(|d| d.timestamp_millis() as f64 / 1000.0).unwrap_or(0.0);
                    mem.add_reminder(&text, ts);
                    REMINDERS_CHANGED.notify_one();
                    ok(format!("Reminder set for {}: {text}", say_when(ts, None)))
                }
                None => ok(format!("I could not understand the time '{phrase}'. Ask Saber for a clearer time.")),
            }
        }
        _ => ok(format!("Error: there is no tool named {name}.")),
    }
}
