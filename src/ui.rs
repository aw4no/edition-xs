//! The window: what is happening, headphones, app rules, hearing test, settings (egui).
//! Talks to the tray engine through files.

use crate::audio::{Mode, Player};
use crate::autoeq::{self, Entry};
use crate::core::{self, Config, Headphone, Level, Profile, Rule, Status, TEST_BANDS};
use crate::eq::{self, Eq};
use crate::{paths, update, win};
use eframe::egui::{self, pos2, vec2, Align, Align2, Color32, FontFamily, FontId, Layout, Margin, RichText, Sense, Stroke, Ui};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};

const BG: Color32 = Color32::from_rgb(17, 19, 24);
const CARD: Color32 = Color32::from_rgb(27, 30, 37);
const FIELD: Color32 = Color32::from_rgb(39, 43, 53);
const LINE: Color32 = Color32::from_rgb(48, 53, 64);
const TEXT: Color32 = Color32::from_rgb(232, 235, 241);
const DIM: Color32 = Color32::from_rgb(158, 166, 181);
const BLUE: Color32 = Color32::from_rgb(90, 170, 255);
const GREEN: Color32 = Color32::from_rgb(76, 200, 130);
const AMBER: Color32 = Color32::from_rgb(255, 176, 74);
const RED: Color32 = Color32::from_rgb(255, 105, 100);

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Home,
    Headphones,
    Apps,
    Hearing,
    Settings,
}

/// Answers from the download threads.
enum Net {
    Index(Result<Vec<Entry>, String>),
    File(Entry, Result<String, String>),
}

/// An EQ file waiting for "what is this for?".
struct Import {
    text: String,
    eq: Eq,
    source: String,
    /// None = a new headphone, Some = a mode of the current one.
    into_mode: Option<String>,
    name: String,
    device: String,
    error: String,
}

#[derive(Default)]
struct AddRule {
    apps: Vec<win::AppInfo>,
    filter: String,
    picked: Option<win::AppInfo>,
    profile: Option<String>,
    dolby: Option<String>,
}

struct App {
    tab: Tab,
    opened: Instant,
    status: Status,
    status_seen: bool,
    status_at: Instant,
    cfg: Config,
    cfg_mtime: Option<SystemTime>,
    dirty: Option<Instant>,
    outputs: Vec<win::Output>,
    apo: PathBuf,
    // live picture
    curve: Eq,
    curve_at: Instant,
    meter: Option<win::Meter>,
    meter_for: String,
    meter_at: Instant,
    level: f32,
    heard_at: Option<Instant>,
    // headphones
    net_tx: Sender<Net>,
    net_rx: Receiver<Net>,
    index: Option<Vec<Entry>>,
    loading: bool,
    net_error: String,
    query: String,
    import: Option<Import>,
    note: String,
    remove_ask: Option<String>,
    // app rules
    add: Option<AddRule>,
    editing: Option<usize>,
    words: String,
    add_app_to: Option<AddRule>,
    // hearing test
    player: Option<Player>,
    player_err: String,
    matches: Vec<f32>,
    band: usize,
    step: u8,
    mode: Mode,
    volume: f32,
    strength: f32,
    result: Vec<(f32, f32)>,
    hearing_note: String,
    flag_at: Instant,
    autostart: bool,
    shown: bool,
}

// ------------------------------------------------------------------ small widgets

fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

fn h(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(FontId::new(size, bold())).color(TEXT)
}

fn dim(text: impl Into<String>) -> RichText {
    RichText::new(text).color(DIM)
}

fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::none()
        .fill(CARD)
        .rounding(10.0)
        .inner_margin(Margin::same(14.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

fn dot(ui: &mut Ui, color: Color32, size: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    ui.painter().circle_filled(r.center(), size * 0.5, color);
}

/// A line whose contents are centred vertically, however tall each is.
fn row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    let w = ui.available_width();
    ui.allocate_ui_with_layout(vec2(w, 32.0), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_height(32.0);
        add(ui)
    })
}

/// Label on the left, control on the right.
fn field<R>(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    row(ui, |ui| {
        column(ui, 104.0, label);
        add(ui)
    })
    .inner
}

/// Left-aligned text in a column of fixed width.
fn column(ui: &mut Ui, width: f32, text: impl Into<egui::WidgetText>) {
    ui.allocate_ui_with_layout(vec2(width, 20.0), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_width(width);
        ui.add(egui::Label::new(text).truncate());
    });
}

fn text_box(ui: &mut Ui, text: &mut String, width: f32) -> bool {
    ui.add(egui::TextEdit::singleline(text).margin(vec2(10.0, 6.0)).desired_width(width - 20.0)).changed()
}

fn primary(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).font(FontId::new(15.0, bold())).color(Color32::from_rgb(8, 20, 34)))
        .fill(BLUE)
        .min_size(vec2(0.0, 32.0))
}

/// On/off switch with a label; the whole line is clickable.
fn switch(ui: &mut Ui, on: &mut bool, label: &str) -> bool {
    let r = ui
        .horizontal(|ui| {
            let (r, mut resp) = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::click());
            resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *on, label));
            if !label.is_empty() {
                resp |= ui.add(egui::Label::new(label).sense(Sense::click()));
            }
            if resp.clicked() {
                *on = !*on;
            }
            let t = ui.ctx().animate_bool(resp.id, *on);
            let p = ui.painter();
            p.rect_filled(r, 10.0, if *on { BLUE } else { LINE });
            p.circle_filled(pos2(r.left() + 10.0 + 16.0 * t, r.center().y), 7.0, Color32::WHITE);
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
        })
        .inner;
    r.clicked()
}

/// Drop-down of choices where None has its own wording. True if changed.
fn choose(ui: &mut Ui, id: impl std::hash::Hash, cur: &mut Option<String>, none: &str, all: &[String], width: f32) -> bool {
    let before = cur.clone();
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .selected_text(cur.clone().unwrap_or_else(|| none.to_string()))
        .show_ui(ui, |ui| {
            ui.selectable_value(cur, None, none);
            for a in all {
                ui.selectable_value(cur, Some(a.clone()), a);
            }
        });
    *cur != before
}

fn ago(t: u64) -> String {
    let s = paths::now().saturating_sub(t);
    match s {
        0..=4 => "now".into(),
        5..=59 => format!("{s} s ago"),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86399 => format!("{} h ago", s / 3600),
        _ => format!("{} d ago", s / 86400),
    }
}

fn hint(mode: &str) -> &'static str {
    match mode.to_lowercase().as_str() {
        "impressive" => "Everyday: deep bass, smooth treble",
        "harman" => "Neutral, for soundtracks and vocals",
        "original" => "Your EQ file exactly as it is",
        "club punch" => "Kick you can feel, for EDM",
        "basshead" => "Maximum sub-bass",
        "valorant" => "Less rumble, clearer footsteps",
        "bypass" => "No EQ",
        _ => "Your own EQ file",
    }
}

