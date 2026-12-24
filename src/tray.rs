//! The always-on tray engine: watches apps, Windows volume and Dolby, and writes
//! <APO config>\XS\active.txt (in place, only when it changes).

use crate::core::{self, ActiveParts, Config, Status, Target, PRESETS};
use crate::{paths, update, win};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE};

fn icon() -> Icon {
    // 32x32: dark rounded square with a white headphone arc and two cups.
    let n = 32usize;
    let mut px = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let i = (y * n + x) * 4;
            let corner = {
                let cx = fx.clamp(6.0, 26.0);
                let cy = fy.clamp(6.0, 26.0);
                ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt() <= 6.0
            };
            if !corner {
                continue;
            }
            let mut c = [24u8, 26, 32, 255];
            let r = ((fx - 16.0).powi(2) + (fy - 17.0).powi(2)).sqrt();
            let arc = fy <= 18.0 && (9.0..=11.6).contains(&r);
            let cup = (fy >= 16.0 && fy <= 26.0) && ((fx >= 5.0 && fx <= 10.0) || (fx >= 22.0 && fx <= 27.0));
            if arc || cup {
                c = [235, 238, 245, 255];
            }
            if cup && fy > 18.0 && ((fx > 6.5 && fx < 8.5) || (fx > 23.5 && fx < 25.5)) {
                c = [90, 170, 255, 255];
            }
            px[i..i + 4].copy_from_slice(&c);
        }
    }
    Icon::from_rgba(px, n as u32, n as u32).expect("icon")
}

struct Items {
    auto: CheckMenuItem,
    profiles: Vec<(String, CheckMenuItem)>,
    open: MenuItem,
    dolby_game: MenuItem,
    dolby_movie: MenuItem,
    dolby_auto: CheckMenuItem,
    startup: CheckMenuItem,
    perms: MenuItem,
    connect: MenuItem,
    log: MenuItem,
    updates: MenuItem,
    quit: MenuItem,
}

fn build_menu(cfg: &Config) -> (Menu, Items) {
    let menu = Menu::new();
    let open = MenuItem::new("Open Edition XS…", true, None);
    let auto = CheckMenuItem::new("Auto switch", true, true, None);
    let mut profiles = vec![];
    for p in &cfg.profiles {
        let it = CheckMenuItem::new(&p.name, true, false, None);
        profiles.push((p.name.clone(), it));
    }
    let dolby = Submenu::new("Dolby Access", true);
    let dolby_auto = CheckMenuItem::new("Switch automatically", true, cfg.dolby_enabled, None);
    let dolby_game = MenuItem::new("Game now", true, None);
    let dolby_movie = MenuItem::new("Movie now", true, None);
    let _ = dolby.append(&dolby_auto);
    let _ = dolby.append(&dolby_game);
    let _ = dolby.append(&dolby_movie);
    let startup = CheckMenuItem::new("Start with Windows", true, win::autostart_enabled(), None);
    let perms = MenuItem::new("Fix permissions (admin)", true, None);
    let connect = MenuItem::new("Connect to Equalizer APO", true, None);
    let log = MenuItem::new("Open log", true, None);
    let updates = MenuItem::new(format!("Check for updates (v{})", update::current()), true, None);
    let quit = MenuItem::new("Quit", true, None);

    let _ = menu.append(&open);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&auto);
    for (_, it) in &profiles {
        let _ = menu.append(it);
    }
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&dolby);
    let _ = menu.append(&startup);
    let _ = menu.append(&connect);
    let _ = menu.append(&perms);
    let _ = menu.append(&log);
    let _ = menu.append(&updates);
    let _ = menu.append(&PredefinedMenuItem::separator());
    let _ = menu.append(&quit);
    (
        menu,
        Items { auto, profiles, open, dolby_game, dolby_movie, dolby_auto, startup, perms, connect, log, updates, quit },
    )
}

enum UpdMsg {
    Found(update::Release),
    None,
    Err(String),
}

