//! File locations and small file helpers shared by the tray and the window.

use crate::core::{Config, Status};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

/// %APPDATA%\edition-xs  (config, status, log, commands)
pub fn app_dir() -> PathBuf {
    let base = std::env::var("APPDATA").unwrap_or_else(|_| ".".into());
    let d = PathBuf::from(base).join("edition-xs");
    let _ = fs::create_dir_all(&d);
    d
}

pub fn config_path() -> PathBuf {
    app_dir().join("config.toml")
}
pub fn status_path() -> PathBuf {
    app_dir().join("status.json")
}
pub fn cmd_path() -> PathBuf {
    app_dir().join("commands.txt")
}
pub fn testing_flag() -> PathBuf {
    app_dir().join("hearing-test.flag")
}
pub fn log_path() -> PathBuf {
    app_dir().join("log.txt")
}

pub fn log(msg: &str) {
    let p = log_path();
    if fs::metadata(&p).map(|m| m.len() > 256 * 1024).unwrap_or(false) {
        let _ = fs::remove_file(&p);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&p) {
        let t = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let _ = writeln!(f, "[{t}] {msg}");
    }
}

pub fn load_config() -> Config {
    let p = config_path();
    match fs::read_to_string(&p) {
        Ok(t) => match toml::from_str::<Config>(&t) {
            Ok(c) => c,
            Err(e) => {
                log(&format!("config.toml has an error, using defaults: {e}"));
                Config::default()
            }
        },
        Err(_) => {
            let c = Config::default();
            save_config(&c);
            c
        }
    }
}

pub fn save_config(c: &Config) {
    if let Ok(t) = toml::to_string_pretty(c) {
        let header = "# Edition XS settings. Edit, save, and the tray app reloads within a second.\n\
                      # Delete this file to get the defaults back.\n\n";
        let _ = fs::write(config_path(), format!("{header}{t}"));
    }
}

pub fn mtime(p: &PathBuf) -> Option<SystemTime> {
    fs::metadata(p).and_then(|m| m.modified()).ok()
}

pub fn read_status() -> Status {
    fs::read_to_string(status_path())
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn write_status(s: &Status) {
    if let Ok(t) = serde_json::to_string_pretty(s) {
        let _ = fs::write(status_path(), t);
    }
}

/// Window -> tray command (one per line).
pub fn send_command(cmd: &str) {
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(cmd_path()) {
        let _ = writeln!(f, "{cmd}");
    }
}

pub fn take_commands() -> Vec<String> {
    let p = cmd_path();
    match fs::read_to_string(&p) {
        Ok(t) => {
            let _ = fs::remove_file(&p);
            t.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
        }
        Err(_) => vec![],
    }
}

/// The hearing-test window refreshes this flag every second while a test runs.
pub fn testing_active() -> bool {
    mtime(&testing_flag())
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .map(|age| age < Duration::from_secs(6))
        .unwrap_or(false)
}
