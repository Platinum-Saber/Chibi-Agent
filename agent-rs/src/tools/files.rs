//! tools/files.py: find, search inside, list, read, open, create, move and copy files. No
//! deleting in v1, never overwriting, and nothing outside the allowed roots (config
//! [tools].allowed_roots, default: the user profile).
//! One difference: search_files always walks (4 s budget) instead of asking the Windows Search
//! index first; the walk here is far quicker than Python's os.walk.

use std::path::{Path, PathBuf};
use std::sync::RwLock;
use std::time::{Duration, Instant, SystemTime};

use serde_json::Value;
use windows_sys::Win32::Storage::FileSystem::{CopyFileW, MoveFileExW, MOVEFILE_COPY_ALLOWED};
use windows_sys::Win32::UI::Shell::ShellExecuteW;

use super::win::wide;
use super::{data, fail, ok, Outcome};
use crate::util::expand_vars;

const SEARCH_ROOTS: &[&str] = &["Desktop", "Documents", "Downloads", "Pictures", "Videos", "Music", "OneDrive"];
const SKIP_DIRS: &[&str] = &[".git", "node_modules", ".venv", "__pycache__", "AppData", "$RECYCLE.BIN"];
const GREP_MAX_BYTES: u64 = 2_000_000;
const GREP_HITS: usize = 30;

static ALLOWED_ROOTS: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());
static DENIED: RwLock<Vec<PathBuf>> = RwLock::new(Vec::new());

/// In the user profile, but never for the file tools: her own data (the Google client secret,
/// the hub token, the audit log, logs), every app's data including browser profiles, and the
/// usual credential files. The Python agent has no such list. Reading is unconfirmed, so text
/// planted in a mail could otherwise have her read these.
const DENIED_IN_HOME: &[&str] = &["AppData", ".ssh", ".aws", ".azure", ".gnupg", ".kube", ".docker", ".git-credentials",
    ".netrc", "_netrc", ".npmrc", ".pypirc"];

fn home() -> PathBuf {
    PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default())
}

fn default_denied() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = DENIED_IN_HOME.iter().map(|n| resolve(&home().join(n).to_string_lossy())).collect();
    // usually inside AppData already; not when the folders were redirected
    v.extend(["APPDATA", "LOCALAPPDATA"].iter().filter_map(|k| std::env::var(k).ok()).filter(|s| !s.is_empty()).map(|s| resolve(&s)));
    v
}

/// files.configure: [tools].allowed_roots, else the user profile; [tools].denied_paths adds to
/// the folders and files that are never touched.
pub fn configure(cfg: &Value) {
    let list = |key: &str| -> Vec<PathBuf> {
        cfg.get("tools").and_then(|t| t.get(key)).and_then(|r| r.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str()).map(resolve).collect()).unwrap_or_default()
    };
    let roots = list("allowed_roots");
    *ALLOWED_ROOTS.write().unwrap() = if roots.is_empty() { vec![home()] } else { roots };
    let mut denied = default_denied();
    denied.extend(list("denied_paths"));
    *DENIED.write().unwrap() = denied;
}

fn denied() -> Vec<PathBuf> {
    let d = DENIED.read().unwrap();
    if d.is_empty() { default_denied() } else { d.clone() }
}

pub fn roots() -> Vec<PathBuf> {
    let r = ALLOWED_ROOTS.read().unwrap();
    if r.is_empty() { vec![home()] } else { r.clone() }
}

fn strip_verbatim(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p
    }
}

/// Path(expandvars(expanduser(s))).resolve(): absolute and normalised, links resolved for the
/// part that exists, the rest kept as written.
pub fn resolve(s: &str) -> PathBuf {
    let mut s = expand_vars(s);
    if s == "~" || s.starts_with("~\\") || s.starts_with("~/") {
        s = format!("{}{}", home().display(), &s[1..]);
    }
    let abs = std::path::absolute(if s.is_empty() { "." } else { &s }).unwrap_or_else(|_| PathBuf::from(&s));
    let mut existing = abs.clone();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    loop {
        if let Ok(c) = std::fs::canonicalize(&existing) {
            let mut out = strip_verbatim(c);
            for part in rest.iter().rev() {
                out.push(part);
            }
            return out;
        }
        match (existing.file_name().map(|f| f.to_os_string()), existing.parent().map(Path::to_path_buf)) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                existing = parent;
            }
            _ => return abs,
        }
    }
}