struct Engine {
    cfg: Config,
    cfg_mtime: Option<SystemTime>,
    apo: PathBuf,
    manual: Option<(String, String)>, // (profile, auto target profile when it was picked)
    last_title: String,
    last_written: String,
    dolby_tx: Sender<String>,
    dolby_rx: Receiver<Result<String, String>>,
    dolby_applied: Option<String>,
    dolby_pending: Option<String>,
    dolby_retry_at: Instant,
    dolby_status: String,
    upd_tx: Sender<UpdMsg>,
    upd_rx: Receiver<UpdMsg>,
    update_text: String,
    next_update_check: Instant,
    manual_update: bool,
    status: Status,
    warning: String,
}

impl Engine {
    fn new() -> Engine {
        let mut cfg = paths::load_config();
        if cfg.migrate_customcans() {
            paths::save_config(&cfg);
            paths::log("all profiles now use the CustomCans tuning");
        }
        let apo = win::apo_config_dir(&cfg);
        let (dolby_tx, worker_rx) = channel::<String>();
        let (worker_tx, dolby_rx) = channel();
        std::thread::spawn(move || {
            for prof in worker_rx {
                let r = win::dolby_select(&prof);
                let _ = worker_tx.send(r);
            }
        });
        let (upd_tx, upd_rx) = channel();
        let mut e = Engine {
            cfg_mtime: paths::mtime(&paths::config_path()),
            cfg,
            apo,
            manual: None,
            last_title: String::new(),
            last_written: String::new(),
            dolby_tx,
            dolby_rx,
            dolby_applied: None,
            dolby_pending: None,
            dolby_retry_at: Instant::now(),
            dolby_status: String::new(),
            upd_tx,
            upd_rx,
            update_text: String::new(),
            next_update_check: Instant::now() + Duration::from_secs(15),
            manual_update: false,
            status: Status::default(),
            warning: String::new(),
        };
        e.install_presets();
        if let Ok(old) = fs::read_to_string(e.active_path()) {
            e.last_written = old;
        }
        e
    }

    fn xs_dir(&self) -> PathBuf {
        self.apo.join("XS")
    }
    fn active_path(&self) -> PathBuf {
        self.xs_dir().join("active.txt")
    }
    fn presets_dir(&self) -> PathBuf {
        self.xs_dir().join("presets")
    }

    fn install_presets(&mut self) {
        let d = self.presets_dir();
        let _ = fs::create_dir_all(&d);
        for (name, text) in PRESETS {
            let p = d.join(name);
            if fs::read_to_string(&p).ok().as_deref() != Some(*text) {
                if let Err(e) = fs::write(&p, text) {
                    paths::log(&format!("cannot write preset {}: {e}", p.display()));
                }
            }
        }
    }

    fn reload_config_if_changed(&mut self) -> bool {
        let m = paths::mtime(&paths::config_path());
        if m != self.cfg_mtime {
            self.cfg_mtime = m;
            self.cfg = paths::load_config();
            self.apo = win::apo_config_dir(&self.cfg);
            paths::log("config reloaded");
            return true;
        }
        false
    }

    fn check_apo_config(&self) -> String {
        let cfg_txt = self.apo.join("config.txt");
        match fs::read_to_string(&cfg_txt) {
            Ok(t) if t.to_lowercase().contains(r"xs\active.txt") => String::new(),
            Ok(_) => format!(
                "Equalizer APO is not using Edition XS yet. Click \"Connect to Equalizer APO\" (or add an Include of {} under your DX1 II device in the Configuration Editor).",
                self.active_path().display()
            ),
            Err(_) => format!("Cannot read {}", cfg_txt.display()),
        }
    }

    /// What is running. While this app's own window, its menu or the taskbar is in front, the
    /// previous app still counts, so picking a profile does not itself change the automatic choice.
    fn snap(&mut self) -> core::Snapshot {
        let mut s = win::snapshot();
        if s.fg_title.is_empty() || s.fg_title == "edition xs" {
            s.fg_title = self.last_title.clone();
        } else {
            self.last_title = s.fg_title.clone();
        }
        s
    }

