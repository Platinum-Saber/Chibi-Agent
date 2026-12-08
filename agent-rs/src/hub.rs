//! The IPC hub (agent/chibi_agent/server.py): a loopback WebSocket server; port and token go to
//! run.json; a client's first frame is `hello` with the token and protocol version. `lip` frames
//! from the voice are relayed to the overlay as raw text.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use futures_util::{SinkExt, StreamExt};
use rand::Rng;
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::Message as WsMsg;

use crate::util::{local_dir, msg};
use crate::{info, warn};

pub const VERSION: i64 = 4;
const MAX_MESSAGE: usize = 8 << 20;

/// A web page can open a WebSocket to 127.0.0.1, and a browser always sends `Origin` with it;
/// the overlay and the voice never do. Such a handshake is refused before the token is read.
fn no_browsers(req: &Request, resp: Response) -> Result<Response, ErrorResponse> {
    if req.headers().contains_key("origin") {
        let mut refused = ErrorResponse::new(None);
        *refused.status_mut() = StatusCode::FORBIDDEN;
        return Err(refused);
    }
    Ok(resp)
}

/// Who may connect: the overlay, the voice, and Raphael Studio (plan B; it reads her state and, step by
/// step, gets the messages it may send).
pub fn is_client_role(role: &str) -> bool {
    matches!(role, "overlay" | "voice" | "studio" | "vision")
}

pub enum Inbound {
    Connected(String),
    Message(String, Value),
}

pub struct Hub {
    token: String,
    clients: Mutex<HashMap<String, UnboundedSender<String>>>,
    inbox: UnboundedSender<Inbound>,
    /// the Studio's Vision tab is showing the camera: `vis` and `vfr` go to it as they are
    pub studio_watch: std::sync::atomic::AtomicBool,
}

impl Hub {
    pub async fn start(inbox: UnboundedSender<Inbound>) -> anyhow::Result<Arc<Hub>> {
        let token: String = rand::thread_rng().sample_iter(&rand::distributions::Alphanumeric).take(32).map(char::from).collect();
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        std::fs::create_dir_all(local_dir())?;
        std::fs::write(local_dir().join("run.json"), json!({"port": port, "token": token}).to_string())?;
        info!("server", "hub listening on 127.0.0.1:{port}");
        let hub = Arc::new(Hub { token, clients: Mutex::new(HashMap::new()), inbox, studio_watch: std::sync::atomic::AtomicBool::new(false) });
        let h = hub.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let h = h.clone();
                tokio::spawn(async move {
                    // 8 MiB a message, as the Python hub (tungstenite's own limit is 64 MiB)
                    let mut limits = WebSocketConfig::default();
                    limits.max_message_size = Some(MAX_MESSAGE);
                    limits.max_frame_size = Some(MAX_MESSAGE);
                    if let Ok(ws) = tokio_tungstenite::accept_hdr_async_with_config(stream, no_browsers, Some(limits)).await {
                        h.serve(ws).await;
                    }
                });
            }
        });
        Ok(hub)
    }

    async fn serve(self: Arc<Self>, ws: tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) {
        let (mut tx, mut rx) = ws.split();
        let first = match tokio::time::timeout(std::time::Duration::from_secs(5), rx.next()).await {
            Ok(Some(Ok(WsMsg::Text(t)))) => serde_json::from_str::<Value>(&t).ok(),
            _ => None,
        };
        let Some(hello) = first else { return };
        let role = hello.get("role").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let ok = hello.get("t") == Some(&json!("hello"))
            && hello.get("token").and_then(|v| v.as_str()) == Some(self.token.as_str())
            && hello.get("version").and_then(|v| v.as_i64()) == Some(VERSION)
            && is_client_role(&role);
        if !ok {
            warn!("server", "rejected a client: bad token or version");
            let _ = tx.close().await;
            return;
        }
        let (out_tx, mut out_rx) = unbounded_channel::<String>();
        if let Some(old) = self.clients.lock().unwrap().insert(role.clone(), out_tx.clone()) {
            drop(old); // the old connection's writer ends
        }
        let _ = out_tx.send(msg("welcome", json!({})).to_string());
        info!("server", "{role} connected");
        let _ = self.inbox.send(Inbound::Connected(role.clone()));
        let writer = tokio::spawn(async move {
            while let Some(s) = out_rx.recv().await {
                if tx.send(WsMsg::Text(s)).await.is_err() {
                    break;
                }
            }
        });
        while let Some(Ok(frame)) = rx.next().await {
            let WsMsg::Text(text) = frame else { continue };
            if role == "voice" && text.contains("\"t\":\"lip\"") {
                // voice -> overlay at 60 Hz: relayed without parsing
                if let Some(o) = self.clients.lock().unwrap().get("overlay") {
                    let _ = o.send(text.to_string());
                }
                continue;
            }
            if role == "vision" {
                // vision -> studio while its Vision tab watches: relayed without parsing; the JPEG
                // goes nowhere else, the hand states also to the agent
                let picture = text.contains("\"t\":\"vfr\"");
                if (picture || text.contains("\"t\":\"vis\"")) && self.studio_watch.load(std::sync::atomic::Ordering::Relaxed) {
                    if let Some(o) = self.clients.lock().unwrap().get("studio") {
                        let _ = o.send(text.to_string());
                    }
                }
                if picture {
                    continue;
                }
            }
            match serde_json::from_str::<Value>(&text) {
                Ok(v) => {
                    let _ = self.inbox.send(Inbound::Message(role.clone(), v));
                }
                Err(e) => warn!("server", "bad message from {role}: {e}"),
            }
        }
        writer.abort();
        let mut c = self.clients.lock().unwrap();
        if c.get(&role).map(|s| s.same_channel(&out_tx)).unwrap_or(false) {
            c.remove(&role);
            info!("server", "{role} disconnected");
        }
    }

    /// Send `m` (built with util::msg) to `role`; false when it isn't connected.
    pub fn has(&self, role: &str) -> bool {
        self.clients.lock().unwrap().contains_key(role)
    }

    /// The roles connected now, sorted.
    pub fn roles(&self) -> Vec<String> {
        let mut r: Vec<String> = self.clients.lock().unwrap().keys().cloned().collect();
        r.sort();
        r
    }

    pub fn send(&self, role: &str, m: Value) -> bool {
        match self.clients.lock().unwrap().get(role) {
            Some(s) => s.send(m.to_string()).is_ok(),
            None => false,
        }
    }

    pub fn stop(&self) {
        let _ = std::fs::remove_file(local_dir().join("run.json"));
    }
}

#[cfg(test)]
mod tests {
    use super::is_client_role;

    #[test]
    fn studio_may_connect_others_may_not() {
        for r in ["overlay", "voice", "studio"] {
            assert!(is_client_role(r), "{r}");
        }
        for r in ["", "browser", "Studio", "agent"] {
            assert!(!is_client_role(r), "{r}");
        }
    }
}
