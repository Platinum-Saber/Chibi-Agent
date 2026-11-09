//! Raphael.exe: start Raphael from the app folder (the install folder, or the repo).
//!
//! First run (or after an update) it runs packaging/setup.ps1 in a console window, which builds
//! the Python environments and downloads her models; then it starts the agent, which starts
//! Ollama, the overlay and the voice. The agent keeps a single instance (mutex), so a second
//! launch is harmless. Built by packaging/build.ps1 (cargo).
//!
//! It replaces a one-file PyInstaller program that unpacked itself into a temp folder at every
//! start (and once couldn't delete it: "Failed to remove temporary directory", 2026-11-09).

#![windows_subsystem = "windows"]

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PACKAGES: [&str; 3] = ["agent", "overlay", "voice"];
const DETACHED: u32 = 0x0000_0008 | 0x0000_0200; // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP
const NEW_CONSOLE: u32 = 0x0000_0010;

/// The folder Raphael.exe sits in (in the repo, cargo's target folder: then the repo root).
fn app_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    dir.ancestors().find(|d| d.join("VERSION").exists()).map(Path::to_path_buf).unwrap_or(dir)
}

fn version(root: &Path) -> String {
    std::fs::read_to_string(root.join("VERSION")).map(|v| v.trim().to_string()).unwrap_or_else(|_| "dev".into())
}

fn local_appdata() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("AppData").join("Local"))
}

fn marker(ver: &str) -> PathBuf {
    local_appdata().join("ChibiAgent").join(format!("setup-{ver}.done"))
}

/// Setup runs until every environment exists and this version's setup has finished once.
fn needs_setup(root: &Path) -> bool {
    let venvs_ok = PACKAGES.iter().all(|p| root.join(p).join(".venv").join("Scripts").join("python.exe").exists());
    !venvs_ok || !marker(&version(root)).exists()
}

fn message(text: &str, error: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_ICONINFORMATION};
    let w = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (t, c) = (w(text), w("Raphael"));
    unsafe { MessageBoxW(std::ptr::null_mut(), t.as_ptr(), c.as_ptr(), if error { MB_ICONERROR } else { MB_ICONINFORMATION }) };
}

fn run_setup(root: &Path) -> bool {
    let script = root.join("packaging").join("setup.ps1");
    if !script.exists() {
        message(&format!("Setup script missing:\n{}", script.display()), true);
        return false;
    }
    Command::new("powershell").args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(&script)
        .current_dir(root).creation_flags(NEW_CONSOLE).status().is_ok_and(|s| s.success())
}

/// [processes] agent: "rust" (default: bin\raphael-agent.exe) or "python" (agent/chibi_agent),
/// from config.toml with %APPDATA%\ChibiAgent\config.toml over it.
fn agent_kind(root: &Path, appdata: Option<PathBuf>) -> String {
    let user = appdata.unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("AppData").join("Roaming"));
    let mut kind = "rust".to_string();
    for f in [root.join("config.toml"), user.join("ChibiAgent").join("config.toml")] {
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        let Ok(v) = text.parse::<toml::Table>() else { continue };
        if let Some(k) = v.get("processes").and_then(|p| p.get("agent")).and_then(|a| a.as_str()) {
            kind = k.to_string();
        }
    }
    kind
}

/// The Rust agent, or the Python one when config.toml says so or there is no exe (an
/// installer built without cargo).
fn agent_command(root: &Path, kind: &str) -> Command {
    let rust = root.join("bin").join("raphael-agent.exe");
    if kind == "rust" && rust.exists() {
        let mut c = Command::new(rust);
        c.arg("--root").arg(root).current_dir(root);
        return c;
    }
    let mut c = Command::new(root.join("agent").join(".venv").join("Scripts").join("pythonw.exe"));
    c.args(["-m", "chibi_agent"]).current_dir(root.join("agent"));
    c
}

fn main() {
    let root = app_dir();
    if needs_setup(&root) && !run_setup(&root) {
        message("Raphael's setup did not finish. See %LOCALAPPDATA%\\ChibiAgent\\logs\\setup.log, then start Raphael again.", true);
        std::process::exit(1);
    }
    let kind = agent_kind(&root, std::env::var_os("APPDATA").map(PathBuf::from));
    let started = agent_command(&root, &kind).creation_flags(DETACHED)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    if let Err(e) = started {
        message(&format!("Raphael's agent could not start: {e}"), true);
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("raphael-launcher-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// launcher/test_raphael.py: setup runs until every venv and this version's marker exist.
    #[test]
    fn setup_runs_until_every_venv_and_the_versions_marker_exist() {
        let root = tmp("setup");
        std::env::set_var("LOCALAPPDATA", root.join("local"));
        std::fs::write(root.join("VERSION"), "9.9.9\n").unwrap();
        assert_eq!(version(&root), "9.9.9");
        assert!(needs_setup(&root));
        for p in PACKAGES {
            let s = root.join(p).join(".venv").join("Scripts");
            std::fs::create_dir_all(&s).unwrap();
            std::fs::write(s.join("python.exe"), b"").unwrap();
        }
        assert!(needs_setup(&root)); // venvs, but this version's setup never finished
        let m = marker("9.9.9");
        std::fs::create_dir_all(m.parent().unwrap()).unwrap();
        std::fs::write(&m, "").unwrap();
        assert!(!needs_setup(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_agent_from_config_with_the_users_over_it() {
        let root = tmp("kind");
        let user = root.join("roaming");
        assert_eq!(agent_kind(&root, Some(user.clone())), "rust"); // no config at all
        std::fs::write(root.join("config.toml"), "[processes]\nagent = \"rust\"\n").unwrap();
        std::fs::create_dir_all(user.join("ChibiAgent")).unwrap();
        std::fs::write(user.join("ChibiAgent").join("config.toml"), "[processes]\nagent = \"python\"\n").unwrap();
        assert_eq!(agent_kind(&root, Some(user.clone())), "python");
        std::fs::write(user.join("ChibiAgent").join("config.toml"), "not toml [[[").unwrap();
        assert_eq!(agent_kind(&root, Some(user)), "rust"); // a broken user file is skipped
        // no exe: the Python agent, even when config says rust
        assert!(agent_command(&root, "rust").get_program().to_string_lossy().ends_with("pythonw.exe"));
        std::fs::create_dir_all(root.join("bin")).unwrap();
        std::fs::write(root.join("bin").join("raphael-agent.exe"), b"").unwrap();
        assert!(agent_command(&root, "rust").get_program().to_string_lossy().ends_with("raphael-agent.exe"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