    fn tick(&mut self) {
        let snap = self.snap();
        let auto = core::decide(&self.cfg, &snap);
        // A manual pick holds until the automatic choice itself changes.
        if let Some((_, at)) = &self.manual {
            if *at != auto.profile {
                self.manual = None;
            }
        }
        let (name, mode, reason) = match &self.manual {
            Some((p, _)) => (p.clone(), "manual".to_string(), "picked by you".to_string()),
            None => (auto.profile.clone(), "auto".to_string(), auto.profile_reason.clone()),
        };
        let profile = self
            .cfg
            .profile(&name)
            .or_else(|| self.cfg.profiles.first())
            .cloned()
            .unwrap_or(core::Profile { name: "Bypass".into(), file: String::new(), crossfeed: false });

        let testing = paths::testing_active();
        let (vol, muted, vol_dev) = win::volume_db(&self.cfg.apo_device).unwrap_or((0.0, false, String::new()));
        let loud = if testing || muted { (0.0, 0.0) } else { core::loudness_gains(&self.cfg.loudness, vol) };
        let personal_path = self.xs_dir().join("personal.txt");
        let personal = (self.cfg.personal_eq && !testing && personal_path.exists()).then_some(personal_path.as_path());
        let hesuvi_path = self.apo.join("HeSuVi").join("hesuvi.txt");
        let hesuvi = (profile.crossfeed && !testing && hesuvi_path.exists()).then_some(hesuvi_path.as_path());
        let presets = self.presets_dir();
        let note = if testing { "hearing test running" } else { reason.as_str() };
        let text = core::active_text(&ActiveParts {
            profile: &profile,
            presets_dir: &presets,
            hesuvi,
            personal,
            loudness: loud,
            note,
        });

        let mut write_err = String::new();
        // Re-check the file itself so another tool (e.g. the old AutoHotkey switcher) can't leave it wrong.
        let on_disk_ok = fs::read_to_string(self.active_path()).map(|t| t == text).unwrap_or(false);
        if text != self.last_written || !on_disk_ok {
            match write_in_place(&self.active_path(), &text) {
                Ok(()) => {
                    self.last_written = text;
                    paths::log(&format!("active -> {} ({}) loud {:?}", profile.name, note, loud));
                    if self.cfg.nudge_config_txt {
                        let c = self.apo.join("config.txt");
                        if let Ok(b) = fs::read(&c) {
                            let _ = fs::write(&c, b);
                        }
                    }
                }
                Err(e) => {
                    write_err = format!(
                        "Cannot write {} ({e}). Use \"Fix permissions\" in the tray menu.",
                        self.active_path().display()
                    );
                }
            }
        }

        self.dolby(&auto, testing);
        self.updates();

        let warning = if !write_err.is_empty() { write_err } else { self.check_apo_config() };
        if warning != self.warning && !warning.is_empty() {
            paths::log(&warning);
        }
        self.warning = warning;
        self.status = Status {
            version: update::current().into(),
            profile: profile.name.clone(),
            mode,
            reason,
            dolby: self.dolby_applied.clone().unwrap_or_default(),
            dolby_status: self.dolby_status.clone(),
            volume_db: vol,
            volume_device: vol_dev,
            loudness_bass: loud.0,
            loudness_treble: loud.1,
            personal_active: personal.is_some(),
            testing,
            active_file: self.active_path().display().to_string(),
            warning: self.warning.clone(),
            update: self.update_text.clone(),
        };
        paths::write_status(&self.status);
    }

    fn dolby(&mut self, auto: &Target, testing: bool) {
        while let Ok(r) = self.dolby_rx.try_recv() {
            let want = self.dolby_pending.take();
            match r {
                Ok(s) => {
                    self.dolby_status = s;
                    self.dolby_applied = want;
                }
                Err(e) => {
                    if self.dolby_status != e {
                        paths::log(&e);
                    }
                    self.dolby_status = e;
                    self.dolby_retry_at = Instant::now() + Duration::from_secs(20);
                }
            }
        }
        if !self.cfg.dolby_enabled || testing {
            return;
        }
        if let Some(want) = &auto.dolby {
            if self.dolby_applied.as_ref() != Some(want)
                && self.dolby_pending.is_none()
                && Instant::now() >= self.dolby_retry_at
            {
                self.request_dolby(want.clone());
            }
        }
    }

    fn request_dolby(&mut self, p: String) {
        self.dolby_pending = Some(p.clone());
        let _ = self.dolby_tx.send(p);
    }

