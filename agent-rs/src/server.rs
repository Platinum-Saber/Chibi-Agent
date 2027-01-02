//! Raphael Studio's Server tab: the home server's settings (`[ollama.remote]`), checked and written into
//! the user's own config.toml, and a connection test run before they're saved. They apply after a restart
//! (the tab has a button): the tunnel and the chat client are made once, at the start.

use std::net::Ipv6Addr;
use std::os::windows::process::CommandExt;
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::io::AsyncReadExt;

use crate::llm::{remote_cfg, RemoteCfg};

const NO_WINDOW: u32 = 0x0800_0000;
/// Keys the tab may change; the rest of the section (num_gpu, keep_alive, local_port...) stays hand-edited.
const KEYS: [&str; 8] = ["enabled", "connect", "hosts", "user", "host_key_alias", "remote_port", "embed", "vision_on"];

/// What the tab shows of a config: every key, with its default.
pub fn view(cfg: &Value) -> Value {
    let r = cfg.get("ollama").and_then(|o| o.get("remote")).cloned().unwrap_or(json!({}));
    let or = |k: &str, d: Value| r.get(k).cloned().unwrap_or(d);
    json!({"enabled": or("enabled", json!(false)), "connect": or("connect", json!("ssh")), "hosts": or("hosts", json!([])),
           "user": or("user", json!("")), "host_key_alias": or("host_key_alias", json!("")), "remote_port": or("remote_port", json!(11435)),
           "embed": or("embed", json!(true)), "vision_on": or("vision_on", json!("local"))})
}

/// An address ssh and a URL take. It can't start with "-": ssh would read it as an option.
fn is_host(h: &str) -> bool {
    h.parse::<Ipv6Addr>().is_ok()
        || (!h.is_empty() && h.len() <= 253 && h.starts_with(|c: char| c.is_ascii_alphanumeric())
            && h.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)))
}

fn is_user(u: &str) -> bool {
    u.len() <= 64 && !u.starts_with('-') && u.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// The tab's settings checked and tidied, or what to correct. `need_host`: a test needs an address even
/// when the server is switched off.
pub fn check(v: &Value, need_host: bool) -> Result<Value, String> {
    let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    let enabled = v["enabled"].as_bool().unwrap_or(false);
    let connect = text("connect");
    if connect != "ssh" && connect != "direct" {
        return Err("Choose how to connect: SSH tunnel or direct.".into());
    }
    let hosts: Vec<String> = v["hosts"].as_array().map(|a| a.iter().filter_map(|h| h.as_str()).map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty()).collect()).unwrap_or_default();
    if let Some(bad) = hosts.iter().find(|h| !is_host(h)) {
        return Err(format!("“{bad}” isn't an address. Enter only a name or IP, such as homeserver or 192.168.0.20 (no http:// or port)."));
    }
    if hosts.is_empty() && (enabled || need_host) {
        return Err("Enter your server's address.".into());
    }
    if hosts.len() > 4 {
        return Err("Four addresses at most.".into());
    }
    if connect == "direct" && hosts.len() > 1 {
        return Err("A direct connection takes one address. Use the SSH tunnel for several.".into());
    }
    let (user, alias) = (text("user"), text("host_key_alias"));
    if !is_user(&user) {
        return Err("The user name can have letters, digits and . _ - only.".into());
    }
    if !alias.is_empty() && !is_host(&alias) {
        return Err("The host key name has to be a name or IP.".into());
    }
    let port = v["remote_port"].as_i64().filter(|p| (1..=65535).contains(p)).ok_or("The port has to be a number from 1 to 65535.")?;
    Ok(json!({"enabled": enabled, "connect": connect, "hosts": hosts, "user": user, "host_key_alias": alias, "remote_port": port,
              "embed": v["embed"].as_bool().unwrap_or(true), "vision_on": if text("vision_on") == "remote" { "remote" } else { "local" }}))
}