fn lower(p: &Path) -> PathBuf {
    PathBuf::from(p.to_string_lossy().to_lowercase())
}

/// `rp == r or r in rp.parents`, case-insensitively as Windows paths compare.
fn within(p: &Path, roots: &[PathBuf]) -> bool {
    let lp = lower(p);
    roots.iter().any(|r| lp.starts_with(lower(r)))
}

/// Under a denied folder, unless an allowed root inside that folder covers it (Saber chose it).
fn is_denied(p: &Path, roots: &[PathBuf], denied: &[PathBuf]) -> bool {
    let lp = lower(p);
    denied.iter().map(|d| lower(d)).any(|ld| {
        lp.starts_with(&ld) && !roots.iter().map(|r| lower(r)).any(|lr| lr.starts_with(&ld) && lp.starts_with(&lr))
    })
}

fn allowed(s: &str, roots: &[PathBuf]) -> Result<PathBuf, String> {
    let rp = resolve(s);
    if !within(&rp, roots) {
        return Err(format!("PermissionError: {} is outside the folders I may touch.", rp.display()));
    }
    if is_denied(&rp, roots, &denied()) {
        return Err(format!("PermissionError: {} is app data or credentials, which I never touch.", rp.display()));
    }
    Ok(rp)
}

fn os_err(e: std::io::Error) -> String {
    format!("OSError: {e}")
}

fn done(r: Result<Outcome, String>) -> Outcome {
    r.unwrap_or_else(fail)
}

// --- fnmatch, walking ---------------------------------------------------------------------------
/// fnmatch.fnmatch on already-lowercased names: `*`, `?`, `[seq]`, `[!seq]`.
pub fn fnmatch(name: &str, pat: &str) -> bool {
    fn class(p: &[char], c: char) -> Option<(bool, usize)> {
        // p starts after '['; returns (matched, length consumed including ']')
        let mut i = 0;
        let neg = p.first() == Some(&'!');
        if neg {
            i += 1;
        }
        let start = i;
        let mut hit = false;
        while i < p.len() {
            if p[i] == ']' && i > start {
                return Some((hit != neg, i + 1));
            }
            if i + 2 < p.len() && p[i + 1] == '-' && p[i + 2] != ']' {
                if p[i] <= c && c <= p[i + 2] {
                    hit = true;
                }
                i += 3;
            } else {
                if p[i] == c {
                    hit = true;
                }
                i += 1;
            }
        }
        None // no closing ']': a literal '['
    }
    fn go(n: &[char], p: &[char]) -> bool {
        match p.first() {
            None => n.is_empty(),
            Some('*') => (0..=n.len()).any(|k| go(&n[k..], &p[1..])),
            Some('?') => !n.is_empty() && go(&n[1..], &p[1..]),
            Some('[') => match (n.first(), class(&p[1..], n.first().copied().unwrap_or('\0'))) {
                (Some(_), Some((m, used))) => m && go(&n[1..], &p[1 + used..]),
                (None, Some(_)) => false,
                (_, None) => n.first() == Some(&'[') && go(&n[1..], &p[1..]),
            },
            Some(&c) => n.first() == Some(&c) && go(&n[1..], &p[1..]),
        }
    }
    let norm = |s: &str| s.replace('/', "\\").chars().collect::<Vec<char>>();
    go(&norm(name), &norm(pat))
}

/// One directory of os.walk: (subdirectories to descend into, files).
fn scan(dir: &Path) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut dirs, mut files) = (Vec::new(), Vec::new());
    let Ok(rd) = std::fs::read_dir(dir) else { return (dirs, files) };
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let p = e.path();
        if ft.is_dir() && !ft.is_symlink() {
            let name = e.file_name().to_string_lossy().to_string();
            if !SKIP_DIRS.contains(&name.as_str()) && !name.starts_with('.') {
                dirs.push(p);
            }
        } else if ft.is_symlink() {
            if std::fs::metadata(&p).map(|m| m.is_file()).unwrap_or(false) {
                files.push(p); // a link to a file is a file; linked folders aren't followed
            }
        } else {
            files.push(p);
        }
    }
    (dirs, files)
}

