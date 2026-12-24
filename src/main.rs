#![cfg_attr(windows, windows_subsystem = "windows")]
//! Edition XS - tray app for Equalizer APO.
//!
//! `edition-xs.exe`        tray engine (auto EQ, loudness, Dolby profiles, updates)
//! `edition-xs.exe --ui`   settings + hearing test window (opened from the tray)

mod core;

#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod paths;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod update;
#[cfg(windows)]
mod win;

fn main() {
    #[cfg(windows)]
    {
        std::panic::set_hook(Box::new(|info| {
            paths::log(&format!("CRASH: {info}"));
        }));
        let args: Vec<String> = std::env::args().collect();
        if args.iter().any(|a| a == "--ui") {
            paths::log("window starting");
            if let Err(e) = ui::run() {
                paths::log(&format!("window error: {e}"));
            }
        } else {
            if args.iter().any(|a| a == "--restarted") {
                std::thread::sleep(std::time::Duration::from_millis(2500));
            }
            tray::run();
        }
    }
    #[cfg(not(windows))]
    {
        let _ = core::Config::default();
        eprintln!("Edition XS runs on Windows only.");
    }
}
