#![cfg_attr(windows, windows_subsystem = "windows")]
//! Edition XS - tray app for Equalizer APO.
//!
//! `edition-xs.exe`        tray engine (auto EQ, loudness, Dolby profiles, updates)
//! `edition-xs.exe --ui`   settings + hearing test window (opened from the tray)

mod autoeq;
mod core;
mod eq;
mod paths;
mod ui;
mod update;

#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod win;

// Stand-ins so the window can be drawn and checked on a development machine.
#[cfg(not(windows))]
#[path = "dev.rs"]
mod win;
#[cfg(not(windows))]
use win::audio;

fn main() {
    let started = std::time::Instant::now();
    std::panic::set_hook(Box::new(move |info| {
        paths::log(&format!("CRASH: {info}"));
        // The engine starts itself again, unless it only just started: then it would crash forever.
        #[cfg(windows)]
        if !std::env::args().any(|a| a == "--ui") && started.elapsed().as_secs() > 60 {
            tray::restart();
        }
        #[cfg(not(windows))]
        let _ = started;
    }));
    let args: Vec<String> = std::env::args().collect();
    if cfg!(not(windows)) || args.iter().any(|a| a == "--ui") {
        if let Err(e) = ui::run() {
            paths::log(&format!("window error: {e}"));
        }
        return;
    }
    #[cfg(windows)]
    {
        if args.iter().any(|a| a == "--restarted") {
            std::thread::sleep(std::time::Duration::from_millis(2500));
        }
        tray::run();
    }
}
