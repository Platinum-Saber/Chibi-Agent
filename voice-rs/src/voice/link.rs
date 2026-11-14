//! The voice's connection to the agent (shared/chibi_shared/wsclient.py AgentLink): run.json for port and
//! token, `hello` as role "voice", reconnect with backoff (0.25 s doubling to 5 s) when the agent restarts,
//! stop for good when the agent closes us as "replaced". Messages are the protocol's JSON envelopes
//! (shared/chibi_shared/protocol.py): every message carries `t`, `id` and `ts`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::tungstenite::Message as WsMsg;

use super::log;

pub const VERSION: i64 = 4;

pub fn local_dir() -> PathBuf {
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default()).join("ChibiAgent")
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn new_id() -> String {
    use rand::Rng;
    let mut r = rand::thread_rng();
    (0..32).map(|_| std::char::from_digit(r.gen_range(0..16), 16).unwrap()).collect()
}

/// A protocol message: `t` plus fields, with a fresh id and timestamp.
pub fn msg(t: &str, mut fields: Value) -> Value {
    let o = fields.as_object_mut().expect("fields must be an object");
    o.insert("t".into(), json!(t));
    o.insert("id".into(), json!(new_id()));
    o.insert("ts".into(), json!(now_ms()));
    fields
}

type Sink = futures_util::stream::SplitSink<tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>, WsMsg>;

/// Sends while connected; drops messages while not (as AgentLink.send).
#[derive(Clone)]
pub struct Sender(Arc<Mutex<Option<Sink>>>);

impl Sender {
    pub async fn send(&self, m: Value) -> bool {
        let mut g = self.0.lock().await;
        match g.as_mut() {
            Some(s) => s.send(WsMsg::Text(m.to_string())).await.is_ok(),
            None => false,
        }
    }
}

/// Connects (and reconnects) in the background; incoming messages arrive on the returned channel,
/// which closes when the link stops for good.
pub fn start() -> (Sender, mpsc::UnboundedReceiver<Value>) {
    let sink = Sender(Arc::new(Mutex::new(None)));
    let (tx, rx) = mpsc::unbounded_channel();
    let s = sink.clone();
    tokio::spawn(async move {
        let mut delay = 0.25f64;
        loop {
            match connect().await {
                Ok(ws) => {
                    delay = 0.25;
                    log("link", "connected to agent as voice");
                    let (w, mut r) = ws.split();
                    *s.0.lock().await = Some(w);
                    let mut replaced = false;
                    while let Some(m) = r.next().await {
                        match m {
                            Ok(WsMsg::Text(t)) => {
                                if let Ok(v) = serde_json::from_str::<Value>(&t) {
                                    if tx.send(v).is_err() {
                                        return;
                                    }
                                }
                            }
                            Ok(WsMsg::Close(f)) => {
                                replaced = f.map(|f| f.reason == "replaced").unwrap_or(false);
                                break;
                            }
                            Ok(_) => {}
                            Err(_) => break,
                        }
                    }
                    *s.0.lock().await = None;
                    if replaced {
                        log("link", "another voice process took over the link; stopping");
                        return;
                    }
                }
                Err(e) => log("link", &format!("agent link down ({e}); retry in {delay:.1}s")),
            }
            tokio::time::sleep(Duration::from_secs_f64(delay)).await;
            delay = (delay * 2.0).min(5.0);
        }
    });
    (sink, rx)
}

async fn connect() -> anyhow::Result<tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>> {
    let info: Value = serde_json::from_str(&std::fs::read_to_string(local_dir().join("run.json"))?)?;
    let (port, token) = (info["port"].as_i64().unwrap_or(0), info["token"].as_str().unwrap_or_default().to_string());
    let mut cfg = tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default();
    cfg.max_message_size = Some(8 << 20);
    let (mut ws, _) = tokio_tungstenite::connect_async_with_config(format!("ws://127.0.0.1:{port}"), Some(cfg), false).await?;
    ws.send(WsMsg::Text(msg("hello", json!({"role": "voice", "token": token, "version": VERSION})).to_string())).await?;
    let reply = tokio::time::timeout(Duration::from_secs(5), ws.next()).await?;
    match reply {
        Some(Ok(WsMsg::Text(t))) if serde_json::from_str::<Value>(&t).ok().map(|v| v["t"] == "welcome").unwrap_or(false) => Ok(ws),
        other => {
            let _ = ws.close(None).await;
            anyhow::bail!("agent refused the handshake: {other:?}")
        }
    }
}
