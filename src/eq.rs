//! Reading Equalizer APO style EQ files, working out their response, and the "modes"
//! (tone layers) that can sit on top of any headphone's EQ file.

use std::path::Path;

#[derive(Clone, Debug, PartialEq)]
pub enum Band {
    Peak { fc: f64, gain: f64, q: f64 },
    LowShelf { fc: f64, gain: f64, q: f64 },
    HighShelf { fc: f64, gain: f64, q: f64 },
    LowPass { fc: f64, q: f64 },
    HighPass { fc: f64, q: f64 },
    /// Equalizer APO "GraphicEQ:" points (Hz, dB).
    Graphic(Vec<(f64, f64)>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Eq {
    pub preamp: f64,
    pub bands: Vec<Band>,
}

const FS: f64 = 48000.0;

impl Band {
    pub fn db(&self, f: f64) -> f64 {
        use std::f64::consts::PI;
        let (kind, fc, gain, q) = match self {
            Band::Graphic(p) => return graphic_db(p, f),
            Band::Peak { fc, gain, q } => (0, *fc, *gain, *q),
            Band::LowShelf { fc, gain, q } => (1, *fc, *gain, *q),
            Band::HighShelf { fc, gain, q } => (2, *fc, *gain, *q),
            Band::LowPass { fc, q } => (3, *fc, 0.0, *q),
            Band::HighPass { fc, q } => (4, *fc, 0.0, *q),
        };
        let w0 = 2.0 * PI * fc.clamp(1.0, FS * 0.49) / FS;
        let (sn, cs) = w0.sin_cos();
        let al = sn / (2.0 * q.max(0.01));
        let a = 10f64.powf(gain / 40.0);
        let s = 2.0 * a.sqrt() * al;
        let (b, d) = match kind {
            0 => ([1.0 + al * a, -2.0 * cs, 1.0 - al * a], [1.0 + al / a, -2.0 * cs, 1.0 - al / a]),
            1 => (
                [
                    a * ((a + 1.0) - (a - 1.0) * cs + s),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cs),
                    a * ((a + 1.0) - (a - 1.0) * cs - s),
                ],
                [(a + 1.0) + (a - 1.0) * cs + s, -2.0 * ((a - 1.0) + (a + 1.0) * cs), (a + 1.0) + (a - 1.0) * cs - s],
            ),
            2 => (
                [
                    a * ((a + 1.0) + (a - 1.0) * cs + s),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cs),
                    a * ((a + 1.0) + (a - 1.0) * cs - s),
                ],
                [(a + 1.0) - (a - 1.0) * cs + s, 2.0 * ((a - 1.0) - (a + 1.0) * cs), (a + 1.0) - (a - 1.0) * cs - s],
            ),
            3 => ([(1.0 - cs) / 2.0, 1.0 - cs, (1.0 - cs) / 2.0], [1.0 + al, -2.0 * cs, 1.0 - al]),
            _ => ([(1.0 + cs) / 2.0, -(1.0 + cs), (1.0 + cs) / 2.0], [1.0 + al, -2.0 * cs, 1.0 - al]),
        };
        let w = 2.0 * PI * f.clamp(1.0, FS * 0.499) / FS;
        let mag = |c: [f64; 3]| {
            let re = c[0] + c[1] * w.cos() + c[2] * (2.0 * w).cos();
            let im = c[1] * w.sin() + c[2] * (2.0 * w).sin();
            (re * re + im * im).max(1e-18)
        };
        10.0 * (mag(b) / mag(d)).log10()
    }
}

fn graphic_db(p: &[(f64, f64)], f: f64) -> f64 {
    let (Some(first), Some(last)) = (p.first(), p.last()) else { return 0.0 };
    if f <= first.0 {
        return first.1;
    }
    if f >= last.0 {
        return last.1;
    }
    let i = p.partition_point(|x| x.0 < f).max(1);
    let (a, b) = (p[i - 1], p[i]);
    let t = (f.ln() - a.0.ln()) / (b.0.ln() - a.0.ln()).max(1e-9);
    a.1 + (b.1 - a.1) * t
}

