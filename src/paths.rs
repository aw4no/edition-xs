//! File locations and small file helpers shared by the tray and the window.

use crate::core::{Config, Status};
use crate::win;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
fn status_path() -> PathBuf {
    app_dir().join("status.json")
}
fn cmd_path() -> PathBuf {
    app_dir().join("commands.txt")
}
/// Touched every second while the hearing test plays.
pub fn testing_flag() -> PathBuf {
    app_dir().join("hearing-test.flag")
}
/// Touched every two seconds while the window is open, so the tray sends live status.
pub fn window_flag() -> PathBuf {
    app_dir().join("window.flag")
}
pub fn log_path() -> PathBuf {
    app_dir().join("log.txt")
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

pub fn log(msg: &str) {
    let p = log_path();
    if fs::metadata(&p).map(|m| m.len() > 256 * 1024).unwrap_or(false) {
        let _ = fs::rename(&p, app_dir().join("log-old.txt"));
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = f.write_all(format!("[{}] {msg}\r\n", win::local_time()).as_bytes());
    }
}

/// Write to a temporary file and swap it in, so nobody ever reads half a file.
pub fn write_whole(p: &Path, text: &str) -> std::io::Result<()> {
    let tmp = p.with_extension(format!("tmp{}", std::process::id()));
    fs::write(&tmp, text)?;
    for _ in 0..5 {
        if fs::rename(&tmp, p).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = fs::remove_file(&tmp);
    fs::write(p, text)
}

/// Ok(None) if there is no config yet.
pub fn read_config() -> Result<Option<Config>, String> {
    let t = match fs::read(config_path()) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    let mut c: Config = toml::from_str(&crate::eq::decode(&t)).map_err(|e| e.message().to_string())?;
    c.tidy();
    Ok(Some(c))
}

/// For starting up: a broken config is kept as config-broken.toml and defaults are used.
pub fn load_config() -> Config {
    match read_config() {
        Ok(Some(c)) => c,
        Ok(None) => Config::default(),
        Err(e) => {
            log(&format!("config.toml has an error, starting with defaults (yours is kept as config-broken.toml): {e}"));
            let _ = fs::copy(config_path(), app_dir().join("config-broken.toml"));
            Config::default()
        }
    }
}

pub fn save_config(c: &Config) -> bool {
    let header = "# Edition XS settings. Everything here can also be changed in the app.\r\n\
                  # Saved changes apply within a second. Delete this file to get the defaults back.\r\n\r\n";
    let r = toml::to_string_pretty(c).map_err(|e| e.to_string()).and_then(|t| {
        write_whole(&config_path(), &format!("{header}{t}")).map_err(|e| e.to_string())
    });
    if let Err(e) = &r {
        log(&format!("cannot save config: {e}"));
    }
    r.is_ok()
}

pub fn mtime(p: &Path) -> Option<SystemTime> {
    fs::metadata(p).and_then(|m| m.modified()).ok()
}

pub fn read_status() -> Option<Status> {
    fs::read_to_string(status_path()).ok().and_then(|t| serde_json::from_str(&t).ok())
}

pub fn write_status(s: &Status) {
    if let Ok(t) = serde_json::to_string_pretty(s) {
        let _ = write_whole(&status_path(), &t);
    }
}

/// Window -> tray command (one per line).
pub fn send_command(cmd: &str) {
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(cmd_path()) {
        let _ = f.write_all(format!("{cmd}\n").as_bytes());
    }
}

pub fn take_commands() -> Vec<String> {
    // Move the file away first, so a command written right now is not lost.
    let taken = app_dir().join("commands.taken");
    if fs::rename(cmd_path(), &taken).is_err() {
        return vec![];
    }
    let t = fs::read_to_string(&taken).unwrap_or_default();
    let _ = fs::remove_file(&taken);
    t.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect()
}

fn fresh(p: &Path, secs: u64) -> bool {
    mtime(p)
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < Duration::from_secs(secs))
}

pub fn testing_active() -> bool {
    fresh(&testing_flag(), 5)
}
pub fn window_open() -> bool {
    fresh(&window_flag(), 6)
}

/// The hearing-test EQ of a headphone. It depends on the headphone, so each has its own.
pub fn personal_file(apo: &Path, headphone: &str) -> PathBuf {
    apo.join("XS").join(format!("personal-{}.txt", crate::core::slug(headphone)))
}
