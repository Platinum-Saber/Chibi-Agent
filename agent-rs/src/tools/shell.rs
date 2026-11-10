//! tools/shell.py: run_shell, with the destructive commands refused before PowerShell sees them.

use super::{data, fail, ok, run_capture, Outcome};

pub fn run_shell(command: &str) -> Outcome {
    let blocked = fancy_regex::Regex::new(
        r"(?ix)\b(remove-item|rm|rmdir|del|erase|rd|format-volume|clear-disk|remove-partition|stop-computer|restart-computer|reg\s+delete|bcdedit|cipher\s+/w|clear-recyclebin|emptyrecyclebin|shemptyrecyclebin)\b|-verb\s+runas|sudo\b").unwrap();
    if blocked.is_match(command).unwrap_or(false) {
        return ok("That command deletes data, needs elevation or shuts the PC down; that ability has not been granted in this version.");
    }
    match run_capture("powershell", &["-NoProfile", "-NonInteractive", "-Command", command], 30) {
        Ok(Some(o)) => {
            let mut text = o.stdout;
            if !o.stderr.trim().is_empty() {
                text.push_str("\n[stderr]\n");
                text.push_str(&o.stderr);
            }
            data(format!("exit code {}\n{}", o.code, text.trim()))
        }
        Ok(None) => ok("The command ran longer than 30 s and was stopped."),
        Err(_) => fail("PowerShell didn't start."),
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