impl Eq {
    /// EQ response at f in dB, without the preamp.
    pub fn db(&self, f: f64) -> f64 {
        self.bands.iter().map(|b| b.db(f)).sum()
    }
    /// Loudest point of the EQ including the preamp. Above 0 dB means possible clipping.
    pub fn peak(&self) -> f64 {
        grid(400).map(|f| self.db(f)).fold(f64::MIN, f64::max) + self.preamp
    }
    /// Average level in the mids (300 Hz - 3 kHz), preamp included: what sets perceived loudness.
    pub fn mid_level(&self) -> f64 {
        let v: Vec<f64> = grid(400).filter(|f| (300.0..=3000.0).contains(f)).map(|f| self.db(f)).collect();
        v.iter().sum::<f64>() / v.len().max(1) as f64 + self.preamp
    }
    pub fn add(&mut self, o: Eq) {
        self.preamp += o.preamp;
        self.bands.extend(o.bands);
    }
}

/// n log-spaced frequencies, 20 Hz - 20 kHz.
pub fn grid(n: usize) -> impl Iterator<Item = f64> {
    (0..n).map(move |i| 20.0 * 1000f64.powf(i as f64 / (n - 1) as f64))
}

// ------------------------------------------------------------------ parsing

fn num(s: &str) -> Option<f64> {
    s.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite())
}

fn after<'a>(tok: &[&'a str], key: &str) -> Option<&'a str> {
    tok.iter().position(|t| t.eq_ignore_ascii_case(key)).and_then(|i| tok.get(i + 1)).copied()
}

fn command(line: &str) -> Option<(String, &str)> {
    let l = line.trim();
    if l.starts_with('#') {
        return None;
    }
    let (k, v) = l.split_once(':')?;
    Some((k.trim().to_lowercase(), v.trim()))
}

fn is_filter(k: &str) -> bool {
    k == "filter" || k.strip_prefix("filter").is_some_and(|r| r.trim().chars().all(|c| c.is_ascii_digit()))
}

fn parse_filter(v: &str) -> Option<Band> {
    let tok: Vec<&str> = v.split_whitespace().collect();
    if !tok.first()?.eq_ignore_ascii_case("on") {
        return None;
    }
    let fc = num(after(&tok, "fc")?)?;
    if !(1.0..=30000.0).contains(&fc) {
        return None;
    }
    let gain = after(&tok, "gain").and_then(num).unwrap_or(0.0).clamp(-60.0, 60.0);
    let q = after(&tok, "q").and_then(num).filter(|q| *q > 0.0);
    match tok.get(1)?.to_uppercase().as_str() {
        "PK" | "PEQ" | "MODAL" => Some(Band::Peak { fc, gain, q: q.unwrap_or(1.0) }),
        "LS" | "LSC" | "LSQ" => Some(Band::LowShelf { fc, gain, q: q.unwrap_or(0.67) }),
        "HS" | "HSC" | "HSQ" => Some(Band::HighShelf { fc, gain, q: q.unwrap_or(0.67) }),
        "LP" | "LPQ" => Some(Band::LowPass { fc, q: q.unwrap_or(0.707) }),
        "HP" | "HPQ" => Some(Band::HighPass { fc, q: q.unwrap_or(0.707) }),
        _ => None,
    }
}

fn parse_graphic(v: &str) -> Option<Band> {
    let mut p: Vec<(f64, f64)> = v
        .split(';')
        .filter_map(|x| {
            let mut t = x.split_whitespace();
            Some((num(t.next()?)?, num(t.next()?)?))
        })
        .filter(|x| x.0 > 0.0)
        .collect();
    p.sort_by(|a, b| a.0.total_cmp(&b.0));
    (p.len() >= 2).then_some(Band::Graphic(p))
}

/// Reads the preamp and filters. Lines it does not understand are skipped.
pub fn parse(text: &str) -> Eq {
    let mut e = Eq::default();
    for line in text.lines() {
        let Some((k, v)) = command(line) else { continue };
        if k == "preamp" {
            e.preamp += v.split_whitespace().next().and_then(num).unwrap_or(0.0);
        } else if k == "graphiceq" {
            e.bands.extend(parse_graphic(v));
        } else if is_filter(&k) {
            e.bands.extend(parse_filter(v));
        }
    }
    e
}

/// Like `parse`, but reads a file from disk and follows its Include lines, the way Equalizer APO
/// does. Used to show what is really on disk. Err names the file that could not be read.
pub fn load_tree(path: &Path, depth: u8) -> Result<Eq, String> {
    let text = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let text = String::from_utf8_lossy(&text);
    let mut e = parse(&text);
    if depth > 0 {
        for line in text.lines() {
            if let Some((k, v)) = command(line) {
                // HeSuVi is a set of convolutions, not an EQ curve.
                if k == "include" && !v.to_lowercase().contains("hesuvi") {
                    let p = Path::new(v);
                    let p = if p.is_absolute() { p.to_path_buf() } else { path.with_file_name(v) };
                    e.add(load_tree(&p, depth - 1)?);
                }
            }
        }
    }
    Ok(e)
}