/// `text` (a config.toml) with these `[ollama.remote]` settings; only what differs from `old` is touched.
pub fn set_in(text: &str, old: &Value, new: &Value) -> Result<String, String> {
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| format!("your config.toml doesn't parse: {e}"))?;
    let odd = |what: &str| format!("[{what}] in your config.toml isn't a table");
    let ollama = doc.entry("ollama").or_insert_with(|| {
        let mut t = toml_edit::Table::new();
        t.set_implicit(true); // no empty [ollama] above [ollama.remote]
        toml_edit::Item::Table(t)
    }).as_table_like_mut().ok_or_else(|| odd("ollama"))?;
    let remote = ollama.entry("remote").or_insert_with(toml_edit::table).as_table_like_mut().ok_or_else(|| odd("ollama.remote"))?;
    for k in KEYS {
        let v = &new[k];
        if old[k] == *v {
            continue;
        }
        let item = match v {
            Value::Bool(b) => toml_edit::value(*b),
            Value::Number(n) => toml_edit::value(n.as_i64().unwrap_or(0)),
            Value::String(s) => toml_edit::value(s.as_str()),
            Value::Array(a) => toml_edit::value(a.iter().filter_map(|h| h.as_str()).collect::<toml_edit::Array>()),
            _ => return Err(format!("unsupported value for {k}")),
        };
        remote.insert(k, item);
    }
    Ok(doc.to_string())
}

pub fn write_user(old: &Value, new: &Value) -> Result<(), String> {
    let path = crate::util::data_dir().join("config.toml");
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("couldn't read {}: {e}", path.display())),
    };
    let out = set_in(&text, old, new)?;
    std::fs::create_dir_all(crate::util::data_dir()).map_err(|e| e.to_string())?;
    std::fs::write(&path, out).map_err(|e| format!("couldn't write {}: {e}", path.display()))
}

/// What ssh said, as something to do about it.
fn ssh_problem(stderr: &str, host: &str, r: &RemoteCfg) -> String {
    let at = if r.user.is_empty() { host.to_string() } else { format!("{}@{host}", r.user) };
    let s = stderr.to_lowercase();
    if s.contains("remote host identification has changed") {
        format!("{host}'s key isn't the one this PC knows. If you reinstalled the server, run: ssh-keygen -R {host}. If not, don't connect.")
    } else if s.contains("host key verification failed") {
        format!("This PC hasn't met {host} yet. Run “ssh {at}” once in a terminal and accept its key, then test again.")
    } else if s.contains("permission denied") || s.contains("too many authentication failures") {
        format!("{host} answered but didn't accept this PC's key for {}. Add your key to the server (step 2 of the guide).",
                if r.user.is_empty() { "your user name" } else { &r.user })
    } else if s.contains("could not resolve") {
        format!("No computer called {host} was found. Try its IP address.")
    } else if s.contains("refused") {
        format!("{host} is on, but its SSH isn't running (port 22 refused).")
    } else if s.contains("timed out") || s.contains("unreachable") || s.contains("no route") {
        format!("{host} doesn't answer. Is it on, and on this network?")
    } else {
        let last = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).last().unwrap_or("ssh closed without a reason");
        format!("{host}: {last}")
    }
}

async fn free_port() -> Option<u16> {
    tokio::net::TcpListener::bind("127.0.0.1:0").await.ok()?.local_addr().ok().map(|a| a.port())
}

