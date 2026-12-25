//! Self-update from GitHub Releases (asset "edition-xs.exe").

#[cfg(windows)]
use std::{fs, process::Command};
use std::io::{self, Read};
use std::time::Duration;

pub const REPO: &str = "aw4no/edition-xs";
const ASSET: &str = "edition-xs.exe";

#[derive(Clone, Debug)]
pub struct Release {
    pub tag: String,
}

pub fn current() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn newer(tag: &str) -> bool {
    match (semver::Version::parse(tag.trim_start_matches('v')), semver::Version::parse(current())) {
        (Ok(n), Ok(c)) => n > c,
        _ => false,
    }
}

/// Newest release if it is newer than this exe. Uses the public "latest" link and not GitHub's API:
/// the API allows 60 requests an hour per address, which people sharing a VPN run out of (error 403).
pub fn latest() -> Result<Option<Release>, String> {
    let agent = ureq::AgentBuilder::new().redirects(0).timeout(Duration::from_secs(20)).build();
    let r = agent
        .get(&format!("https://github.com/{REPO}/releases/latest"))
        .set("User-Agent", "edition-xs")
        .call()
        .map_err(|e| e.to_string())?;
    let to = r.header("location").ok_or("GitHub did not say which version is newest")?;
    let tag = to.rsplit('/').next().unwrap_or_default().to_string();
    if !tag.starts_with('v') {
        return Err("no release found".into());
    }
    Ok(newer(&tag).then_some(Release { tag }))
}

/// Download, check, swap the running exe, start the new one and exit.
#[cfg(windows)]
pub fn install(r: &Release) -> Result<(), String> {
    let body = download(r)?;
    let tmp = std::env::temp_dir().join("edition-xs-update.exe");
    fs::write(&tmp, &body).map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let done = self_replace::self_replace(&tmp).map_err(|e| e.to_string());
    let _ = fs::remove_file(&tmp);
    done?;
    Command::new(exe).arg("--restarted").spawn().map_err(|e| e.to_string())?;
    std::process::exit(0);
}

fn download(r: &Release) -> Result<Vec<u8>, String> {
    let resp = ureq::get(&format!("https://github.com/{REPO}/releases/download/{}/{ASSET}", r.tag))
        .set("User-Agent", "edition-xs")
        .timeout(Duration::from_secs(180))
        .call()
        .map_err(|e| e.to_string())?;
    let want: Option<usize> = resp.header("content-length").and_then(|l| l.parse().ok());
    let mut body = vec![];
    resp.into_reader().take(100_000_000).read_to_end(&mut body).map_err(|e: io::Error| e.to_string())?;
    if body.len() < 300_000 || !body.starts_with(b"MZ") || want.is_some_and(|w| w != body.len()) {
        return Err(format!("the download was incomplete ({} bytes)", body.len()));
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    #[test]
    fn versions() {
        assert!(super::newer("v99.0.0"));
        assert!(!super::newer("v0.0.1") && !super::newer("nonsense"));
        assert!(!super::newer(&format!("v{}", super::current())));
    }
    /// Needs the internet: cargo test -- --ignored
    #[test]
    #[ignore]
    fn finds_and_downloads_the_release() {
        assert!(super::latest().is_ok());
        assert!(super::download(&super::Release { tag: "v0.2.0".into() }).unwrap().len() > 1_000_000);
    }
}