// ------------------------------------------------------------------ importing a dropped file

/// Text of a file whatever its encoding (UTF-8, or UTF-16 as Notepad sometimes saves).
pub fn decode(b: &[u8]) -> String {
    if b.starts_with(&[0xFF, 0xFE]) || b.starts_with(&[0xFE, 0xFF]) {
        let le = b[0] == 0xFF;
        let u: Vec<u16> = b[2..]
            .chunks_exact(2)
            .map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) })
            .collect();
        return String::from_utf16_lossy(&u);
    }
    String::from_utf8_lossy(b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b)).into_owned()
}

/// Checks a dropped file and returns a clean Equalizer APO file, or a plain-words reason why not.
/// Only EQ lines are kept: Device/Include/Stage lines from somebody else's setup would break ours.
pub fn import(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() > 2_000_000 || bytes.starts_with(b"RIFF") {
        return Err("That is not a text EQ file. Use the ParametricEQ or GraphicEQ .txt version.".into());
    }
    let text = decode(bytes);
    let mut out = vec![];
    for line in text.lines() {
        let l = line.trim();
        if let Some((k, v)) = command(l) {
            let keep = match k.as_str() {
                "preamp" => v.split_whitespace().next().and_then(num).is_some(),
                "graphiceq" => parse_graphic(v).is_some(),
                "channel" => true,
                k => is_filter(k) && v.to_lowercase().starts_with("on"),
            };
            if keep {
                out.push(l.to_string());
                continue;
            }
        }
        // GraphicEQ files for phones (Wavelet) are the same line, some without the "GraphicEQ:" word.
        if l.contains(';') && !l.contains(':') && parse_graphic(l).is_some() {
            out.push(format!("GraphicEQ: {l}"));
        }
    }
    let clean = out.join("\r\n") + "\r\n";
    if !parse(&clean).bands.is_empty() {
        return Ok(clean);
    }
    let rows = text
        .lines()
        .filter(|l| {
            let v: Vec<f64> = l.split([',', '\t', ' ', ';']).filter(|x| !x.is_empty()).map_while(num).collect();
            v.len() >= 2 && (5.0..=30000.0).contains(&v[0])
        })
        .count();
    if rows > 20 {
        return Err("This is a measurement graph, not an EQ. Search for your model below instead, or on squig.link use \
                    Equalizer > AutoEQ > Export and drop that file here."
            .into());
    }
    Err("No EQ found in this file. It needs lines like \"Filter 1: ON PK Fc 100 Hz Gain -2 dB Q 1\" or \"GraphicEQ: ...\"."
        .into())
}

/// "Simgot EW300 ParametricEQ.txt" -> "Simgot EW300"
pub fn nice_name(file: &str) -> String {
    let stem = Path::new(file).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut s = stem.replace('_', " ");
    for junk in ["parametriceq", "parametric eq", "graphiceq", "graphic eq", "fixedbandeq", "fixed band eq"] {
        if let Some(i) = s.to_lowercase().find(junk) {
            if s.is_char_boundary(i) && s.is_char_boundary(i + junk.len()) {
                s.replace_range(i..i + junk.len(), "");
            }
        }
    }
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s = s.trim_matches(|c: char| " -_.".contains(c)).to_string();
    if s.is_empty() {
        "My headphone".into()
    } else {
        s.chars().take(60).collect()
    }
}

// ------------------------------------------------------------------ modes

