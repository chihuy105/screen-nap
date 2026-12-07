use crate::idle::run_checked;
use std::process::Command;

pub const LOW_BATTERY_PERCENT: u8 = 20;

const PMSET: &str = "/usr/bin/pmset";
const SUDO: &str = "/usr/bin/sudo";
const SUDOERS_FILE: &str = "/etc/sudoers.d/screen-nap";
const SUDOERS_TMP: &str = "/etc/sudoers.d/.screen-nap.tmp";
const CANCELLED_MARKERS: [&str; 2] = ["(-128)", "User canceled"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Battery {
    pub on_battery: bool,
    pub percent: u8,
}

impl Battery {
    pub fn is_low(&self) -> bool {
        self.on_battery && self.percent < LOW_BATTERY_PERCENT
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Cancelled,
    Failed(String),
}

pub fn may_turn_on(battery: &Battery) -> bool {
    !battery.is_low()
}

pub fn should_auto_off(sleep_disabled: bool, battery: &Battery) -> bool {
    sleep_disabled && battery.is_low()
}

fn parse_sleep_disabled(output: &str) -> Result<bool, String> {
    output
        .lines()
        .find_map(|line| {
            let mut tokens = line.split_whitespace();
            (tokens.next() == Some("SleepDisabled")).then(|| tokens.next())
        })
        .ok_or_else(|| "SleepDisabled not reported by pmset".to_string())
        .and_then(|value| match value {
            Some("0") => Ok(false),
            Some("1") => Ok(true),
            _ => Err("unexpected SleepDisabled value".to_string()),
        })
}

fn parse_battery(output: &str) -> Result<Battery, String> {
    let on_battery = output
        .lines()
        .next()
        .is_some_and(|line| line.contains("'Battery Power'"));
    let percent = output
        .lines()
        .find(|line| line.contains("InternalBattery"))
        .and_then(|line| line.split_once('%'))
        .and_then(|(head, _)| head.rsplit(|c: char| !c.is_ascii_digit()).next())
        .and_then(|digits| digits.parse::<u8>().ok());
    match percent {
        Some(percent) => Ok(Battery {
            on_battery,
            percent,
        }),
        None if !on_battery => Ok(Battery {
            on_battery: false,
            percent: 100,
        }),
        None => Err("cannot read the battery percentage".to_string()),
    }
}

fn valid_user(user: &str) -> bool {
    !user.is_empty()
        && user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn sudoers_line(user: &str) -> Result<String, String> {
    if !valid_user(user) {
        return Err(format!("unsupported user name: {user}"));
    }
    Ok(format!(
        "{user} ALL=(root) NOPASSWD: {PMSET} -a disablesleep 0, {PMSET} -a disablesleep 1"
    ))
}

fn escape_applescript(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn setup_script(line: &str) -> String {
    let shell = format!(
        "umask 0337; printf '%s\\n' '{line}' > {SUDOERS_TMP} && /usr/sbin/visudo -cf {SUDOERS_TMP} && /bin/mv -f {SUDOERS_TMP} {SUDOERS_FILE} || {{ /bin/rm -f {SUDOERS_TMP}; exit 1; }}"
    );
    format!(
        "do shell script \"{}\" with administrator privileges",
        escape_applescript(&shell)
    )
}

fn stdout_of(command: &mut Command) -> Result<String, String> {
    run_checked(command).map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
}

pub fn sleep_disabled() -> Result<bool, String> {
    parse_sleep_disabled(&stdout_of(Command::new(PMSET).arg("-g"))?)
}

pub fn battery() -> Result<Battery, String> {
    parse_battery(&stdout_of(Command::new(PMSET).args(["-g", "batt"]))?)
}

pub fn rule_allows() -> bool {
    Command::new(SUDO)
        .args(["-n", "-l", PMSET, "-a", "disablesleep", "1"])
        .output()
        .is_ok_and(|out| out.status.success())
}

pub fn set(on: bool) -> Result<(), String> {
    let value = if on { "1" } else { "0" };
    run_checked(Command::new(SUDO).args(["-n", PMSET, "-a", "disablesleep", value]))?;
    if sleep_disabled()? == on {
        Ok(())
    } else {
        Err("pmset did not change SleepDisabled".to_string())
    }
}

fn run_setup() -> Outcome {
    let line = match stdout_of(Command::new("/usr/bin/id").arg("-un"))
        .and_then(|user| sudoers_line(user.trim()))
    {
        Ok(line) => line,
        Err(e) => return Outcome::Failed(e),
    };
    match run_checked(Command::new("/usr/bin/osascript").args(["-e", &setup_script(&line)])) {
        Ok(_) => Outcome::Done,
        Err(e) if CANCELLED_MARKERS.iter().any(|marker| e.contains(marker)) => Outcome::Cancelled,
        Err(e) => Outcome::Failed(e),
    }
}

pub fn apply(on: bool) -> Outcome {
    if !rule_allows() {
        match run_setup() {
            Outcome::Done if rule_allows() => {}
            Outcome::Done => return Outcome::Failed("lid rule not active".to_string()),
            other => return other,
        }
    }
    match set(on) {
        Ok(()) => Outcome::Done,
        Err(e) => Outcome::Failed(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BATTERY_OUT: &str = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=22872163)\t100%; discharging; 6:10 remaining present: true\n";

    #[test]
    fn sleep_disabled_with_tabs() {
        assert_eq!(parse_sleep_disabled(" SleepDisabled\t\t0\n"), Ok(false));
        assert_eq!(parse_sleep_disabled(" SleepDisabled\t\t1\n"), Ok(true));
    }

    #[test]
    fn sleep_disabled_with_spaces_among_other_lines() {
        let out = "System-wide power settings:\nCurrently in use:\n standby 1\n SleepDisabled         1\n sleep 1\n";
        assert_eq!(parse_sleep_disabled(out), Ok(true));
    }

    #[test]
    fn sleep_disabled_missing_is_an_error() {
        assert!(parse_sleep_disabled(" sleep 1\n").is_err());
        assert!(parse_sleep_disabled("").is_err());
        assert!(parse_sleep_disabled(" SleepDisabled\n").is_err());
    }

    #[test]
    fn battery_discharging() {
        assert_eq!(
            parse_battery(BATTERY_OUT),
            Ok(Battery {
                on_battery: true,
                percent: 100
            })
        );
    }

    #[test]
    fn battery_on_ac() {
        let out = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=22872163)\t85%; charging; 0:40 remaining present: true\n";
        assert_eq!(
            parse_battery(out),
            Ok(Battery {
                on_battery: false,
                percent: 85
            })
        );
    }

    #[test]
    fn battery_missing_counts_as_not_on_battery() {
        let out = "Now drawing from 'AC Power'\n";
        assert_eq!(
            parse_battery(out),
            Ok(Battery {
                on_battery: false,
                percent: 100
            })
        );
    }

    #[test]
    fn battery_power_without_percentage_is_an_error() {
        assert!(parse_battery("Now drawing from 'Battery Power'\n").is_err());
    }

    #[test]
    fn low_battery_decisions() {
        let low = Battery {
            on_battery: true,
            percent: 19,
        };
        let edge = Battery {
            on_battery: true,
            percent: 20,
        };
        let low_on_ac = Battery {
            on_battery: false,
            percent: 5,
        };
        assert!(!may_turn_on(&low));
        assert!(may_turn_on(&edge));
        assert!(may_turn_on(&low_on_ac));
        assert!(should_auto_off(true, &low));
        assert!(!should_auto_off(false, &low));
        assert!(!should_auto_off(true, &edge));
        assert!(!should_auto_off(true, &low_on_ac));
    }

    #[test]
    fn username_validation() {
        assert!(valid_user("chi.phan"));
        assert!(valid_user("a_b-C9"));
        for bad in ["", "a b", "a;b", "a'b", "a\"b", "a\nb"] {
            assert!(!valid_user(bad), "{bad:?}");
        }
    }

    #[test]
    fn sudoers_line_is_exact() {
        assert_eq!(
            sudoers_line("chi.phan").unwrap(),
            "chi.phan ALL=(root) NOPASSWD: /usr/bin/pmset -a disablesleep 0, /usr/bin/pmset -a disablesleep 1"
        );
        assert!(sudoers_line("a b").is_err());
    }

    #[test]
    fn script_embeds_line_and_escapes() {
        let line = sudoers_line("chi.phan").unwrap();
        let script = setup_script(&line);
        assert!(script.starts_with("do shell script \""));
        assert!(script.ends_with("\" with administrator privileges"));
        assert!(script.contains(&format!("'{line}'")));
        assert!(script.contains("umask 0337; printf '%s\\\\n'"));
        assert!(script.contains("/usr/sbin/visudo -cf /etc/sudoers.d/.screen-nap.tmp"));
        assert!(
            script.contains("/bin/mv -f /etc/sudoers.d/.screen-nap.tmp /etc/sudoers.d/screen-nap")
        );
        assert!(script.contains("|| { /bin/rm -f /etc/sudoers.d/.screen-nap.tmp; exit 1; }"));
    }

    #[test]
    fn applescript_escaping() {
        assert_eq!(escape_applescript(r#"a\b"c"#), r#"a\\b\"c"#);
    }
}
