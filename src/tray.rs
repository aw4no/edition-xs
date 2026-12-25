//! The always-on tray engine: watches apps, music, the Windows output and Dolby, and writes
//! <APO config>\XS\active.txt (in place, only when it changes).

use crate::core::{self, ActiveParts, By, Check, Config, Decision, Event, Level, Status, Switcher, PRESETS};
use crate::win::{ApoOnDevice, Output, Playing};
use crate::{eq, paths, update, win};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE};

/// Dark rounded square with a headphone. The ear cups take the colour of the EQ mode; an orange
/// dot in the corner means something needs attention.
fn icon(cups: [u8; 3], trouble: bool) -> Icon {
    let n = 32usize;
    let mut px = vec![0u8; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = |cx: f32, cy: f32| ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
            let mut c = if d(fx.clamp(6.0, 26.0), fy.clamp(6.0, 26.0)) <= 6.0 { [24, 26, 32, 255] } else { [0; 4] };
            let r = d(16.0, 17.0);
            if fy <= 18.0 && (9.0..=11.6).contains(&r) {
                c = [235, 238, 245, 255];
            }
            if (16.0..=26.0).contains(&fy) && ((5.0..=11.0).contains(&fx) || (21.0..=27.0).contains(&fx)) {
                c = [cups[0], cups[1], cups[2], 255];
            }
            if trouble && d(25.0, 25.0) <= 7.0 {
                c = if d(25.0, 25.0) <= 5.5 { [255, 150, 40, 255] } else { [24, 26, 32, 255] };
            }
            let i = (y * n + x) * 4;
            px[i..i + 4].copy_from_slice(&c);
        }
    }
    Icon::from_rgba(px, n as u32, n as u32).expect("icon")
}

struct Items {
    /// What the menu was built from, to know when to rebuild it.
    key: String,
    open: MenuItem,
    auto: CheckMenuItem,
    modes: Vec<(String, CheckMenuItem)>,
    headphones: Vec<(String, CheckMenuItem)>,
    dolby: Vec<(&'static str, MenuItem)>,
    startup: CheckMenuItem,
    updates: MenuItem,
    quit: MenuItem,
}

fn menu_key(cfg: &Config) -> String {
    let h = cfg.current();
    let mut k = h.name.clone();
    h.profiles.iter().for_each(|p| k += &format!("|{}", p.name));
    cfg.headphones.iter().for_each(|h| k += &format!("/{}", h.name));
    k
}

fn build_menu(cfg: &Config) -> (Menu, Items) {
    // '&' marks a keyboard letter in Windows menus.
    let esc = |s: &str| s.replace('&', "&&");
    let menu = Menu::new();
    let open = MenuItem::new("Open Edition XS", true, None);
    let auto = CheckMenuItem::new("Automatic", true, true, None);
    let modes: Vec<_> = cfg
        .current()
        .profiles
        .iter()
        .map(|p| (p.name.clone(), CheckMenuItem::new(esc(&p.name), true, false, None)))
        .collect();
    let headphones: Vec<_> = cfg
        .headphones
        .iter()
        .map(|h| (h.name.clone(), CheckMenuItem::new(esc(&h.name), true, h.name == cfg.headphone, None)))
        .collect();
    let hp = Submenu::new("Headphone", true);
    for (_, it) in &headphones {
        let _ = hp.append(it);
    }
    let dolby: Vec<_> = ["Game", "Movie", "Music"].into_iter().map(|d| (d, MenuItem::new(d, true, None))).collect();
    let dm = Submenu::new("Dolby Atmos profile", true);
    for (_, it) in &dolby {
        let _ = dm.append(it);
    }
    let startup = CheckMenuItem::new("Start with Windows", true, win::autostart_enabled(), None);
    let updates = MenuItem::new(format!("Check for updates (v{})", update::current()), true, None);
    let quit = MenuItem::new("Quit (EQ stays as it is)", true, None);

    let sep = || PredefinedMenuItem::separator();
    let _ = menu.append(&open);
    let _ = menu.append(&sep());
    let _ = menu.append(&auto);
    for (_, it) in &modes {
        let _ = menu.append(it);
    }
    let _ = menu.append(&sep());
    let _ = menu.append(&hp);
    let _ = menu.append(&dm);
    let _ = menu.append(&sep());
    let _ = menu.append(&startup);
    let _ = menu.append(&updates);
    let _ = menu.append(&quit);
    (menu, Items { key: menu_key(cfg), open, auto, modes, headphones, dolby, startup, updates, quit })
}

enum UpdMsg {
    Found(update::Release),
    None,
    Err(String),
}

enum DolbyJob {
    Open,
    Select(String),
}

/// Talks to Dolby Access on its own thread, because that can take seconds.
struct Dolby {
    tx: Sender<DolbyJob>,
    rx: Receiver<Result<Option<String>, String>>,
    installed: bool,
    open: bool,
    applied: Option<String>,
    busy: bool,
    fails: u32,
    retry_at: Instant,
    error: String,
}

impl Dolby {
    fn new() -> Dolby {
        let (tx, jobs) = channel::<DolbyJob>();
        let (done, rx) = channel();
        std::thread::spawn(move || {
            for j in jobs {
                let _ = done.send(match j {
                    DolbyJob::Open => win::dolby_open_minimised().map(|_| None),
                    DolbyJob::Select(p) => win::dolby_select(&p).map(|_| Some(p)),
                });
            }
        });
        Dolby {
            tx,
            rx,
            installed: win::dolby_installed(),
            open: false,
            applied: None,
            busy: false,
            fails: 0,
            retry_at: Instant::now(),
            error: String::new(),
        }
    }

