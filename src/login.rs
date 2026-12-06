use crate::config::home_dir;
use std::fs;
use std::path::{Component, Path, PathBuf};

const LABEL: &str = "com.chiphan.screen-nap";

fn plist_path() -> Result<PathBuf, String> {
    home_dir()
        .map(|home| home.join(format!("Library/LaunchAgents/{LABEL}.plist")))
        .ok_or_else(|| "HOME is not set".to_string())
}

fn escape_xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn plist_text(exe: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{LABEL}</string>
    <key>ProgramArguments</key>
    <array>
        <string>{}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>LimitLoadToSessionType</key>
    <string>Aqua</string>
    <key>ProcessType</key>
    <string>Interactive</string>
</dict>
</plist>
"#,
        escape_xml(exe)
    )
}

fn check_target(exe: &Path) -> Result<(), String> {
    let in_target = exe
        .components()
        .any(|c| matches!(c, Component::Normal(part) if part == "target"));
    if in_target {
        Err("Run `cargo install --path .` first, then enable this from the installed app".into())
    } else {
        Ok(())
    }
}

pub fn is_enabled() -> bool {
    plist_path().is_ok_and(|path| path.exists())
}

pub fn enable() -> Result<(), String> {
    let exe = std::env::current_exe()
        .and_then(fs::canonicalize)
        .map_err(|e| e.to_string())?;
    check_target(&exe)?;
    let exe = exe
        .to_str()
        .ok_or_else(|| "executable path is not valid UTF-8".to_string())?;
    let path = plist_path()?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    fs::write(path, plist_text(exe)).map_err(|e| e.to_string())
}

pub fn disable() -> Result<(), String> {
    match fs::remove_file(plist_path()?) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plist_contains_required_keys() {
        let text = plist_text("/Users/x/.cargo/bin/screen-nap");
        assert!(text.contains("<string>com.chiphan.screen-nap</string>"));
        assert!(text.contains("<string>/Users/x/.cargo/bin/screen-nap</string>"));
        assert!(text.contains("<key>RunAtLoad</key>\n    <true/>"));
        assert!(text.contains("<key>LimitLoadToSessionType</key>\n    <string>Aqua</string>"));
        assert!(text.contains("<key>ProcessType</key>\n    <string>Interactive</string>"));
        assert!(!text.contains("KeepAlive"));
    }

    #[test]
    fn plist_escapes_xml_in_path() {
        let text = plist_text("/a&b/<c>/\"d\"");
        assert!(text.contains("<string>/a&amp;b/&lt;c&gt;/&quot;d&quot;</string>"));
    }

    #[test]
    fn refuses_target_dir_exe() {
        let err = check_target(Path::new("/Users/x/screen-nap/target/release/screen-nap"));
        assert!(err.unwrap_err().contains("cargo install --path ."));
    }

    #[test]
    fn accepts_installed_exe() {
        assert!(check_target(Path::new("/Users/x/.cargo/bin/screen-nap")).is_ok());
        assert!(check_target(Path::new("/Users/x/targets/screen-nap")).is_ok());
    }
}
