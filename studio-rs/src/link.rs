//! The studio's link to Raphael's agent (plan B step 2): a client of the agent's WebSocket hub with
//! `role: "studio"`. A background thread reads %LOCALAPPDATA%\ChibiAgent\run.json (port + token),
//! connects, says hello, and passes what the agent sends to the UI; it reconnects by itself when
//! Raphael starts, restarts or quits. The agent ignores what the studio says until later steps wire
//! each message.

use std::io::ErrorKind;
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

pub const PROTOCOL: i64 = 4; // agent-rs hub::VERSION
const RETRY: Duration = Duration::from_secs(2);

pub enum Event {
    Up,
    Down(String),
    Message(Value),
}

pub struct Link {
    pub events: Receiver<Event>,
    #[allow(dead_code)] // the first messages the studio sends arrive with plan B step 3
    pub send: Sender<Value>,
}

/// What the Live processes pane shows, kept from the agent's messages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    pub up: bool,
    pub why: String, // when down
    pub clients: Vec<String>,
    pub procs: Vec<(String, u32)>,
    pub ollama: bool,
    pub model: String,
    pub muted: bool,
    pub gaming: bool,
    pub agent_pid: u32,
    pub statuses: u64,
}

impl Live {
    pub fn apply(&mut self, ev: &Event) {
        match ev {
            Event::Up => {
                self.up = true;
                self.why.clear();
            }
            Event::Down(why) => *self = Live { why: why.clone(), ..Live::default() },
            Event::Message(m) => match m.get("t").and_then(|t| t.as_str()) {
                Some("studio_status") => {
                    let strs = |k: &str| m.get(k).and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                    self.clients = strs("clients");
                    self.procs = m
                        .get("procs")
                        .and_then(|v| v.as_array())
                        .map(|a| a.iter().filter_map(|p| Some((p.get("name")?.as_str()?.to_string(), p.get("pid")?.as_u64()? as u32))).collect())
                        .unwrap_or_default();
                    self.ollama = m.get("ollama").and_then(|v| v.as_bool()).unwrap_or(false);
                    self.model = m.get("model").and_then(|v| v.as_str()).unwrap_or("").to_string();
                    self.agent_pid = m.get("agent_pid").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                    self.muted = m.get("muted").and_then(|v| v.as_bool()).unwrap_or(self.muted);
                    self.gaming = m.get("gaming").and_then(|v| v.as_bool()).unwrap_or(self.gaming);
                    self.statuses += 1;
                }
                Some("state") => {
                    self.muted = m.get("muted").and_then(|v| v.as_bool()).unwrap_or(self.muted);
                    self.gaming = m.get("gaming").and_then(|v| v.as_bool()).unwrap_or(self.gaming);
                }
                _ => {}
            },
        }
    }

    pub fn pid(&self, name: &str) -> Option<u32> {
        self.procs.iter().find(|p| p.0 == name).map(|p| p.1)
    }

    pub fn has(&self, role: &str) -> bool {
        self.clients.iter().any(|c| c == role)
    }
}

/// %LOCALAPPDATA%\ChibiAgent\run.json: the hub's port and token.
pub fn read_run(dir: &std::path::Path) -> Result<(u16, String), String> {
    let text = std::fs::read_to_string(dir.join("run.json")).map_err(|_| "Raphael isn't running".to_string())?;
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("run.json: {e}"))?;
    let port = v.get("port").and_then(|p| p.as_u64()).filter(|p| *p > 0 && *p <= 65535).ok_or("run.json has no port")? as u16;
    let token = v.get("token").and_then(|t| t.as_str()).filter(|t| !t.is_empty()).ok_or("run.json has no token")?.to_string();
    Ok((port, token))
}

fn local_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("ChibiAgent")
}

pub fn hello(token: &str) -> Value {
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    json!({"t": "hello", "id": format!("studio-{ts}"), "ts": ts, "role": "studio", "token": token, "version": PROTOCOL})
}

pub fn start(repaint: impl Fn() + Send + 'static) -> Link {
    let (ev_tx, events) = channel();
    let (send, out_rx) = channel::<Value>();
    std::thread::Builder::new()
        .name("hub-link".into())
        .spawn(move || run(ev_tx, out_rx, repaint))
        .expect("hub link thread");
    Link { events, send }
}

