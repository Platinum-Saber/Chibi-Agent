//! Her memory (agent/chibi_agent/memory/): the same memory.db, its facts and summaries searched
//! with sqlite-vec (loaded from the Python agent's venv: sqlite_vec/vec0.dll), conversations
//! logged, reminders stored. Mining finished conversations for facts stays with the Python agent.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection};

use crate::util::data_dir;
use crate::{info, warn};

pub const FACT_MIN_SIM: f64 = 0.5;
pub const SUMMARY_MIN_SIM: f64 = 0.6;
pub const DUPLICATE_SIM: f64 = 0.9;
pub const IDLE_S: f64 = 300.0;
/// memory/store.py SCHEMA (768 = nomic-embed-text's dims)
const SCHEMA: &str = r#"CREATE TABLE IF NOT EXISTS facts (
    id INTEGER PRIMARY KEY, text TEXT NOT NULL, source TEXT NOT NULL,
    created REAL NOT NULL, last_used REAL);
CREATE VIRTUAL TABLE IF NOT EXISTS vec_facts USING vec0(embedding float[768] distance_metric=cosine);
CREATE TABLE IF NOT EXISTS conversations (
    id INTEGER PRIMARY KEY, started REAL NOT NULL, ended REAL, summary TEXT, extracted INTEGER DEFAULT 0);
CREATE VIRTUAL TABLE IF NOT EXISTS vec_convs USING vec0(embedding float[768] distance_metric=cosine);
CREATE TABLE IF NOT EXISTS messages (
    conv_id INTEGER NOT NULL REFERENCES conversations(id), role TEXT NOT NULL,
    content TEXT NOT NULL, ts REAL NOT NULL);
