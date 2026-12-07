use std::process::{Command, Output};

pub const UNKNOWN_BLOCKER: &str = "unknown (pmset failed)";

const DISPLAY_ASSERTIONS: [&str; 2] = ["PreventUserIdleDisplaySleep", "NoDisplaySleepAssertion"];
const OWNER_SECTION: &str = "Listed by owning process:";

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    fn CGMainDisplayID() -> u32;
    fn CGDisplayIsAsleep(display: u32) -> u32;
}

const HID_SYSTEM_STATE: i32 = 1;
const ANY_INPUT_EVENT: u32 = !0;

pub fn idle_seconds() -> f64 {
    unsafe { CGEventSourceSecondsSinceLastEventType(HID_SYSTEM_STATE, ANY_INPUT_EVENT) }
}

pub fn main_display_id() -> u32 {
    unsafe { CGMainDisplayID() }
}

pub fn display_asleep() -> bool {
    unsafe { CGDisplayIsAsleep(main_display_id()) != 0 }
}

fn parse_blockers(output: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let Some((_, listed)) = output.split_once(OWNER_SECTION) else {
        return names;
    };
    for line in listed.lines() {
        let Some(rest) = line.trim_start().strip_prefix("pid ") else {
            continue;
        };
        let Some((head, details)) = rest.split_once("): [") else {
            continue;
        };
        let Some((_, name)) = head.split_once('(') else {
            continue;
        };
        let assertion = details.split_whitespace().nth(2).unwrap_or_default();
        if DISPLAY_ASSERTIONS.contains(&assertion) && !names.iter().any(|n| n == name) {
            names.push(name.to_string());
        }
    }
    names
}

pub fn display_blockers() -> Vec<String> {
    match Command::new("pmset").args(["-g", "assertions"]).output() {
        Ok(out) if out.status.success() => parse_blockers(&String::from_utf8_lossy(&out.stdout)),
        _ => vec![UNKNOWN_BLOCKER.to_string()],
    }
}

pub fn run_checked(command: &mut Command) -> Result<Output, String> {
    let out = command.output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(out)
    } else {
        let text = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(if text.is_empty() {
            format!("exited with {}", out.status)
        } else {
            text
        })
    }
}