fn run(ev: Sender<Event>, out: Receiver<Value>, repaint: impl Fn()) {
    let mut last_down = String::new();
    loop {
        let reason = match session(&ev, &out, &repaint) {
            Ok(()) => return, // the UI went away
            Err(why) => why,
        };
        if reason != last_down {
            crate::shell::log(&format!("hub: {reason}"));
            if ev.send(Event::Down(reason.clone())).is_err() {
                return;
            }
            repaint();
            last_down = reason;
        }
        std::thread::sleep(RETRY);
    }
}

/// One connection, until it drops. Err(why) to retry; Ok(()) when the UI has closed.
fn session(ev: &Sender<Event>, out: &Receiver<Value>, repaint: &impl Fn()) -> Result<(), String> {
    let (port, token) = read_run(&local_dir())?;
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(1)).map_err(|_| "Raphael's agent isn't answering".to_string())?;
    let (mut ws, _) = tungstenite::client(format!("ws://127.0.0.1:{port}/"), stream).map_err(|e| format!("hub handshake: {e}"))?;
    ws.send(tungstenite::Message::text(hello(&token).to_string())).map_err(|e| format!("hello: {e}"))?;
    ws.get_ref().set_read_timeout(Some(Duration::from_millis(200))).map_err(|e| e.to_string())?;
    let started = Instant::now();
    let mut welcomed = false;
    loop {
        match ws.read() {
            Ok(tungstenite::Message::Text(t)) => {
                let Ok(v) = serde_json::from_str::<Value>(t.as_str()) else { continue };
                if v.get("t").and_then(|x| x.as_str()) == Some("welcome") {
                    welcomed = true;
                    crate::shell::log("hub: connected to Raphael's agent");
                    if ev.send(Event::Up).is_err() {
                        return Ok(());
                    }
                } else if ev.send(Event::Message(v)).is_err() {
                    return Ok(());
                }
                repaint();
            }
            Ok(tungstenite::Message::Close(_)) => {
                return Err(if welcomed { "the agent closed the link".into() } else { "the agent refused the studio (protocol or token)".into() })
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                if !welcomed && started.elapsed() > Duration::from_secs(5) {
                    return Err("the agent didn't welcome the studio".into());
                }
            }
            Err(e) => return Err(if welcomed { format!("lost the agent ({e})") } else { "the agent refused the studio (protocol or token)".into() }),
        }
        loop {
            match out.try_recv() {
                Ok(m) => ws.send(tungstenite::Message::text(m.to_string())).map_err(|e| format!("send: {e}"))?,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_json() {
        let d = std::env::temp_dir().join(format!("studio-run-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(read_run(&d).unwrap_err(), "Raphael isn't running");
        std::fs::write(d.join("run.json"), r#"{"port": 51234, "token": "abc"}"#).unwrap();
        assert_eq!(read_run(&d).unwrap(), (51234, "abc".to_string()));
        std::fs::write(d.join("run.json"), r#"{"port": 0, "token": "abc"}"#).unwrap();
        assert!(read_run(&d).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn hello_is_what_the_hub_checks() {
        let h = hello("tok");
        assert_eq!((h["t"].as_str(), h["role"].as_str(), h["token"].as_str(), h["version"].as_i64()), (Some("hello"), Some("studio"), Some("tok"), Some(4)));
    }

    #[test]
    fn status_and_down() {
        let mut l = Live::default();
        l.apply(&Event::Up);
        l.apply(&Event::Message(json!({"t": "studio_status", "clients": ["overlay", "studio"], "procs": [{"name": "overlay", "pid": 12}, {"name": "cat", "pid": 34}],
                                        "ollama": true, "model": "qwen3.5-text:4b", "muted": false, "gaming": true, "agent_pid": 7})));
        assert!(l.up && l.ollama && l.gaming && l.has("overlay") && !l.has("voice"));
        assert_eq!((l.pid("cat"), l.pid("voice"), l.agent_pid, l.model.as_str()), (Some(34), None, 7, "qwen3.5-text:4b"));
        l.apply(&Event::Message(json!({"t": "state", "muted": true, "gaming": false})));
        assert!(l.muted && !l.gaming);
        l.apply(&Event::Down("Raphael isn't running".into()));
        assert_eq!(l, Live { why: "Raphael isn't running".into(), ..Live::default() });
    }
}
