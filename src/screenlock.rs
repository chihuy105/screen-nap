use crate::idle::run_checked;
use crate::osascript::{self, Outcome};
use std::io::Write;
use std::process::{Command, Stdio};

const SYSADMINCTL: &str = "/usr/sbin/sysadminctl";
const PASSWORD_DIALOG: &str = "display dialog \"Enter your Mac login password to change whether a password is required after the screen turns off.\" default answer \"\" with hidden answer with title \"Screen Nap\" with icon caution buttons {\"Cancel\", \"Change\"} default button \"Change\" cancel button \"Cancel\"\ntext returned of result";

fn parse_status(output: &str) -> Result<bool, String> {
    if output.contains("Unknown state") {
        Err("unknown screen lock state".to_string())
    } else if output.contains("screenLock is off") {
        Ok(false)
    } else if output.contains("screenLock delay is") {
        Ok(true)
    } else {
        Err("cannot read the screen lock state".to_string())
    }
}

pub fn status() -> Result<bool, String> {
    let out = run_checked(Command::new(SYSADMINCTL).args(["-screenLock", "status"]))?;
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    );
    parse_status(&text)
}

pub fn set(on: bool, password: &str) -> Result<(), String> {
    let mode = if on { "immediate" } else { "off" };
    let mut child = Command::new(SYSADMINCTL)
        .args(["-screenLock", mode, "-password", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut line = Vec::with_capacity(password.len() + 1);
    line.extend_from_slice(password.as_bytes());
    line.push(b'\n');
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&line);
    }
    line.fill(0);
    std::hint::black_box(&line);
    let _ = child.wait_with_output();
    if status()? == on {
        Ok(())
    } else {
        Err("password not accepted".to_string())
    }
}

pub fn apply(on: bool) -> Outcome {
    let password = match osascript::run_text(PASSWORD_DIALOG) {
        Ok(password) => password,
        Err(outcome) => return outcome,
    };
    let result = set(on, &password);
    osascript::wipe(password);
    match result {
        Ok(()) => Outcome::Done,
        Err(e) => Outcome::Failed(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn immediate_and_timed_delays_are_checked() {
        assert_eq!(parse_status("screenLock delay is immediate"), Ok(true));
        assert_eq!(parse_status("screenLock delay is 300 seconds"), Ok(true));
    }

    #[test]
    fn off_is_unchecked() {
        assert_eq!(parse_status("screenLock is off"), Ok(false));
    }

    #[test]
    fn unknown_state_is_an_error() {
        assert!(parse_status("Unknown state for screenLock (foo)").is_err());
        assert!(parse_status("").is_err());
    }

    #[test]
    fn nslog_prefix_is_ignored() {
        let line =
            "2026-12-07 07:56:40.576 sysadminctl[33895:27110509] screenLock delay is immediate\n";
        assert_eq!(parse_status(line), Ok(true));
        let off = "2026-12-07 07:56:40.576 sysadminctl[33895:27110509] screenLock is off\n";
        assert_eq!(parse_status(off), Ok(false));
        let unknown = "2026-12-07 07:56:40.576 sysadminctl[1:2] Unknown state for screenLock (x)\n";
        assert!(parse_status(unknown).is_err());
    }

    #[test]
    fn dialog_script_has_no_interpolation_and_reads_the_answer() {
        assert!(PASSWORD_DIALOG.contains("with hidden answer"));
        assert!(PASSWORD_DIALOG.ends_with("\ntext returned of result"));
    }

    #[test]
    #[ignore = "runs sysadminctl read-only; run with --ignored"]
    fn real_status_is_readable() {
        let state = status().expect("read screen lock state");
        eprintln!("screen lock checked: {state}");
    }
}
