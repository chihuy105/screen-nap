use crate::idle::run_checked;
use std::process::Command;

const OSASCRIPT: &str = "/usr/bin/osascript";
const CANCELLED_MARKERS: [&str; 2] = ["(-128)", "User canceled"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Cancelled,
    Failed(String),
}

pub fn escape_applescript(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

fn strip_trailing_newline(text: &mut String) {
    if text.ends_with('\n') {
        text.pop();
    }
}

pub fn wipe(text: String) {
    let mut bytes = text.into_bytes();
    bytes.fill(0);
    std::hint::black_box(&bytes);
}

fn classify(error: String) -> Outcome {
    if CANCELLED_MARKERS
        .iter()
        .any(|marker| error.contains(marker))
    {
        Outcome::Cancelled
    } else {
        Outcome::Failed(error)
    }
}

pub fn run_text(script: &str) -> Result<String, Outcome> {
    let out = run_checked(Command::new(OSASCRIPT).args(["-e", script])).map_err(classify)?;
    match String::from_utf8(out.stdout) {
        Ok(mut text) => {
            strip_trailing_newline(&mut text);
            Ok(text)
        }
        Err(e) => {
            let mut bytes = e.into_bytes();
            bytes.fill(0);
            std::hint::black_box(&bytes);
            Err(Outcome::Failed("osascript returned invalid text".into()))
        }
    }
}

pub fn run(script: &str) -> Outcome {
    match run_text(script) {
        Ok(text) => {
            wipe(text);
            Outcome::Done
        }
        Err(outcome) => outcome,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applescript_escaping() {
        assert_eq!(escape_applescript(r#"a\b"c"#), r#"a\\b\"c"#);
    }

    #[test]
    fn strips_exactly_one_trailing_newline() {
        let mut text = "  pass word  \n".to_string();
        strip_trailing_newline(&mut text);
        assert_eq!(text, "  pass word  ");
        let mut text = "a\n\n".to_string();
        strip_trailing_newline(&mut text);
        assert_eq!(text, "a\n");
        let mut text = "abc".to_string();
        strip_trailing_newline(&mut text);
        assert_eq!(text, "abc");
    }

    #[test]
    fn cancel_markers_are_recognised() {
        let cancelled = "execution error: User canceled. (-128)".to_string();
        assert_eq!(classify(cancelled), Outcome::Cancelled);
        assert_eq!(classify("boom (-128)".into()), Outcome::Cancelled);
        assert_eq!(
            classify("some other error".into()),
            Outcome::Failed("some other error".into())
        );
    }
}