/// os.walk(root) top-down, depth first; `visit` gets each folder's files and says whether to go on.
fn walk(root: &Path, mut visit: impl FnMut(&[PathBuf]) -> bool) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let (dirs, files) = scan(&d);
        if !visit(&files) {
            return;
        }
        stack.extend(dirs.into_iter().rev());
    }
}

fn name_lower(p: &Path) -> String {
    p.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn mtime(m: &std::fs::Metadata) -> f64 {
    m.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn walk_search(query: &str, roots: &[PathBuf], limit: usize, budget: Duration) -> Vec<PathBuf> {
    let pat = query.to_lowercase();
    let glob = pat.contains('*') || pat.contains('?');
    let mut hits: Vec<(f64, PathBuf)> = Vec::new();
    let t0 = Instant::now();
    for root in roots {
        walk(root, |files| {
            for f in files {
                let fl = name_lower(f);
                if if glob { fnmatch(&fl, &pat) } else { fl.contains(&pat) } {
                    if let Ok(m) = std::fs::metadata(f) {
                        hits.push((mtime(&m), f.clone()));
                    }
                }
            }
            t0.elapsed() <= budget
        });
    }
    hits.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap().then_with(|| b.1.cmp(&a.1)));
    hits.into_iter().take(limit).map(|(_, p)| p).collect()
}

pub fn search_files(query: &str, folder: &str, roots: &[PathBuf]) -> Outcome {
    done((|| {
        let base = if folder.is_empty() { None } else { Some(allowed(folder, roots)?) };
        let search: Vec<PathBuf> = match base {
            Some(b) => vec![b],
            None => SEARCH_ROOTS.iter().map(|r| home().join(r)).filter(|p| p.exists()).collect(),
        };
        let hits: Vec<PathBuf> = walk_search(query, &search, 15, Duration::from_secs(4)).into_iter()
            .filter(|h| h.parent().is_some_and(|p| within(p, roots))).collect();
        if hits.is_empty() {
            return Ok(ok(format!("No files found matching '{query}'.")));
        }
        Ok(data(hits.iter().map(|h| h.display().to_string()).collect::<Vec<_>>().join("\n")))
    })())
}

// --- opening, moving, copying -------------------------------------------------------------------
/// What Windows runs rather than shows when it is opened. `.lnk` and `.url` can point at any of them.
const PROGRAM_EXTS: &[&str] = &["exe", "com", "bat", "cmd", "ps1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "msi", "msix",
    "scr", "lnk", "url", "reg", "pif", "cpl", "jar", "py", "pyw", "appref-ms"];

pub fn is_program(path: &str) -> bool {
    Path::new(path.trim().trim_end_matches(['.', ' '])).extension()
        .is_some_and(|e| PROGRAM_EXTS.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

pub fn shell_open(target: &str) -> bool {
    let w = wide(target);
    unsafe { ShellExecuteW(std::ptr::null_mut(), std::ptr::null(), w.as_ptr(), std::ptr::null(), std::ptr::null(), 1) as isize > 32 }
}

pub fn open_path(path: &str, roots: &[PathBuf]) -> Outcome {
    done((|| {
        let p = allowed(path, roots)?;
        if !p.exists() {
            return Ok(ok(format!("{} does not exist.", p.display())));
        }
        if !shell_open(&p.to_string_lossy()) {
            return Err(format!("OSError: Windows could not open {}", p.display()));
        }
        Ok(ok(format!("Opened {}.", p.display())))
    })())
}

fn target(source: &Path, destination: &str, roots: &[PathBuf]) -> Result<PathBuf, String> {
    let d = allowed(destination, roots)?;
    Ok(if d.is_dir() { d.join(source.file_name().unwrap_or_default()) } else { d })
}

/// One file, never over an existing one (shutil.copy2: CopyFile keeps the dates and attributes).
fn copy_one(s: &Path, t: &Path) -> Result<(), String> {
    let (ws, wt) = (wide(&s.to_string_lossy()), wide(&t.to_string_lossy()));
    if unsafe { CopyFileW(ws.as_ptr(), wt.as_ptr(), 1) } == 0 {
        return Err(os_err(std::io::Error::last_os_error()));
    }
    Ok(())
}

/// shutil.copytree: the folder must not exist yet.
fn copy_tree(s: &Path, t: &Path) -> Result<(), String> {
    std::fs::create_dir(t).map_err(os_err)?;
    for e in std::fs::read_dir(s).map_err(os_err)?.flatten() {
        let (from, to) = (e.path(), t.join(e.file_name()));
        if std::fs::metadata(&from).map(|m| m.is_dir()).unwrap_or(false) {
            copy_tree(&from, &to)?;
        } else {
            copy_one(&from, &to)?;
        }
    }
    Ok(())
}

pub fn move_file(source: &str, destination: &str, roots: &[PathBuf]) -> Outcome {
    done((|| {
        let s = allowed(source, roots)?;
        if !s.exists() {
            return Ok(ok(format!("{} does not exist.", s.display())));
        }
        let t = target(&s, destination, roots)?;
        if t.exists() {
            return Ok(ok(format!("{} already exists; I will not overwrite it.", t.display())));
        }
        let (ws, wt) = (wide(&s.to_string_lossy()), wide(&t.to_string_lossy()));
        // no MOVEFILE_REPLACE_EXISTING: it fails rather than overwrite; files may cross drives
        if unsafe { MoveFileExW(ws.as_ptr(), wt.as_ptr(), MOVEFILE_COPY_ALLOWED) } == 0 {
            let e = std::io::Error::last_os_error();
            if !(s.is_dir() && e.raw_os_error() == Some(17)) {
                return Err(os_err(e)); // 17: ERROR_NOT_SAME_DEVICE, a folder to another drive
            }
            // shutil.move across drives: copy the tree, then remove the original (the move was confirmed)
            copy_tree(&s, &t)?;
            std::fs::remove_dir_all(&s).map_err(os_err)?;
        }
        Ok(ok(format!("Moved to {}.", t.display())))
    })())
}

pub fn copy_file(source: &str, destination: &str, roots: &[PathBuf]) -> Outcome {
    done((|| {
        let s = allowed(source, roots)?;
        if !s.exists() {
            return Ok(ok(format!("{} does not exist.", s.display())));
        }
        let t = target(&s, destination, roots)?;
        if t.exists() {
            return Ok(ok(format!("{} already exists; I will not overwrite it.", t.display())));
        }
        if s.is_dir() { copy_tree(&s, &t)? } else { copy_one(&s, &t)? }
        Ok(ok(format!("Copied to {}.", t.display())))
    })())
}

// --- content search, listings, reading, creating --------------------------------------------------
fn is_text(p: &Path) -> bool {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(p) else { return false };
    let mut buf = vec![0u8; 4096];
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(_) => return false,
        }
    }
    !buf[..n].contains(&0)
}

pub fn human(n: f64) -> String {
    let mut n = n;
    for unit in ["B", "KB", "MB", "GB"] {
        if n < 1024.0 || unit == "GB" {
            return if unit == "B" { format!("{n:.0} {unit}") } else { format!("{n:.1} {unit}") };
        }
        n /= 1024.0;
    }
    format!("{n:.1} GB")
}

/// A text file's lines as Python's text mode reads them: UTF-8 with replacement, universal
/// newlines; each line with whether it ended in a newline.
fn text_lines(p: &Path) -> std::io::Result<Vec<(String, bool)>> {
    use std::io::Read;
    // read_file shows at most 400 lines of it: a huge log isn't loaded whole
    let mut bytes = Vec::new();
    std::fs::File::open(p)?.take(GREP_MAX_BYTES).read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes).replace("\r\n", "\n").replace('\r', "\n");
    let mut out: Vec<(String, bool)> = text.split_inclusive('\n').map(|l| match l.strip_suffix('\n') {
        Some(s) => (s.to_string(), true),
        None => (l.to_string(), false),
    }).collect();
    if text.is_empty() {
        out.clear();
    }
    Ok(out)
}

