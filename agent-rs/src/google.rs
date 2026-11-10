//! google_auth.py and tools/_google.py: Google sign-in for Calendar and Gmail, read-only.
//! Saber saves the Desktop OAuth client as %APPDATA%\ChibiAgent\google_client.json and signs in
//! from the tray: Google's own page opens in the browser and Saber completes it there (never
//! automated). Each account's refresh token is kept in Windows Credential Manager exactly as
//! Python's `keyring` keeps it (service "ChibiAgent", users "google:<email>" and the account list
//! "google:accounts"), so both agents share the sign-ins. Access tokens live in memory.
//! The OAuth app is in Testing mode: Google expires a sign-in after 7 days, and that account is
//! dropped with a line telling Saber to sign in again.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine;
use futures_util::future::join_all;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::util::data_dir;
use crate::{info, warn};

pub const SCOPES: [&str; 2] = ["https://www.googleapis.com/auth/calendar.readonly",
                               "https://www.googleapis.com/auth/gmail.readonly"];
pub const SERVICE: &str = "ChibiAgent";
pub const INDEX: &str = "google:accounts";
const PRIMARY: &str = "https://www.googleapis.com/calendar/v3/calendars/primary";
const SUCCESS: &str = "Raphael is connected. You may close this tab.";

/// What she says aloud for an account: the part before the @.
pub fn short(email: &str) -> String {
    email.split('@').next().unwrap_or(email).to_string()
}

pub fn not_connected(service: &str) -> String {
    format!("Google {service} is not connected. Saber can choose 'Google accounts', then 'Add Google account' in the tray.")
}

#[derive(Debug)]
pub enum GErr {
    NotConnected(String), // no usable sign-in: Saber has to sign in from the tray
    Status(u16),
    Transport(String),
}

impl std::fmt::Display for GErr {
    /// _google.reason
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GErr::NotConnected(s) => write!(f, "{s}"),
            GErr::Status(403) => write!(f, "Google refused access (an admin may block this app)"),
            GErr::Status(401) => write!(f, "Google rejected the sign-in"),
            GErr::Status(c) => write!(f, "Google answered {c}"),
            GErr::Transport(k) => write!(f, "Google could not be reached ({k})"),
        }
    }
}

impl From<reqwest::Error> for GErr {
    fn from(e: reqwest::Error) -> GErr {
        match e.status() {
            Some(s) => GErr::Status(s.as_u16()),
            None => GErr::Transport(if e.is_timeout() { "ReadTimeout".into() } else if e.is_connect() { "ConnectError".into() } else { "TransportError".into() }),
        }
    }
}

// --- Credential Manager, as keyring's WinVaultKeyring ---------------------------------------
mod cred {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::Security::Credentials::{CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW,
                                                    CRED_PERSIST_ENTERPRISE, CRED_TYPE_GENERIC};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// (user name, value) of a generic credential; the blob is UTF-16 (keyring also reads UTF-8).
    pub fn read(target: &str) -> Option<(String, String)> {
        let t = wide(target);
        let mut p: *mut CREDENTIALW = std::ptr::null_mut();
        unsafe {
            if CredReadW(t.as_ptr(), CRED_TYPE_GENERIC, 0, &mut p) == 0 || p.is_null() {
                return None;
            }
            let c = &*p;
            let user = if c.UserName.is_null() { String::new() } else {
                let mut n = 0;
                while *c.UserName.add(n) != 0 { n += 1; }
                String::from_utf16_lossy(std::slice::from_raw_parts(c.UserName, n))
            };
            let blob = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize).to_vec();
            CredFree(p as *const _);
            let value = if blob.len() % 2 == 0 {
                let units: Vec<u16> = blob.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
                String::from_utf16(&units).unwrap_or_else(|_| String::from_utf8_lossy(&blob).into_owned())
            } else {
                String::from_utf8_lossy(&blob).into_owned()
            };
            Some((user, value))
        }
    }

    pub fn write(target: &str, user: &str, value: &str) -> bool {
        let (t, u) = (wide(target), wide(user));
        let comment = wide("Stored using python-keyring");
        let blob: Vec<u8> = value.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
        let c = CREDENTIALW {
            Flags: 0, Type: CRED_TYPE_GENERIC, TargetName: t.as_ptr() as *mut u16, Comment: comment.as_ptr() as *mut u16,
            LastWritten: FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }, CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_ptr() as *mut u8, Persist: CRED_PERSIST_ENTERPRISE, AttributeCount: 0,
            Attributes: std::ptr::null_mut(), TargetAlias: std::ptr::null_mut(), UserName: u.as_ptr() as *mut u16,
        };
        unsafe { CredWriteW(&c, 0) != 0 }
    }

    pub fn delete(target: &str) {
        let t = wide(target);
        unsafe { CredDeleteW(t.as_ptr(), CRED_TYPE_GENERIC, 0); }
    }
}

