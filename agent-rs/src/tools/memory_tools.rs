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
