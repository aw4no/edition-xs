//! Platform-independent logic: config, rule matching, Equalizer APO file text,
//! loudness compensation and the personal hearing-test EQ maths.

use serde::{Deserialize, Serialize};
use std::path::Path;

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

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Profile {
    pub name: String,
    /// File name inside the presets folder. Empty = no EQ (bypass).
    pub file: String,
    /// Add HeSuVi (crossfeed) after the EQ.
    pub crossfeed: bool,
}

impl Default for Profile {
    fn default() -> Self {
        Profile { name: String::new(), file: String::new(), crossfeed: false }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct Rule {
    /// Label shown in the status.
    pub name: String,
    /// Exe names (any case). Matches while any of them is running.
    pub process: Vec<String>,
    /// Words in the title of the window in front (any case), e.g. a YouTube or Spotify tab.
    pub title: Vec<String>,
    /// Profile to use when this rule matches.
    pub profile: Option<String>,
    /// Dolby Access profile to select when this rule matches: "Game", "Movie", "Music", "Voice".
    pub dolby: Option<String>,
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
            enabled: true,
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
    pub default_profile: String,
    /// Dolby profile when no rule asks for one. None = leave Dolby alone.
    pub default_dolby: Option<String>,
    pub dolby_enabled: bool,
    pub poll_ms: u64,
    pub personal_eq: bool,
    pub auto_update: bool,
    /// Also re-save config.txt after each switch (only needed if APO does not notice active.txt).
    pub nudge_config_txt: bool,
    /// Part of the Equalizer APO device name that is the Edition XS output (used by "Connect").
    pub apo_device: String,
    pub loudness: Loudness,
    pub profiles: Vec<Profile>,
    pub rules: Vec<Rule>,
}

fn p(name: &str, file: &str, crossfeed: bool) -> Profile {
    Profile { name: name.into(), file: file.into(), crossfeed }
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

impl Default for Config {
    fn default() -> Self {
        Config {
            apo_config_dir: String::new(),
            default_profile: "Impressive".into(),
            default_dolby: None,
            dolby_enabled: true,
            poll_ms: 1000,
            personal_eq: true,
            auto_update: true,
            nudge_config_txt: false,
            apo_device: "DX1".into(),
            loudness: Loudness::default(),
            profiles: vec![
                p("Impressive", "Edition XS - Impressive v2 CustomCans.txt", true),
                p("Harman", "Edition XS - Harman exact CustomCans.txt", true),
                p("Club Punch", "Edition XS - Club Punch v3 CustomCans.txt", false),
                p("Basshead", "Edition XS - Basshead v2 CustomCans.txt", false),
                p("Valorant", "Edition XS - Valorant CustomCans.txt", false),
                p("Bypass", "", false),
            ],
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
                },
                Rule {
                    name: "Movies".into(),
                    process: s(&["vlc.exe", "mpc-hc64.exe", "mpc-be64.exe", "PotPlayerMini64.exe", "mpv.exe"]),
                    title: s(&["netflix", "prime video", "disney+"]),
                    profile: None,
                    dolby: Some("Movie".into()),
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
        }
    }
}

impl Config {
    /// Before v0.2 only one profile was tuned for the CustomCans grilles. If that one was the
    /// default, the headphone has the grilles, so move every profile to its CustomCans version
    /// and fold the separate "CustomCans" profile into "Impressive". True if anything changed.
    pub fn migrate_customcans(&mut self) -> bool {
        const OLD: &str = "CustomCans";
        if !self.default_profile.eq_ignore_ascii_case(OLD) || self.profile("Impressive").is_none() {
            return false;
        }
        for p in &mut self.profiles {
            if let Some(stem) = p.file.strip_suffix(".txt") {
                let f = format!("{stem} CustomCans.txt");
                if PRESETS.iter().any(|(n, _)| *n == f) {
                    p.file = f;
                }
            }
        }
        self.profiles.retain(|p| !p.name.eq_ignore_ascii_case(OLD));
        self.default_profile = "Impressive".into();
        for r in &mut self.rules {
            if r.profile.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(OLD)) {
                r.profile = Some("Impressive".into());
            }
        }
        true
    }

    pub fn profile(&self, name: &str) -> Option<&Profile> {
        self.profiles.iter().find(|p| p.name.eq_ignore_ascii_case(name))
    }
}

// ------------------------------------------------------------------ rules

/// What is running right now. All strings lowercase.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub processes: Vec<String>,
    pub fg_title: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub profile: String,
    pub profile_reason: String,
    pub dolby: Option<String>,
    pub dolby_reason: String,
}

fn word_in(title: &str, word: &str) -> bool {
    // Short words ("ost", "edm") must stand alone so "most" or "redmi" do not match.
    let w = word.to_lowercase();
    if w.len() > 4 {
        return title.contains(&w);
    }
    title
        .split(|c: char| !c.is_alphanumeric())
        .any(|t| t == w)
}

fn rule_matches(r: &Rule, s: &Snapshot) -> bool {
    let by_proc = r
        .process
        .iter()
        .any(|p| s.processes.iter().any(|q| q.eq_ignore_ascii_case(p)));
    let by_title = !s.fg_title.is_empty() && r.title.iter().any(|w| word_in(&s.fg_title, w));
    by_proc || by_title
}

pub fn decide(cfg: &Config, s: &Snapshot) -> Target {
    let mut t = Target {
        profile: cfg.default_profile.clone(),
        profile_reason: "default".into(),
        dolby: cfg.default_dolby.clone(),
        dolby_reason: "default".into(),
    };
    let mut got_profile = false;
    let mut got_dolby = false;
    for r in &cfg.rules {
        if !rule_matches(r, s) {
            continue;
        }
        if !got_profile {
            if let Some(p) = &r.profile {
                t.profile = p.clone();
                t.profile_reason = r.name.clone();
                got_profile = true;
            }
        }
        if !got_dolby {
            if let Some(d) = &r.dolby {
                t.dolby = Some(d.clone());
                t.dolby_reason = r.name.clone();
                got_dolby = true;
            }
        }
        if got_profile && got_dolby {
            break;
        }
    }
    t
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

// ------------------------------------------------------------------ active.txt

pub struct ActiveParts<'a> {
    pub profile: &'a Profile,
    pub presets_dir: &'a Path,
    pub hesuvi: Option<&'a Path>,
    pub personal: Option<&'a Path>,
    pub loudness: (f32, f32),
    pub note: &'a str,
}

pub fn active_text(a: &ActiveParts) -> String {
    let mut t = String::new();
    t.push_str("# Written by Edition XS (github.com/aw4no/edition-xs). Changes here are overwritten.\r\n");
    t.push_str(&format!("# Profile: {}  ({})\r\n", a.profile.name, a.note));
    if !a.profile.file.is_empty() {
        t.push_str(&format!("Include: {}\r\n", a.presets_dir.join(&a.profile.file).display()));
    }
    if let Some(pe) = a.personal {
        t.push_str(&format!("Include: {}\r\n", pe.display()));
    }
    let (b, tr) = a.loudness;
    if b > 0.0 || tr > 0.0 {
        t.push_str(&format!("# Loudness compensation for the current volume\r\nPreamp: -{:.1} dB\r\n", b.max(tr)));
        if b > 0.0 {
            t.push_str(&format!("Filter: ON LSC Fc 105 Hz Gain {:.1} dB Q 0.71\r\n", b));
        }
        if tr > 0.0 {
            t.push_str(&format!("Filter: ON HSC Fc 10000 Hz Gain {:.1} dB Q 0.71\r\n", tr));
        }
    }
    if let Some(h) = a.hesuvi {
        t.push_str(&format!("Include: {}\r\n", h.display()));
    }
    t
}

// ------------------------------------------------------------------ config.txt

/// Make the device section whose "Device:" line contains `device` include only `include`.
/// Everything else in config.txt (other devices, MR4 speakers...) is kept as it is.
/// None if no such device section exists.
pub fn connect_config_txt(text: &str, device: &str, include: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    let dev = device.to_lowercase();
    let start = lines.iter().position(|l| {
        let t = l.trim_start().to_lowercase();
        t.starts_with("device:") && t.contains(&dev)
    })?;
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.trim_start().to_lowercase().starts_with("device:"))
        .map(|i| start + 1 + i)
        .unwrap_or(lines.len());
    let mut out: Vec<String> = lines[..=start].iter().map(|l| l.to_string()).collect();
    out.push(format!("Include: {include}"));
    out.extend(lines[end..].iter().map(|l| l.to_string()));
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

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Status {
    pub version: String,
    pub profile: String,
    pub mode: String,
    pub reason: String,
    pub dolby: String,
    pub dolby_status: String,
    pub volume_db: f32,
    pub volume_device: String,
    pub loudness_bass: f32,
    pub loudness_treble: f32,
    pub personal_active: bool,
    pub testing: bool,
    pub active_file: String,
    pub warning: String,
    pub update: String,
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(procs: &[&str], title: &str) -> Snapshot {
        Snapshot {
            processes: procs.iter().map(|x| x.to_lowercase()).collect(),
            fg_title: title.to_lowercase(),
        }
    }

    #[test]
    fn default_config_roundtrips() {
        let c = Config::default();
        let t = toml::to_string_pretty(&c).unwrap();
        let back: Config = toml::from_str(&t).unwrap();
        assert_eq!(c, back);
        for (name, text) in PRESETS {
            assert!(text.contains("Preamp"), "{name}");
        }
        for pr in &c.profiles {
            if !pr.file.is_empty() {
                assert!(PRESETS.iter().any(|(n, _)| *n == pr.file), "{}", pr.file);
            }
        }
    }

    #[test]
    fn partial_config_fills_defaults() {
        let c: Config = toml::from_str("default_profile = \"Harman\"").unwrap();
        assert_eq!(c.default_profile, "Harman");
        assert!(!c.profiles.is_empty());
    }

    #[test]
    fn valorant_wins_over_titles() {
        let c = Config::default();
        let t = decide(&c, &snap(&["VALORANT-Win64-Shipping.exe", "chrome.exe"], "Vinahouse 2026 - YouTube"));
        assert_eq!(t.profile, "Valorant");
        assert_eq!(t.dolby, None);
    }

    #[test]
    fn titles_pick_profiles() {
        let c = Config::default();
        assert_eq!(decide(&c, &snap(&["chrome.exe"], "NONSTOP Vinahouse 2026 - YouTube")).profile, "Club Punch");
        assert_eq!(decide(&c, &snap(&[], "Lumière - Clair Obscur: Expedition 33 OST - YouTube")).profile, "Harman");
        assert_eq!(decide(&c, &snap(&[], "Most popular videos - YouTube")).profile, "Impressive");
        assert_eq!(decide(&c, &snap(&[], "Redmi Note review")).profile, "Impressive");
    }

    #[test]
    fn games_set_dolby() {
        let c = Config::default();
        let t = decide(&c, &snap(&["eldenring.exe"], "ELDEN RING"));
        assert_eq!(t.dolby.as_deref(), Some("Game"));
        let t = decide(&c, &snap(&["vlc.exe"], "Dune - VLC"));
        assert_eq!(t.dolby.as_deref(), Some("Movie"));
        assert_eq!(t.profile, "Impressive");
    }

    #[test]
    fn connect_keeps_other_devices() {
        let t = "Device: Edifier MR4s Realtek USB Audio {e}\r\nInclude: mr4.txt\r\nDevice: Edition XS DX1 II {b}\r\nInclude: old.txt\r\nPreamp: -3 dB";
        let n = connect_config_txt(t, "dx1", r"XS\active.txt").unwrap();
        assert_eq!(n, "Device: Edifier MR4s Realtek USB Audio {e}\r\nInclude: mr4.txt\r\nDevice: Edition XS DX1 II {b}\r\nInclude: XS\\active.txt\r\n");
        let t2 = "Device: Edition XS DX1 II {b}\nInclude: a.txt\nDevice: Other {c}\nInclude: b.txt\n";
        let n2 = connect_config_txt(t2, "DX1", "X").unwrap();
        assert_eq!(n2, "Device: Edition XS DX1 II {b}\r\nInclude: X\r\nDevice: Other {c}\r\nInclude: b.txt\r\n");
        assert!(connect_config_txt("Include: a.txt", "DX1", "X").is_none());
    }

    #[test]
    fn default_profiles_use_shipped_presets() {
        for p in Config::default().profiles {
            assert!(p.file.is_empty() || PRESETS.iter().any(|(n, _)| *n == p.file), "{}", p.file);
        }
    }

    #[test]
    fn migrates_to_customcans_once() {
        let mut c = Config::default();
        for p in &mut c.profiles {
            p.file = p.file.replace(" CustomCans", "");
        }
        assert!(!c.clone().migrate_customcans());
        c.profiles.push(p("CustomCans", "Edition XS - Impressive v2 CustomCans.txt", true));
        c.default_profile = "CustomCans".into();
        c.loudness.enabled = false;
        assert!(c.migrate_customcans());
        assert_eq!(c.profiles, Config::default().profiles);
        assert_eq!(c.default_profile, "Impressive");
        assert!(!c.loudness.enabled);
        assert!(!c.migrate_customcans());
    }

    #[test]
    fn loudness_curve() {
        let l = Loudness::default();
        assert_eq!(loudness_gains(&l, -20.0), (0.0, 0.0));
        assert_eq!(loudness_gains(&l, -40.0), (3.5, 1.0));
        assert_eq!(loudness_gains(&l, -90.0), (7.0, 3.0));
        let off = Loudness { enabled: false, ..l };
        assert_eq!(loudness_gains(&off, -30.0), (0.0, 0.0));
    }

    #[test]
    fn active_text_layout() {
        let pr = p("Impressive", "Edition XS - Impressive v2.txt", true);
        let dir = Path::new("C:/apo/XS/presets");
        let hs = Path::new("C:/apo/HeSuVi/hesuvi.txt");
        let pe = Path::new("C:/apo/XS/personal.txt");
        let t = active_text(&ActiveParts {
            profile: &pr,
            presets_dir: dir,
            hesuvi: Some(hs),
            personal: Some(pe),
            loudness: (3.0, 1.0),
            note: "test",
        });
        let eq = t.find("Impressive v2.txt").unwrap();
        let per = t.find("personal.txt").unwrap();
        let lsc = t.find("LSC").unwrap();
        let hes = t.find("hesuvi.txt").unwrap();
        assert!(eq < per && per < lsc && lsc < hes, "{t}");
        assert!(t.contains("Preamp: -3.0 dB"));
        let bypass = p("Bypass", "", false);
        let t = active_text(&ActiveParts { profile: &bypass, presets_dir: dir, hesuvi: None, personal: None, loudness: (0.0, 0.0), note: "" });
        assert!(!t.contains("Include"));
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