/// keyring.get_password: the credential at the service name if it is this user's, else at "user@service".
pub fn get_password(service: &str, user: &str) -> Option<String> {
    match cred::read(service) {
        Some((u, v)) if u == user => Some(v),
        _ => cred::read(&format!("{user}@{service}")).map(|(_, v)| v),
    }
}

/// keyring.set_password: another user's credential at the service name moves to its compound
/// name first; this one takes the service name.
pub fn set_password(service: &str, user: &str, value: &str) -> bool {
    if let Some((u, v)) = cred::read(service) {
        cred::write(&format!("{u}@{service}"), &u, &v);
    }
    cred::write(service, user, value)
}

/// keyring.delete_password: both places, where they hold this user.
pub fn delete_password(service: &str, user: &str) {
    for target in [service.to_string(), format!("{user}@{service}")] {
        if matches!(cred::read(&target), Some((u, _)) if u == user) {
            cred::delete(&target);
        }
    }
}

// --- the accounts ------------------------------------------------------------------------------
pub struct Google {
    cache: Mutex<HashMap<String, (String, Instant)>>, // email -> (access token, expires)
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>, // one per account: refreshes run side by side
    pub http: reqwest::Client,
    signing_in: Mutex<bool>,
}

pub fn google() -> &'static Google {
    static G: OnceLock<Google> = OnceLock::new();
    G.get_or_init(|| Google {
        cache: Mutex::new(HashMap::new()),
        locks: Mutex::new(HashMap::new()),
        http: reqwest::Client::builder().timeout(Duration::from_secs(15)).pool_max_idle_per_host(12).build().expect("http client"),
        signing_in: Mutex::new(false),
    })
}

fn client_file() -> std::path::PathBuf {
    data_dir().join("google_client.json")
}

/// The Desktop client: its "installed" block (or "web", or the file itself).
fn client() -> Result<Value, GErr> {
    let f = client_file();
    let text = std::fs::read_to_string(&f)
        .map_err(|_| GErr::NotConnected(format!("The Google client file is missing. Save it as {}.", f.display())))?;
    let v: Value = serde_json::from_str(&text).map_err(|_| GErr::NotConnected("The Google client file is not valid JSON.".into()))?;
    let c = v.get("installed").or_else(|| v.get("web")).cloned().unwrap_or(v);
    // The refresh token and the client secret are posted to token_uri: only ever to Google.
    for (key, host) in [("token_uri", "oauth2.googleapis.com"), ("auth_uri", "accounts.google.com")] {
        if let Some(u) = c[key].as_str() {
            if !google_url(u, host) {
                return Err(GErr::NotConnected(format!("The Google client file's {key} is not Google's ({host}). Download the file again.")));
            }
        }
    }
    Ok(c)
}

fn google_url(url: &str, host: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| u.scheme() == "https" && u.host_str() == Some(host))
}

fn token_uri(c: &Value) -> String {
    c["token_uri"].as_str().unwrap_or("https://oauth2.googleapis.com/token").to_string()
}

fn save_index(emails: &[String]) {
    if emails.is_empty() {
        delete_password(SERVICE, INDEX);
    } else {
        set_password(SERVICE, INDEX, &serde_json::to_string(emails).unwrap_or_default());
    }
}

/// Signed-in accounts, in sign-in order.
pub fn accounts() -> Vec<String> {
    let emails: Vec<String> = get_password(SERVICE, INDEX).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    emails.into_iter().filter(|e| get_password(SERVICE, &format!("google:{e}")).is_some()).collect()
}

/// Sign out one account, or all of them.
pub fn sign_out(email: Option<&str>) {
    let emails = accounts();
    let gone: Vec<String> = match email.filter(|e| !e.is_empty()) { Some(e) => vec![e.to_lowercase()], None => emails.clone() };
    for e in &gone {
        delete_password(SERVICE, &format!("google:{e}"));
        google().cache.lock().unwrap().remove(e);
    }
    save_index(&emails.into_iter().filter(|e| !gone.contains(e)).collect::<Vec<_>>());
    info!("google", "google signed out: {}", if gone.is_empty() { "nothing".into() } else { gone.join(", ") });
}