fn draw_curve(ui: &mut Ui, eq: &Eq, color: Color32, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let p = ui.painter_at(rect);
    let plot = egui::Rect::from_min_max(rect.min + vec2(26.0, 6.0), rect.max - vec2(6.0, 16.0));
    let top = eq::grid(120).map(|f| eq.db(f).abs()).fold(6.0, f64::max).min(24.0);
    let span = (top / 6.0).ceil() * 6.0;
    let x = |f: f64| plot.left() + plot.width() * ((f / 20.0).ln() / 1000f64.ln()) as f32;
    let y = |d: f64| plot.center().y - plot.height() * 0.5 * (d / span) as f32;
    let small = FontId::proportional(10.5);
    for d in [-span, 0.0, span] {
        p.hline(plot.x_range(), y(d), Stroke::new(1.0_f32, if d == 0.0 { Color32::from_rgb(70, 77, 92) } else { LINE }));
        p.text(pos2(plot.left() - 4.0, y(d)), Align2::RIGHT_CENTER, format!("{d:+.0}").replace("+0", "0"), small.clone(), DIM);
    }
    for (f, t) in [(50.0, "50"), (100.0, "100"), (200.0, "200"), (500.0, "500"), (1000.0, "1k"), (2000.0, "2k"), (5000.0, "5k"), (10000.0, "10k")] {
        p.vline(x(f), plot.y_range(), Stroke::new(1.0_f32, Color32::from_rgb(36, 40, 49)));
        p.text(pos2(x(f), rect.bottom()), Align2::CENTER_BOTTOM, t, small.clone(), DIM);
    }
    let pts: Vec<egui::Pos2> = eq::grid(240).map(|f| pos2(x(f), y(eq.db(f).clamp(-span, span)))).collect();
    p.add(egui::Shape::line(pts, Stroke::new(2.2_f32, color)));
}

fn fonts(ctx: &egui::Context) {
    let mut f = egui::FontDefinitions::default();
    let mut add = |file: &str, key: &str| -> bool {
        match fs::read(Path::new(r"C:\Windows\Fonts").join(file)).or_else(|_| fs::read(Path::new("/usr/share/fonts/dev").join(file))) {
            Ok(b) => {
                f.font_data.insert(key.into(), egui::FontData::from_owned(b));
                true
            }
            Err(_) => false,
        }
    };
    // Segoe UI also covers Vietnamese, which the built-in font does not.
    let (reg, semi) = (add("segoeui.ttf", "segoe"), add("seguisb.ttf", "segoe-bold"));
    let base = f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let list = |first: &[(&str, bool)]| {
        let mut v: Vec<String> = first.iter().filter(|x| x.1).map(|x| x.0.to_string()).collect();
        v.extend(base.clone());
        v
    };
    f.families.insert(FontFamily::Proportional, list(&[("segoe", reg)]));
    f.families.insert(bold(), list(&[("segoe-bold", semi), ("segoe", reg)]));
    ctx.set_fonts(f);
}

fn theme(ctx: &egui::Context) {
    fonts(ctx);
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.window_stroke = Stroke::new(1.0_f32, LINE);
    v.extreme_bg_color = Color32::from_rgb(20, 22, 28);
    v.override_text_color = Some(TEXT);
    v.hyperlink_color = BLUE;
    v.selection.bg_fill = Color32::from_rgb(38, 78, 122);
    v.selection.stroke = Stroke::new(1.0_f32, TEXT);
    for (w, fill) in [
        (&mut v.widgets.inactive, FIELD),
        (&mut v.widgets.hovered, Color32::from_rgb(52, 58, 71)),
        (&mut v.widgets.active, Color32::from_rgb(62, 69, 84)),
        (&mut v.widgets.open, Color32::from_rgb(52, 58, 71)),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.rounding = 6.0.into();
        w.bg_stroke = Stroke::NONE;
        w.expansion = 0.0;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
    ctx.set_visuals(v);
    let mut s = (*ctx.style()).clone();
    s.spacing.item_spacing = vec2(8.0, 8.0);
    s.spacing.button_padding = vec2(11.0, 6.0);
    s.spacing.interact_size.y = 26.0;
    s.spacing.combo_width = 150.0;
    use egui::TextStyle::*;
    s.text_styles.insert(Body, FontId::proportional(14.5));
    s.text_styles.insert(Button, FontId::proportional(14.5));
    s.text_styles.insert(Small, FontId::proportional(12.5));
    s.text_styles.insert(Heading, FontId::new(19.0, bold()));
    ctx.set_style(s);
}

fn hearing_save_path(headphone: &str) -> PathBuf {
    paths::app_dir().join(format!("hearing-{}.json", core::slug(headphone)))
}

fn load_matches(headphone: &str) -> Vec<f32> {
    fs::read_to_string(hearing_save_path(headphone))
        .or_else(|_| fs::read_to_string(paths::app_dir().join("hearing.json")))
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<f32>>(&t).ok())
        .filter(|v| v.len() == TEST_BANDS.len())
        .unwrap_or_else(|| vec![0.0; TEST_BANDS.len()])
}