    fn send(&mut self, j: DolbyJob) {
        if !self.busy {
            self.busy = self.tx.send(j).is_ok();
        }
    }

    /// Returns a line for the history when the profile changed.
    fn step(&mut self, want: Option<&str>) -> Option<String> {
        let mut said = None;
        while let Ok(r) = self.rx.try_recv() {
            self.busy = false;
            match r {
                Ok(p) => {
                    self.error.clear();
                    self.fails = 0;
                    if let Some(p) = p {
                        said = Some(format!("Dolby Atmos set to {p}"));
                        self.applied = Some(p);
                    }
                }
                Err(e) => {
                    if self.error != e {
                        paths::log(&format!("Dolby: {e}"));
                    }
                    self.error = e;
                    self.fails += 1;
                    // Trying makes the Dolby window blink, so back off and then give up until asked again.
                    let wait = [15, 60, 300].get(self.fails as usize - 1).copied().unwrap_or(24 * 3600);
                    self.retry_at = Instant::now() + Duration::from_secs(wait);
                }
            }
        }
        let was_open = self.open;
        self.open = win::dolby_is_open();
        if self.open && !was_open {
            self.fails = 0;
            self.retry_at = Instant::now();
            self.applied = None; // it may have been changed by hand
        }
        if let Some(w) = want {
            if self.open && !self.busy && self.applied.as_deref() != Some(w) && Instant::now() >= self.retry_at {
                self.send(DolbyJob::Select(w.to_string()));
            }
        }
        said
    }
}

/// Everything active.txt depends on; it is only worked out again when this changes.
#[derive(Clone, PartialEq, Default)]
struct WriteKey {
    headphone: String,
    profile: core::Profile,
    personal: Option<(PathBuf, Option<SystemTime>)>,
    hesuvi: bool,
    loud: (f32, f32),
    compare: bool,
}

struct Engine {
    cfg: Config,
    cfg_mtime: Option<SystemTime>,
    cfg_error: String,
    apo: PathBuf,
    apo_installed: bool,
    playing: Playing,
    watcher: win::Watcher,
    switcher: Switcher,
    /// A mode picked by hand shortly before a restart (update), to pick again.
    restore: Option<String>,
    last_snap: core::Snapshot,
    front_app: (u32, String),
    suggestion: Option<core::Suggestion>,
    pending_output: String,
    outputs: Vec<Output>,
    last_output: String,
    apo_state: ApoOnDevice,
    connected: Result<bool, String>,
    slow_at: Instant,
    written: Option<WriteKey>,
    write_error: String,
    file_state: Result<usize, String>,
    level: f64,
    compare_until: Option<Instant>,
    announced: Option<(String, String, bool, By)>,
    dolby: Dolby,
    history: Vec<Event>,
    upd_tx: Sender<UpdMsg>,
    upd_rx: Receiver<UpdMsg>,
    update_text: String,
    next_update_check: Instant,
    manual_update: bool,
    ready_update: Option<update::Release>,
    status: Status,
    status_at: Instant,
    started: Instant,
}

impl Engine {
    fn new() -> Engine {
        let fresh = !paths::config_path().exists();
        let cfg = paths::load_config();
        if fresh {
            paths::save_config(&cfg);
        }
        let apo = win::apo_config_dir(&cfg);
        let (upd_tx, upd_rx) = channel();
        let mut e = Engine {
            cfg_mtime: paths::mtime(&paths::config_path()),
            cfg,
            cfg_error: String::new(),
            apo,
            apo_installed: win::apo_installed(),
            playing: win::watch_playing(),
            watcher: win::Watcher::new(),
            switcher: Switcher::default(),
            restore: paths::read_status()
                .filter(|s| s.manual && paths::now().saturating_sub(s.time) < 120)
                .map(|s| s.profile),
            last_snap: Default::default(),
            front_app: Default::default(),
            suggestion: None,
            pending_output: String::new(),
            outputs: vec![],
            last_output: String::new(),
            apo_state: ApoOnDevice::Unknown,
            connected: Ok(true),
            slow_at: Instant::now(),
            written: None,
            write_error: String::new(),
            file_state: Ok(0),
            level: 0.0,
            compare_until: None,
            announced: None,
            dolby: Dolby::new(),
            history: paths::read_status().map(|s| s.history).unwrap_or_default(),
            upd_tx,
            upd_rx,
            update_text: String::new(),
            next_update_check: Instant::now() + Duration::from_secs(15),
            manual_update: false,
            ready_update: None,
            status: Status::default(),
            status_at: Instant::now(),
            started: Instant::now(),
        };
        // Before v0.3 there was one hearing-test EQ for everything.
        let old = e.xs_dir().join("personal.txt");
        if old.exists() {
            let _ = fs::rename(&old, paths::personal_file(&e.apo, &e.cfg.headphone));
        }
        e.install_presets();
        if e.cfg.dolby_enabled && e.cfg.open_dolby && e.dolby.installed && e.cfg.rules.iter().any(|r| r.dolby.is_some()) {
            e.dolby.send(DolbyJob::Open);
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

    fn save(&mut self) {
        paths::save_config(&self.cfg);
        self.cfg_mtime = paths::mtime(&paths::config_path());
    }

    fn reload_config_if_changed(&mut self) {
        let m = paths::mtime(&paths::config_path());
        if m == self.cfg_mtime {
            return;
        }
        self.cfg_mtime = m;
        match paths::read_config() {
            Ok(c) => {
                self.cfg = c.unwrap_or_default();
                self.cfg_error.clear();
                self.apo = win::apo_config_dir(&self.cfg);
                self.slow_at = Instant::now();
                self.written = None;
            }
            Err(e) => {
                // Keep going with the last good settings.
                paths::log(&format!("config.toml has an error, keeping the previous settings: {e}"));
                self.cfg_error = e;
            }
        }
    }

    fn event(&mut self, text: String) {
        paths::log(&text);
        self.history.insert(0, Event { t: paths::now(), text });
        self.history.truncate(30);
    }

    /// What is running. While this app or the taskbar is in front, the app before it still counts,
    /// so looking at this window does not change anything.
    fn snap(&mut self) -> core::Snapshot {
        let Some(mut s) = self.watcher.look() else { return self.last_snap.clone() };
        if s.fg_title.is_empty() || s.fg_exe.is_empty() || s.fg_exe == "edition-xs.exe" {
            s.fg_exe = self.last_snap.fg_exe.clone();
            s.fg_title = self.last_snap.fg_title.clone();
        } else {
            self.front_app = (self.watcher.front_pid, self.watcher.front_exe.clone());
        }
        self.last_snap = s.clone();
        s
    }

    /// Slower checks, every few seconds: outputs, Equalizer APO, the files on disk.
    fn slow(&mut self) {
        self.outputs = win::outputs();
        if let Some(def) = self.outputs.iter().find(|o| o.default).map(|o| o.name.clone()) {
            // Two looks in a row: outputs come and go for a moment when something is plugged in.
            if def != self.last_output && !self.last_output.is_empty() && def != self.pending_output {
                self.pending_output = def;
            } else if def != self.last_output {
                self.last_output = def.clone();
                if let Some(h) = self.cfg.headphone_for_output(&def).map(|h| h.to_string()) {
                    self.event(format!("Windows now plays to {def}, using {h}"));
                    self.cfg.headphone = h;
                    self.save();
                }
            }
        }
        let dev = self.cfg.current().device.clone();
        self.apo_state = self.output(&dev).map_or(ApoOnDevice::Unknown, |o| win::apo_on_device(&o.id));
        self.connected = fs::read(self.apo.join("config.txt"))
            .map(|t| core::is_connected(&eq::decode(&t), &dev))
            .map_err(|e| e.to_string());
        // If something else touched our file, write it again.
        self.written = None;
    }

    fn output(&self, device: &str) -> Option<&Output> {
        self.outputs.iter().find(|o| core::device_match(&o.name, device))
    }

    fn tick(&mut self) {
        let slow = Instant::now() >= self.slow_at;
        if slow {
            self.slow();
            self.slow_at = Instant::now() + Duration::from_secs(4);
        }
        let mut snap = self.snap();
        let playing = self
            .playing
            .lock()
            .ok()
            .and_then(|p| p.clone())
            .filter(|p| p.0.elapsed() < Duration::from_secs(20))
            .map(|p| p.1)
            .unwrap_or_default();
        snap.playing = Some(playing.to_lowercase()).filter(|p| !p.is_empty());
        let target = core::decide(&self.cfg, &snap);
        let ms = self.started.elapsed().as_millis() as u64;
        if let Some(m) = self.restore.take() {
            self.switcher.step(target.clone(), ms);
            self.switcher.pick(Some(m));
        }
        let d = self.switcher.step(target, ms);
        if !d.manual {
            self.suggestion = None;
        }

        let hp = self.cfg.current().clone();
        let profile = hp.resolve(d.profile.as_deref().unwrap_or(&hp.default_profile));
        let testing = paths::testing_active();
        if self.compare_until.is_some_and(|t| Instant::now() >= t) {
            self.compare_until = None;
        }
        let comparing = self.compare_until.is_some() && !testing;
        let watched = paths::window_open();
        let vol = if self.cfg.loudness.enabled || watched { win::volume_db(&hp.device) } else { None };
        let loud = match vol {
            Some((v, false)) if !testing => core::loudness_gains(&self.cfg.loudness, v),
            _ => (0.0, 0.0),
        };
        let personal = Some(paths::personal_file(&self.apo, &hp.name))
            .filter(|p| self.cfg.personal_eq && !testing && p.exists())
            .map(|p| (p.clone(), paths::mtime(&p)));
        let hesuvi = self.apo.join("HeSuVi").join("hesuvi.txt");
        let key = WriteKey {
            headphone: hp.name.clone(),
            hesuvi: profile.crossfeed && !testing && hesuvi.exists(),
            profile: profile.clone(),
            personal,
            loud,
            compare: comparing,
        };
        if self.written.as_ref() != Some(&key) {
            self.apply(&key, &hesuvi);
        }

        self.announce(&hp.name, &profile.name, &d, &playing);
        let want = d.target.dolby.clone().filter(|_| self.cfg.dolby_enabled && self.dolby.installed && !testing);
        if let Some(t) = self.dolby.step(want.as_deref()) {
            self.event(t);
        }
        self.updates(d.target.by == By::App);

        let s = Status {
            time: paths::now(),
            running: true,
            version: update::current().into(),
            headphone: hp.name.clone(),
            profile: profile.name.clone(),
            manual: d.manual,
            reason: d.reason.clone(),
            active_rules: d.target.active.clone(),
            playing,
            dolby: self.dolby.applied.clone().unwrap_or_default(),
            volume_db: vol.map_or(0.0, |v| v.0),
            loudness_bass: loud.0,
            loudness_treble: loud.1,
            personal_active: key.personal.is_some(),
            testing,
            comparing,
            active_file: self.active_path().display().to_string(),
            checks: self.checks(&hp),
            history: self.history.clone(),
            suggestion: self.suggestion.clone(),
            update: self.update_text.clone(),
        };
        // Nobody looking: only write when something changed, plus a sign of life now and then.
        let same = Status { time: self.status.time, ..s.clone() } == self.status;
        if watched || !same || self.status_at.elapsed() > Duration::from_secs(60) {
            paths::write_status(&s);
            self.status_at = Instant::now();
        }
        self.status = s;
    }

    /// Writes active.txt if its text should change, and reads it back the way Equalizer APO will.
    fn apply(&mut self, key: &WriteKey, hesuvi: &Path) {
        let presets = self.presets_dir();
        let text = core::active_text(
            &ActiveParts {
                headphone: &key.headphone,
                profile: &key.profile,
                presets_dir: &presets,
                hesuvi: key.hesuvi.then(|| hesuvi.to_path_buf()),
                personal: key.personal.as_ref().map(|p| p.0.clone()),
                loudness: key.loud,
                compare: key.compare.then_some(self.level),
            },
            |p| eq::load_tree(p, 2).unwrap_or_default(),
        );
        let path = self.active_path();
        if fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
            if let Err(e) = write_in_place(&path, &text) {
                let e = format!("Cannot write {}: {e}", path.display());
                if self.write_error != e {
                    paths::log(&e);
                }
                self.write_error = e;
                self.written = Some(key.clone()); // tried again by the next slow check
                return;
            }
            if self.cfg.nudge_config_txt {
                let c = self.apo.join("config.txt");
                if let Ok(b) = fs::read(&c) {
                    let _ = fs::write(&c, b);
                }
            }
        }
        self.write_error.clear();
        self.written = Some(key.clone());
        let tree = eq::load_tree(&path, 4);
        if let (Ok(t), false) = (&tree, key.compare) {
            self.level = t.mid_level();
        }
        let state = tree.map(|t| t.bands.len());
        if let (Err(e), true) = (&state, state != self.file_state) {
            paths::log(&format!("EQ file missing: {e}"));
        }
        self.file_state = state;
    }

    /// History line, and a notification when an app rule was the reason.
    fn announce(&mut self, hp: &str, profile: &str, d: &Decision, playing: &str) {
        let by = d.target.by;
        let now = (hp.to_string(), profile.to_string(), d.manual, by);
        let Some(old) = self.announced.replace(now.clone()) else {
            self.event(format!("Started: {hp}, {profile}"));
            return;
        };
        if old == now {
            return;
        }
        if old.0 != now.0 {
            self.event(format!("Headphone {hp}, {profile}"));
            return;
        }
        let text = if d.manual {
            format!("You picked {profile}")
        } else if by == By::App {
            format!("{} is open, switched to {profile}", d.reason)
        } else if by == By::Words && !playing.is_empty() {
            format!("Playing {}, switched to {profile}", playing.chars().take(60).collect::<String>())
        } else if by == By::Words {
            format!("{}, switched to {profile}", d.reason)
        } else {
            format!("Back to {profile}")
        };
        let app = !d.manual && (by == By::App || old.3 == By::App) && old.1 != now.1;
        if app && self.cfg.notify {
            win::notify(&format!("{profile} EQ on"), &text);
        }
        self.event(text);
    }

    fn checks(&self, hp: &core::Headphone) -> Vec<Check> {
        let ok = |name: &str, detail: String| Check { name: name.into(), detail, ..Default::default() };
        let bad = |name: &str, level, detail: String, fix: &str, label: &str| Check {
            name: name.into(),
            level,
            detail,
            fix: fix.into(),
            fix_label: label.into(),
        };
        let mut v = vec![];
        let out = self.output(&hp.device);

        v.push(if !self.apo_installed {
            bad("Equalizer APO", Level::Bad, "Not installed. This app needs it to change the sound.".into(), "get-apo", "Get it")
        } else if let Err(e) = &self.connected {
            bad("Equalizer APO", Level::Bad, format!("Its config.txt cannot be read: {e}"), "fix-permissions", "Fix (admin)")
        } else if self.connected == Ok(false) {
            bad("Equalizer APO", Level::Bad, format!("Not set up for {} yet.", hp.name), "connect-apo", "Connect")
        } else if self.apo_state == ApoOnDevice::No {
            bad(
                "Equalizer APO",
                Level::Bad,
                "Switched off for this output (a driver update can do that). Tick the output, then restart the PC.".into(),
                "apo-devices",
                "Open its device list",
            )
        } else if self.apo_state == ApoOnDevice::EnhancementsOff {
            bad(
                "Equalizer APO",
                Level::Bad,
                "Windows has audio enhancements switched off for this output, which blocks it.".into(),
                "sound-settings",
                "Open sound settings",
            )
        } else {
            ok("Equalizer APO", "Connected to this output".into())
        });

        v.push(if !self.write_error.is_empty() {
            bad("EQ file", Level::Bad, self.write_error.clone(), "fix-permissions", "Fix (admin)")
        } else {
            match &self.file_state {
                Err(e) => bad("EQ file", Level::Bad, format!("Missing: {e}"), "", ""),
                Ok(0) => ok("EQ file", "Loaded, no filters (bypass)".into()),
                Ok(n) => ok("EQ file", format!("Loaded and checked, {n} filters")),
            }
        });

        v.push(match out {
            None => bad("Output", Level::Info, format!("\"{}\" is not plugged in or switched off.", hp.device), "", ""),
            Some(o) if !o.default => bad(
                "Output",
                Level::Info,
                format!("Windows is playing to {}, so you won't hear this EQ right now.", self.last_output),
                "sound-settings",
                "Change output",
            ),
            Some(o) => ok("Output", format!("Windows is playing to {}", o.name)),
        });

        if self.cfg.dolby_enabled && self.dolby.installed {
            v.push(if !self.dolby.open {
                bad("Dolby Access", Level::Info, "Must be open (minimised is fine) to be switched.".into(), "open-dolby", "Open it")
            } else if !self.dolby.error.is_empty() {
                bad("Dolby Access", Level::Info, self.dolby.error.clone(), "dolby-retry", "Try again")
            } else {
                match &self.dolby.applied {
                    Some(p) => ok("Dolby Access", format!("Set to {p}")),
                    None => ok("Dolby Access", "Ready".into()),
                }
            });
        }
        if !self.cfg_error.is_empty() {
            v.push(bad(
                "Settings file",
                Level::Bad,
                format!("config.toml has a mistake, the previous settings stay on: {}", self.cfg_error),
                "edit-config",
                "Open it",
            ));
        }
        v
    }

    fn updates(&mut self, busy: bool) {
        while let Ok(m) = self.upd_rx.try_recv() {
            match m {
                UpdMsg::Found(r) => {
                    self.update_text = format!("{} is available", r.tag);
                    if self.cfg.auto_update || self.manual_update {
                        self.ready_update = Some(r);
                    }
                }
                UpdMsg::None => {
                    self.manual_update = false;
                    self.update_text = "Up to date".into();
                }
                UpdMsg::Err(e) => {
                    self.manual_update = false;
                    paths::log(&format!("update check failed: {e}"));
                    self.update_text = format!("Update check failed: {e}");
                }
            }
        }
        // Do not restart in the middle of a game or a hearing test unless asked to.
        if self.ready_update.is_some() && (self.manual_update || (!busy && !paths::testing_active())) {
            let r = self.ready_update.take().unwrap();
            self.manual_update = false;
            self.update_text = format!("Installing {}", r.tag);
            paths::write_status(&Status { update: self.update_text.clone(), ..self.status.clone() });
            paths::log(&format!("updating to {}", r.tag));
            if let Err(e) = update::install(&r) {
                self.update_text = format!("Update failed: {e}");
                paths::log(&self.update_text);
            }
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

    /// Point this headphone's output in config.txt at active.txt. The old file is kept as a backup.
    fn connect_apo(&mut self) {
        let c = self.apo.join("config.txt");
        let text = match fs::read(&c) {
            Ok(t) => eq::decode(&t),
            Err(e) => return paths::log(&format!("cannot read config.txt: {e}")),
        };
        let dev = self.cfg.current().device.clone();
        self.outputs = win::outputs();
        let line = self.output(&dev).map(|o| o.apo_line());
        let inc = self.active_path().display().to_string();
        let Some(new) = core::connect_config_txt(&text, &dev, line.as_deref(), &inc) else {
            return self.event(format!("Cannot connect: the output \"{dev}\" is not plugged in"));
        };
        let _ = fs::create_dir_all(self.xs_dir());
        let _ = fs::write(self.xs_dir().join(format!("config-backup-{}.txt", paths::now())), &text);
        let mut last = Ok(());
        for _ in 0..20 {
            last = write_in_place(&c, &new);
            // 32: another program (the Configuration Editor, a virus scan) has it open for a moment.
            if last.as_ref().err().and_then(|e| e.raw_os_error()) != Some(32) {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        match last {
            Ok(()) => self.event(format!("Equalizer APO connected to {dev}")),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                paths::log(&format!("cannot write config.txt ({e}), asking for permission"));
                win::fix_permissions(&self.apo);
            }
            Err(e) => self.event(format!("Could not change Equalizer APO's config.txt: {e}. Close its editor and try again.")),
        }
        self.slow_at = Instant::now();
    }

    fn command(&mut self, c: &str) -> bool {
        // The window saves settings and then sends a command about them.
        self.reload_config_if_changed();
        let (k, v) = c.split_once(':').unwrap_or((c, ""));
        match k {
            "profile" => {
                self.compare_until = None;
                self.switcher.pick(Some(v.to_string()));
                // Picked while using some app? Offer to make it a rule.
                let (pid, exe) = self.front_app.clone();
                self.suggestion = (!core::is_everyday_app(&exe) && self.last_snap.processes.contains(&exe.to_lowercase()))
                    .then(|| core::Suggestion { name: win::app_name(pid, &exe), exe, mode: v.to_string() });
            }
            "learn" => {
                if let Some(l) = self.suggestion.take() {
                    self.cfg.learn(&l);
                    self.save();
                    self.switcher.pick(None);
                    self.event(format!("New rule: {} uses {}", l.name, l.mode));
                }
            }
            "no-learn" => self.suggestion = None,
            "auto" => {
                self.compare_until = None;
                self.switcher.pick(None);
            }
            "headphone" => {
                if self.cfg.headphones.iter().any(|h| h.name == v) && self.cfg.headphone != v {
                    self.cfg.headphone = v.to_string();
                    self.save();
                    self.slow_at = Instant::now();
                }
            }
            "compare" => self.compare_until = (v == "on").then(|| Instant::now() + Duration::from_secs(20)),
            "dolby" => {
                self.dolby.fails = 0;
                // Asked for by hand, so queue it even if the thread is busy.
                self.dolby.busy = self.dolby.tx.send(DolbyJob::Select(v.to_string())).is_ok();
            }
            "dolby-retry" => {
                self.dolby.fails = 0;
                self.dolby.retry_at = Instant::now();
                self.dolby.error.clear();
            }
            "open-dolby" => self.dolby.send(DolbyJob::Open),
            "reload" => {
                self.cfg_mtime = None;
                self.slow_at = Instant::now();
            }
            "fix-permissions" => win::fix_permissions(&self.apo),
            "connect-apo" => self.connect_apo(),
            "apo-devices" => win::open_apo_devices(&self.apo),
            "check-update" => {
                self.manual_update = true;
                self.update_text = "Checking for updates".into();
                self.next_update_check = Instant::now();
            }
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

static BEAT: AtomicU64 = AtomicU64::new(0);

/// Starts a fresh copy of the engine and ends this one.
pub fn restart() -> ! {
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--restarted").spawn();
    }
    std::process::exit(1)
}

/// If the main loop has not moved for ten minutes, something in Windows is stuck: start over.
/// (An open menu, an admin prompt or a slow update can hold it up for a while.)
fn watchdog() {
    std::thread::spawn(|| {
        let (mut last, mut stuck) = (0, 0);
        loop {
            std::thread::sleep(Duration::from_secs(30));
            let now = BEAT.load(Ordering::Relaxed);
            stuck = if now == last { stuck + 1 } else { 0 };
            last = now;
            if stuck >= 20 {
                paths::log("the engine was stuck, restarting it");
                restart();
            }
        }
    });
}

pub fn open_window() {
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
    if std::env::args().any(|a| a == "--restarted") && win::kill_other_copies() > 0 {
        // The window was still open on the old version: open it again on the new one.
        open_window();
    }
    win::refresh_autostart();
    let mut eng = Engine::new();
    let (menu, mut items) = build_menu(&eng.cfg);
    let mut look = (core::mode_color(""), false);
    let tray: TrayIcon = match TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Edition XS")
        .with_icon(icon(look.0, look.1))
        .build()
    {
        Ok(t) => t,
        Err(e) => {
            paths::log(&format!("tray icon failed: {e}"));
            return;
        }
    };
    let seen = paths::app_dir().join("seen");
    if !seen.exists() {
        let _ = fs::write(seen, "1");
        win::set_autostart(true);
        items.startup.set_checked(true);
        open_window();
    }

    let mut next_tick = Instant::now();
    let mut last_tip = String::new();
    let mut front = 0;
    watchdog();
    loop {
        BEAT.fetch_add(1, Ordering::Relaxed);
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                open_window();
            }
        }
        let mut keep = true;
        let mut cmds = paths::take_commands();
        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            let id = &ev.id;
            if id == items.quit.id() {
                cmds.push("quit".into());
            } else if id == items.open.id() {
                open_window();
            } else if id == items.auto.id() {
                cmds.push("auto".into());
            } else if id == items.updates.id() {
                cmds.push("check-update".into());
            } else if id == items.startup.id() {
                let on = items.startup.is_checked();
                if !win::set_autostart(on) {
                    items.startup.set_checked(!on);
                }
            } else if let Some(m) = items.modes.iter().find(|m| m.1.id() == id) {
                cmds.push(format!("profile:{}", m.0));
            } else if let Some(m) = items.headphones.iter().find(|m| m.1.id() == id) {
                cmds.push(format!("headphone:{}", m.0));
            } else if let Some(m) = items.dolby.iter().find(|m| m.1.id() == id) {
                cmds.push(format!("dolby:{}", m.0));
            }
            next_tick = Instant::now();
        }
        for c in cmds {
            keep &= eng.command(&c);
            next_tick = Instant::now();
        }
        if !keep {
            break;
        }
        // Another window came to the front: look now and not at the next second.
        let f = win::foreground();
        if f != front {
            front = f;
            next_tick = Instant::now();
        }
        if Instant::now() >= next_tick {
            eng.reload_config_if_changed();
            eng.tick();
            next_tick = Instant::now() + Duration::from_millis(eng.cfg.poll_ms.clamp(250, 10_000));
            if items.key != menu_key(&eng.cfg) {
                let (menu, new) = build_menu(&eng.cfg);
                tray.set_menu(Some(Box::new(menu)));
                items = new;
            }
            let s = &eng.status;
            items.auto.set_checked(!s.manual);
            for (n, it) in &items.modes {
                it.set_checked(n.eq_ignore_ascii_case(&s.profile));
            }
            for (n, it) in &items.headphones {
                it.set_checked(*n == s.headphone);
            }
            let trouble = s.checks.iter().find(|c| c.level == Level::Bad);
            let now = (core::mode_color(&s.profile), trouble.is_some());
            if now != look {
                let _ = tray.set_icon(Some(icon(now.0, now.1)));
                look = now;
            }
            let tip = match trouble {
                Some(c) => format!("Edition XS needs attention\n{}: {}", c.name, c.detail),
                None => format!("{}: {}\n{}", s.headphone, s.profile, s.reason),
            };
            let tip: String = tip.chars().take(120).collect();
            if tip != last_tip {
                let _ = tray.set_tooltip(Some(&tip));
                last_tip = tip;
            }
        }
        win::wait(150);
    }
    paths::log("quit");
    paths::write_status(&Status { running: false, time: paths::now(), ..eng.status.clone() });
}
