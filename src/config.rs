use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub enabled: bool,
    pub minutes: u32,
    pub ignore: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dimmed_from: Option<f32>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            minutes: 5,
            ignore: vec!["RustDesk".into()],
            dimmed_from: None,
        }
    }
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub fn app_dir() -> Option<PathBuf> {
    home_dir().map(|home| home.join("Library/Application Support/screen-nap"))
}

fn config_path() -> Option<PathBuf> {
    app_dir().map(|dir| dir.join("config.json"))
}

fn parse(text: &str) -> Config {
    serde_json::from_str(text).unwrap_or_default()
}

pub fn load() -> Config {
    config_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .map(|text| parse(&text))
        .unwrap_or_default()
}

pub fn save(config: &Config) -> io::Result<()> {
    let dir = app_dir().ok_or_else(|| io::Error::other("HOME is not set"))?;
    fs::create_dir_all(&dir)?;
    let json = serde_json::to_string_pretty(config).map_err(io::Error::other)?;
    let tmp = dir.join("config.json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, dir.join("config.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_json_gives_defaults() {
        assert_eq!(parse("{}"), Config::default());
        assert_eq!(parse(""), Config::default());
    }

    #[test]
    fn corrupt_json_gives_defaults() {
        assert_eq!(parse("{not json"), Config::default());
        assert_eq!(parse(r#"{"minutes":"five"}"#), Config::default());
    }

    #[test]
    fn round_trip() {
        let config = Config {
            enabled: false,
            minutes: 15,
            ignore: vec!["RustDesk".into(), "Zoom".into()],
            dimmed_from: Some(0.6),
        };
        let json = serde_json::to_string_pretty(&config).unwrap();
        assert_eq!(parse(&json), config);
    }

    #[test]
    fn partial_json_keeps_other_defaults() {
        let config = parse(r#"{"minutes": 10}"#);
        assert_eq!(config.minutes, 10);
        assert!(config.enabled);
        assert_eq!(config.ignore, vec!["RustDesk".to_string()]);
    }
}
