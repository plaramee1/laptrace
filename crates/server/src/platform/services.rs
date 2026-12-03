//! Background helpers that run beside the server (the pit-wall launcher, the
//! voice sidecar): systemd user units on Linux, Task Scheduler tasks started
//! at logon on Windows (deploy/windows/pitwall-launcher.ps1; #263).
//!
//! Names are given the Linux way ("laptrace-pitwall.service",
//! "laptrace-voice"); on Windows the task is the same name without ".service".

/// Who to ask, for messages: "systemd", "Task Scheduler".
pub const MANAGER: &str = if cfg!(windows) { "Task Scheduler" } else { "systemd" };

fn task_name(unit: &str) -> &str {
    unit.strip_suffix(".service").unwrap_or(unit)
}

/// The command that restarts `unit`, for a health "fix" line.
pub fn restart_command(unit: &str) -> String {
    if cfg!(windows) {
        let t = task_name(unit);
        format!("Stop-ScheduledTask {t}; Start-ScheduledTask {t}")
    } else {
        format!("systemctl --user restart {unit}")
    }
}

/// Linux: what `systemctl --user is-active` prints ("active", "inactive",
/// "failed", …). Windows: the task's state in the same words ("active" while
/// it runs, "inactive" when ready but not running, "disabled", "" when there
/// is no such task).
pub fn state(unit: &str) -> Result<String, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let script = format!("(Get-ScheduledTask -TaskName '{}' -ErrorAction SilentlyContinue).State", task_name(unit));
        let out = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| e.to_string())?;
        Ok(task_state(&String::from_utf8_lossy(&out.stdout)))
    }
    #[cfg(not(windows))]
    {
        let out = std::process::Command::new("systemctl").args(["--user", "is-active", unit]).output().map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }
}

/// A ScheduledTask State (an enum name, the same in every Windows language)
/// in systemd's words.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn task_state(ps: &str) -> String {
    match ps.trim() {
        "Running" => "active",
        "Queued" => "activating",
        "Ready" => "inactive",
        "Disabled" => "disabled",
        "" => "",
        _ => "unknown",
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_states() {
        assert_eq!(task_state("Running\r\n"), "active");
        assert_eq!(task_state("Ready"), "inactive");
        assert_eq!(task_state("Disabled"), "disabled");
        assert_eq!(task_state(""), "");
        assert_eq!(task_state("Weird"), "unknown");
    }

    #[test]
    fn restart_lines() {
        if cfg!(windows) {
            assert_eq!(restart_command("laptrace-pitwall.service"), "Stop-ScheduledTask laptrace-pitwall; Start-ScheduledTask laptrace-pitwall");
        } else {
            assert_eq!(restart_command("laptrace-voice"), "systemctl --user restart laptrace-voice");
        }
    }
}
