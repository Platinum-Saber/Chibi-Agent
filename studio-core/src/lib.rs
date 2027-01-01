//! Raphael Studio's logic, shared by its UI (plan B): the hub link, clip_sources.cfg editing and FBX
//! import, the pose wheel, and the voice / agent / character data the tabs show. No UI code here.

pub mod agent;
pub mod anims;
pub mod avatars;
pub mod character;
pub mod clipcfg;
pub mod link;
pub mod names;
pub mod settings;
pub mod voice;
pub mod wheel;

/// One line in %LOCALAPPDATA%\ChibiAgent\logs\studio.log (ms since the epoch, then the message).
pub fn log(msg: &str) {
    use std::io::Write;
    let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| std::path::PathBuf::from(d).join("ChibiAgent").join("logs")) else { return };
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("studio.log")) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let _ = writeln!(f, "{t} {msg}");
    }
}