    fn updates(&mut self) {
        while let Ok(m) = self.upd_rx.try_recv() {
            match m {
                UpdMsg::Found(r) => {
                    if self.cfg.auto_update || self.manual_update {
                        self.update_text = format!("Installing {}…", r.tag);
                        paths::write_status(&Status { update: self.update_text.clone(), ..self.status.clone() });
                        paths::log(&format!("updating to {}", r.tag));
                        if let Err(e) = update::install(&r) {
                            self.update_text = format!("Update failed: {e}");
                            paths::log(&self.update_text);
                        }
                    } else {
                        self.update_text = format!("{} is available", r.tag);
                    }
                }
                UpdMsg::None => self.update_text = format!("Up to date (v{})", update::current()),
                UpdMsg::Err(e) => self.update_text = format!("Update check failed: {e}"),
            }
            self.manual_update = false;
        }
        if Instant::now() >= self.next_update_check && (self.cfg.auto_update || self.manual_update) {
            self.next_update_check = Instant::now() + Duration::from_secs(6 * 3600);
            let tx = self.upd_tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(match update::latest() {
                    Ok(Some(r)) => UpdMsg::Found(r),
                    Ok(None) => UpdMsg::None,
                    Err(e) => UpdMsg::Err(e),
                });
            });
        }
    }

    fn check_updates_now(&mut self) {
        self.manual_update = true;
        self.update_text = "Checking…".into();
        self.next_update_check = Instant::now();
    }

    /// Point the Edition XS device in config.txt at active.txt (backup kept in XS\config-backup.txt).
    fn connect_apo(&mut self) {
        let c = self.apo.join("config.txt");
        let text = match fs::read_to_string(&c) {
            Ok(t) => t,
            Err(e) => return paths::log(&format!("cannot read config.txt: {e}")),
        };
        let inc = self.active_path().display().to_string();
        match core::connect_config_txt(&text, &self.cfg.apo_device, &inc) {
            Some(new) => {
                let _ = fs::write(self.xs_dir().join("config-backup.txt"), &text);
                match write_in_place(&c, &new) {
                    Ok(()) => paths::log("config.txt now includes active.txt for the Edition XS device"),
                    Err(e) => {
                        paths::log(&format!("cannot write config.txt ({e}), asking for permission"));
                        win::fix_permissions(&self.apo);
                    }
                }
            }
            None => paths::log(&format!(
                "no device containing '{}' in config.txt; set apo_device in config.toml",
                self.cfg.apo_device
            )),
        }
    }

    fn pick(&mut self, profile: Option<String>) {
        match profile {
            None => self.manual = None,
            Some(p) => {
                let auto = {
                    let snap = self.snap();
                    core::decide(&self.cfg, &snap)
                };
                self.manual = Some((p, auto.profile));
            }
        }
    }

    fn command(&mut self, c: &str) -> bool {
        let (k, v) = c.split_once(':').unwrap_or((c, ""));
        match k {
            "profile" => self.pick(Some(v.to_string())),
            "auto" => self.pick(None),
            "dolby" => {
                self.dolby_retry_at = Instant::now();
                self.request_dolby(v.to_string());
            }
            "reload" => {
                self.cfg_mtime = None;
                self.last_written.clear();
            }
            "fix-permissions" => win::fix_permissions(&self.apo),
            "connect-apo" => self.connect_apo(),
            "dolby-dump" => {
                std::thread::spawn(win::dolby_dump);
            }
            "loudness-ref" => {
                if let Some((v, _, _)) = win::volume_db(&self.cfg.apo_device) {
                    self.cfg.loudness.reference_db = (v * 2.0).round() / 2.0;
                    paths::save_config(&self.cfg);
                    self.cfg_mtime = paths::mtime(&paths::config_path());
                    paths::log(&format!("loudness reference set to {:.1} dB", self.cfg.loudness.reference_db));
                }
            }
            "check-update" => self.check_updates_now(),
            "quit" => return false,
            _ => paths::log(&format!("unknown command {c}")),
        }
        true
    }
}

