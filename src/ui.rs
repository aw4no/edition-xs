//! Settings / status / hearing-test window (egui). Talks to the tray through files.

use crate::audio::{Mode, Player};
use crate::core::{self, Config, Status, TEST_BANDS};
use crate::{paths, update, win};
use eframe::egui::{self, Color32, RichText};
use std::fs;
use std::time::{Duration, Instant};

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Status,
    Hearing,
    Settings,
}

struct App {
    tab: Tab,
    status: Status,
    last_status: Instant,
    cfg: Config,
    cfg_dirty: bool,
    saved_note: String,
    // hearing test
    player: Option<Player>,
    player_err: String,
    matches: Vec<f32>,
    band: usize,
    mode: Mode,
    master_db: f32,
    strength: f32,
    result: Vec<(f32, f32)>,
    hearing_note: String,
    last_flag: Instant,
    shown: bool,
}

fn hearing_save_path() -> std::path::PathBuf {
    paths::app_dir().join("hearing.json")
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> App {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let mut style = (*cc.egui_ctx.style()).clone();
        style.spacing.item_spacing = egui::vec2(8.0, 7.0);
        style.spacing.slider_width = 230.0;
        cc.egui_ctx.set_style(style);
        let matches = fs::read_to_string(hearing_save_path())
            .ok()
            .and_then(|t| serde_json::from_str::<Vec<f32>>(&t).ok())
            .filter(|v| v.len() == TEST_BANDS.len())
            .unwrap_or_else(|| vec![0.0; TEST_BANDS.len()]);
        App {
            tab: Tab::Status,
            status: paths::read_status(),
            last_status: Instant::now(),
            cfg: paths::load_config(),
            cfg_dirty: false,
            saved_note: String::new(),
            player: None,
            player_err: String::new(),
            matches,
            band: 0,
            mode: Mode::Off,
            master_db: -6.0,
            strength: 0.8,
            result: vec![],
            hearing_note: String::new(),
            last_flag: Instant::now() - Duration::from_secs(10),
            shown: false,
        }
    }

    fn status_tab(&mut self, ui: &mut egui::Ui) {
        let s = self.status.clone();
        if s.version.is_empty() || s.mode == "stopped" {
            ui.colored_label(Color32::from_rgb(255, 170, 60), "The tray engine is not running.");
            if ui.button("Start it").clicked() {
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).spawn();
                }
            }
            ui.separator();
        }
        if !s.warning.is_empty() {
            egui::Frame::none()
                .fill(Color32::from_rgb(70, 40, 10))
                .inner_margin(8.0)
                .rounding(6.0)
                .show(ui, |ui| {
                    ui.label(RichText::new(&s.warning).color(Color32::from_rgb(255, 200, 120)));
                    ui.horizontal(|ui| {
                        if s.warning.contains("not using") && ui.button("Connect to Equalizer APO").clicked() {
                            paths::send_command("connect-apo");
                        }
                        if ui.button("Fix permissions (admin prompt)").clicked() {
                            paths::send_command("fix-permissions");
                        }
                    });
                });
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new(&s.profile).size(26.0).strong());
            ui.label(RichText::new(format!("{} · {}", s.mode, s.reason)).weak());
        });
        egui::Grid::new("st").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
            ui.label("Windows volume");
            ui.label(format!("{:.1} dB  ({})", s.volume_db, s.volume_device));
            ui.end_row();
            ui.label("Loudness EQ");
            ui.horizontal(|ui| {
                if s.loudness_bass > 0.0 || s.loudness_treble > 0.0 {
                    ui.label(format!("+{:.1} dB bass, +{:.1} dB treble", s.loudness_bass, s.loudness_treble));
                } else {
                    ui.label("off at this volume");
                }
                if ui.small_button("This is my normal volume").clicked() {
                    paths::send_command("loudness-ref");
                }
            });
            ui.end_row();
            ui.label("Personal EQ");
            ui.label(if s.testing {
                "paused (hearing test)"
            } else if s.personal_active {
                "on"
            } else {
                "off"
            });
            ui.end_row();
            ui.label("Dolby Access");
            ui.label(if s.dolby_status.is_empty() { s.dolby.clone() } else { s.dolby_status.clone() });
            ui.end_row();
        });
        ui.separator();
        ui.label("Pick a profile (holds until the app in front changes):");
        ui.horizontal_wrapped(|ui| {
            if ui.selectable_label(s.mode == "auto", "Auto").clicked() {
                paths::send_command("auto");
            }
            for p in &self.cfg.profiles {
                let on = s.mode == "manual" && s.profile == p.name;
                if ui.selectable_label(on, &p.name).clicked() {
                    paths::send_command(&format!("profile:{}", p.name));
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("Dolby now:");
            for d in ["Game", "Movie", "Music"] {
                if ui.button(d).clicked() {
                    paths::send_command(&format!("dolby:{d}"));
                }
            }
        });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui.button("Open log").clicked() {
                win::edit(&paths::log_path());
            }
            if ui.button("Open active.txt").clicked() && !s.active_file.is_empty() {
                win::edit(std::path::Path::new(&s.active_file));
            }
            if ui.button(format!("Check for updates (v{})", update::current())).clicked() {
                paths::send_command("check-update");
            }
            if ui.button("Quit tray").clicked() {
                paths::send_command("quit");
            }
        });
        if !s.update.is_empty() {
            ui.label(RichText::new(&s.update).weak());
        }
    }

    fn hearing_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(
            "Treble matching: you hear a 1 kHz noise band, then a test band, over and over. \
             Move the slider until both sound equally loud. It finds peaks and dips that are \
             specific to your ears and your fit, and makes a small EQ just for those.",
        );
        ui.label(
            RichText::new(
                "Before you start: wear the Edition XS as you normally do, quiet room, turn Windows \
                 Spatial sound (Dolby Atmos) OFF, Windows volume at your normal level. The test plays on the Edition XS DAC even if it isn't the default device. \
                 Your EQ, crossfeed and loudness are paused automatically while the test plays.",
            )
            .weak(),
        );
        if self.player.is_none() {
            if ui.button(RichText::new("▶ Start the test sound").size(16.0)).clicked() {
                match Player::start(&self.cfg.apo_device) {
                    Ok(p) => {
                        self.player = Some(p);
                        self.mode = Mode::Alternate;
                        self.player_err.clear();
                    }
                    Err(e) => self.player_err = e,
                }
            }
            if !self.player_err.is_empty() {
                ui.colored_label(Color32::LIGHT_RED, &self.player_err);
            }
        } else {
            let dev = self.player.as_ref().map(|p| p.device.clone()).unwrap_or_default();
            ui.label(RichText::new(format!("Playing on: {dev}")).weak());
            ui.horizontal(|ui| {
                ui.label("Level");
                ui.add(egui::Slider::new(&mut self.master_db, -30.0..=0.0).suffix(" dB").step_by(1.0));
            });
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.mode, Mode::Alternate, "Alternate");
                ui.selectable_value(&mut self.mode, Mode::RefOnly, "1 kHz only");
                ui.selectable_value(&mut self.mode, Mode::TestOnly, "Test band only");
                ui.selectable_value(&mut self.mode, Mode::Off, "Pause");
                if ui.button("Stop").clicked() {
                    self.player = None;
                    self.mode = Mode::Off;
                }
            });
        }
        ui.separator();
        egui::Grid::new("bands").num_columns(3).spacing([10.0, 4.0]).show(ui, |ui| {
            for (i, f) in TEST_BANDS.iter().enumerate() {
                let label = format!("{} kHz", f / 1000.0);
                if ui.selectable_label(self.band == i, label).clicked() {
                    self.band = i;
                }
                let r = ui.add(egui::Slider::new(&mut self.matches[i], -20.0..=20.0).suffix(" dB").step_by(0.5));
                if r.changed() || r.drag_started() || r.clicked() {
                    self.band = i;
                }
                ui.label(if self.band == i { "◀ playing" } else { "" });
                ui.end_row();
            }
        });
        ui.horizontal(|ui| {
            if ui.button("◀ Prev").clicked() && self.band > 0 {
                self.band -= 1;
            }
            if ui.button("Next ▶").clicked() && self.band + 1 < TEST_BANDS.len() {
                self.band += 1;
            }
            if ui.button("Reset all").clicked() {
                self.matches.iter_mut().for_each(|m| *m = 0.0);
                self.result.clear();
            }
        });
        ui.label(RichText::new("Slider up = the test band sounded quieter than 1 kHz. Tip: do the whole list twice.").weak());
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Correction strength");
            ui.add(egui::Slider::new(&mut self.strength, 0.3..=1.0).fixed_decimals(2));
        });
        ui.horizontal(|ui| {
            if ui.button("Make my EQ").clicked() {
                let m: Vec<(f32, f32)> = TEST_BANDS.iter().cloned().zip(self.matches.iter().cloned()).collect();
                self.result = core::personal_filters(&m, self.strength);
                let _ = fs::write(hearing_save_path(), serde_json::to_string(&self.matches).unwrap_or_default());
                self.hearing_note = if self.result.is_empty() {
                    "Nothing stood out: your matches follow a smooth curve, so no personal EQ is needed.".into()
                } else {
                    String::new()
                };
            }
            if ui.button("Save and turn on").clicked() {
                let dir = win::apo_config_dir(&self.cfg).join("XS");
                let txt = core::personal_text(&self.result);
                self.hearing_note = match fs::write(dir.join("personal.txt"), txt) {
                    Ok(()) => {
                        self.cfg.personal_eq = true;
                        paths::save_config(&self.cfg);
                        paths::send_command("reload");
                        "Saved. It is applied on top of every profile.".into()
                    }
                    Err(e) => format!("Could not save ({e}). Use Fix permissions on the Status tab."),
                };
            }
            if ui.button("Remove personal EQ").clicked() {
                let p = win::apo_config_dir(&self.cfg).join("XS").join("personal.txt");
                let _ = fs::remove_file(p);
                paths::send_command("reload");
                self.hearing_note = "Personal EQ removed.".into();
            }
        });
        for (f, g) in &self.result {
            ui.monospace(format!("PK {:>6.0} Hz  {:+.1} dB  Q 4.32", f, g));
        }
        if !self.hearing_note.is_empty() {
            ui.label(&self.hearing_note);
        }
    }

    fn settings_tab(&mut self, ui: &mut egui::Ui) {
        let c = &mut self.cfg;
        let mut ch = false;
        egui::ComboBox::from_label("Default profile (when no rule matches)")
            .selected_text(c.default_profile.clone())
            .show_ui(ui, |ui| {
                for p in c.profiles.clone() {
                    ch |= ui.selectable_value(&mut c.default_profile, p.name.clone(), &p.name).changed();
                }
            });
        ch |= ui.checkbox(&mut c.dolby_enabled, "Switch Dolby Access profile automatically (Game / Movie)").changed();
        ui.label(RichText::new("Dolby Access must be open (minimised is fine) for this to work.").weak());
        ch |= ui.checkbox(&mut c.personal_eq, "Apply my personal hearing EQ").changed();
        ch |= ui.checkbox(&mut c.auto_update, "Update automatically from GitHub").changed();
        ui.separator();
        ui.label(RichText::new("Loudness EQ (adds bass and a little treble as you turn Windows volume down)").strong());
        let l = &mut c.loudness;
        ch |= ui.checkbox(&mut l.enabled, "On").changed();
        ch |= ui
            .add(egui::Slider::new(&mut l.reference_db, -30.0..=0.0).suffix(" dB").text("no boost at or above"))
            .changed();
        ch |= ui.add(egui::Slider::new(&mut l.bass_per_db, 0.0..=0.8).text("bass per dB below")).changed();
        ch |= ui.add(egui::Slider::new(&mut l.treble_per_db, 0.0..=0.4).text("treble per dB below")).changed();
        ch |= ui.add(egui::Slider::new(&mut l.max_bass_db, 0.0..=12.0).suffix(" dB").text("max bass")).changed();
        ch |= ui.add(egui::Slider::new(&mut l.max_treble_db, 0.0..=6.0).suffix(" dB").text("max treble")).changed();
        ui.separator();
        ui.label(RichText::new("Rules").strong());
        for r in &c.rules {
            let what = [r.profile.clone(), r.dolby.as_ref().map(|d| format!("Dolby {d}"))]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" + ");
            ui.label(format!("• {} → {}", r.name, what));
        }
        ui.horizontal(|ui| {
            if ui.button("Edit rules and everything else (config.toml)").clicked() {
                win::edit(&paths::config_path());
            }
            if ui.button("Start with Windows").clicked() {
                win::set_autostart(true);
            }
        });
        if ch {
            self.cfg_dirty = true;
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.add_enabled(self.cfg_dirty, egui::Button::new("Save")).clicked() {
                paths::save_config(&self.cfg);
                self.cfg_dirty = false;
                self.saved_note = "Saved, applied within a second.".into();
            }
            if ui.button("Reload from file").clicked() {
                self.cfg = paths::load_config();
                self.cfg_dirty = false;
            }
            ui.label(&self.saved_note);
        });
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.shown {
            // Windows sometimes starts a window launched from the tray minimised.
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.shown = true;
        }
        if self.last_status.elapsed() > Duration::from_millis(500) {
            self.status = paths::read_status();
            self.last_status = Instant::now();
        }
        if let Some(p) = &self.player {
            p.set(self.mode, self.band, self.matches[self.band], self.master_db);
            if self.mode != Mode::Off && self.last_flag.elapsed() > Duration::from_secs(1) {
                let _ = fs::write(paths::testing_flag(), "1");
                self.last_flag = Instant::now();
            }
        }
        egui::TopBottomPanel::top("tabs").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Edition XS");
                ui.add_space(12.0);
                ui.selectable_value(&mut self.tab, Tab::Status, "Status");
                ui.selectable_value(&mut self.tab, Tab::Hearing, "Hearing test");
                ui.selectable_value(&mut self.tab, Tab::Settings, "Settings");
            });
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| match self.tab {
                Tab::Status => self.status_tab(ui),
                Tab::Hearing => self.hearing_tab(ui),
                Tab::Settings => self.settings_tab(ui),
            });
        });
        ctx.request_repaint_after(Duration::from_millis(500));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let _ = fs::remove_file(paths::testing_flag());
    }
}

pub fn run() -> Result<(), String> {
    // One window: if it is already open, bring it up. If the other copy has no window
    // (e.g. left over from before an update), open a new one anyway.
    if !win::single_instance("Local\\EditionXS-Window") && win::focus_window("Edition XS") {
        return Ok(());
    }
    let opts = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Edition XS")
            .with_inner_size([560.0, 720.0])
            .with_min_inner_size([420.0, 400.0]),
        ..Default::default()
    };
    eframe::run_native("Edition XS", opts, Box::new(|cc| Ok(Box::new(App::new(cc))))).map_err(|e| e.to_string())
}