pub fn sleep_display_now() -> Result<(), String> {
    run_checked(Command::new("pmset").arg("displaysleepnow")).map(|_| ())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Response {
    Sleep,
    Dim,
    Blocked(Vec<String>),
}

pub fn respond_when_due(holders: &[String], ignore: &[String]) -> Response {
    if holders.is_empty() {
        return Response::Sleep;
    }
    let others: Vec<String> = holders
        .iter()
        .filter(|name| !ignore.contains(name))
        .cloned()
        .collect();
    if others.is_empty() {
        Response::Dim
    } else {
        Response::Blocked(others)
    }
}

pub fn respond_manually(holders: &[String], ignore: &[String]) -> Response {
    if holders.iter().any(|name| ignore.contains(name)) {
        Response::Dim
    } else {
        Response::Sleep
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tick {
    Idle,
    Due,
}

#[derive(Debug)]
pub struct Watcher {
    armed: bool,
    last_wake: Option<f64>,
    was_asleep: bool,
}

impl Default for Watcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Watcher {
    pub fn new() -> Self {
        Self {
            armed: true,
            last_wake: None,
            was_asleep: false,
        }
    }

    pub fn tick(
        &mut self,
        now: f64,
        idle: f64,
        asleep: bool,
        enabled: bool,
        threshold: f64,
    ) -> Tick {
        if self.was_asleep && !asleep {
            self.last_wake = Some(now);
            self.armed = true;
        }
        self.was_asleep = asleep;
        if asleep {
            return Tick::Idle;
        }
        let effective = match self.last_wake {
            Some(wake) => idle.min(now - wake),
            None => idle,
        };
        if effective < threshold {
            self.armed = true;
        }
        if enabled && self.armed && effective >= threshold {
            Tick::Due
        } else {
            Tick::Idle
        }
    }

    pub fn mark_fired(&mut self) {
        self.armed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUSTDESK_DISPLAY: &str = r#"   pid 44253(RustDesk): [0x0004d26b00059e98] 00:26:58 PreventUserIdleDisplaySleep named: "User requested"  "#;
    const RUSTDESK_SYSTEM: &str = r#"   pid 44253(RustDesk): [0x0004d26b00019e99] 00:26:58 PreventUserIdleSystemSleep named: "User requested"  "#;
    const COREAUDIO_DISPLAY: &str = r#"   pid 123(coreaudiod): [0x0004d26b00059e11] 00:01:02 NoDisplaySleepAssertion named: "com.apple.audio.context1.preventuseridledisplaysleep"  "#;

    fn listing(lines: &[&str]) -> String {
        format!(
            "Assertion status system-wide:\n   PreventUserIdleDisplaySleep    1\n{OWNER_SECTION}\n{}\nKernel Assertions: 0x100=MAGICWAKE\n   id=557  level=255 owner=en0\n",
            lines.join("\n")
        )
    }

    #[test]
    fn parses_display_assertion_owner() {
        assert_eq!(parse_blockers(&listing(&[RUSTDESK_DISPLAY])), ["RustDesk"]);
    }

    #[test]
    fn ignores_system_sleep_assertion() {
        assert!(parse_blockers(&listing(&[RUSTDESK_SYSTEM])).is_empty());
    }

    #[test]
    fn parses_coreaudiod_display_line() {
        assert_eq!(
            parse_blockers(&listing(&[RUSTDESK_SYSTEM, COREAUDIO_DISPLAY])),
            ["coreaudiod"]
        );
    }

    #[test]
    fn empty_output_has_no_blockers() {
        assert!(parse_blockers("").is_empty());
    }

    #[test]
    fn duplicate_owners_listed_once() {
        assert_eq!(
            parse_blockers(&listing(&[RUSTDESK_DISPLAY, RUSTDESK_DISPLAY])),
            ["RustDesk"]
        );
    }

    #[test]
    fn name_with_parentheses_is_kept() {
        let line = r#"   pid 9(Helper (Renderer)): [0x01] 00:00:01 PreventUserIdleDisplaySleep named: "x"  "#;
        assert_eq!(parse_blockers(&listing(&[line])), ["Helper (Renderer)"]);
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn due_with_no_holders_sleeps_the_display() {
        assert_eq!(
            respond_when_due(&[], &names(&["RustDesk"])),
            Response::Sleep
        );
    }

    #[test]
    fn due_with_only_ignored_holders_dims() {
        assert_eq!(
            respond_when_due(&names(&["RustDesk"]), &names(&["RustDesk"])),
            Response::Dim
        );
    }

    #[test]
    fn due_with_another_holder_is_blocked() {
        assert_eq!(
            respond_when_due(&names(&["RustDesk", "zoom.us"]), &names(&["RustDesk"])),
            Response::Blocked(names(&["zoom.us"]))
        );
    }

    #[test]
    fn manual_dims_whenever_an_ignored_holder_is_active() {
        let ignore = names(&["RustDesk"]);
        assert_eq!(
            respond_manually(&names(&["RustDesk"]), &ignore),
            Response::Dim
        );
        assert_eq!(
            respond_manually(&names(&["RustDesk", "zoom.us"]), &ignore),
            Response::Dim
        );
        assert_eq!(
            respond_manually(&names(&["zoom.us"]), &ignore),
            Response::Sleep
        );
        assert_eq!(respond_manually(&[], &ignore), Response::Sleep);
    }

    const T: f64 = 300.0;

    #[test]
    fn fires_once_at_threshold_until_input() {
        let mut w = Watcher::new();
        assert_eq!(w.tick(0.0, 299.0, false, true, T), Tick::Idle);
        assert_eq!(w.tick(5.0, 300.0, false, true, T), Tick::Due);
        w.mark_fired();
        assert_eq!(w.tick(10.0, 305.0, false, true, T), Tick::Idle);
        assert_eq!(w.tick(15.0, 310.0, false, true, T), Tick::Idle);
    }

    #[test]
    fn rearms_after_input() {
        let mut w = Watcher::new();
        assert_eq!(w.tick(0.0, 300.0, false, true, T), Tick::Due);
        w.mark_fired();
        assert_eq!(w.tick(5.0, 2.0, false, true, T), Tick::Idle);
        assert_eq!(w.tick(400.0, 300.0, false, true, T), Tick::Due);
    }

    #[test]
    fn rearms_after_wake_without_input() {
        let mut w = Watcher::new();
        assert_eq!(w.tick(0.0, 300.0, false, true, T), Tick::Due);
        w.mark_fired();
        assert_eq!(w.tick(5.0, 305.0, true, true, T), Tick::Idle);
        assert_eq!(w.tick(100.0, 400.0, false, true, T), Tick::Idle);
        assert_eq!(w.tick(399.0, 699.0, false, true, T), Tick::Idle);
        assert_eq!(w.tick(400.0, 700.0, false, true, T), Tick::Due);
    }

    #[test]
    fn never_fires_while_asleep_or_disabled() {
        let mut w = Watcher::new();
        assert_eq!(w.tick(0.0, 1000.0, true, true, T), Tick::Idle);
        assert_eq!(w.tick(5.0, 1005.0, true, true, T), Tick::Idle);
        assert_eq!(w.tick(10.0, 1010.0, false, false, T), Tick::Idle);
    }

    #[test]
    fn threshold_change_applies_next_tick() {
        let mut w = Watcher::new();
        assert_eq!(w.tick(0.0, 120.0, false, true, T), Tick::Idle);
        assert_eq!(w.tick(5.0, 125.0, false, true, 60.0), Tick::Due);
    }
}