pub fn grep_files(text: &str, folder: &str, pattern: &str, roots: &[PathBuf]) -> Outcome {
    done((|| {
        let base = allowed(folder, roots)?;
        if !base.is_dir() {
            return Ok(ok(format!("{} is not a folder.", base.display())));
        }
        let needle = text.to_lowercase();
        let pat = if pattern.is_empty() { "*".to_string() } else { pattern.to_lowercase() };
        let budget = Duration::from_secs(5);
        let mut hits: Vec<String> = Vec::new();
        let mut files_seen = 0usize;
        let t0 = Instant::now();
        let never = denied();
        walk(&base, |files| {
            for p in files {
                // the walk skips AppData and dot-folders; this is for files like ~\.git-credentials
                if !fnmatch(&name_lower(p), &pat) || is_denied(p, roots, &never) {
                    continue;
                }
                let Ok(m) = std::fs::metadata(p) else { continue };
                if m.len() > GREP_MAX_BYTES || !is_text(p) {
                    continue;
                }
                files_seen += 1;
                if let Ok(lines) = text_lines(p) {
                    for (n, (line, _)) in lines.iter().enumerate() {
                        if line.to_lowercase().contains(&needle) {
                            hits.push(format!("{}:{}: {}", p.display(), n + 1, line.trim().chars().take(160).collect::<String>()));
                            if hits.len() >= GREP_HITS {
                                break;
                            }
                        }
                    }
                }
                if hits.len() >= GREP_HITS || t0.elapsed() > budget {
                    break;
                }
            }
            !(hits.len() >= GREP_HITS || t0.elapsed() > budget)
        });
        if hits.is_empty() {
            return Ok(ok(format!("'{text}' was not found in {files_seen} files under {}.", base.display())));
        }
        let more = if hits.len() >= GREP_HITS { " (stopped at the limit)" } else { "" };
        Ok(data(format!("{} matches{more}:\n{}", hits.len(), hits.join("\n"))))
    })())
}

