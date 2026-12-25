//! Platform-independent logic: config, rules, what to switch to and when, the Equalizer APO file
//! text, loudness compensation and the personal hearing-test EQ maths.

use crate::eq;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Presets shipped inside the exe. They are written to `<APO config>\XS\presets\` on start.
pub const PRESETS: &[(&str, &str)] = &[
    ("Edition XS - Impressive v2.txt", include_str!("../presets/Edition XS - Impressive v2.txt")),
    ("Edition XS - Harman exact.txt", include_str!("../presets/Edition XS - Harman exact.txt")),
    ("Edition XS - Club Punch v3.txt", include_str!("../presets/Edition XS - Club Punch v3.txt")),
    ("Edition XS - Basshead v2.txt", include_str!("../presets/Edition XS - Basshead v2.txt")),
    ("Edition XS - Valorant.txt", include_str!("../presets/Edition XS - Valorant.txt")),
    // Tuned for the CustomCans SG41 supergrille mod (the defaults).
    (
        "Edition XS - Impressive v2 CustomCans.txt",
        include_str!("../presets/Edition XS - Impressive v2 CustomCans.txt"),
    ),
    (
        "Edition XS - Harman exact CustomCans.txt",
        include_str!("../presets/Edition XS - Harman exact CustomCans.txt"),
    ),
    (
        "Edition XS - Club Punch v3 CustomCans.txt",
        include_str!("../presets/Edition XS - Club Punch v3 CustomCans.txt"),
    ),
    (
        "Edition XS - Basshead v2 CustomCans.txt",
        include_str!("../presets/Edition XS - Basshead v2 CustomCans.txt"),
    ),
    ("Edition XS - Valorant CustomCans.txt", include_str!("../presets/Edition XS - Valorant CustomCans.txt")),
];

// ------------------------------------------------------------------ config

/// One EQ mode of a headphone, e.g. "Impressive" or "Valorant".
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    /// File inside the presets folder (may include a sub-folder). Empty = no EQ file.
    pub file: String,
    /// Tone layer added on top of the file ("Impressive", "Club Punch", "Basshead", "Valorant").
    #[serde(skip_serializing_if = "String::is_empty")]
    pub layer: String,
    /// Add HeSuVi (crossfeed) after the EQ, if HeSuVi is installed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub crossfeed: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Headphone {
    pub name: String,
    /// Words from the Windows output this headphone is plugged into, e.g. "DX1".
    pub device: String,
    pub default_profile: String,
    pub profiles: Vec<Profile>,
}

/// "Original" is the plain file of an added headphone; the Edition XS calls the same thing "Harman".
const PLAIN: [&str; 2] = ["Harman", "Original"];

impl Headphone {
    /// The mode with this name. Rules name modes, and not every headphone has all of them, so a
    /// missing one falls back to the headphone's default.
    pub fn resolve(&self, name: &str) -> Profile {
        let find = |n: &str| self.profiles.iter().find(|p| p.name.eq_ignore_ascii_case(n));
        let plain = PLAIN.iter().any(|p| p.eq_ignore_ascii_case(name));
        find(name)
            .or_else(|| plain.then(|| PLAIN.iter().find_map(|p| find(p))).flatten())
            .or_else(|| find(&self.default_profile))
            .or_else(|| self.profiles.first())
            .cloned()
            .unwrap_or(Profile { name: "Bypass".into(), ..Default::default() })
    }

    /// A new headphone built from one EQ file: the file as it is, plus the usual modes on top.
    pub fn from_file(name: &str, device: &str, file: &str) -> Headphone {
        let mut profiles = vec![Profile { name: "Original".into(), file: file.into(), ..Default::default() }];
        for m in ["Impressive", "Club Punch", "Basshead", "Valorant"] {
            profiles.push(Profile { name: m.into(), file: file.into(), layer: m.into(), crossfeed: false });
        }
        profiles.push(Profile { name: "Bypass".into(), ..Default::default() });
        Headphone { name: name.into(), device: device.into(), default_profile: "Original".into(), profiles }
    }
}

/// File-name-safe version of a headphone name.
pub fn slug(name: &str) -> String {
    let s: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let s = s.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-");
    if s.is_empty() || !name.is_ascii() {
        // Different non-Latin names must not end up sharing one folder.
        let h = name.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
        return format!("{}{}{h:08x}", s, if s.is_empty() { "" } else { "-" });
    }
    s
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Rule {
    /// Label shown in the app.
    pub name: String,
    pub enabled: bool,
    /// Exe names (any case).
    pub process: Vec<String>,
    /// false: the rule applies while an app is open. true: only while it is the window in front.
    pub front_only: bool,
    /// Words in the song or video that is playing, or in the title of the window in front.
    pub title: Vec<String>,
    /// EQ mode to use. None = leave the EQ alone.
    pub profile: Option<String>,
    /// Dolby Access profile to select: "Game", "Movie", "Music", "Voice". None = leave alone.
    pub dolby: Option<String>,
}

impl Default for Rule {
    fn default() -> Self {
        Rule {
            name: String::new(),
            enabled: true,
            process: vec![],
            front_only: false,
            title: vec![],
            profile: None,
            dolby: None,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Loudness {
    pub enabled: bool,
    /// Windows volume (dB) at which no compensation is added. 0 dB = 100 %.
    pub reference_db: f32,
    /// dB of bass boost added per dB the volume is below the reference.
    pub bass_per_db: f32,
    /// dB of treble boost added per dB the volume is below the reference.
    pub treble_per_db: f32,
    pub max_bass_db: f32,
    pub max_treble_db: f32,
}

impl Default for Loudness {
    fn default() -> Self {
        Loudness {
            enabled: false,
            reference_db: -30.0,
            bass_per_db: 0.35,
            treble_per_db: 0.12,
            max_bass_db: 7.0,
            max_treble_db: 3.0,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Config {
    /// Equalizer APO config folder. Empty = read from the registry.
    pub apo_config_dir: String,
    /// Name of the headphone in use.
    pub headphone: String,
    /// Follow the Windows output: use the headphone that belongs to it.
    pub auto_headphone: bool,
    /// Dolby profile when no rule asks for one. None = leave Dolby alone.
    pub default_dolby: Option<String>,
    pub dolby_enabled: bool,
    /// Open Dolby Access minimised when needed (it must be open to be switched).
    pub open_dolby: bool,
    /// Windows notification when an app rule switches the EQ.
    pub notify: bool,
    pub poll_ms: u64,
    pub personal_eq: bool,
    pub auto_update: bool,
    /// Also re-save config.txt after each switch (only needed if APO does not notice active.txt).
    pub nudge_config_txt: bool,
    pub loudness: Loudness,
    pub headphones: Vec<Headphone>,
    pub rules: Vec<Rule>,

    // Settings from before v0.3, read once and turned into a headphone.
    #[serde(skip_serializing)]
    default_profile: Option<String>,
    #[serde(skip_serializing)]
    apo_device: Option<String>,
    #[serde(skip_serializing)]
    profiles: Option<Vec<Profile>>,
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

fn edition_xs() -> Headphone {
    let p = |name: &str, file: &str, crossfeed| Profile {
        name: name.into(),
        file: file.into(),
        layer: String::new(),
        crossfeed,
    };
    Headphone {
        name: "Edition XS".into(),
        device: "DX1".into(),
        default_profile: "Impressive".into(),
        profiles: vec![
            p("Impressive", "Edition XS - Impressive v2 CustomCans.txt", true),
            p("Harman", "Edition XS - Harman exact CustomCans.txt", true),
            p("Club Punch", "Edition XS - Club Punch v3 CustomCans.txt", false),
            p("Basshead", "Edition XS - Basshead v2 CustomCans.txt", false),
            p("Valorant", "Edition XS - Valorant CustomCans.txt", false),
            p("Bypass", "", false),
        ],
    }
}

impl Default for Config {
    fn default() -> Self {
        Config {
            apo_config_dir: String::new(),
            headphone: "Edition XS".into(),
            auto_headphone: true,
            default_dolby: None,
            dolby_enabled: true,
            open_dolby: true,
            notify: true,
            poll_ms: 1000,
            personal_eq: true,
            auto_update: true,
            nudge_config_txt: false,
            loudness: Loudness::default(),
            headphones: vec![edition_xs()],
            rules: vec![
                Rule {
                    name: "Valorant".into(),
                    process: s(&["VALORANT-Win64-Shipping.exe"]),
                    profile: Some("Valorant".into()),
                    ..Default::default()
                },
                Rule {
                    name: "Atmos games".into(),
                    process: s(&[
                        "eldenring.exe",
                        "b1-Win64-Shipping.exe",
                        "GoW.exe",
                        "GoWR.exe",
                        "ACBlackFlagResynced.exe",
                    ]),
                    title: s(&["black flag resynced"]),
                    profile: Some("Impressive".into()),
                    dolby: Some("Game".into()),
                    ..Default::default()
                },
                Rule {
                    name: "Movies".into(),
                    process: s(&["vlc.exe", "mpc-hc64.exe", "mpc-be64.exe", "PotPlayerMini64.exe", "mpv.exe"]),
                    title: s(&["netflix", "prime video", "disney+"]),
                    dolby: Some("Movie".into()),
                    ..Default::default()
                },
                Rule {
                    name: "EDM / Vinahouse".into(),
                    title: s(&["vinahouse", "remix", "nonstop", "edm", "bass boosted", "hardstyle", "dubstep"]),
                    profile: Some("Club Punch".into()),
                    ..Default::default()
                },
                Rule {
                    name: "Soundtracks / vocals".into(),
                    title: s(&[
                        "ost",
                        "soundtrack",
                        "expedition 33",
                        "clair obscur",
                        "interstellar",
                        "hans zimmer",
                        "lumière",
                        "lumiere",
                        "acoustic",
                        "piano",
                        "jazz",
                    ]),
                    profile: Some("Harman".into()),
                    ..Default::default()
                },
            ],
            default_profile: None,
            apo_device: None,
            profiles: None,
        }
    }
}

impl Config {
    /// Brings an older or hand-edited config into shape. True if something changed.
    pub fn tidy(&mut self) -> bool {
        let before = self.clone();
        if let Some(profiles) = self.profiles.take().filter(|p| !p.is_empty()) {
            let d = edition_xs();
            self.headphones = vec![Headphone {
                name: d.name.clone(),
                device: self.apo_device.take().unwrap_or(d.device),
                default_profile: self.default_profile.take().unwrap_or(d.default_profile),
                profiles,
            }];
            self.headphone = d.name;
        }
        self.apo_device = None;
        self.default_profile = None;
        self.headphones.retain(|h| !h.name.trim().is_empty());
        if self.headphones.is_empty() {
            self.headphones = vec![edition_xs()];
        }
        if !self.headphones.iter().any(|h| h.name == self.headphone) {
            self.headphone = self.headphones[0].name.clone();
        }
        *self != before
    }

    pub fn current(&self) -> &Headphone {
        // tidy() keeps at least one headphone.
        self.headphones.iter().find(|h| h.name == self.headphone).unwrap_or(&self.headphones[0])
    }

    /// Which headphone to use when Windows now plays to `output`. None = keep the current one.
    pub fn headphone_for_output(&self, output: &str) -> Option<&str> {
        if !self.auto_headphone || output.is_empty() || device_match(output, &self.current().device) {
            return None;
        }
        self.headphones.iter().find(|h| device_match(output, &h.device)).map(|h| h.name.as_str())
    }

    /// A name that no other headphone uses yet.
    pub fn free_name(&self, want: &str) -> String {
        let want = want.trim();
        let want = if want.is_empty() { "My headphone" } else { want };
        let taken = |n: &str| self.headphones.iter().any(|h| h.name.eq_ignore_ascii_case(n) || slug(&h.name) == slug(n));
        if !taken(want) {
            return want.into();
        }
        (2..).map(|i| format!("{want} {i}")).find(|n| !taken(n)).unwrap()
    }
}

/// True if every word of `want` is in `device`. Equalizer APO and Windows write the same device
/// slightly differently ("Edition XS DX1 II {id}" / "Edition XS (DX1 II)").
pub fn device_match(device: &str, want: &str) -> bool {
    let d = device.to_lowercase();
    let w = want.to_lowercase();
    let mut words = w.split(|c: char| !c.is_alphanumeric()).filter(|x| !x.is_empty()).peekable();
    words.peek().is_some() && words.all(|x| d.contains(x))
}

// ------------------------------------------------------------------ rules

/// What is running right now. All strings lowercase.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub processes: Vec<String>,
    pub fg_exe: String,
    pub fg_title: String,
    /// "title artist" of whatever Windows says is playing (Spotify, browsers, players).
    pub playing: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum By {
    #[default]
    Nothing,
    App,
    Words,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Target {
    /// None = the headphone's default mode.
    pub profile: Option<String>,
    pub reason: String,
    pub by: By,
    pub dolby: Option<String>,
    /// Every rule that applies right now.
    pub active: Vec<String>,
    /// Which app rules are on. When this changes, a mode picked by hand is dropped.
    pub apps: String,
}

fn word_in(title: &str, word: &str) -> bool {
    // Short words ("ost", "edm") must stand alone so "most" or "redmi" do not match.
    let w = word.trim().to_lowercase();
    if w.is_empty() {
        return false;
    }
    if w.chars().count() > 4 {
        return title.contains(&w);
    }
    title.split(|c: char| !c.is_alphanumeric()).any(|t| t == w)
}

fn matches(r: &Rule, s: &Snapshot) -> Option<By> {
    if !r.enabled {
        return None;
    }
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b);
    let app = if r.front_only {
        r.process.iter().any(|p| same(p, &s.fg_exe))
    } else {
        r.process.iter().any(|p| s.processes.iter().any(|q| same(p, q)))
    };
    if app && !r.process.is_empty() {
        return Some(By::App);
    }
    let hit = |t: &str| r.title.iter().any(|w| word_in(t, w));
    let playing = s.playing.as_deref().filter(|p| !p.trim().is_empty());
    // When Windows knows the song, a web page that merely mentions "piano" must not switch the EQ.
    // Film sites are still recognised by their window title.
    let by_title = (playing.is_none() || r.dolby.is_some()) && hit(&s.fg_title);
    (playing.is_some_and(hit) || by_title).then_some(By::Words)
}

/// The app in front wins over apps that are merely open; after that, the order of the list counts.
pub fn decide(cfg: &Config, s: &Snapshot) -> Target {
    let mut hits: Vec<(u8, &Rule, By)> = cfg
        .rules
        .iter()
        .filter_map(|r| {
            let by = matches(r, s)?;
            let front = by == By::App && r.process.iter().any(|p| p.trim().eq_ignore_ascii_case(&s.fg_exe));
            Some((u8::from(!front), r, by))
        })
        .collect();
    hits.sort_by_key(|h| h.0);
    let mut t = Target { reason: "no rule applies".into(), dolby: cfg.default_dolby.clone(), ..Default::default() };
    if let Some((_, r, by)) = hits.iter().find(|h| h.1.profile.is_some()) {
        t.profile = r.profile.clone();
        t.reason = r.name.clone();
        t.by = *by;
    }
    if let Some((_, r, _)) = hits.iter().find(|h| h.1.dolby.is_some()) {
        t.dolby = r.dolby.clone();
    }
    t.active = hits.iter().map(|h| h.1.name.clone()).collect();
    let mut apps: Vec<&str> =
        hits.iter().filter(|h| h.2 == By::App && !h.1.front_only).map(|h| h.1.name.as_str()).collect();
    apps.sort_unstable();
    t.apps = apps.join("|");
    t
}

/// Turns the moment-to-moment target into calm switching, and remembers a mode picked by hand.
#[derive(Default)]
pub struct Switcher {
    manual: Option<(String, String)>,
    cur: Option<Target>,
    pending: Option<(Target, u64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    /// None = the headphone's default mode.
    pub profile: Option<String>,
    pub manual: bool,
    pub reason: String,
    pub target: Target,
}

/// Switches caused by words in a title must hold this long; apps switch at once.
const SETTLE_MS: u64 = 2000;

impl Switcher {
    pub fn pick(&mut self, mode: Option<String>) {
        let apps = self.cur.as_ref().map(|t| t.apps.clone()).unwrap_or_default();
        self.manual = mode.map(|m| (m, apps));
    }

    pub fn step(&mut self, new: Target, now_ms: u64) -> Decision {
        let cur = self.cur.get_or_insert_with(|| new.clone());
        if new.profile == cur.profile && new.by == cur.by {
            *cur = new;
            self.pending = None;
        } else if new.apps != cur.apps || new.by == By::App || cur.by == By::App {
            *cur = new;
            self.pending = None;
        } else {
            let since = match &self.pending {
                Some((p, t)) if p.profile == new.profile => *t,
                _ => now_ms,
            };
            if now_ms.saturating_sub(since) >= SETTLE_MS {
                *cur = new;
                self.pending = None;
            } else {
                self.pending = Some((new, since));
            }
        }
        if self.manual.as_ref().is_some_and(|m| m.1 != cur.apps) {
            self.manual = None;
        }
        match &self.manual {
            Some((m, _)) => Decision {
                profile: Some(m.clone()),
                manual: true,
                reason: "picked by you".into(),
                target: cur.clone(),
            },
            None => Decision {
                profile: cur.profile.clone(),
                manual: false,
                reason: cur.reason.clone(),
                target: cur.clone(),
            },
        }
    }
}

// ------------------------------------------------------------------ loudness

/// (bass_db, treble_db) to add for the current Windows volume, rounded to 0.5 dB.
pub fn loudness_gains(l: &Loudness, volume_db: f32) -> (f32, f32) {
    if !l.enabled {
        return (0.0, 0.0);
    }
    let below = (l.reference_db - volume_db).max(0.0);
    let q = |x: f32| (x * 2.0).round() / 2.0;
    (
        q((below * l.bass_per_db).min(l.max_bass_db)),
        q((below * l.treble_per_db).min(l.max_treble_db)),
    )
}

/// Colour of a mode, the same in the tray icon and the window.
pub fn mode_color(mode: &str) -> [u8; 3] {
    match mode.to_lowercase().as_str() {
        "valorant" => [255, 92, 98],
        "club punch" => [199, 125, 255],
        "basshead" => [255, 159, 67],
        "harman" | "original" => [88, 214, 141],
        "bypass" => [140, 146, 160],
        _ => [90, 170, 255],
    }
}

// ------------------------------------------------------------------ active.txt

pub struct ActiveParts<'a> {
    pub headphone: &'a str,
    pub profile: &'a Profile,
    pub presets_dir: &'a Path,
    pub hesuvi: Option<PathBuf>,
    pub personal: Option<PathBuf>,
    pub loudness: (f32, f32),
    /// Play without EQ, at the same loudness as this level in dB (the "hear it without EQ" button).
    pub compare: Option<f64>,
}

/// Where a preset file is on disk. `file` may contain a sub-folder, written with either slash.
pub fn preset_path(dir: &Path, file: &str) -> PathBuf {
    file.split(['/', '\\']).filter(|p| !p.is_empty() && *p != "..").fold(dir.to_path_buf(), |d, p| d.join(p))
}

const HEAD: &str = "# Written by Edition XS (github.com/aw4no/edition-xs). Changes here are overwritten.\r\n";

/// Text of active.txt. `response` reads the EQ of an included file so that combinations that would
/// clip get turned down.
pub fn active_text(a: &ActiveParts, response: impl Fn(&Path) -> eq::Eq) -> String {
    let mut head = String::from(HEAD);
    if let Some(level) = a.compare {
        head.push_str("# Playing without EQ for comparison, at the same loudness\r\n");
        head.push_str(&format!("Preamp: {:.1} dB\r\n", level.min(0.0)));
        return head;
    }
    head.push_str(&format!("# {}: {}\r\n", a.headphone, a.profile.name));
    let mut t = String::new();
    let mut sum = eq::Eq::default();
    let include = |t: &mut String, sum: &mut eq::Eq, p: &Path| {
        t.push_str(&format!("Include: {}\r\n", p.display()));
        sum.add(response(p));
    };
    if !a.profile.file.is_empty() {
        include(&mut t, &mut sum, &preset_path(a.presets_dir, &a.profile.file));
    }
    let layer = eq::layer(&a.profile.layer);
    if !layer.is_empty() {
        t.push_str(layer);
        sum.add(eq::parse(layer));
    }
    if let Some(p) = &a.personal {
        include(&mut t, &mut sum, p);
    }
    let (b, tr) = a.loudness;
    let mut loud = String::new();
    if b > 0.0 {
        loud.push_str(&format!("Filter: ON LSC Fc 105 Hz Gain {b:.1} dB Q 0.71\r\n"));
    }
    if tr > 0.0 {
        loud.push_str(&format!("Filter: ON HSC Fc 10000 Hz Gain {tr:.1} dB Q 0.71\r\n"));
    }
    sum.add(eq::parse(&loud));
    t.push_str(&loud);
    let over = sum.peak();
    if over > 0.0 {
        head.push_str(&format!("# Turned down so nothing clips\r\nPreamp: -{:.1} dB\r\n", (over * 10.0).ceil() / 10.0 + 0.2));
    }
    if let Some(h) = &a.hesuvi {
        t.push_str(&format!("Include: {}\r\n", h.display()));
    }
    head + &t
}

// ------------------------------------------------------------------ config.txt

fn directive<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let (k, v) = line.trim().split_once(':')?;
    k.trim().eq_ignore_ascii_case(key).then(|| v.trim())
}

/// Does config.txt load active.txt for this output? Lines switched off in the Configuration Editor
/// start with '#' and do not count.
pub fn is_connected(text: &str, device: &str) -> bool {
    let mut here = true; // before the first Device line, everything applies to every output
    for l in text.lines() {
        if let Some(d) = directive(l, "device") {
            here = d.split(';').any(|d| d.trim().eq_ignore_ascii_case("all") || device_match(d, device));
        } else if here && directive(l, "include").is_some_and(|i| i.to_lowercase().replace('/', "\\").ends_with(r"xs\active.txt"))
        {
            return true;
        }
    }
    false
}

/// Make the section of config.txt for `device` load only `include`. Other outputs keep their
/// settings. If there is no such section yet, one is added using `device_line` ("Name {id}").
pub fn connect_config_txt(text: &str, device: &str, device_line: Option<&str>, include: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let is_dev = |l: &str| directive(l, "device").is_some();
    let start = lines.iter().position(|l| directive(l, "device").is_some_and(|d| device_match(d, device)));
    let mut out: Vec<String>;
    match start {
        Some(start) => {
            let end = lines[start + 1..].iter().position(|l| is_dev(l)).map_or(lines.len(), |i| start + 1 + i);
            out = lines[..=start].iter().map(|l| l.to_string()).collect();
            out.push(format!("Include: {include}"));
            out.extend(lines[end..].iter().map(|l| l.to_string()));
        }
        None => {
            out = lines.iter().map(|l| l.to_string()).collect();
            while out.last().is_some_and(|l| l.trim().is_empty()) {
                out.pop();
            }
            out.push(format!("Device: {}", device_line?));
            out.push(format!("Include: {include}"));
        }
    }
    Some(out.join("\r\n") + "\r\n")
}

// ------------------------------------------------------------------ hearing test

/// Reference band and the bands the user matches against it (1/3 octave centres).
pub const REF_BAND: f32 = 1000.0;
pub const TEST_BANDS: [f32; 10] = [2000.0, 2500.0, 3150.0, 4000.0, 5000.0, 6300.0, 8000.0, 10000.0, 12500.0, 16000.0];

/// Least-squares quadratic fit y = a + b x + c x^2.
fn quad_fit(xs: &[f64], ys: &[f64]) -> [f64; 3] {
    let mut m = [[0.0f64; 4]; 3];
    for (&x, &y) in xs.iter().zip(ys) {
        let v = [1.0, x, x * x];
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += v[i] * v[j];
            }
            m[i][3] += v[i] * y;
        }
    }
    for c in 0..3 {
        let piv = (c..3).max_by(|&a, &b| m[a][c].abs().total_cmp(&m[b][c].abs())).unwrap();
        m.swap(c, piv);
        let d = m[c][c];
        if d.abs() < 1e-12 {
            return [ys.iter().sum::<f64>() / ys.len() as f64, 0.0, 0.0];
        }
        for k in c..4 {
            m[c][k] /= d;
        }
        for r in 0..3 {
            if r != c {
                let f = m[r][c];
                for k in c..4 {
                    m[r][k] -= f * m[c][k];
                }
            }
        }
    }
    [m[0][3], m[1][3], m[2][3]]
}

/// From the user's matches (band Hz, dB they had to set so the band sounded as loud as the
/// reference) work out narrow corrections. The smooth trend (normal ear sensitivity and the
/// target tilt) is removed, so only *your* resonances and dips are corrected.
/// Positive match = band sounded too quiet (needed boost); negative = too loud / harsh.
pub fn personal_filters(matches: &[(f32, f32)], strength: f32) -> Vec<(f32, f32)> {
    if matches.len() < 4 {
        return vec![];
    }
    let xs: Vec<f64> = matches.iter().map(|m| (m.0 as f64 / 1000.0).log2()).collect();
    let ys: Vec<f64> = matches.iter().map(|m| m.1 as f64).collect();
    // Robust trend: refit without the biggest outliers (the resonances we want to keep).
    let mut keep: Vec<usize> = (0..xs.len()).collect();
    let mut c = quad_fit(&xs, &ys);
    for _ in 0..3 {
        if keep.len() <= 6 {
            break;
        }
        let (worst, err) = keep
            .iter()
            .map(|&i| (i, (ys[i] - (c[0] + c[1] * xs[i] + c[2] * xs[i] * xs[i])).abs()))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();
        if err < 1.5 {
            break;
        }
        keep.retain(|&i| i != worst);
        let kx: Vec<f64> = keep.iter().map(|&i| xs[i]).collect();
        let ky: Vec<f64> = keep.iter().map(|&i| ys[i]).collect();
        c = quad_fit(&kx, &ky);
    }
    let mut out = vec![];
    for (i, m) in matches.iter().enumerate() {
        let trend = c[0] + c[1] * xs[i] + c[2] * xs[i] * xs[i];
        let resid = (ys[i] - trend) as f32 * strength;
        let g = resid.clamp(-5.0, 3.0);
        let g = (g * 2.0).round() / 2.0;
        if g.abs() >= 1.0 {
            out.push((m.0, g));
        }
    }
    out
}

pub fn personal_text(filters: &[(f32, f32)]) -> String {
    let mut t = String::from("# Personal hearing EQ from the Edition XS hearing test\r\n");
    let max_boost = filters.iter().map(|f| f.1).fold(0.0f32, f32::max);
    if max_boost > 0.0 {
        t.push_str(&format!("Preamp: -{:.1} dB\r\n", max_boost));
    }
    for (f, g) in filters {
        t.push_str(&format!("Filter: ON PK Fc {:.0} Hz Gain {:.1} dB Q 4.32\r\n", f, g));
    }
    t
}

// ------------------------------------------------------------------ status shared with the window

/// One line of the "Is it working?" list.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Check {
    pub name: String,
    pub level: Level,
    pub detail: String,
    /// Command that fixes it, and the label for its button.
    pub fix: String,
    pub fix_label: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub enum Level {
    #[default]
    Ok,
    /// Worth knowing, nothing is broken.
    Info,
    Bad,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Event {
    /// Unix seconds.
    pub t: u64,
    pub text: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Status {
    /// Unix seconds of the last look around. The window uses it to tell that the engine is alive.
    pub time: u64,
    pub running: bool,
    pub version: String,
    pub headphone: String,
    pub profile: String,
    pub manual: bool,
    pub reason: String,
    pub active_rules: Vec<String>,
    pub playing: String,
    pub dolby: String,
    pub volume_db: f32,
    pub loudness_bass: f32,
    pub loudness_treble: f32,
    pub personal_active: bool,
    pub testing: bool,
    pub comparing: bool,
    pub active_file: String,
    pub checks: Vec<Check>,
    pub history: Vec<Event>,
    pub update: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(procs: &[&str], front: &str, title: &str, playing: Option<&str>) -> Snapshot {
        Snapshot {
            processes: procs.iter().map(|x| x.to_lowercase()).collect(),
            fg_exe: front.to_lowercase(),
            fg_title: title.to_lowercase(),
            playing: playing.map(|p| p.to_lowercase()),
        }
    }
    const VAL: &str = "VALORANT-Win64-Shipping.exe";
    fn mode(t: &Target) -> &str {
        t.profile.as_deref().unwrap_or("-")
    }

    #[test]
    fn app_rules() {
        let c = Config::default();
        assert_eq!(mode(&decide(&c, &snap(&["explorer.exe"], "explorer.exe", "", None))), "-");
        // Open in the background is enough, and it beats a music tab in front.
        let t = decide(&c, &snap(&[VAL, "msedge.exe"], "msedge.exe", "vinahouse remix - youtube", None));
        assert_eq!((mode(&t), t.by), ("Valorant", By::App));
        assert_eq!(t.apps, "Valorant");
        let t = decide(&c, &snap(&["eldenring.exe"], "eldenring.exe", "", None));
        assert_eq!((mode(&t), t.dolby.as_deref()), ("Impressive", Some("Game")));
    }

    #[test]
    fn front_app_wins_and_front_only() {
        let mut c = Config::default();
        c.rules.push(Rule { name: "Spotify".into(), process: s(&["Spotify.exe"]), profile: Some("Basshead".into()), ..Default::default() });
        let both = [VAL, "spotify.exe"];
        assert_eq!(mode(&decide(&c, &snap(&both, VAL, "", None))), "Valorant");
        assert_eq!(mode(&decide(&c, &snap(&both, "spotify.exe", "", None))), "Basshead");
        c.rules.last_mut().unwrap().front_only = true;
        assert_eq!(mode(&decide(&c, &snap(&["spotify.exe"], "spotify.exe", "", None))), "Basshead");
        let t = decide(&c, &snap(&["spotify.exe"], "explorer.exe", "", None));
        assert_eq!((mode(&t), t.apps.as_str()), ("-", ""));
        c.rules.last_mut().unwrap().enabled = false;
        assert_eq!(mode(&decide(&c, &snap(&["spotify.exe"], "spotify.exe", "", None))), "-");
    }

    #[test]
    fn words() {
        let c = Config::default();
        let t = |title: &str, playing: Option<&str>| {
            let t = decide(&c, &snap(&[], "msedge.exe", title, playing));
            (mode(&t).to_string(), t.dolby.unwrap_or_default())
        };
        assert_eq!(t("Vinahouse 2026 - YouTube", None).0, "Club Punch");
        assert_eq!(t("My most wanted redmi", None).0, "-");
        // The song counts, the page in front does not.
        assert_eq!(t("Piano lessons near me", Some("Lac Troi Remix Son Tung")).0, "Club Punch");
        assert_eq!(t("Piano lessons near me", Some("Some pop song")).0, "-");
        // Film sites are known by their title even though a film name is "playing".
        assert_eq!(t("Netflix", Some("Interstellar")), ("Harman".into(), "Movie".into()));
        // A song name containing an apostrophe or Vietnamese text is fine.
        assert_eq!(t("Nhạc sống", Some("Nonstop Việt Mix")).0, "Club Punch");
    }

    #[test]
    fn switching_is_calm() {
        let c = Config::default();
        let mut w = Switcher::default();
        let idle = decide(&c, &snap(&[], "", "", None));
        let song = decide(&c, &snap(&[], "", "", Some("x remix")));
        let game = decide(&c, &snap(&[VAL], VAL, "", None));
        assert_eq!(w.step(idle.clone(), 0).profile, None);
        // Words need two steady seconds...
        assert_eq!(w.step(song.clone(), 1000).profile, None);
        assert_eq!(w.step(idle.clone(), 2000).profile, None);
        assert_eq!(w.step(song.clone(), 3000).profile, None);
        assert_eq!(w.step(song.clone(), 5000).profile.as_deref(), Some("Club Punch"));
        // ...apps switch at once, both ways.
        assert_eq!(w.step(game.clone(), 5100).profile.as_deref(), Some("Valorant"));
        assert_eq!(w.step(idle.clone(), 6000).profile, None);
    }

    #[test]
    fn manual_pick() {
        let c = Config::default();
        let mut w = Switcher::default();
        let idle = decide(&c, &snap(&[], "", "", None));
        let song = decide(&c, &snap(&[], "", "", Some("x remix")));
        let game = decide(&c, &snap(&[VAL], VAL, "", None));
        w.step(idle.clone(), 0);
        w.pick(Some("Basshead".into()));
        for t in 1..9 {
            // Songs changing or alt-tabbing does not undo a pick.
            let d = w.step(if t % 4 < 2 { song.clone() } else { idle.clone() }, t * 1500);
            assert!(d.manual && d.profile.as_deref() == Some("Basshead"));
        }
        // Starting a game with a rule does.
        assert_eq!(w.step(game.clone(), 20000).profile.as_deref(), Some("Valorant"));
        w.pick(Some("Harman".into()));
        assert_eq!(w.step(game.clone(), 21000).profile.as_deref(), Some("Harman"));
        assert_eq!(w.step(idle.clone(), 22000).profile, None);
        w.pick(Some("Harman".into()));
        w.pick(None);
        assert!(!w.step(idle, 23000).manual);
    }

    #[test]
    fn old_config_becomes_a_headphone() {
        let old = r#"
default_profile = "Impressive"
poll_ms = 1000
apo_device = "DX1"
[loudness]
enabled = false
[[profiles]]
name = "Impressive"
file = "Edition XS - Impressive v2 CustomCans.txt"
crossfeed = true
[[profiles]]
name = "Mine"
file = "mine.txt"
crossfeed = false
[[rules]]
name = "Valorant"
process = ["VALORANT-Win64-Shipping.exe"]
title = []
profile = "Valorant"
"#;
        let mut c: Config = toml::from_str(old).unwrap();
        assert!(c.tidy());
        assert_eq!(c.headphones.len(), 1);
        let h = c.current();
        assert_eq!((h.name.as_str(), h.device.as_str(), h.default_profile.as_str()), ("Edition XS", "DX1", "Impressive"));
        assert_eq!(h.resolve("mine").file, "mine.txt");
        assert!(c.rules[0].enabled && c.rules.len() == 1 && !c.loudness.enabled);
        // Saved and read back, nothing changes any more.
        let t = toml::to_string_pretty(&c).unwrap();
        assert!(!t.contains("apo_device"));
        let mut again: Config = toml::from_str(&t).unwrap();
        assert!(!again.tidy());
        assert_eq!(again, c);
    }

    #[test]
    fn broken_config_is_repaired() {
        let mut c: Config = toml::from_str("headphone = \"Gone\"\nheadphones = []\n").unwrap();
        assert!(c.tidy());
        assert_eq!(c.current().name, "Edition XS");
    }

    #[test]
    fn headphones() {
        let mut c = Config::default();
        for p in &c.headphones[0].profiles {
            assert!(p.file.is_empty() || PRESETS.iter().any(|(n, _)| *n == p.file), "{}", p.file);
        }
        let h = Headphone::from_file("EW300", "Speakers (USB-C Audio)", "ew300/eq.txt");
        assert_eq!(h.resolve("Valorant").layer, "Valorant");
        assert_eq!(h.resolve("Harman").name, "Original");
        assert_eq!(h.resolve("nope").name, "Original");
        assert_eq!(c.headphones[0].resolve("Original").name, "Harman");
        c.headphones.push(h);
        assert_eq!(c.headphone_for_output("Speakers (USB-C Audio)"), Some("EW300"));
        assert_eq!(c.headphone_for_output("Edition XS (DX1 II)"), None);
        assert_eq!(c.headphone_for_output("Edifier MR4s (Realtek USB Audio)"), None);
        assert_eq!(c.free_name("ew300"), "ew300 2");
        assert_eq!(slug("Moondrop: Blessing 3!"), "moondrop-blessing-3");
        assert_ne!(slug("水月雨"), slug("竹"));
    }

    #[test]
    fn device_words() {
        assert!(device_match("Edition XS DX1 II {b2f0e8a9}", "DX1"));
        assert!(device_match("Edition XS DX1 II {b2f0e8a9}", "Edition XS (DX1 II)"));
        assert!(!device_match("Edifier MR4s Realtek USB Audio {e}", "DX1"));
        assert!(!device_match("anything", ""));
    }

    #[test]
    fn active_file() {
        let h = edition_xs();
        let read = |p: &Path| {
            let n = p.file_name().unwrap().to_string_lossy().into_owned();
            eq::parse(PRESETS.iter().find(|x| x.0 == n).map_or("Preamp: -1 dB\nFilter: ON PK Fc 3000 Hz Gain 6 dB Q 1", |x| x.1))
        };
        let parts = |p: Profile, loudness, personal| ActiveParts {
            headphone: "X",
            profile: Box::leak(Box::new(p)),
            presets_dir: Path::new("P"),
            hesuvi: None,
            personal,
            loudness,
            compare: None,
        };
        for p in &h.profiles {
            let t = active_text(&parts(p.clone(), (0.0, 0.0), None), read);
            assert!(!t.contains("Preamp"), "{t}");
            assert_eq!(t.contains("Include"), !p.file.is_empty());
        }
        // Everything stacked on a file with too little headroom still stays under 0 dB.
        let f = Headphone::from_file("n", "d", "other.txt");
        for p in &f.profiles {
            let t = active_text(&parts(p.clone(), (7.0, 3.0), Some("me.txt".into())), read);
            let mut e = eq::parse(&t);
            for l in t.lines().filter_map(|l| directive(l, "include")) {
                e.add(read(Path::new(l)));
            }
            assert!(e.peak() <= 0.0, "{} {}\n{t}", p.name, e.peak());
        }
        let mut c = parts(h.profiles[0].clone(), (0.0, 0.0), None);
        c.compare = Some(-9.4);
        let t = active_text(&c, read);
        assert!(t.contains("Preamp: -9.4 dB") && !t.contains("Include"));
    }

    #[test]
    fn config_txt() {
        let t = "Device: Edifier MR4s Realtek USB Audio {e}\r\nInclude: mr4.txt\r\nDevice: Edition XS DX1 II {b}\r\nInclude: old.txt\r\nPreamp: -3 dB";
        assert!(!is_connected(t, "DX1"));
        let inc = r"C:\APO\config\XS\active.txt";
        let n = connect_config_txt(t, "dx1", None, inc).unwrap();
        assert_eq!(n, format!("Device: Edifier MR4s Realtek USB Audio {{e}}\r\nInclude: mr4.txt\r\nDevice: Edition XS DX1 II {{b}}\r\nInclude: {inc}\r\n"));
        assert!(is_connected(&n, "DX1") && !is_connected(&n, "MR4s"));
        assert!(!is_connected(&n.replace("Include: C", "# Include: C"), "DX1"));
        assert!(connect_config_txt("Include: a.txt", "DX1", None, inc).is_none());
        let added = connect_config_txt(t, "USB-C", Some("Speakers USB-C {c}"), inc).unwrap();
        assert!(added.starts_with("Device: Edifier") && added.contains("Include: old.txt") && is_connected(&added, "USB-C"));
        assert!(is_connected(&format!("Include: {inc}"), "whatever"));
    }

    #[test]
    fn loudness_curve() {
        let l = Loudness { enabled: true, ..Default::default() };
        assert_eq!(loudness_gains(&l, -20.0), (0.0, 0.0));
        assert_eq!(loudness_gains(&l, -40.0), (3.5, 1.0));
        assert_eq!(loudness_gains(&l, -90.0), (7.0, 3.0));
        let off = Loudness { enabled: false, ..l };
        assert_eq!(loudness_gains(&off, -30.0), (0.0, 0.0));
    }

    #[test]
    fn hearing_removes_trend_keeps_peaks() {
        // smooth trend + a harsh 8 kHz resonance (needed -6 dB) and a 3.15 kHz dip (+4)
        let m: Vec<(f32, f32)> = TEST_BANDS
            .iter()
            .map(|&f| {
                let x = (f / 1000.0).log2();
                let mut y = 2.0 - 1.5 * x + 0.4 * x * x;
                if f == 8000.0 {
                    y -= 6.0;
                }
                if f == 3150.0 {
                    y += 4.0;
                }
                (f, y)
            })
            .collect();
        let fl = personal_filters(&m, 1.0);
        let g8 = fl.iter().find(|f| f.0 == 8000.0).unwrap().1;
        let g3 = fl.iter().find(|f| f.0 == 3150.0).unwrap().1;
        assert!(g8 <= -3.0, "{fl:?}");
        assert!(g3 >= 2.0, "{fl:?}");
        assert!(fl.len() <= 5, "{fl:?}");
        let flat: Vec<(f32, f32)> = TEST_BANDS.iter().map(|&f| (f, 3.0 - (f / 1000.0).log2())).collect();
        assert!(personal_filters(&flat, 1.0).is_empty());
        let txt = personal_text(&fl);
        assert!(txt.contains("Preamp: -"));
    }
}