fn b64url(bytes: &[u8]) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// The authorization code from Google's redirect to the loopback port.
fn wait_for_code(listener: TcpListener, state: &str) -> Result<String, GErr> {
    listener.set_nonblocking(true).ok();
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        if Instant::now() > deadline {
            return Err(GErr::NotConnected("The sign-in timed out after 5 minutes.".into()));
        }
        let (mut s, _) = match listener.accept() {
            Ok(x) => x,
            Err(_) => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        s.set_nonblocking(false).ok();
        s.set_read_timeout(Some(Duration::from_secs(5))).ok();
        let mut buf = [0u8; 8192];
        let n = s.read(&mut buf).unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]);
        let path = req.split_whitespace().nth(1).unwrap_or("/");
        let url = reqwest::Url::parse(&format!("http://127.0.0.1{path}")).map_err(|_| GErr::Transport("bad redirect".into()))?;
        let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
        if !q.contains_key("code") && !q.contains_key("error") {
            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n"); // the favicon and such
            continue;
        }
        let ok = q.get("state").map(|s| s.as_str()) == Some(state) && q.contains_key("code");
        let body = if ok { SUCCESS.to_string() } else { format!("The sign-in did not work: {}", q.get("error").map(|s| s.as_str()).unwrap_or("bad state")) };
        let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
        return if ok { Ok(q["code"].clone()) } else { Err(GErr::NotConnected(body)) };
    }
}

/// GoogleAuth.sign_in: Google's own page in Saber's browser, with the account chooser every
/// time (PKCE, a loopback redirect on a random port); returns the account's email.
pub async fn sign_in() -> Result<String, GErr> {
    let c = client()?;
    let client_id = c["client_id"].as_str().unwrap_or("").to_string();
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| GErr::Transport(e.to_string()))?;
    let port = listener.local_addr().map_err(|e| GErr::Transport(e.to_string()))?.port();
    let redirect = format!("http://127.0.0.1:{port}/");
    let mut rnd = [0u8; 48];
    rand::Rng::fill(&mut rand::thread_rng(), &mut rnd[..]);
    let verifier = b64url(&rnd);
    let challenge = b64url(&Sha256::digest(verifier.as_bytes()));
    let state = b64url(&rnd[..16]);
    let auth_uri = c["auth_uri"].as_str().unwrap_or("https://accounts.google.com/o/oauth2/auth");
    let url = reqwest::Url::parse_with_params(auth_uri, &[
        ("client_id", client_id.as_str()), ("redirect_uri", redirect.as_str()), ("response_type", "code"),
        ("scope", &SCOPES.join(" ")), ("state", state.as_str()), ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"), ("access_type", "offline"), ("prompt", "select_account consent"),
    ]).map_err(|_| GErr::Transport("bad auth_uri".into()))?;
    crate::tools::shell_open(url.as_str());
    let st = state.clone();
    let code = tokio::task::spawn_blocking(move || wait_for_code(listener, &st)).await
        .map_err(|e| GErr::Transport(e.to_string()))??;
    let mut form = vec![("grant_type", "authorization_code".to_string()), ("code", code), ("client_id", client_id),
                        ("redirect_uri", redirect), ("code_verifier", verifier)];
    if let Some(sec) = c["client_secret"].as_str() {
        form.push(("client_secret", sec.to_string()));
    }
    let tok: Value = google().http.post(token_uri(&c)).form(&form).send().await?.error_for_status()?.json().await?;
    let (Some(access), Some(refresh)) = (tok["access_token"].as_str(), tok["refresh_token"].as_str()) else {
        return Err(GErr::NotConnected("Google returned no refresh token. Sign in again.".into()));
    };
    let who: Value = google().http.get(PRIMARY).bearer_auth(access).send().await?.error_for_status()?.json().await?;
    let email = who["id"].as_str().unwrap_or("").to_lowercase();
    if email.is_empty() {
        return Err(GErr::NotConnected("Google did not say which account this is.".into()));
    }
    set_password(SERVICE, &format!("google:{email}"), refresh);
    let mut emails = accounts();
    if !emails.contains(&email) {
        emails.push(email.clone());
    }
    save_index(&emails);
    google().cache.lock().unwrap().insert(email.clone(), (access.to_string(), Instant::now() + Duration::from_secs(3000)));
    info!("google", "google connected: {email}");
    Ok(email)
}

/// One sign-in at a time (the tray's "Add Google account").
pub fn begin_sign_in() -> bool {
    let mut s = google().signing_in.lock().unwrap();
    if *s { return false; }
    *s = true;
    true
}

pub fn end_sign_in() {
    *google().signing_in.lock().unwrap() = false;
}

