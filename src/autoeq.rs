//! The AutoEq database (github.com/jaakkopasanen/AutoEq, MIT): measured EQ for thousands of
//! headphones and IEMs. The list is downloaded once and cached.

use std::fs;
use std::path::Path;
use std::time::Duration;

const BASE: &str = "https://raw.githubusercontent.com/jaakkopasanen/AutoEq/master/results/";

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    /// Who measured it, e.g. "crinacle on 711".
    pub by: String,
    path: String,
    key: String,
}

fn get(url: &str) -> Result<String, String> {
    let r = ureq::get(url)
        .set("User-Agent", "edition-xs")
        .timeout(Duration::from_secs(25))
        .call()
        .map_err(|e| format!("Could not download from AutoEq: {e}"))?;
    r.into_string().map_err(|e| e.to_string())
}

fn norm(s: &str) -> String {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Lines look like: - [Name](./source/rig/Name) by source on rig
pub fn parse_index(md: &str) -> Vec<Entry> {
    md.lines()
        .filter_map(|l| {
            let l = l.strip_prefix("- [")?;
            let (name, rest) = l.split_once("](./")?;
            let (path, by) = rest.rsplit_once(") by ")?;
            Some(Entry { name: name.into(), by: by.trim().into(), path: path.into(), key: norm(name) })
        })
        .collect()
}

pub fn load(cache: &Path) -> Result<Vec<Entry>, String> {
    let fresh = fs::metadata(cache)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < Duration::from_secs(30 * 86400));
    let cached = fs::read_to_string(cache).ok().map(|t| parse_index(&t)).filter(|v| v.len() > 100);
    if fresh {
        if let Some(v) = cached {
            return Ok(v);
        }
    }
    match get(&format!("{BASE}INDEX.md")) {
        Ok(t) => {
            let v = parse_index(&t);
            if v.len() < 100 {
                return cached.ok_or("The AutoEq list could not be read.".into());
            }
            let _ = fs::write(cache, t);
            Ok(v)
        }
        Err(e) => cached.ok_or(e),
    }
}

/// Every typed word must appear in the name. Best matches first; the well-known measurers win ties.
pub fn search<'a>(all: &'a [Entry], q: &str, max: usize) -> Vec<&'a Entry> {
    let q = norm(q);
    let joined = q.replace(' ', "");
    if joined.len() < 2 {
        return vec![];
    }
    let words: Vec<&str> = q.split(' ').collect();
    let mut hit: Vec<(usize, &Entry)> = all
        .iter()
        .filter(|e| words.iter().all(|w| e.key.contains(w)) || e.key.replace(' ', "").contains(&joined))
        .map(|e| {
            let who = ["oratory1990", "crinacle", "super review", "kazi", "hypethesonics"]
                .iter()
                .position(|s| e.by.to_lowercase().starts_with(s))
                .unwrap_or(9);
            (e.key.len() * 10 + who, e)
        })
        .collect();
    hit.sort_by_key(|h| h.0);
    hit.into_iter().take(max).map(|h| h.1).collect()
}

pub fn url(e: &Entry) -> String {
    format!("{BASE}{}/{}%20ParametricEQ.txt", e.path, e.path.rsplit('/').next().unwrap_or_default())
}

pub fn download(e: &Entry) -> Result<String, String> {
    get(&url(e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn index_and_search() {
        let md = "# Index\n\n- [HIFIMAN Edition XS](./Super%20Review/over-ear/HIFIMAN%20Edition%20XS) by Super Review\n\
                  - [HIFIMAN Edition XS](./oratory1990/over-ear/HIFIMAN%20Edition%20XS) by oratory1990\n\
                  - [Simgot Audio EW300 (gold)](./Filk/in-ear/Simgot%20Audio%20EW300%20(gold)) by Filk\nbad\n";
        let v = parse_index(md);
        assert_eq!(v.len(), 3);
        assert_eq!(search(&v, "edition xs", 9)[0].by, "oratory1990");
        assert_eq!(search(&v, "ew 300", 9).len(), 1);
        assert_eq!(search(&v, "x", 9).len(), 0);
        assert_eq!(url(&v[2]), format!("{BASE}Filk/in-ear/Simgot%20Audio%20EW300%20(gold)/Simgot%20Audio%20EW300%20(gold)%20ParametricEQ.txt"));
    }
}