/// Overwrite the file's bytes without replacing the file, so Equalizer APO's watcher sees a change.
fn write_in_place(p: &Path, text: &str) -> std::io::Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    if let Some(d) = p.parent() {
        let _ = fs::create_dir_all(d);
    }
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(false).open(p)?;
    f.seek(SeekFrom::Start(0))?;
    f.write_all(text.as_bytes())?;
    f.set_len(text.len() as u64)?;
    f.flush()
}

fn open_window() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--ui").spawn();
    }
}

pub fn run() {
    if !win::single_instance("Local\\EditionXS-Tray") {
        // Already running: just open the window.
        open_window();
        return;
    }
    win::com_init_sta();
    paths::log(&format!("Edition XS v{} started", update::current()));
    let restarted = std::env::args().any(|a| a == "--restarted");
    let stale = if restarted { win::kill_other_copies() } else { 0 };
    if stale > 0 {
        paths::log(&format!("closed {stale} copy(ies) left from the previous version"));
        // It was most likely the window: open it again on the new version.
        open_window();
    }
    let mut eng = Engine::new();
    let (menu, items) = build_menu(&eng.cfg);
    let tray: TrayIcon = match TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Edition XS")
        .with_icon(icon())
        .build()
    {
        Ok(t) => t,
        Err(e) => {
            paths::log(&format!("tray icon failed: {e}"));
            return;
        }
    };
    let first_run = !paths::app_dir().join("seen").exists();
    if first_run {
        let _ = fs::write(paths::app_dir().join("seen"), "1");
        win::set_autostart(true);
        items.startup.set_checked(true);
        open_window();
    }

    let mut next_tick = Instant::now();
    let mut last_tip = String::new();
    loop {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } = ev {
                open_window();
            }
        }
        let mut keep = true;
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            let id: &MenuId = &ev.id;
            if id == items.quit.id() {
                keep = false;
            } else if id == items.open.id() {
                open_window();
            } else if id == items.auto.id() {
                eng.pick(None);
            } else if id == items.dolby_game.id() {
                eng.command("dolby:Game");
            } else if id == items.dolby_movie.id() {
                eng.command("dolby:Movie");
            } else if id == items.dolby_auto.id() {
                eng.cfg.dolby_enabled = items.dolby_auto.is_checked();
                paths::save_config(&eng.cfg);
                eng.cfg_mtime = paths::mtime(&paths::config_path());
            } else if id == items.startup.id() {
                let on = items.startup.is_checked();
                if !win::set_autostart(on) {
                    items.startup.set_checked(!on);
                }
            } else if id == items.connect.id() {
                eng.command("connect-apo");
            } else if id == items.perms.id() {
                eng.command("fix-permissions");
            } else if id == items.log.id() {
                win::edit(&paths::log_path());
            } else if id == items.updates.id() {
                eng.check_updates_now();
            } else if let Some((name, _)) = items.profiles.iter().find(|(_, it)| it.id() == id) {
                let n = name.clone();
                eng.pick(Some(n));
            }
            next_tick = Instant::now();
        }
        for c in paths::take_commands() {
            if !eng.command(&c) {
                keep = false;
            }
            next_tick = Instant::now();
        }
        if !keep {
            break;
        }
        if Instant::now() >= next_tick {
            if eng.reload_config_if_changed() {
                eng.install_presets();
                eng.last_written.clear();
            }
            eng.tick();
            next_tick = Instant::now() + Duration::from_millis(eng.cfg.poll_ms.clamp(250, 10_000));
            let s = &eng.status;
            items.auto.set_checked(s.mode == "auto");
            for (n, it) in &items.profiles {
                it.set_checked(n.eq_ignore_ascii_case(&s.profile));
            }
            items.dolby_auto.set_checked(eng.cfg.dolby_enabled);
            let mut tip = format!("Edition XS: {} ({})", s.profile, s.reason);
            if s.loudness_bass > 0.0 {
                tip.push_str(&format!("\nLoudness +{:.1} dB bass", s.loudness_bass));
            }
            if !s.warning.is_empty() {
                tip.push_str("\n⚠ needs attention, open the app");
            }
            let tip: String = tip.chars().take(120).collect();
            if tip != last_tip {
                let _ = tray.set_tooltip(Some(&tip));
                last_tip = tip;
            }
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    paths::log("quit");
    paths::write_status(&Status { mode: "stopped".into(), ..eng.status.clone() });
}