// ------------------------------------------------------------------ app

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> App {
        theme(&cc.egui_ctx);
        let _ = fs::write(paths::window_flag(), "1");
        let (net_tx, net_rx) = channel();
        let cfg = paths::load_config();
        let past = Instant::now().checked_sub(Duration::from_secs(60)).unwrap_or_else(Instant::now);
        let start = match std::env::var("EDITION_XS_TAB").as_deref() {
            Ok("headphones") => Tab::Headphones,
            Ok("apps") => Tab::Apps,
            Ok("hearing") => Tab::Hearing,
            Ok("settings") => Tab::Settings,
            _ => Tab::Home,
        };
        App {
            tab: start,
            opened: Instant::now(),
            status: paths::read_status().unwrap_or_default(),
            status_seen: false,
            status_at: past,
            cfg_mtime: paths::mtime(&paths::config_path()),
            dirty: None,
            outputs: win::outputs(),
            apo: win::apo_config_dir(&cfg),
            curve: Eq::default(),
            curve_at: past,
            meter: None,
            meter_for: String::new(),
            meter_at: past,
            level: 0.0,
            heard_at: None,
            net_tx,
            net_rx,
            index: None,
            loading: false,
            net_error: String::new(),
            query: String::new(),
            import: None,
            note: String::new(),
            remove_ask: None,
            add: None,
            editing: None,
            words: String::new(),
            add_app_to: None,
            player: None,
            player_err: String::new(),
            matches: load_matches(&cfg.headphone),
            band: 0,
            step: 0,
            mode: Mode::Off,
            volume: -6.0,
            strength: 0.8,
            result: vec![],
            hearing_note: String::new(),
            flag_at: past,
            autostart: win::autostart_enabled(),
            shown: false,
            cfg,
        }
    }

    /// Settings are saved by themselves a moment after the last change.
    fn touch(&mut self) {
        self.dirty = Some(Instant::now());
    }

    fn save_now(&mut self) {
        self.dirty = None;
        paths::save_config(&self.cfg);
        self.cfg_mtime = paths::mtime(&paths::config_path());
    }

    fn alive(&self) -> bool {
        self.status.running && paths::now().saturating_sub(self.status.time) < 10
    }

    /// Mode names of all headphones, for the rules.
    fn mode_names(&self) -> Vec<String> {
        let mut v: Vec<String> = vec![];
        for p in self.cfg.current().profiles.iter().chain(self.cfg.headphones.iter().flat_map(|h| &h.profiles)) {
            if !v.iter().any(|x| x.eq_ignore_ascii_case(&p.name)) {
                v.push(p.name.clone());
            }
        }
        v
    }

    fn fix(&mut self, cmd: &str) {
        match cmd {
            "get-apo" => win::open("https://sourceforge.net/projects/equalizerapo/"),
            "sound-settings" => win::open("ms-settings:sound"),
            "edit-config" => win::edit(&paths::config_path()),
            c => paths::send_command(c),
        }
    }

    // -------------------------------------------------------------- home

    fn home(&mut self, ui: &mut Ui) {
        let mut s = self.status.clone();
        let alive = self.alive();
        s.comparing &= alive;
        let waiting = !alive && self.opened.elapsed() < Duration::from_secs(5);
        let bad = s.checks.iter().filter(|c| c.level == Level::Bad).count();
        let (color, title, sub) = if waiting {
            (DIM, "Connecting".to_string(), String::new())
        } else if !alive {
            (RED, "Not running".into(), "The part that switches your EQ is closed.".into())
        } else if bad > 0 {
            (AMBER, "Needs attention".into(), "See the list below for what to fix.".into())
        } else {
            (GREEN, "Working".into(), format!("Watching your apps, last look {}", ago(s.time)))
        };
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
                if alive {
                    let t = (ui.input(|i| i.time) % 2.0) as f32 / 2.0;
                    let a = ((1.0 - t) * 90.0) as u8;
                    ui.painter().circle_filled(
                        r.center(),
                        8.0 + 9.0 * t,
                        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), a),
                    );
                }
                ui.painter().circle_filled(r.center(), 8.0, color);
                ui.vertical(|ui| {
                    ui.label(h(title, 20.0));
                    if !sub.is_empty() {
                        ui.label(dim(sub));
                    }
                });
                if !alive && !waiting {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.add(primary("Start it")).clicked() {
                            if let Ok(exe) = std::env::current_exe() {
                                let _ = std::process::Command::new(exe).spawn();
                            }
                            self.opened = Instant::now();
                        }
                    });
                }
            });
            if self.meter.is_some() {
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    let heard = self.heard_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1500));
                    let hp = self.cfg.current().name.clone();
                    ui.label(dim(if heard { format!("Sound is playing on {hp}") } else { format!("Nothing is playing on {hp}") }));
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
                    ui.painter().rect_filled(r, 4.0, FIELD);
                    // -50 dB .. 0 dB
                    let db = 20.0 * self.level.max(1e-5).log10();
                    let w = ((db + 50.0) / 50.0).clamp(0.0, 1.0);
                    if w > 0.0 {
                        ui.painter().rect_filled(egui::Rect::from_min_size(r.min, vec2(r.width() * w, r.height())), 4.0, GREEN);
                    }
                });
            }
        });

        if self.cfg.headphones.len() > 1 {
            card(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Headphone");
                    let names: Vec<String> = self.cfg.headphones.iter().map(|x| x.name.clone()).collect();
                    for n in names {
                        if ui.selectable_label(self.cfg.headphone == n, &n).clicked() {
                            self.use_headphone(&n);
                        }
                    }
                });
            });
        }

        card(ui, |ui| {
            row(ui, |ui| {
                dot(ui, if s.comparing { DIM } else { rgb(core::mode_color(&s.profile)) }, 14.0);
                ui.label(h(if s.comparing { "EQ is off" } else { &s.profile }, 22.0));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let t = if s.comparing { "Turn EQ back on" } else { "Hear it without EQ" };
                    if ui.add_enabled(alive && !s.testing, egui::Button::new(t)).on_hover_text("Same loudness, no EQ, for 20 seconds. If the sound changes, the EQ is really working.").clicked() {
                        paths::send_command(if s.comparing { "compare:off" } else { "compare:on" });
                    }
                });
            });
            let why = if s.comparing {
                "Same loudness, so you hear only what the EQ does. It comes back by itself.".into()
            } else if s.testing {
                "The hearing test is running".into()
            } else if s.manual {
                "Picked by you. A game or app with its own rule still takes over.".to_string()
            } else if s.reason == "no rule applies" {
                "Your default. No rule applies right now.".into()
            } else {
                format!("Automatic, because of the rule \"{}\"", s.reason)
            };
            ui.label(dim(why));
            if !s.playing.is_empty() {
                ui.add(egui::Label::new(dim(format!("Playing: {}", s.playing))).truncate());
            }
            if let Some(l) = s.suggestion.as_ref().filter(|_| alive) {
                egui::Frame::none().fill(Color32::from_rgb(30, 48, 70)).rounding(8.0).inner_margin(Margin::symmetric(12.0, 6.0)).show(ui, |ui| {
                    row(ui, |ui| {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("No").clicked() {
                                paths::send_command("no-learn");
                                self.status.suggestion = None;
                            }
                            if ui.add(primary("Yes, always")).clicked() {
                                paths::send_command("learn");
                                self.status.suggestion = None;
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(egui::Label::new(format!("Always use {} with {}?", l.mode, l.name)).wrap());
                            });
                        });
                    });
                });
            }
            let flat = Eq::default();
            let color = if s.comparing { DIM } else { rgb(core::mode_color(&s.profile)) };
            draw_curve(ui, if s.comparing { &flat } else { &self.curve }, color, 130.0);
        });

        card(ui, |ui| {
            ui.label(h("Choose a mode", 16.0));
            let modes: Vec<(String, &str)> = std::iter::once(("Automatic".to_string(), "Follows your apps and music"))
                .chain(self.cfg.current().profiles.iter().map(|p| (p.name.clone(), hint(&p.name))))
                .collect();
            let gap = 8.0;
            let cols = if ui.available_width() > 640.0 { 4 } else { 2 };
            let w = (ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32;
            for row in modes.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (name, what) in row {
                        let auto = name == "Automatic";
                        let on = if auto { !s.manual } else { s.manual && s.profile.eq_ignore_ascii_case(name) };
                        if tile(ui, name, what, on, if auto { TEXT } else { rgb(core::mode_color(name)) }, w) {
                            paths::send_command(&if auto { "auto".into() } else { format!("profile:{name}") });
                            // Show it at once; the engine confirms within a moment.
                            self.status.manual = !auto;
                            if !auto {
                                self.status.profile = name.clone();
                            }
                        }
                    }
                });
            }
        });

        if !s.checks.is_empty() {
            card(ui, |ui| {
                ui.label(h("Is everything working?", 16.0));
                for c in &s.checks {
                    row(ui, |ui| {
                        let col = match c.level {
                            _ if !alive => DIM,
                            Level::Ok => GREEN,
                            Level::Info => AMBER,
                            Level::Bad => RED,
                        };
                        dot(ui, col, 10.0);
                        column(ui, 130.0, h(&c.name, 14.5));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if !c.fix.is_empty() && alive && ui.button(&c.fix_label).clicked() {
                                self.fix(&c.fix);
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                ui.add(egui::Label::new(dim(&c.detail)).wrap());
                            });
                        });
                    });
                }
            });
        }

        if !s.history.is_empty() {
            card(ui, |ui| {
                ui.label(h("What it did", 16.0));
                for e in s.history.iter().take(8) {
                    ui.horizontal(|ui| {
                        column(ui, 84.0, dim(ago(e.t)));
                        ui.add(egui::Label::new(&e.text).truncate());
                    });
                }
            });
        }
    }

    // -------------------------------------------------------------- headphones

    fn use_headphone(&mut self, name: &str) {
        if self.cfg.headphone != name {
            self.cfg.headphone = name.into();
            self.matches = load_matches(name);
            self.result.clear();
            self.step = 0;
            self.stop_test();
            self.save_now();
        }
    }

    fn offer(&mut self, bytes: &[u8], source: &str, name: &str) {
        self.note.clear();
        match eq::import(bytes) {
            Ok(text) => {
                self.outputs = win::outputs();
                let cur = self.cfg.current().device.clone();
                let device = self
                    .outputs
                    .iter()
                    .find(|o| o.default)
                    .or_else(|| self.outputs.iter().find(|o| core::device_match(&o.name, &cur)))
                    .map(|o| o.name.clone())
                    .unwrap_or(cur);
                self.import = Some(Import {
                    eq: eq::parse(&text),
                    text,
                    source: source.into(),
                    into_mode: None,
                    name: self.cfg.free_name(name),
                    device,
                    error: String::new(),
                });
            }
            Err(e) => self.note = format!("{source}: {e}"),
        }
        self.tab = Tab::Headphones;
    }

    fn offer_file(&mut self, p: &Path) {
        let source = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        match fs::read(p) {
            Ok(b) => self.offer(&b, &source, &eq::nice_name(&source)),
            Err(e) => {
                self.note = format!("Cannot read {source}: {e}");
                self.tab = Tab::Headphones;
            }
        }
    }

    fn write_preset(&self, headphone: &str, mode: &str, text: &str) -> Result<String, String> {
        let file = format!("{}/{}.txt", core::slug(headphone), core::slug(mode));
        let p = core::preset_path(&self.apo.join("XS").join("presets"), &file);
        p.parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|_| fs::write(&p, text))
            .map(|_| file)
            .map_err(|e| format!("Could not save it ({e}). Use \"Fix\" next to EQ file on the Home page, then try again."))
    }

    fn finish_import(&mut self) {
        let Some(mut i) = self.import.take() else { return };
        let r = match &i.into_mode {
            None => {
                let name = self.cfg.free_name(&i.name);
                self.write_preset(&name, "original", &i.text).map(|file| {
                    let new = Headphone::from_file(&name, &i.device, &file);
                    self.cfg.headphones.push(new);
                    self.use_headphone(&name);
                    let linked = fs::read(self.apo.join("config.txt"))
                        .map(|t| core::is_connected(&eq::decode(&t), &i.device))
                        .unwrap_or(false);
                    if !linked {
                        paths::send_command("connect-apo");
                    }
                    self.note = format!("{name} is ready and in use. Every mode works with it.");
                })
            }
            Some(m) => {
                let m = m.trim().to_string();
                let hp = self.cfg.headphone.clone();
                self.write_preset(&hp, &m, &i.text).map(|file| {
                    let list = self.cfg.headphones.iter_mut().find(|x| x.name == hp).map(|x| &mut x.profiles);
                    if let Some(list) = list {
                        match list.iter_mut().find(|p| p.name.eq_ignore_ascii_case(&m)) {
                            Some(p) => {
                                p.file = file;
                                p.layer.clear();
                            }
                            None => {
                                let at = list.iter().position(|p| p.file.is_empty()).unwrap_or(list.len());
                                list.insert(at, Profile { name: m.clone(), file, ..Default::default() });
                            }
                        }
                    }
                    self.note = format!("{hp} now uses your file for {m}.");
                })
            }
        };
        match r {
            Ok(()) => self.save_now(),
            Err(e) => {
                i.error = e;
                self.import = Some(i);
            }
        }
    }

    fn import_window(&mut self, ctx: &egui::Context) {
        let Some(mut i) = self.import.take() else { return };
        let (mut add, mut cancel) = (false, ctx.input(|x| x.key_pressed(egui::Key::Escape)));
        let width = (ctx.screen_rect().width() - 60.0).min(460.0);
        egui::Window::new("import")
            .title_bar(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, vec2(0.0, 0.0))
            .fixed_size(vec2(width, 0.0))
            .frame(egui::Frame::window(&ctx.style()).fill(CARD).inner_margin(Margin::same(18.0)))
            .show(ctx, |ui| {
                ui.label(h("What is this EQ for?", 19.0));
                ui.add(egui::Label::new(dim(format!("{}, {} filters", i.source, i.eq.bands.len()))).truncate());
                draw_curve(ui, &i.eq, BLUE, 110.0);
                let cur = self.cfg.current().name.clone();
                ui.horizontal(|ui| {
                    if ui.selectable_label(i.into_mode.is_none(), "Another headphone or IEM").clicked() {
                        i.into_mode = None;
                    }
                    if ui.selectable_label(i.into_mode.is_some(), format!("A mode for {cur}")).clicked() && i.into_mode.is_none() {
                        i.into_mode = Some(i.name.clone());
                    }
                });
                ui.add_space(4.0);
                match &mut i.into_mode {
                    None => {
                        field(ui, "Name", |ui| text_box(ui, &mut i.name, 280.0));
                        field(ui, "Plugged into", |ui| self.output_box(ui, "impdev", &mut i.device));
                        let linked = fs::read(self.apo.join("config.txt"))
                            .map(|t| core::is_connected(&eq::decode(&t), &i.device))
                            .unwrap_or(true);
                        if !linked {
                            ui.label(dim("Equalizer APO will be connected to this output. If it already has an EQ there, this replaces it (a backup is kept)."));
                        }
                    }
                    Some(m) => {
                        field(ui, "Mode", |ui| text_box(ui, m, 280.0));
                        ui.horizontal_wrapped(|ui| {
                            ui.label(dim("Replace:"));
                            for p in self.cfg.current().profiles.iter().filter(|p| !p.file.is_empty()) {
                                if ui.selectable_label(p.name.eq_ignore_ascii_case(m), &p.name).clicked() {
                                    *m = p.name.clone();
                                }
                            }
                        });
                    }
                }
                if !i.error.is_empty() {
                    ui.colored_label(RED, &i.error);
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    let ok = match &i.into_mode {
                        None => !i.name.trim().is_empty() && !i.device.is_empty(),
                        Some(m) => !m.trim().is_empty() && !m.trim().eq_ignore_ascii_case("bypass"),
                    };
                    add = ui.add_enabled(ok, primary("Add and use it")).clicked();
                    cancel |= ui.button("Cancel").clicked();
                });
            });
        if !cancel {
            self.import = Some(i);
            if add {
                self.finish_import();
            }
        }
    }

    fn output_box(&self, ui: &mut Ui, id: &str, device: &mut String) -> bool {
        let before = device.clone();
        let shown = self.outputs.iter().find(|o| core::device_match(&o.name, device)).map(|o| o.name.clone());
        egui::ComboBox::from_id_salt(id)
            .width(280.0)
            .selected_text(shown.clone().unwrap_or_else(|| format!("{device} (not plugged in)")))
            .show_ui(ui, |ui| {
                for o in &self.outputs {
                    let on = shown.as_deref() == Some(o.name.as_str());
                    if ui.selectable_label(on, &o.name).clicked() && !on {
                        *device = o.name.clone();
                    }
                }
            });
        *device != before
    }

    fn net(&mut self, ctx: &egui::Context, job: Option<Entry>) {
        self.loading = true;
        self.net_error.clear();
        let (tx, ctx) = (self.net_tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(match job {
                None => Net::Index(autoeq::load(&paths::app_dir().join("autoeq-index.md"))),
                Some(e) => {
                    let r = autoeq::download(&e);
                    Net::File(e, r)
                }
            });
            ctx.request_repaint();
        });
    }

    fn headphones(&mut self, ui: &mut Ui) {
        card(ui, |ui| {
            ui.label(h("Add a headphone or IEM", 17.0));
            let over = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 84.0), Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let hot = over || resp.hovered();
            ui.painter().rect(r, 8.0, if hot { FIELD } else { Color32::from_rgb(21, 24, 30) }, Stroke::new(1.5_f32, if hot { BLUE } else { LINE }));
            let p = ui.painter();
            p.text(r.center() - vec2(0.0, 11.0), Align2::CENTER_CENTER, "Drop an EQ file here, or click to choose one", FontId::new(15.5, bold()), TEXT);
            p.text(
                r.center() + vec2(0.0, 13.0),
                Align2::CENTER_CENTER,
                "Equalizer APO, AutoEq, squig.link, Peace export or GraphicEQ (.txt)",
                FontId::proportional(13.0),
                DIM,
            );
            if resp.clicked() {
                if let Some(p) = win::browse_eq() {
                    self.offer_file(&p);
                }
            }
            if !self.note.is_empty() {
                ui.label(&self.note);
            }
            ui.add_space(4.0);
            ui.label("No file? Search your model in the AutoEq database:");
            let ed = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text(dim("for example: Simgot EW300, HD 600, Blessing 3").color(Color32::from_rgb(110, 118, 133)))
                    .margin(vec2(10.0, 7.0))
                    .desired_width(f32::INFINITY),
            );
            if (ed.gained_focus() || ed.changed()) && self.index.is_none() && !self.loading {
                self.net(&ui.ctx().clone(), None);
            }
            if self.loading {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(dim("Downloading"));
                });
            }
            if !self.net_error.is_empty() {
                ui.colored_label(AMBER, &self.net_error);
            }
            let mut pick = None;
            if let Some(ix) = &self.index {
                if self.query.trim().len() >= 2 {
                    let found = autoeq::search(ix, &self.query, 40);
                    if found.is_empty() {
                        ui.label(dim("Nothing with that name. Try fewer words, or drop an EQ file."));
                    }
                    egui::ScrollArea::vertical().id_salt("found").max_height(210.0).show(ui, |ui| {
                        for e in found {
                            ui.horizontal(|ui| {
                                if ui.add_enabled(!self.loading, egui::Button::new("Use")).clicked() {
                                    pick = Some(e.clone());
                                }
                                ui.label(&e.name);
                                ui.add(egui::Label::new(dim(format!("measured by {}", e.by))).truncate());
                            });
                        }
                    });
                }
            }
            if let Some(e) = pick {
                self.net(&ui.ctx().clone(), Some(e));
            }
        });

        let mut changed = false;
        let mut select = None;
        let mut remove = None;
        let mut swap: Option<String> = None;
        let many = self.cfg.headphones.len() > 1;
        for ix in 0..self.cfg.headphones.len() {
            let mut hp = self.cfg.headphones[ix].clone();
            let active = hp.name == self.cfg.headphone;
            card(ui, |ui| {
                row(ui, |ui| {
                    ui.label(h(&hp.name, 18.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if active {
                            ui.label(RichText::new("In use").color(GREEN));
                        } else if ui.add(primary("Use this one")).clicked() {
                            select = Some(hp.name.clone());
                        }
                        if many {
                            if self.remove_ask.as_deref() == Some(hp.name.as_str()) {
                                if ui.button("Keep").clicked() {
                                    self.remove_ask = None;
                                }
                                if ui.button(RichText::new("Really remove").color(RED)).clicked() {
                                    remove = Some(ix);
                                }
                            } else if ui.button("Remove").clicked() {
                                self.remove_ask = Some(hp.name.clone());
                            }
                        }
                    });
                });
                changed |= field(ui, "Plugged into", |ui| self.output_box(ui, &format!("dev{ix}"), &mut hp.device));
                field(ui, "Normal mode", |ui| {
                    egui::ComboBox::from_id_salt(("def", ix)).width(280.0).selected_text(hp.default_profile.clone()).show_ui(ui, |ui| {
                        for p in &hp.profiles {
                            changed |= ui.selectable_value(&mut hp.default_profile, p.name.clone(), &p.name).changed();
                        }
                    });
                });
                egui::CollapsingHeader::new("Modes and files").id_salt(("modes", ix)).show(ui, |ui| {
                    let mut gone = None;
                    for (k, p) in hp.profiles.iter().enumerate() {
                        ui.horizontal(|ui| {
                            dot(ui, rgb(core::mode_color(&p.name)), 10.0);
                            column(ui, 110.0, &p.name);
                            let what = if p.file.is_empty() {
                                "no EQ".to_string()
                            } else if !p.layer.is_empty() {
                                "your file plus a tone layer".into()
                            } else {
                                p.file.rsplit('/').next().unwrap_or_default().to_string()
                            };
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if hp.profiles.len() > 1 && !p.name.eq_ignore_ascii_case(&hp.default_profile) && ui.small_button("Delete").clicked() {
                                    gone = Some(k);
                                }
                                if active && !p.file.is_empty() && ui.small_button("Use my file").clicked() {
                                    swap = Some(p.name.clone());
                                }
                                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                    ui.add(egui::Label::new(dim(what)).truncate());
                                });
                            });
                        });
                    }
                    if let Some(k) = gone {
                        hp.profiles.remove(k);
                        changed = true;
                    }
                    if active {
                        ui.label(dim("To add your own mode, drop a file on this window."));
                    }
                });
            });
            self.cfg.headphones[ix] = hp;
        }
        if let Some(n) = select {
            self.use_headphone(&n);
        }
        if let Some(ix) = remove {
            self.remove_ask = None;
            let gone = self.cfg.headphones.remove(ix);
            if gone.name == self.cfg.headphone {
                let n = self.cfg.headphones[0].name.clone();
                self.use_headphone(&n);
            }
            changed = true;
        }
        if let Some(m) = swap {
            if let Some(p) = win::browse_eq() {
                self.offer_file(&p);
                if let Some(i) = &mut self.import {
                    i.into_mode = Some(m);
                }
            }
        }
        if changed {
            self.touch();
        }
    }

    // -------------------------------------------------------------- app rules

    fn picker(a: &mut AddRule, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut a.filter).hint_text(dim("Search, or type an exe name").color(Color32::from_rgb(110, 118, 133))).margin(vec2(10.0, 6.0)).desired_width(ui.available_width() - 190.0));
            if ui.button("Refresh").clicked() {
                a.apps = win::open_apps();
            }
            if ui.button("Browse").on_hover_text("Pick an app that is not open. Shortcuts work too.").clicked() {
                if let Some(p) = win::browse_app() {
                    a.picked = Some(p);
                }
            }
        });
        let f = a.filter.trim().to_lowercase();
        egui::ScrollArea::vertical().id_salt("apps").max_height(230.0).auto_shrink([false, true]).show(ui, |ui| {
            let mut any = false;
            for app in &a.apps {
                if f.is_empty() || app.name.to_lowercase().contains(&f) || app.exe.to_lowercase().contains(&f) {
                    any = true;
                    let on = a.picked.as_ref() == Some(app);
                    let r = ui.horizontal(|ui| {
                        let r = ui.selectable_label(on, &app.name);
                        ui.label(dim(&app.exe));
                        r
                    });
                    if r.inner.clicked() {
                        a.picked = Some(app.clone());
                    }
                }
            }
            if f.ends_with(".exe") && !a.apps.iter().any(|x| x.exe.eq_ignore_ascii_case(&f)) {
                any = true;
                let exe = a.filter.trim().to_string();
                if ui.selectable_label(false, format!("Use \"{exe}\"")).clicked() {
                    a.picked = Some(win::AppInfo { name: exe[..exe.len() - 4].to_string(), exe });
                }
            }
            if !any {
                ui.label(dim("Not open right now. Open the app and press Refresh, press Browse, or type its exe name."));
            }
        });
    }

    fn rules(&mut self, ui: &mut Ui) {
        let modes = self.mode_names();
        let dolby: Vec<String> = ["Game", "Movie", "Music", "Voice"].iter().map(|x| x.to_string()).collect();
        let mut changed = false;

        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(h("When an app opens, switch the EQ", 17.0));
                    ui.label(dim("It switches back when the app closes. Games are found by themselves."));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.add.is_none() && ui.add(primary("Add an app")).clicked() {
                        self.add = Some(AddRule { apps: win::open_apps(), ..Default::default() });
                    }
                });
            });
            if let Some(mut a) = self.add.take() {
                ui.separator();
                let (mut done, mut cancel) = (false, false);
                match a.picked.clone() {
                    None => {
                        ui.label("1. Pick the app. These are open now:");
                        Self::picker(&mut a, ui);
                        cancel = ui.button("Cancel").clicked();
                    }
                    Some(app) => {
                        ui.horizontal_wrapped(|ui| {
                            ui.label("2. When");
                            ui.label(h(&app.name, 15.0));
                            ui.label(dim(format!("({})", app.exe)));
                            ui.label("opens:");
                        });
                        field(ui, "Switch EQ to", |ui| choose(ui, "nm", &mut a.profile, "Leave as it is", &modes, 200.0));
                        field(ui, "Dolby Atmos", |ui| choose(ui, "nd", &mut a.dolby, "Leave as it is", &dolby, 200.0));
                        ui.horizontal(|ui| {
                            done = ui.add_enabled(a.profile.is_some() || a.dolby.is_some(), primary("Add")).clicked();
                            if ui.button("Back").clicked() {
                                a.picked = None;
                            }
                            cancel = ui.button("Cancel").clicked();
                        });
                        if done {
                            let rule = Rule {
                                name: app.name.clone(),
                                process: vec![app.exe.clone()],
                                profile: a.profile.clone(),
                                dolby: a.dolby.clone(),
                                ..Default::default()
                            };
                            self.cfg.rules.insert(0, rule);
                            self.editing = None;
                            changed = true;
                        }
                    }
                }
                if !done && !cancel {
                    self.add = Some(a);
                }
            }
        });

        let mut mv: Option<(usize, usize)> = None;
        let mut del = None;
        let active = if self.alive() { self.status.active_rules.clone() } else { vec![] };
        for part in 0..2 {
            let of = |r: &Rule| usize::from(r.process.is_empty() && !r.any_game);
            let list: Vec<usize> = (0..self.cfg.rules.len()).filter(|&i| of(&self.cfg.rules[i]) == part).collect();
            if part == 1 {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(h("When a song or video matches, switch the EQ", 17.0));
                            ui.label(dim("Looks at what Windows says is playing: Spotify, YouTube and so on."));
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button("Add words").clicked() {
                                self.cfg.rules.push(Rule { name: "New music rule".into(), ..Default::default() });
                                self.editing = Some(self.cfg.rules.len() - 1);
                                self.words = String::new();
                                changed = true;
                            }
                        });
                    });
                });
            }
            for (pos, &i) in list.iter().enumerate() {
                let mut r = self.cfg.rules[i].clone();
                let open = self.editing == Some(i);
                card(ui, |ui| {
                    row(ui, |ui| {
                        changed |= switch(ui, &mut r.enabled, "");
                        let mut what: Vec<String> = vec![];
                        if let Some(p) = &r.profile {
                            what.push(format!("EQ {p}"));
                        }
                        if let Some(d) = &r.dolby {
                            what.push(format!("Dolby {d}"));
                        }
                        let what = if what.is_empty() { "does nothing yet".to_string() } else { what.join(", ") };
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.button(if open { "Done" } else { "Edit" }).clicked() {
                                self.editing = if open { None } else { Some(i) };
                                self.words = r.title.join(", ");
                                self.add_app_to = None;
                            }
                            if active.contains(&r.name) {
                                ui.label(RichText::new("active now").color(GREEN));
                            }
                            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                if let Some(p) = &r.profile {
                                    dot(ui, rgb(core::mode_color(p)), 10.0);
                                }
                                ui.label(h(&r.name, 15.0));
                                ui.add(egui::Label::new(dim(what)).truncate());
                            });
                        });
                    });
                    if !open {
                        return;
                    }
                    ui.separator();
                    changed |= field(ui, "Name", |ui| text_box(ui, &mut r.name, 300.0));
                    changed |= field(ui, "Switch EQ to", |ui| choose(ui, ("em", i), &mut r.profile, "Leave as it is", &modes, 200.0));
                    changed |= field(ui, "Dolby Atmos", |ui| choose(ui, ("ed", i), &mut r.dolby, "Leave as it is", &dolby, 200.0));
                    ui.label("Apps");
                    ui.horizontal_wrapped(|ui| {
                        let mut gone = None;
                        for (k, p) in r.process.iter().enumerate() {
                            if ui.button(format!("{p}  ×")).on_hover_text("Click to remove").clicked() {
                                gone = Some(k);
                            }
                        }
                        if let Some(k) = gone {
                            r.process.remove(k);
                            changed = true;
                        }
                        if ui.button(RichText::new("+ Add an app").color(BLUE)).clicked() {
                            self.add_app_to = Some(AddRule { apps: win::open_apps(), ..Default::default() });
                        }
                    });
                    if let Some(mut a) = self.add_app_to.take() {
                        Self::picker(&mut a, ui);
                        if let Some(p) = &a.picked {
                            if !r.process.iter().any(|x| x.eq_ignore_ascii_case(&p.exe)) {
                                r.process.push(p.exe.clone());
                                changed = true;
                            }
                        } else if !ui.button("Close list").clicked() {
                            self.add_app_to = Some(a);
                        }
                    }
                    ui.label("Words in the song, video or window title, separated by commas");
                    let w = ui.available_width();
                    if text_box(ui, &mut self.words, w) {
                        r.title = self.words.split(',').map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect();
                        changed = true;
                    }
                    changed |= switch(ui, &mut r.any_game, "Also any game that has no rule of its own (found automatically)");
                    if !r.process.is_empty() || r.any_game {
                        changed |= switch(ui, &mut r.front_only, "Only while the app is in front");
                    }
                    ui.horizontal(|ui| {
                        if ui.add_enabled(pos > 0, egui::Button::new("Move up")).clicked() {
                            mv = Some((i, list[pos.max(1) - 1]));
                        }
                        if ui.add_enabled(pos + 1 < list.len(), egui::Button::new("Move down")).clicked() {
                            mv = Some((i, list[(pos + 1).min(list.len() - 1)]));
                        }
                        if ui.button(RichText::new("Delete").color(RED)).clicked() {
                            del = Some(i);
                        }
                    });
                });
                self.cfg.rules[i] = r;
            }
        }
        ui.label(dim("If several apply, the app in front wins, then the one higher in the list."));
        if let Some((a, b)) = mv {
            self.cfg.rules.swap(a, b);
            self.editing = Some(b);
            changed = true;
        }
        if let Some(i) = del {
            self.cfg.rules.remove(i);
            self.editing = None;
            changed = true;
        }
        if changed {
            self.touch();
        }
    }

    // -------------------------------------------------------------- hearing test

    fn stop_test(&mut self) {
        self.player = None;
        self.mode = Mode::Off;
        let _ = fs::remove_file(paths::testing_flag());
    }

    fn hearing(&mut self, ui: &mut Ui) {
        let hp = self.cfg.current().clone();
        let file = paths::personal_file(&self.apo, &hp.name);
        card(ui, |ui| {
            ui.label(h(format!("Match {} to your ears", hp.name), 17.0));
            ui.label(dim(
                "Everyone's ears make some treble notes stick out. This finds yours and evens them out. It takes about 3 minutes.",
            ));
            match self.step {
                0 => {
                    ui.add_space(4.0);
                    for t in [
                        "Put your headphones on, in a quiet room.",
                        "Set the volume you normally listen at.",
                        "Switch Dolby Atmos (spatial sound) off in Windows for the test.",
                    ] {
                        ui.horizontal(|ui| {
                            dot(ui, BLUE, 7.0);
                            ui.label(t);
                        });
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.add(primary("Start the test")).on_hover_text("Sound starts right away").clicked() {
                            match Player::start(&hp.device) {
                                Ok(p) => {
                                    self.player = Some(p);
                                    self.mode = Mode::Alternate;
                                    self.player_err.clear();
                                    self.band = 0;
                                    self.step = 1;
                                }
                                Err(e) => self.player_err = e,
                            }
                        }
                        if ui.button("Open spatial sound settings").clicked() {
                            win::open("ms-settings:sound");
                        }
                    });
                    if !self.player_err.is_empty() {
                        ui.colored_label(RED, &self.player_err);
                    }
                }
                1 => {
                    let n = TEST_BANDS.len();
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        for i in 0..n {
                            let (r, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                            let c = if i == self.band { BLUE } else if i < self.band { GREEN } else { LINE };
                            ui.painter().circle_filled(r.center(), if i == self.band { 7.0 } else { 5.0 }, c);
                            if resp.on_hover_text(format!("{} kHz", TEST_BANDS[i] / 1000.0)).clicked() {
                                self.band = i;
                            }
                        }
                        ui.label(dim(format!("{} of {n}", self.band + 1)));
                    });
                    ui.label(h(format!("Make both sounds equally loud ({} kHz)", TEST_BANDS[self.band] / 1000.0), 16.0));
                    ui.label(dim("You hear a low hiss, then a higher one, over and over. The slider changes the higher one. Move it until neither is louder."));
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.button("Quieter").clicked() {
                            self.matches[self.band] = (self.matches[self.band] - 1.0).max(-20.0);
                        }
                        ui.spacing_mut().slider_width = (ui.available_width() - 190.0).max(120.0);
                        ui.add(egui::Slider::new(&mut self.matches[self.band], -20.0..=20.0).suffix(" dB").step_by(0.5));
                        if ui.button("Louder").clicked() {
                            self.matches[self.band] = (self.matches[self.band] + 1.0).min(20.0);
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(self.band > 0, egui::Button::new("Back")).clicked() {
                            self.band -= 1;
                        }
                        let last = self.band + 1 == n;
                        if ui.add(primary(if last { "Finish" } else { "Next" })).clicked() {
                            if last {
                                self.stop_test();
                                let _ = paths::write_whole(&hearing_save_path(&hp.name), &serde_json::to_string(&self.matches).unwrap_or_default());
                                self.compute();
                                self.hearing_note.clear();
                                self.step = 2;
                            } else {
                                self.band += 1;
                            }
                        }
                        if ui.button("Stop").clicked() {
                            self.stop_test();
                            self.step = 0;
                        }
                        ui.separator();
                        for (m, t) in [(Mode::Alternate, "Both"), (Mode::RefOnly, "Low only"), (Mode::TestOnly, "High only"), (Mode::Off, "Pause")] {
                            ui.selectable_value(&mut self.mode, m, t);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label(dim("Test volume"));
                        ui.add(egui::Slider::new(&mut self.volume, -30.0..=0.0).suffix(" dB").step_by(1.0));
                    });
                }
                _ => {
                    ui.add_space(4.0);
                    if self.result.is_empty() {
                        ui.label("Nothing sticks out for you, so no correction is needed.");
                    } else {
                        ui.label("This is what your ears need on top of every mode:");
                        let e = eq::parse(&core::personal_text(&self.result));
                        draw_curve(ui, &e, GREEN, 120.0);
                        ui.horizontal(|ui| {
                            ui.label("How much of it");
                            if ui.add(egui::Slider::new(&mut self.strength, 0.3..=1.0).show_value(false)).changed() {
                                self.compute();
                            }
                            ui.label(format!("{:.0}%", self.strength * 100.0));
                        });
                    }
                    ui.horizontal(|ui| {
                        if !self.result.is_empty() && ui.add(primary("Turn it on")).clicked() {
                            let r = file.parent().map_or(Ok(()), fs::create_dir_all).and_then(|_| fs::write(&file, core::personal_text(&self.result)));
                            self.hearing_note = match r {
                                Ok(()) => {
                                    self.cfg.personal_eq = true;
                                    self.save_now();
                                    "On. It works together with every mode.".into()
                                }
                                Err(e) => format!("Could not save it ({e}). Use \"Fix\" on the Home page."),
                            };
                        }
                        if ui.button("Test again").clicked() {
                            self.step = 0;
                        }
                    });
                }
            }
            if !self.hearing_note.is_empty() {
                ui.label(&self.hearing_note);
            }
        });
        if file.exists() {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    if switch(ui, &mut self.cfg.personal_eq, "Use my hearing correction") {
                        self.touch();
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Delete it").clicked() {
                            let _ = fs::remove_file(&file);
                            self.hearing_note = "Deleted.".into();
                        }
                    });
                });
            });
        }
    }

    fn compute(&mut self) {
        let m: Vec<(f32, f32)> = TEST_BANDS.iter().cloned().zip(self.matches.iter().cloned()).collect();
        self.result = core::personal_filters(&m, self.strength);
    }

    // -------------------------------------------------------------- settings

    fn settings(&mut self, ui: &mut Ui) {
        let mut ch = false;
        card(ui, |ui| {
            ui.label(h("General", 17.0));
            if switch(ui, &mut self.autostart, "Start with Windows") {
                win::set_autostart(self.autostart);
                self.autostart = win::autostart_enabled();
            }
            ch |= switch(ui, &mut self.cfg.notify, "Show a notification when an app switches the EQ");
            ch |= switch(ui, &mut self.cfg.auto_headphone, "Follow the Windows output: pick the headphone that belongs to it");
        });
        card(ui, |ui| {
            ui.label(h("Dolby Atmos", 17.0));
            ch |= switch(ui, &mut self.cfg.dolby_enabled, "Switch the Dolby Access profile with my rules");
            if self.cfg.dolby_enabled {
                ch |= switch(ui, &mut self.cfg.open_dolby, "Open Dolby Access minimised at start-up (it must be open to be switched)");
                row(ui, |ui| {
                    ui.label("When no rule applies, use");
                    let all: Vec<String> = ["Game", "Movie", "Music", "Voice"].iter().map(|x| x.to_string()).collect();
                    ch |= choose(ui, "dd", &mut self.cfg.default_dolby, "whatever was last", &all, 150.0);
                });
            }
            row(ui, |ui| {
                ui.label("Switch now:");
                for d in ["Game", "Movie", "Music"] {
                    if ui.button(d).clicked() {
                        paths::send_command(&format!("dolby:{d}"));
                    }
                }
            });
        });
        card(ui, |ui| {
            ui.label(h("Quiet listening", 17.0));
            let l = &mut self.cfg.loudness;
            ch |= switch(ui, &mut l.enabled, "Add bass and a little treble when Windows volume is low");
            ui.label(dim("Only works if you change the volume in Windows. A volume knob on the amp cannot be seen."));
            if l.enabled {
                let cur = self.status.volume_db;
                ui.horizontal(|ui| {
                    ui.label(format!("Normal volume: {:.0} dB (now {cur:.0} dB)", l.reference_db));
                    if ui.button("Use the current volume").clicked() {
                        l.reference_db = (cur * 2.0).round() / 2.0;
                        ch = true;
                    }
                });
                ch |= field(ui, "Bass at most", |ui| ui.add(egui::Slider::new(&mut l.max_bass_db, 0.0..=12.0).suffix(" dB").step_by(0.5)).changed());
                ch |= field(ui, "Treble at most", |ui| ui.add(egui::Slider::new(&mut l.max_treble_db, 0.0..=6.0).suffix(" dB").step_by(0.5)).changed());
            }
        });
        card(ui, |ui| {
            ui.label(h("Updates", 17.0));
            ch |= switch(ui, &mut self.cfg.auto_update, "Update by itself (never while a game with a rule is open)");
            ui.horizontal(|ui| {
                if ui.button("Check now").clicked() {
                    paths::send_command("check-update");
                }
                let u = if self.status.update.is_empty() { String::new() } else { format!(". {}", self.status.update) };
                ui.label(dim(format!("Version {}{u}", update::current())));
            });
        });
        card(ui, |ui| {
            ui.label(h("Help", 17.0));
            ui.horizontal_wrapped(|ui| {
                if ui.button("Open log").clicked() {
                    win::edit(&paths::log_path());
                }
                if ui.button("Open settings file").clicked() {
                    win::edit(&paths::config_path());
                }
                if ui.button("Reconnect Equalizer APO").clicked() {
                    paths::send_command("connect-apo");
                }
                if ui.button("Fix permissions (admin)").clicked() {
                    paths::send_command("fix-permissions");
                }
                if ui.button("GitHub page").clicked() {
                    win::open(&format!("https://github.com/{}", update::REPO));
                }
            });
        });
        if ch {
            self.touch();
        }
    }

    // -------------------------------------------------------------- upkeep

    fn upkeep(&mut self, ctx: &egui::Context) {
        if self.status_at.elapsed() > Duration::from_millis(400) {
            self.status_at = Instant::now();
            if let Some(s) = paths::read_status() {
                self.status = s;
                self.status_seen = true;
            }
            let m = paths::mtime(&paths::config_path());
            if m != self.cfg_mtime && self.dirty.is_none() {
                self.cfg_mtime = m;
                if let Ok(Some(c)) = paths::read_config() {
                    if c.rules.len() != self.cfg.rules.len() {
                        self.editing = None;
                    }
                    if c.headphone != self.cfg.headphone {
                        self.matches = load_matches(&c.headphone);
                        self.step = 0;
                        self.stop_test();
                    }
                    self.cfg = c;
                }
            }
        }
        if self.flag_at.elapsed() > Duration::from_secs(1) {
            self.flag_at = Instant::now();
            let _ = fs::write(paths::window_flag(), "1");
            if self.player.is_some() && self.mode != Mode::Off {
                let _ = fs::write(paths::testing_flag(), "1");
            }
        }
        if self.dirty.is_some_and(|t| t.elapsed() > Duration::from_millis(350)) && !ctx.input(|i| i.pointer.any_down()) {
            self.save_now();
        }
        if self.curve_at.elapsed() > Duration::from_millis(700) {
            self.curve_at = Instant::now();
            if !self.status.comparing {
                self.curve = eq::load_tree(&self.apo.join("XS").join("active.txt"), 4).unwrap_or_default();
            }
        }
        if let Some(p) = &self.player {
            p.set(self.mode, self.band, self.matches[self.band], self.volume);
        }
        // Leaving the page ends the test instead of letting it hiss on.
        if self.player.is_some() && self.tab != Tab::Hearing {
            self.stop_test();
            self.step = 0;
        }
        let dev = self.cfg.current().device.clone();
        if (self.meter.is_none() || self.meter_for != dev) && self.meter_at.elapsed() > Duration::from_secs(3) {
            self.meter_at = Instant::now();
            self.meter = win::Meter::open(&dev);
            self.meter_for = dev;
            self.outputs = win::outputs();
        }
        if let Some(m) = &self.meter {
            match m.peak() {
                Some(p) => {
                    self.level = p.max(self.level * 0.85);
                    if p > 0.0005 {
                        self.heard_at = Some(Instant::now());
                    }
                }
                None => self.meter = None,
            }
        }
        while let Ok(n) = self.net_rx.try_recv() {
            self.loading = false;
            match n {
                Net::Index(Ok(v)) => self.index = Some(v),
                Net::Index(Err(e)) => self.net_error = e,
                Net::File(e, Ok(t)) => self.offer(t.as_bytes(), &format!("{} by {}", e.name, e.by), &e.name),
                Net::File(_, Err(e)) => self.net_error = e,
            }
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if let Some(f) = dropped.first() {
            if let Some(p) = &f.path {
                self.offer_file(p);
            }
        }
    }
}