CREATE TABLE IF NOT EXISTS reminders (
    id INTEGER PRIMARY KEY, text TEXT NOT NULL, due REAL NOT NULL, created REAL NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending');  -- pending | fired | cancelled
CREATE INDEX IF NOT EXISTS reminders_due ON reminders(state, due);
CREATE TABLE IF NOT EXISTS mail (  -- labels for the briefing; never bodies or snippets
    key TEXT PRIMARY KEY, account TEXT NOT NULL, sender TEXT NOT NULL, subject TEXT NOT NULL,
    received REAL NOT NULL, label TEXT NOT NULL, reason TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL DEFAULT 'new', seen REAL NOT NULL);  -- new | announced | briefed
CREATE INDEX IF NOT EXISTS mail_received ON mail(received);
CREATE TABLE IF NOT EXISTS notif (  -- Windows toasts for the briefing; app and title only, never the body
    key TEXT PRIMARY KEY, app TEXT NOT NULL, title TEXT NOT NULL, received REAL NOT NULL,
    label TEXT NOT NULL, reason TEXT NOT NULL DEFAULT '',
    state TEXT NOT NULL DEFAULT 'new', seen REAL NOT NULL);  -- new | briefed
CREATE INDEX IF NOT EXISTS notif_received ON notif(received);
CREATE TABLE IF NOT EXISTS kv (key TEXT PRIMARY KEY, value TEXT NOT NULL);"#;

pub struct Hit {
    pub id: i64,
    pub text: String,
}

pub struct Reminder {
    pub id: i64,
    pub text: String,
    pub due: f64,
}

struct Conv {
    id: Option<i64>,
    last: f64,
}

pub struct Memory {
    db: Mutex<Connection>,
    conv: Mutex<Conv>,
}

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn find_vec0(root: &Path) -> Option<PathBuf> {
    let p = root.join("agent").join(".venv").join("Lib").join("site-packages").join("sqlite_vec").join("vec0.dll");
    p.exists().then_some(p)
}

impl Memory {
    pub fn open(root: &Path) -> anyhow::Result<Memory> {
        std::fs::create_dir_all(data_dir())?;
        let db = Connection::open(data_dir().join("memory.db"))?;
        let vec0 = find_vec0(root).ok_or_else(|| anyhow::anyhow!("sqlite-vec (vec0.dll) not found in the agent venv"))?;
        unsafe {
            db.load_extension_enable()?;
            db.load_extension(&vec0, None::<&str>)?;
            db.load_extension_disable()?;
        }
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
        db.execute_batch(SCHEMA)?;
        info!("memory", "memory.db open (sqlite-vec from {})", vec0.display());
        Ok(Memory { db: Mutex::new(db), conv: Mutex::new(Conv { id: None, last: 0.0 }) })
    }

    fn search(&self, table: &str, join: &str, col: &str, vec: &[f32], k: i64, min_sim: f64, touch: bool) -> Vec<Hit> {
        let db = self.db.lock().unwrap();
        let sql = format!("SELECT f.id, f.{col}, v.distance FROM {table} v JOIN {join} f ON f.id = v.rowid \
                           WHERE v.embedding MATCH ? AND k = ? ORDER BY v.distance");
        let hits: Vec<Hit> = match db.prepare(&sql) {
            Ok(mut st) => st.query_map(params![blob(vec), k], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, f64>(2)?)))
                .map(|rows| rows.flatten().filter(|(_, t, d)| t.is_some() && 1.0 - d >= min_sim)
                    .map(|(id, t, _)| Hit { id, text: t.unwrap_or_default() }).collect())
                .unwrap_or_default(),
            Err(e) => {
                warn!("memory", "search failed: {e}");
                Vec::new()
            }
        };
        if touch && !hits.is_empty() {
            let n = now();
            for h in &hits {
                let _ = db.execute("UPDATE facts SET last_used=? WHERE id=?", params![n, h.id]);
            }
        }
        hits
    }

    pub fn search_facts(&self, vec: &[f32], k: i64, min_sim: f64) -> Vec<Hit> {
        self.search("vec_facts", "facts", "text", vec, k, min_sim, true)
    }

    pub fn search_summaries(&self, vec: &[f32], k: i64, min_sim: f64) -> Vec<Hit> {
        self.search("vec_convs", "conversations", "summary", vec, k, min_sim, false)
    }

    /// Memory.recall's prompt block ("" when nothing relates).
    pub fn recall_block(&self, vec: &[f32]) -> String {
        let facts = self.search_facts(vec, 5, FACT_MIN_SIM);
        let convs = self.search_summaries(vec, 2, SUMMARY_MIN_SIM);
        if facts.is_empty() && convs.is_empty() {
            return String::new();
        }
        let mut lines = vec!["What you remember (use only if relevant; never recite it as a list):".to_string()];
        lines.extend(facts.iter().map(|h| format!("- {}", h.text)));
        lines.extend(convs.iter().map(|h| format!("- Earlier conversation: {}", h.text)));
        lines.join("\n")
    }

    /// Memory.remember after embedding: a near duplicate (>= 0.9) is replaced.
    pub fn store_fact(&self, text: &str, vec: &[f32], source: &str) -> &'static str {
        let near = self.search_facts(vec, 1, DUPLICATE_SIM);
        let db = self.db.lock().unwrap();
        let n = now();
        if let Some(h) = near.first() {
            let _ = db.execute("UPDATE facts SET text=?, created=? WHERE id=?", params![text, n, h.id]);
            let _ = db.execute("DELETE FROM vec_facts WHERE rowid=?", params![h.id]);
            let _ = db.execute("INSERT INTO vec_facts(rowid, embedding) VALUES (?,?)", params![h.id, blob(vec)]);
            "updated"
        } else {
            let _ = db.execute("INSERT INTO facts(text, source, created) VALUES (?,?,?)", params![text, source, n]);
            let id = db.last_insert_rowid();
            let _ = db.execute("INSERT INTO vec_facts(rowid, embedding) VALUES (?,?)", params![id, blob(vec)]);
            "added"
        }
    }

    /// Store.delete_facts (forget_memory, which Saber confirmed).
    pub fn delete_facts(&self, ids: &[i64]) {
        let db = self.db.lock().unwrap();
        for id in ids {
            let _ = db.execute("DELETE FROM facts WHERE id=?", params![id]);
            let _ = db.execute("DELETE FROM vec_facts WHERE rowid=?", params![id]);
        }
    }

    pub fn log_turn(&self, user: &str, reply: &str) {
        let n = now();
        let mut c = self.conv.lock().unwrap();
        let db = self.db.lock().unwrap();
        if c.id.is_none() || n - c.last > IDLE_S {
            let _ = db.execute("INSERT INTO conversations(started) VALUES (?)", params![n]);
            c.id = Some(db.last_insert_rowid());
        }
        let id = c.id.unwrap();
        let _ = db.execute("INSERT INTO messages VALUES (?,?,?,?)", params![id, "user", user, n]);
        if !reply.is_empty() {
            let _ = db.execute("INSERT INTO messages VALUES (?,?,?,?)", params![id, "assistant", reply, n]);
        }
        let _ = db.execute("UPDATE conversations SET ended=? WHERE id=?", params![n, id]);
        c.last = n;
    }

    pub fn add_reminder(&self, text: &str, due: f64) -> i64 {
        let db = self.db.lock().unwrap();
        let _ = db.execute("INSERT INTO reminders(text, due, created) VALUES (?,?,?)", params![text, due, now()]);
        db.last_insert_rowid()
    }

    pub fn pending_reminders(&self) -> Vec<Reminder> {
        let db = self.db.lock().unwrap();
        let Ok(mut st) = db.prepare("SELECT id, text, due FROM reminders WHERE state='pending' ORDER BY due") else { return vec![] };
        st.query_map([], |r| Ok(Reminder { id: r.get(0)?, text: r.get(1)?, due: r.get(2)? }))
            .map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    pub fn set_reminder_state(&self, id: i64, state: &str) {
        let _ = self.db.lock().unwrap().execute("UPDATE reminders SET state=? WHERE id=?", params![state, id]);
    }
}