/// GoogleAuth.token: a valid access token for this account, refreshed when needed.
pub async fn token(email: &str) -> Result<String, GErr> {
    let lock = google().locks.lock().unwrap().entry(email.to_string()).or_default().clone();
    let _held = lock.lock().await;
    if let Some((t, exp)) = google().cache.lock().unwrap().get(email) {
        if Instant::now() + Duration::from_secs(60) < *exp {
            return Ok(t.clone());
        }
    }
    let refresh = get_password(SERVICE, &format!("google:{email}"))
        .ok_or_else(|| GErr::NotConnected(format!("{} is not signed in.", short(email))))?;
    let c = client()?;
    let mut form = vec![("grant_type", "refresh_token".to_string()), ("refresh_token", refresh),
                        ("client_id", c["client_id"].as_str().unwrap_or("").to_string())];
    if let Some(sec) = c["client_secret"].as_str() {
        form.push(("client_secret", sec.to_string()));
    }
    let r = google().http.post(token_uri(&c)).form(&form).send().await?;
    if !r.status().is_success() {
        let code = r.status().as_u16();
        let body = r.text().await.unwrap_or_default();
        if body.contains("invalid_grant") { // expired (Testing: 7 days), revoked, or password changed
            sign_out(Some(email));
            return Err(GErr::NotConnected(format!("the sign-in for {} has expired", short(email))));
        }
        return Err(GErr::Status(code));
    }
    let v: Value = r.json().await?;
    let tok = v["access_token"].as_str().unwrap_or("").to_string();
    let secs = v["expires_in"].as_u64().unwrap_or(3000);
    google().cache.lock().unwrap().insert(email.to_string(), (tok.clone(), Instant::now() + Duration::from_secs(secs)));
    Ok(tok)
}

/// GET base+path with the account's token; the JSON body.
pub async fn get_json(email: &str, url: &str, query: &[(&str, &str)]) -> Result<Value, GErr> {
    let tok = token(email).await?;
    Ok(google().http.get(url).query(query).bearer_auth(tok).send().await?.error_for_status()?.json().await?)
}

/// _google.each_account: fn for every account at the same time; ([(email, result)], [problem lines]).
pub async fn each_account<T, F, Fut>(emails: &[String], f: F) -> (Vec<(String, T)>, Vec<String>)
where F: Fn(String) -> Fut, Fut: std::future::Future<Output = Result<T, GErr>> {
    let results = join_all(emails.iter().map(|e| f(e.clone()))).await;
    let (mut done, mut problems) = (Vec::new(), Vec::new());
    for (email, r) in emails.iter().zip(results) {
        match r {
            Ok(v) => done.push((email.clone(), v)),
            Err(e) => problems.push(format!("Could not read {}: {e}. Saber can sign in again from the tray.", short(email))),
        }
    }
    (done, problems)
}

/// For the State message (the tray's account list).
pub fn state_accounts() -> Value {
    json!(accounts())
}

/// The tray's sign-in, run on its own task: (ok, the line she says).
pub async fn tray_sign_in() -> (bool, String) {
    match sign_in().await {
        Ok(email) => (true, format!("{} is connected, Saber.", short(&email))),
        Err(e) => {
            warn!("google", "google sign-in failed: {}", match &e { GErr::NotConnected(_) => "not connected".to_string(), other => other.to_string() });
            (false, format!("The Google sign-in did not work. {e}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_only_go_to_google() {
        assert!(google_url("https://oauth2.googleapis.com/token", "oauth2.googleapis.com"));
        assert!(google_url("https://accounts.google.com/o/oauth2/auth", "accounts.google.com"));
        for bad in ["http://oauth2.googleapis.com/token", "https://oauth2.googleapis.com.evil.example/token",
                    "https://evil.example/?oauth2.googleapis.com", "https://user@evil.example/oauth2.googleapis.com", "token"] {
            assert!(!google_url(bad, "oauth2.googleapis.com"), "{bad}");
        }
    }

    #[test]
    fn reasons_like_python() {
        assert_eq!(GErr::Status(403).to_string(), "Google refused access (an admin may block this app)");
        assert_eq!(GErr::Status(401).to_string(), "Google rejected the sign-in");
        assert_eq!(GErr::Status(500).to_string(), "Google answered 500");
        assert!(not_connected("Mail").contains("'Add Google account'"));
        assert_eq!(short("kryo.22@uni.lk"), "kryo.22");
    }

    /// keyring's semantics, on a throwaway service name in the real Credential Manager.
    #[test]
    fn credential_store_like_keyring() {
        let svc = format!("ChibiAgentTest-{}", std::process::id());
        assert!(get_password(&svc, "a").is_none());
        assert!(set_password(&svc, "a", "one"));
        assert!(set_password(&svc, "b", "two ✓")); // "a" moves to a@svc, "b" takes svc
        assert_eq!(get_password(&svc, "a").as_deref(), Some("one"));
        assert_eq!(get_password(&svc, "b").as_deref(), Some("two ✓"));
        delete_password(&svc, "a");
        delete_password(&svc, "b");
        assert!(get_password(&svc, "a").is_none() && get_password(&svc, "b").is_none());
    }

    /// Python keyring wrote it; Rust reads it, and the other way round (KEYRING_SVC set by the caller).
    #[test]
    #[ignore]
    fn interop_with_python_keyring() {
        let svc = std::env::var("KEYRING_SVC").unwrap();
        println!("read from python: {:?}", get_password(&svc, "google:py@x.lk"));
        set_password(&svc, "google:rs@x.lk", "from-rust ✓");
    }
}
