//! The link to the agent's hub (agent-rs/src/hub.rs): run.json for port and token, `hello` as
//! role "vision", then JSON text frames both ways. Blocking tungstenite on two threads: one
//! writer (a channel), one reader.

use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;

use anyhow::{bail, Context};
use serde_json::{json, Map, Value};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

pub const VERSION: i64 = 4;

pub fn local_dir() -> PathBuf {
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("ChibiAgent")
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// util::msg's shape: id, ts, t, then the fields.
pub fn msg(t: &str, fields: Value) -> String {
    let mut m = Map::new();
    m.insert("id".into(), json!(format!("{:016x}", now_ms() ^ (std::process::id() as u64) << 40)));
    m.insert("ts".into(), json!(now_ms()));
    m.insert("t".into(), json!(t));
    if let Value::Object(f) = fields {
        m.extend(f);
    }
    Value::Object(m).to_string()
}

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

fn connect() -> anyhow::Result<Ws> {
    let info: Value = serde_json::from_str(&std::fs::read_to_string(local_dir().join("run.json")).context("run.json (is the agent running?)")?)?;
    let (port, token) = (info["port"].as_i64().unwrap_or(0), info["token"].as_str().unwrap_or_default().to_string());
    let (mut ws, _) = tungstenite::connect(format!("ws://127.0.0.1:{port}/"))?;
    ws.send(Message::text(msg("hello", json!({"role": "vision", "token": token, "version": VERSION}))))?;
    if let MaybeTlsStream::Plain(s) = ws.get_ref() {
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
    }
    match ws.read()? {
        Message::Text(t) if serde_json::from_str::<Value>(&t).map(|v| v["t"] == "welcome").unwrap_or(false) => {}
        other => bail!("agent refused the handshake: {other:?}"),
    }
    if let MaybeTlsStream::Plain(s) = ws.get_ref() {
        // short reads so the reader thread can let the writer in
        s.set_read_timeout(Some(Duration::from_millis(20)))?;
        s.set_nodelay(true)?;
    }
    Ok(ws)
}

pub struct Link {
    pub out: Sender<String>,
    pub inbox: Receiver<Value>,
}

/// Connects (5 tries over ~5 s) and runs the socket on its own thread. When the agent goes away
/// the inbox closes: the caller exits (the agent starts vision again when it wants it).
pub fn open() -> anyhow::Result<Link> {
    let mut ws = None;
    let mut err = None;
    for i in 0..5 {
        match connect() {
            Ok(w) => {
                ws = Some(w);
                break;
            }
            Err(e) => err = Some(e),
        }
        std::thread::sleep(Duration::from_millis(250 << i.min(2)));
    }
    let mut ws = ws.ok_or_else(|| err.unwrap())?;
    let (out_tx, out_rx) = channel::<String>();
    let (in_tx, in_rx) = channel::<Value>();
    std::thread::spawn(move || loop {
        // drain the outgoing queue, then read for up to 20 ms
        while let Ok(m) = out_rx.try_recv() {
            if ws.send(Message::text(m)).is_err() {
                return;
            }
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                if let Ok(v) = serde_json::from_str::<Value>(&t) {
                    if in_tx.send(v).is_err() {
                        return;
                    }
                }
            }
            Ok(Message::Close(_)) => return,
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => return,
        }
    });
    Ok(Link { out: out_tx, inbox: in_rx })
}