/// Total bytes under `p`, or None if the time ran out.
fn tree_size(p: &Path, deadline: Instant) -> Option<u64> {
    let mut total = 0u64;
    let mut out_of_time = false;
    let mut stack = vec![p.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() && !ft.is_symlink() {
                stack.push(e.path());
            } else if let Ok(m) = std::fs::metadata(e.path()) {
                if m.is_file() {
                    total += m.len();
                }
            }
        }
        if Instant::now() > deadline {
            out_of_time = true;
            break;
        }
    }
    (!out_of_time).then_some(total)
}

fn local_time(t: f64) -> String {
    use chrono::TimeZone;
    chrono::Local.timestamp_opt(t as i64, 0).single().map(|d| d.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default()
}

pub fn list_folder(folder: &str, sort: &str, roots: &[PathBuf]) -> Outcome {
    done((|| {
        let base = allowed(folder, roots)?;
        if !base.is_dir() {
            return Ok(ok(format!("{} is not a folder.", base.display())));
        }
        let sort = if sort.is_empty() { "name".to_string() } else { sort.to_lowercase() };
        let deadline = Instant::now() + Duration::from_secs(6);
        let mut rows: Vec<(bool, String, Option<u64>, f64)> = Vec::new();
        for e in std::fs::read_dir(&base).map_err(os_err)?.flatten() {
            let Ok(m) = std::fs::metadata(e.path()) else { continue };
            let size = if m.is_file() { Some(m.len()) } else if sort == "size" { tree_size(&e.path(), deadline) } else { None };
            rows.push((m.is_dir(), e.file_name().to_string_lossy().to_string(), size, mtime(&m)));
        }
        match sort.as_str() {
            "size" => rows.sort_by_key(|r| std::cmp::Reverse(r.2.unwrap_or(0))),
            "date" => rows.sort_by(|a, b| b.3.partial_cmp(&a.3).unwrap()),
            _ => rows.sort_by_key(|r| (!r.0, r.1.to_lowercase())),
        }
        let lines: Vec<String> = rows.iter().take(60).map(|(d, name, s, m)| {
            format!("{}{name}  {}  {}", if *d { "[folder] " } else { "" }, s.map(|s| human(s as f64)).unwrap_or_default(), local_time(*m))
                .replace("    ", "  ")
        }).collect();
        let more = if rows.len() > 60 { format!("\n... and {} more", rows.len() - 60) } else { String::new() };
        Ok(data(format!("{} ({} items):\n{}{more}", base.display(), rows.len(), lines.join("\n"))))
    })())
}

pub fn read_file(path: &str, lines: &str, roots: &[PathBuf]) -> Outcome {
    done((|| {
        let p = allowed(path, roots)?;
        if !p.is_file() {
            return Ok(ok(format!("{} is not a file.", p.display())));
        }
        if !is_text(&p) {
            return Ok(ok(format!("{} is not a text file.", p.file_name().unwrap_or_default().to_string_lossy())));
        }
        let lines = if lines.is_empty() { "60" } else { lines };
        let n = lines.trim().parse::<i64>().map(|n| n.clamp(1, 400)).unwrap_or(60) as usize;
        let mut out: Vec<String> = Vec::new();
        let mut size = 0usize;
        for (i, (line, nl)) in text_lines(&p).map_err(os_err)?.into_iter().enumerate() {
            if i >= n || size > 8000 {
                out.push("...".into());
                break;
            }
            size += line.chars().count() + usize::from(nl);
            out.push(line);
        }
        Ok(data(format!("{}:\n{}", p.display(), out.join("\n"))))
    })())
}

pub fn create_folder(path: &str, roots: &[PathBuf]) -> Outcome {
    done((|| {
        let p = allowed(path, roots)?;
        if p.exists() {
            return Ok(ok(format!("{} already exists.", p.display())));
        }
        std::fs::create_dir_all(&p).map_err(os_err)?;
        Ok(ok(format!("Created {}.", p.display())))
    })())
}

pub fn create_file(path: &str, text: &str, roots: &[PathBuf]) -> Outcome {
    use std::io::Write;
    done((|| {
        let p = allowed(path, roots)?;
        if p.exists() {
            return Ok(ok(format!("{} already exists; I will not overwrite it.", p.display())));
        }
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(os_err)?;
        }
        // create_new: fails if it appeared meanwhile; text mode on Windows writes \n as \r\n
        let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&p).map_err(os_err)?;
        f.write_all(text.replace('\n', "\r\n").as_bytes()).map_err(os_err)?;
        Ok(ok(format!("Created {}.", p.display())))
    })())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox(name: &str) -> (PathBuf, Vec<PathBuf>) {
        let d = std::env::temp_dir().join(format!("rs-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("dest")).unwrap();
        std::fs::write(d.join("a.txt"), "hi\nHello world\r\nlast").unwrap();
        let root = resolve(&d.to_string_lossy());
        (root.clone(), vec![root])
    }

    #[test]
    fn fnmatch_like_python() {
        assert!(fnmatch("report.pdf", "*.pdf"));
        assert!(fnmatch("a.py", "?.py"));
        assert!(!fnmatch("ab.py", "?.py"));
        assert!(fnmatch("x1.txt", "x[0-9].txt"));
        assert!(fnmatch("xa.txt", "x[!0-9].txt"));
        assert!(fnmatch("[x", "[x"));
        assert!(fnmatch("anything", "*"));
        assert!(!fnmatch("notes.txt", "*.pdf"));
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human(512.0), "512 B");
        assert_eq!(human(1536.0), "1.5 KB");
        assert_eq!(human(3.0 * 1024.0 * 1024.0 * 1024.0 * 1024.0), "3072.0 GB");
    }

    #[test]
    fn outside_roots_refused() {
        let (_, roots) = sandbox("outside");
        let r = move_file("C:/Windows/win.ini", &roots[0].to_string_lossy(), &roots);
        assert!(r.failed && r.text.contains("outside"), "{}", r.text);
        assert!(read_file(r"..\..\..\..\..\..\Windows\win.ini", "", &roots).text.contains("outside"));
    }

    #[test]
    fn app_data_and_credentials_refused() {
        let roots = vec![resolve(&home().to_string_lossy())];
        let secret = std::env::var("APPDATA").unwrap() + r"\ChibiAgent\google_client.json";
        let never = "never touch";
        assert!(read_file(&secret, "", &roots).text.contains(never));
        assert!(read_file(r"~\Documents\..\AppData\Roaming\ChibiAgent\audit.jsonl", "", &roots).text.contains(never));
        assert!(list_folder(r"%LOCALAPPDATA%\ChibiAgent", "", &roots).text.contains(never));
        assert!(grep_files("token", r"~\AppData", "", &roots).text.contains(never));
        assert!(open_path(r"~\.ssh\id_ed25519", &roots).text.contains(never));
        assert!(copy_file(&secret, r"~\Documents", &roots).text.contains(never));
        // a move or copy's destination (move_file looks at its source first)
        let startup = r"~\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup";
        assert!(target(Path::new("x.cmd"), startup, &roots).unwrap_err().contains(never));
        assert!(create_file(r"~\.ssh\authorized_keys", "x", &roots).text.contains(never));
        assert!(create_folder(r"~\AppData\Local\x", &roots).text.contains(never));
        assert!(!read_file(r"~\Documents\nothing-here.txt", "", &roots).text.contains(never));
    }

    #[test]
    fn a_root_inside_app_data_is_saber_s_choice() {
        let p = |s: &str| PathBuf::from(s);
        let denied = [p(r"C:\Users\s\AppData"), p(r"C:\Users\s\.netrc")];
        let home = [p(r"C:\Users\s")];
        assert!(is_denied(&p(r"C:\Users\s\appdata\Local\x.txt"), &home, &denied));
        assert!(is_denied(&p(r"C:\Users\s\.netrc"), &home, &denied));
        assert!(!is_denied(&p(r"C:\Users\s\AppDataNotes\x.txt"), &home, &denied));
        assert!(!is_denied(&p(r"C:\Users\s\Documents\x.txt"), &home, &denied));
        let chosen = [p(r"C:\Users\s"), p(r"C:\Users\s\AppData\Local\MyNotes")];
        assert!(!is_denied(&p(r"C:\Users\s\AppData\Local\MyNotes\a.txt"), &chosen, &denied));
        assert!(is_denied(&p(r"C:\Users\s\AppData\Local\Other\a.txt"), &chosen, &denied));
    }

    #[test]
    fn move_copy_never_overwrite() {
        let (d, roots) = sandbox("move");
        let a = d.join("a.txt").to_string_lossy().to_string();
        let dest = d.join("dest").to_string_lossy().to_string();
        std::fs::write(d.join("dest").join("a.txt"), "keep").unwrap();
        assert!(move_file(&a, &dest, &roots).text.contains("will not overwrite"));
        assert!(copy_file(&a, &dest, &roots).text.contains("will not overwrite"));
        assert_eq!(std::fs::read_to_string(d.join("dest").join("a.txt")).unwrap(), "keep");
        std::fs::remove_file(d.join("dest").join("a.txt")).unwrap();
        assert!(copy_file(&a, &dest, &roots).text.starts_with("Copied to"));
        let b = d.join("b.txt").to_string_lossy().to_string();
        assert!(move_file(&a, &b, &roots).text.starts_with("Moved to"));
        assert!(d.join("b.txt").exists() && !d.join("a.txt").exists());
        assert!(create_file(&b, "x", &roots).text.contains("will not overwrite"));
        let c = d.join("new").join("c.txt").to_string_lossy().to_string();
        assert!(create_file(&c, "one\ntwo", &roots).text.starts_with("Created"));
        assert_eq!(std::fs::read(d.join("new").join("c.txt")).unwrap(), b"one\r\ntwo");
        assert!(create_folder(&dest, &roots).text.contains("already exists"));
    }

    #[test]
    fn read_list_grep_search() {
        let (d, roots) = sandbox("read");
        let a = d.join("a.txt").to_string_lossy().to_string();
        let r = read_file(&a, "2", &roots);
        assert!(r.untrusted);
        assert_eq!(r.text, format!("{}:\nhi\nHello world\n...", d.join("a.txt").display()));
        let l = list_folder(&d.to_string_lossy(), "name", &roots).text;
        assert!(l.contains("(2 items):\n[folder] dest  ") && l.contains("\na.txt  20 B  "), "{l}");
        let g = grep_files("WORLD", &d.to_string_lossy(), "*.txt", &roots).text;
        assert!(g.starts_with("1 matches:\n") && g.ends_with("a.txt:2: Hello world"), "{g}");
        assert!(grep_files("absent", &d.to_string_lossy(), "", &roots).text.starts_with("'absent' was not found in 1 files under"));
        let s = search_files("A.TXT", &d.to_string_lossy(), &roots).text;
        assert_eq!(s, d.join("a.txt").display().to_string());
        assert!(search_files("*.pdf", &d.to_string_lossy(), &roots).text.starts_with("No files found"));
    }
}
