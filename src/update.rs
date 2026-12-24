//! Self-update from GitHub Releases (asset "edition-xs.exe").

use std::fs;
use std::io;
use std::process::Command;

pub const REPO: &str = "aw4no/edition-xs";
const ASSET: &str = "edition-xs.exe";

#[derive(Clone, Debug)]
pub struct Release {
    pub tag: String,
    pub url: String,
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Newest release if it is newer than this exe.
pub fn latest() -> Result<Option<Release>, String> {
    let resp = ureq::get(&format!("https://api.github.com/repos/{REPO}/releases/latest"))
        .set("User-Agent", "edition-xs")
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?;
    let text = resp.into_string().map_err(|e| e.to_string())?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let tag = v["tag_name"].as_str().unwrap_or_default().to_string();
    let newer = match (
        semver::Version::parse(tag.trim_start_matches('v')),
        semver::Version::parse(current()),
    ) {
        (Ok(n), Ok(c)) => n > c,
        _ => false,
    };
    if !newer {
        return Ok(None);
    }
    let url = v["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"] == ASSET))
        .and_then(|x| x["browser_download_url"].as_str())
        .ok_or("release has no edition-xs.exe")?
        .to_string();
    Ok(Some(Release { tag, url }))
}

/// Download, swap the running exe, start the new one and exit.
pub fn install(r: &Release) -> Result<(), String> {
    let tmp = std::env::temp_dir().join("edition-xs-update.exe");
    let resp = ureq::get(&r.url).set("User-Agent", "edition-xs").call().map_err(|e| e.to_string())?;
    let mut reader = resp.into_reader();
    {
        let mut f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
        io::copy(&mut reader, &mut f).map_err(|e| e.to_string())?;
    }
    let size = fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
    if size < 300_000 {
        let _ = fs::remove_file(&tmp);
        return Err(format!("download looks broken ({size} bytes)"));
    }
    self_replace::self_replace(&tmp).map_err(|e| e.to_string())?;
    let _ = fs::remove_file(&tmp);
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Command::new(exe).arg("--restarted").spawn().map_err(|e| e.to_string())?;
    std::process::exit(0);
}