/// Tone layers on top of a headphone's own EQ file: how the Edition XS presets differ from its
/// plain Harman preset, fitted to within 0.1 dB.
pub fn layer(name: &str) -> &'static str {
    match name.to_lowercase().as_str() {
        "impressive" => {
            "Filter: ON LSC Fc 47 Hz Gain 2.9 dB Q 0.64\r\n\
             Filter: ON HSC Fc 7375 Hz Gain -1.3 dB Q 0.73\r\n"
        }
        "club punch" => {
            "Filter: ON LSC Fc 98 Hz Gain 3.6 dB Q 0.80\r\n\
             Filter: ON PK Fc 284 Hz Gain -0.9 dB Q 0.79\r\n\
             Filter: ON PK Fc 22 Hz Gain -1.0 dB Q 0.81\r\n\
             Filter: ON HSC Fc 6509 Hz Gain -1.8 dB Q 0.72\r\n"
        }
        "basshead" => {
            "Filter: ON LSC Fc 55 Hz Gain 6.0 dB Q 0.61\r\n\
             Filter: ON PK Fc 188 Hz Gain -1.0 dB Q 0.40\r\n\
             Filter: ON HSC Fc 6117 Hz Gain -1.6 dB Q 0.76\r\n"
        }
        "valorant" => {
            "Filter: ON LSC Fc 65 Hz Gain -4.3 dB Q 0.58\r\n\
             Filter: ON PK Fc 280 Hz Gain -1.3 dB Q 0.64\r\n\
             Filter: ON PK Fc 3793 Hz Gain 2.2 dB Q 0.47\r\n"
        }
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_maths() {
        let e = parse("Preamp: -3 dB\nFilter 1: ON PK Fc 1000 Hz Gain 6 dB Q 1\nFilter 2: OFF PK Fc 50 Hz Gain 9 dB Q 1");
        assert_eq!(e.bands.len(), 1);
        assert!((e.db(1000.0) - 6.0).abs() < 1e-6);
        assert!((e.peak() - 3.0).abs() < 0.01);
        let ls = parse("Filter: ON LSC Fc 100 Hz Gain 5 dB Q 0.7");
        assert!((ls.db(20.0) - 5.0).abs() < 0.3 && (ls.db(100.0) - 2.5).abs() < 0.05 && ls.db(5000.0).abs() < 0.05);
        let hs = parse("Filter: ON HSC Fc 5000 Hz Gain -4 dB Q 0.7");
        assert!((hs.db(5000.0) + 2.0).abs() < 0.05 && hs.db(50.0).abs() < 0.05);
        assert!(parse("Filter: ON HPQ Fc 100 Hz Q 0.707").db(20.0) < -20.0);
        let g = parse("GraphicEQ: 20 0; 200 -4; 2000 2");
        assert!((g.db(200.0) + 4.0).abs() < 1e-9 && (g.db(5000.0) - 2.0).abs() < 1e-9);
    }

    #[test]
    fn shipped_presets_do_not_clip() {
        for (n, t) in crate::core::PRESETS {
            let e = parse(t);
            assert_eq!(e.bands.len(), 10, "{n}");
            assert!(e.peak() < 0.0, "{n} {}", e.peak());
        }
    }

    #[test]
    fn imports_common_files() {
        let auto = "\u{feff}Preamp: -6.0 dB\nFilter 1: ON LSC Fc 105 Hz Gain 5.5 dB Q 0.70\nDevice: all\nInclude: x.txt\n";
        let c = import(auto.as_bytes()).unwrap();
        assert!(c.contains("Preamp: -6.0") && !c.contains("Device") && !c.contains("Include"));
        assert!(import(b"GraphicEQ: 20 0; 21 -1; 22 3").is_ok());
        assert!(import(b"20 0.5; 21 -1; 22 3").unwrap().starts_with("GraphicEQ: 20"));
        let u16: Vec<u8> = [0xFF, 0xFE].into_iter().chain("Filter: ON PK Fc 100 Hz Gain -2 dB Q 1".encode_utf16().flat_map(|c| c.to_le_bytes())).collect();
        assert!(import(&u16).is_ok());
        let graph: String = (0..100).map(|i| format!("{}\t{}\n", 20 + i * 100, 80)).collect();
        assert!(import(graph.as_bytes()).unwrap_err().contains("measurement"));
        assert!(import(b"hello").unwrap_err().contains("No EQ"));
        assert!(import(b"").is_err());
        assert!(import(&[0, 159, 146, 150, 255]).is_err());
    }

    #[test]
    fn names() {
        assert_eq!(nice_name("Simgot EW300 ParametricEQ.txt"), "Simgot EW300");
        assert_eq!(nice_name("EW300_Valorant_Silver_DUNU.txt"), "EW300 Valorant Silver DUNU");
        assert_eq!(nice_name("ParametricEQ.txt"), "My headphone");
        assert_eq!(nice_name("Tai nghe của Đạt.txt"), "Tai nghe của Đạt");
    }

    #[test]
    fn layers_are_sane() {
        for n in ["Impressive", "Club Punch", "Basshead", "Valorant"] {
            let e = parse(layer(n));
            assert!(e.bands.len() >= 2 && e.peak() < 7.0, "{n}");
        }
        assert!(parse(layer("Valorant")).db(3500.0) > 1.5);
        assert!(layer("whatever").is_empty());
    }
}
