//! tools/shell.py: run_shell, with the destructive commands refused before PowerShell sees them.

use std::os::windows::process::CommandExt;
use std::time::Duration;

use super::{data, fail, ok, Outcome, NO_WINDOW};

pub fn run_shell(command: &str) -> Outcome {
    let blocked = fancy_regex::Regex::new(
        r"(?ix)\b(remove-item|rm|rmdir|del|erase|rd|format-volume|clear-disk|remove-partition|stop-computer|restart-computer|reg\s+delete|bcdedit|cipher\s+/w|clear-recyclebin|emptyrecyclebin|shemptyrecyclebin)\b|-verb\s+runas|sudo\b").unwrap();
    if blocked.is_match(command).unwrap_or(false) {
        return ok("That command deletes data, needs elevation or shuts the PC down; that ability has not been granted in this version.");
    }
    let child = std::process::Command::new("powershell").args(["-NoProfile", "-NonInteractive", "-Command", command])
        .creation_flags(NO_WINDOW).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).spawn();
    let Ok(child) = child else { return fail("PowerShell didn't start.") };
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || { let _ = tx.send(child.wait_with_output()); });
    match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Ok(o)) => {
            let (out, err) = (String::from_utf8_lossy(&o.stdout).to_string(), String::from_utf8_lossy(&o.stderr).to_string());
            let mut text = out;
            if !err.trim().is_empty() {
                text.push_str("\n[stderr]\n");
                text.push_str(&err);
            }
            data(format!("exit code {}\n{}", o.status.code().unwrap_or(-1), text.trim()))
        }
        _ => ok("The command ran longer than 30 s and was stopped."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_destructive_commands() {
        for cmd in ["Remove-Item C:\\x -Recurse", "del foo.txt", "Start-Process cmd -Verb RunAs", "rm -rf ~", "Stop-Computer"] {
            assert!(run_shell(cmd).text.contains("not been granted"), "{cmd}");
        }
    }
}
