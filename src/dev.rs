//! Stand-ins for the Windows parts, so the window can be drawn on a development machine.
#![allow(dead_code)]

use crate::core::Config;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct AppInfo {
    pub exe: String,
    pub name: String,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Output {
    pub name: String,
    pub id: String,
    pub default: bool,
}
pub fn outputs() -> Vec<Output> {
    [("Edifier MR4s (Realtek USB Audio)", false), ("Edition XS (DX1 II)", true), ("Speakers (USB-C Audio)", false)]
        .map(|(n, d)| Output { name: n.into(), id: "{x}".into(), default: d })
        .to_vec()
}
pub fn open_apps() -> Vec<AppInfo> {
    [("Discord.exe", "Discord"), ("eldenring.exe", "ELDEN RING"), ("GenshinImpact.exe", "Genshin Impact"), ("msedge.exe", "Microsoft Edge"), ("Spotify.exe", "Spotify")]
        .map(|(e, n)| AppInfo { exe: e.into(), name: n.into() })
        .to_vec()
}
pub fn browse_app() -> Option<AppInfo> {
    None
}
pub fn browse_eq() -> Option<PathBuf> {
    std::env::var("DEV_EQ").ok().map(Into::into)
}
pub struct Meter;
impl Meter {
    pub fn open(_: &str) -> Option<Meter> {
        Some(Meter)
    }
    pub fn peak(&self) -> Option<f32> {
        Some(0.4)
    }
}
pub fn autostart_enabled() -> bool {
    true
}
pub fn set_autostart(_: bool) -> bool {
    true
}
pub fn apo_config_dir(c: &Config) -> PathBuf {
    if c.apo_config_dir.is_empty() {
        PathBuf::from(std::env::var("APPDATA").unwrap_or_default()).join("apo")
    } else {
        PathBuf::from(&c.apo_config_dir)
    }
}
pub fn single_instance(_: &str) -> bool {
    true
}
pub fn focus_window(_: &str) -> bool {
    false
}
pub fn edit(_: &Path) {}
pub fn open(_: &str) {}
pub fn local_time() -> String {
    "dev".into()
}

pub mod audio {
    #[derive(Clone, Copy, PartialEq, Debug)]
    pub enum Mode {
        Off,
        Alternate,
        RefOnly,
        TestOnly,
    }
    pub struct Player {
        pub device: String,
    }
    impl Player {
        pub fn start(d: &str) -> Result<Player, String> {
            Ok(Player { device: d.into() })
        }
        pub fn set(&self, _: Mode, _: usize, _: f32, _: f32) {}
    }
}