fn tile(ui: &mut Ui, name: &str, what: &str, on: bool, color: Color32, width: f32) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(width, 52.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, name));
    let fill = if on {
        Color32::from_rgb(33, 58, 88)
    } else if resp.hovered() {
        Color32::from_rgb(48, 53, 65)
    } else {
        FIELD
    };
    let p = ui.painter_at(r);
    p.rect(r, 8.0, fill, if on { Stroke::new(1.5_f32, BLUE) } else { Stroke::NONE });
    p.circle_filled(pos2(r.left() + 15.0, r.top() + 17.0), 5.0, color);
    p.text(pos2(r.left() + 27.0, r.top() + 17.0), Align2::LEFT_CENTER, name, FontId::new(15.0, bold()), TEXT);
    p.text(pos2(r.left() + 12.0, r.top() + 37.0), Align2::LEFT_CENTER, what, FontId::proportional(12.0), DIM);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.shown {
            // Windows sometimes starts a window launched from the tray minimised.
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.shown = true;
        }
        self.upkeep(ctx);
        egui::TopBottomPanel::top("tabs")
            .frame(egui::Frame::none().fill(BG).inner_margin(Margin::symmetric(14.0, 10.0)))
            .show_separator_line(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().button_padding = vec2(12.0, 7.0);
                    ui.spacing_mut().item_spacing.x = 4.0;
                    for (t, n) in [
                        (Tab::Home, "Home"),
                        (Tab::Headphones, "Headphones"),
                        (Tab::Apps, "App rules"),
                        (Tab::Hearing, "Hearing test"),
                        (Tab::Settings, "Settings"),
                    ] {
                        let on = self.tab == t;
                        let text = RichText::new(n).font(FontId::new(15.0, bold())).color(if on { TEXT } else { DIM });
                        if ui.add(egui::Button::new(text).fill(if on { FIELD } else { BG })).clicked() {
                            self.tab = t;
                        }
                    }
                });
            });
        egui::CentralPanel::default().frame(egui::Frame::none().fill(BG)).show(ctx, |ui| {
            egui::ScrollArea::vertical().id_salt(self.tab as u8).auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::none().inner_margin(Margin { left: 14.0, right: 16.0, top: 2.0, bottom: 16.0 }).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 9.0;
                    ui.add_enabled_ui(self.import.is_none(), |ui| match self.tab {
                        Tab::Home => self.home(ui),
                        Tab::Headphones => self.headphones(ui),
                        Tab::Apps => self.rules(ui),
                        Tab::Hearing => self.hearing(ui),
                        Tab::Settings => self.settings(ui),
                    });
                });
            });
        });
        self.import_window(ctx);
        // Smooth on the Home page while it is being looked at, nearly idle otherwise.
        let live = self.tab == Tab::Home && ctx.input(|i| i.focused);
        ctx.request_repaint_after(Duration::from_millis(if live { 50 } else { 400 }));
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.dirty.is_some() {
            self.save_now();
        }
        let _ = fs::remove_file(paths::testing_flag());
        let _ = fs::remove_file(paths::window_flag());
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
            .with_inner_size([640.0, 860.0])
            .with_min_inner_size([560.0, 420.0]),
        ..Default::default()
    };
    eframe::run_native("Edition XS", opts, Box::new(|cc| Ok(Box::new(App::new(cc))))).map_err(|e| e.to_string())
}