/// Try checked settings without saving them: reach the server (over its own short-lived tunnel for ssh)
/// and see which of `models` [(what for, name)] it has.
pub async fn test(settings: &Value, models: &[(&str, String)]) -> Value {
    let mut s = settings.clone();
    s["enabled"] = json!(true);
    let Some(mut r) = remote_cfg(&json!({"ollama": {"remote": s}})) else { return json!({"ok": false, "message": "Enter your server's address."}) };
    let started = Instant::now();
    if r.direct {
        let url = r.url();
        if !crate::supervisor::ollama_up(&url).await {
            return json!({"ok": false, "message": format!("No Ollama answers at {url}. Is the server on, and is Ollama set to listen on the network (OLLAMA_HOST)?")});
        }
        return found(&url, &r.hosts[0], started, models).await;
    }
    let mut problems = Vec::new();
    for (i, host) in r.hosts.clone().iter().enumerate() {
        let Some(port) = free_port().await else { return json!({"ok": false, "message": "This PC has no free port for the test."}) };
        r.local_port = port;
        let argv = crate::supervisor::tunnel_argvs(&r).swap_remove(i);
        let mut cmd = std::process::Command::new(&argv[0]);
        #[cfg(test)]
        if let Ok(f) = std::env::var("RAPHAEL_TEST_SSH_CONFIG") {
            cmd.args(["-F", &f]); // live_ssh: its own key and known_hosts
        }
        cmd.args(&argv[1..]).creation_flags(NO_WINDOW).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = match tokio::process::Command::from(cmd).kill_on_drop(true).spawn() {
            Ok(c) => c,
            Err(e) => return json!({"ok": false, "message": format!("Windows' ssh didn't start ({e}). Add “OpenSSH Client” in Settings → Optional features.")}),
        };
        let until = Instant::now() + Duration::from_secs(12);
        loop {
            if let Ok(Some(_)) = child.try_wait() {
                let mut err = String::new();
                if let Some(mut e) = child.stderr.take() {
                    let _ = e.read_to_string(&mut err).await;
                }
                problems.push(ssh_problem(&err, host, &r));
                break;
            }
            if crate::supervisor::ollama_up(&r.url()).await {
                let out = found(&r.url(), host, started, models).await;
                let _ = child.kill().await;
                return out;
            }
            if Instant::now() > until {
                let _ = child.kill().await;
                problems.push(format!("SSH to {host} works, but no Ollama answers on its port {}. Run the setup script on the server, or correct the port.", r.remote_port));
                break;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }
    json!({"ok": false, "message": problems.join("\n")})
}

/// The server answered: which models it has.
async fn found(url: &str, host: &str, started: Instant, models: &[(&str, String)]) -> Value {
    let ms = started.elapsed().as_millis() as u64;
    let tags: Value = match reqwest::Client::new().get(format!("{url}/api/tags")).timeout(Duration::from_secs(5)).send().await {
        Ok(r) => r.json().await.unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    let Some(list) = tags["models"].as_array() else {
        return json!({"ok": false, "message": format!("{host} answers, but not like Ollama does. Check the port.")});
    };
    let plain = |m: &str| m.trim_end_matches(":latest").to_string();
    let names: Vec<String> = list.iter().filter_map(|m| m["name"].as_str()).map(plain).collect();
    let models: Vec<Value> = models.iter().map(|(what, m)| json!({"for": what, "name": m, "there": names.contains(&plain(m))})).collect();
    let chat = models.iter().any(|m| m["for"] == "chat" && m["there"] == true);
    let message = if chat { format!("Connected to {host}.") } else { format!("Connected to {host}, but her chat model isn't there yet, so this PC would keep thinking for her.") };
    json!({"ok": true, "ready": chat, "message": message, "host": host, "ms": ms, "models": models})
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    fn form() -> Value {
        json!({"enabled": true, "connect": "ssh", "hosts": [" homeserver ", "192.0.2.10", ""], "user": "sam", "host_key_alias": "",
               "remote_port": 11435, "embed": true, "vision_on": "local"})
    }
    fn with(k: &str, v: Value) -> Value {
        let mut f = form();
        f[k] = v;
        f
    }

    #[test]
    fn settings_are_checked() {
        assert_eq!(check(&form(), false).unwrap()["hosts"], json!(["homeserver", "192.0.2.10"]));
        assert!(check(&with("hosts", json!(["fe80::1"])), false).is_ok());
        for bad in ["-oProxyCommand=calc", "http://box", "box:22", "a b", "$(x)", "box;ls"] {
            assert!(check(&with("hosts", json!([bad])), false).is_err(), "{bad}");
        }
        for bad in ["-l", "a@b", "a b"] {
            assert!(check(&with("user", json!(bad)), false).is_err(), "{bad}");
        }
        assert!(check(&with("host_key_alias", json!("a b")), false).is_err());
        assert!(check(&with("remote_port", json!(0)), false).is_err());
        assert!(check(&with("remote_port", json!("x")), false).is_err());
        assert!(check(&with("connect", json!("telnet")), false).is_err());
        assert!(check(&with("connect", json!("direct")), false).is_err(), "one address when direct");
        let mut off = with("hosts", json!([]));
        assert!(check(&off, false).is_err());
        off["enabled"] = json!(false);
        assert!(check(&off, false).is_ok(), "switched off needs no address");
        assert!(check(&off, true).is_err(), "a test does");
    }

    #[test]
    fn only_changed_keys_are_written_and_the_rest_is_kept() {
        let text = "# mine\n[ollama.remote]\nenabled = true\nhosts = ['192.0.2.10']  # cable\nuser = 'sam'\nnum_gpu = 99  # all\n\n[voice]\nf5 = true\n";
        let cfg: Value = json!({"ollama": {"remote": {"enabled": true, "hosts": ["192.0.2.10"], "user": "sam", "num_gpu": 99}}});
        let old = view(&cfg);
        let mut new = old.clone();
        new["user"] = json!("alex");
        let out = set_in(text, &old, &new).unwrap();
        assert_eq!(out, text.replace("'sam'", "\"alex\""));
        let out = set_in("", &view(&json!({})), &check(&form(), false).unwrap()).unwrap();
        assert!(out.starts_with("[ollama.remote]\n") && out.contains("hosts = [\"homeserver\", \"192.0.2.10\"]") && !out.contains("connect"), "{out}");
        assert!(set_in("ollama = 3\n", &view(&json!({})), &form()).is_err());
        // next to settings the Agent tab wrote
        let out = set_in("[ollama]\nmodel = \"m\"\n", &view(&json!({})), &form()).unwrap();
        assert!(out.contains("[ollama]\nmodel = \"m\"") && out.contains("[ollama.remote]"), "{out}");
    }

    #[test]
    fn ssh_errors_say_what_to_do() {
        let r = remote_cfg(&json!({"ollama": {"remote": form()}})).unwrap();
        let p = |s: &str| ssh_problem(s, "box", &r);
        assert!(p("Host key verification failed.").contains("ssh sam@box"));
        assert!(p("@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @\nHost key verification failed.").contains("don't connect"));
        assert!(p("sam@box: Permission denied (publickey).").contains("step 2"));
        assert!(p("ssh: connect to host box port 22: Connection refused").contains("isn't running"));
        assert!(p("ssh: connect to host box port 22: Connection timed out").contains("doesn't answer"));
        assert!(p("ssh: Could not resolve hostname box: No such host is known.").contains("IP address"));
        assert!(p("kex error\n").contains("kex error"));
    }

    /// An Ollama with one model.
    async fn stub() -> u16 {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = l.accept().await {
                let mut buf = vec![0u8; 4096];
                let _ = s.read(&mut buf).await;
                let body = r#"{"version":"1","models":[{"name":"chat:4b"},{"name":"embed:latest"}]}"#;
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
                let _ = s.shutdown().await;
            }
        });
        port
    }

    /// Over a real ssh.exe: RAPHAEL_TEST_SSH_CONFIG = an ssh config whose host `stand-in` is a test server
    /// with an Ollama on its RAPHAEL_TEST_PORT.
    #[tokio::test]
    #[ignore]
    async fn live_ssh() {
        let port: u16 = std::env::var("RAPHAEL_TEST_PORT").unwrap().parse().unwrap();
        let s = json!({"connect": "ssh", "hosts": ["nowhere.invalid", "stand-in"], "user": "sam", "remote_port": port});
        let out = test(&s, &[("chat", "qwen3.5-text:4b".into())]).await;
        println!("{out}");
        assert_eq!((&out["ready"], &out["host"]), (&json!(true), &json!("stand-in")));
        let mut wrong = s.clone();
        wrong["remote_port"] = json!(free_port().await.unwrap());
        let out = test(&wrong, &[]).await;
        println!("{out}");
        assert!(out["message"].as_str().unwrap().contains("no Ollama answers"));
        wrong["hosts"] = json!(["bad-key"]);
        let out = test(&wrong, &[]).await;
        println!("{out}");
        assert!(out["message"].as_str().unwrap().contains("didn't accept"));
    }

    #[tokio::test]
    async fn a_direct_server_is_tested() {
        let models = [("chat", "chat:4b".to_string()), ("memory", "embed".to_string()), ("vision", "eyes".to_string())];
        let s = json!({"connect": "direct", "hosts": ["127.0.0.1"], "remote_port": stub().await});
        let out = test(&s, &models).await;
        assert_eq!((&out["ok"], &out["ready"]), (&json!(true), &json!(true)), "{out}");
        assert_eq!(out["models"].as_array().unwrap().iter().map(|m| m["there"].as_bool().unwrap()).collect::<Vec<_>>(), [true, true, false]);
        let out = test(&s, &[("chat", "other".into())]).await;
        assert_eq!((&out["ok"], &out["ready"]), (&json!(true), &json!(false)));
        let none = json!({"connect": "direct", "hosts": ["127.0.0.1"], "remote_port": free_port().await.unwrap()});
        assert_eq!(test(&none, &models).await["ok"], json!(false));
    }
}
