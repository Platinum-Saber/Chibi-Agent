//! control.py and main.py's process bits: the user config file, autostart, the single-instance
//! mutex and the tray's restart.

use std::os::windows::process::CommandExt;
use std::path::PathBuf;

use crate::util::data_dir;
use crate::{error, info};

const USER_CONFIG_HEADER: &str = "# Your Chibi-Agent settings. Anything here overrides the defaults in the repo's\n\
# config.toml (copy a [section] and the keys you want to change). Restart Raphael after editing.\n";
const NO_WINDOW: u32 = 0x0800_0000;
const BREAKAWAY: u32 = 0x0100_0000; // CREATE_BREAKAWAY_FROM_JOB

/// %APPDATA%\ChibiAgent\config.toml, made with a header if missing, opened in the editor.
pub fn open_user_config() {
    let cfg = data_dir().join("config.toml");
    if !cfg.exists() {
        let _ = std::fs::create_dir_all(data_dir());
        let _ = std::fs::write(&cfg, USER_CONFIG_HEADER);
    }
    crate::tools::shell_open(&cfg.to_string_lossy());
}

fn shortcut() -> PathBuf {
    PathBuf::from(std::env::var("APPDATA").unwrap_or_default())
        .join("Microsoft").join("Windows").join("Start Menu").join("Programs").join("Startup").join("Raphael (Chibi-Agent).lnk")
}

pub fn autostart() -> bool {
    shortcut().exists()
}

fn ps_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// The Startup shortcut, made only when Saber ticks the tray option: it starts this agent the
/// way it was started (the Rust agent and its --root).
pub fn set_autostart(on: bool) {
    let link = shortcut();
    if !on {
        let _ = std::fs::remove_file(&link); // the shortcut she made, nothing else
        return;
    }
    if let Some(dir) = link.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let args: Vec<String> = std::env::args().skip(1).map(|a| if a.contains(' ') { format!("\"{a}\"") } else { a }).collect();
    let dir = exe.parent().and_then(|p| p.parent()).map(PathBuf::from).unwrap_or_default();
    let script = format!(
        "$s = (New-Object -ComObject WScript.Shell).CreateShortcut({}); $s.TargetPath = {}; $s.Arguments = {}; \
         $s.WorkingDirectory = {}; $s.Description = 'Raphael, the Chibi-Agent desktop companion'; $s.Save()",
        ps_quote(&link.to_string_lossy()), ps_quote(&exe.to_string_lossy()), ps_quote(&args.join(" ")), ps_quote(&dir.to_string_lossy()));
    match std::process::Command::new(crate::util::sys_exe("powershell")).args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(NO_WINDOW).status() {
        Ok(s) if s.success() => info!("controller", "autostart on: {}", link.display()),
        other => error!("controller", "autostart failed: {other:?}"),
    }
}

/// main.single_instance: a second agent would fight the first for the mic, the speakers and the
/// hotkey. The same name as the Python agent (tools/reset_memory.py checks it). None if taken.
pub fn single_instance() -> Option<isize> {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    // test runs (smoke.py, cases_live.py) take their own name, so they run beside Saber's Raphael
    let name = match std::env::var("CHIBI_INSTANCE") {
        Ok(i) if !i.is_empty() => format!("Local\\ChibiAgent.agent.{i}"),
        _ => "Local\\ChibiAgent.agent".to_string(),
    };
    let name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let h = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS { None } else { Some(h as isize) }
    }
}

/// main.relaunch: once this agent has shut down, let go of the mutex and start a fresh one. It
/// must leave the kill-on-close job or Windows kills it with this process; when breaking away
/// is refused (started from a terminal whose job forbids it), WMI starts it instead.
pub fn relaunch(lock: Option<isize>) {
    if let Some(h) = lock {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(h as _) };
    }
    let exe = std::env::current_exe().unwrap_or_default();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir().unwrap_or_default();
    match std::process::Command::new(&exe).args(&args).current_dir(&cwd).creation_flags(NO_WINDOW | BREAKAWAY).spawn() {
        Ok(c) => {
            info!("main", "restarting: a fresh agent is starting (pid {})", c.id());
            return;
        }
        Err(e) => info!("main", "restarting: can't leave the job ({e}); starting the fresh agent through WMI"),
    }
    let line = std::iter::once(format!("\"{}\"", exe.display())).chain(args.iter().map(|a| format!("\"{a}\""))).collect::<Vec<_>>().join(" ");
    let script = format!("$r = Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{{CommandLine={}; CurrentDirectory={}}}; exit $r.ReturnValue",
                         ps_quote(&line), ps_quote(&cwd.to_string_lossy()));
    match std::process::Command::new(crate::util::sys_exe("powershell")).args(["-NoProfile", "-NonInteractive", "-Command", &script])
        .creation_flags(NO_WINDOW).status() {
        Ok(s) if s.success() => info!("main", "restarting: a fresh agent is starting (WMI)"),
        other => error!("main", "restart failed ({other:?}): start Raphael again by hand"),
    }
}
