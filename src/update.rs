//! Getting a newer Modarr from GitHub and changing places with it.
use crate::auth::answer;
use crate::model::{Failure, Outcome};
use reqwest::Client;
use sha2::{Digest, Sha256};
use std::{fs, path::Path, time::Duration};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const LATEST: &str = "https://api.github.com/repos/massrider/modarr/releases/latest";
const DOWNLOADS: &str = "https://github.com/massrider/modarr/releases/download/";
/// Tells the new copy to wait for the old one to close.
pub const WAIT: &str = "--updated";

#[derive(Debug, Clone, PartialEq)]
pub struct Release { pub version: String, url: String, sha256: String }

fn number(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version.trim_start_matches('v').split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// The newest release, or None when `own` is not older.
pub async fn check(http: &Client, latest: &str, downloads: &str, own: &str) -> Outcome<Option<Release>> {
    let (status, json) = answer(http.get(latest).header("User-Agent", "Modarr"), "GitHub").await?;
    if status != 200 { return Err(Failure::new(format!("GitHub could not say what the newest version is ({status})."))); }
    let odd = || Failure::new("GitHub's answer about the newest version made no sense.");
    let version = json["tag_name"].as_str().ok_or_else(odd)?.trim_start_matches('v').to_owned();
    if number(&version).ok_or_else(odd)? <= number(own).expect("our own version has three numbers") { return Ok(None); }
    let file = json["assets"].as_array().into_iter().flatten().find(|a| a["name"] == "Modarr.exe").ok_or_else(odd)?;
    let url = file["browser_download_url"].as_str().filter(|u| u.starts_with(downloads)).ok_or_else(odd)?;
    let sha256 = file["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).ok_or_else(odd)?;
    Ok(Some(Release { version, url: url.into(), sha256: sha256.to_lowercase() }))
}
pub async fn check_github(http: Client) -> Outcome<Option<Release>> { check(&http, LATEST, DOWNLOADS, VERSION).await }

/// Downloads the release and puts it where `exe` is. The old file stays beside it until the next start.
pub async fn install(http: &Client, release: &Release, exe: &Path) -> Outcome<()> {
    let lost = |e: reqwest::Error| Failure::new(format!("The download failed: {}", e.without_url()));
    let request = http.get(&release.url).header("User-Agent", "Modarr").timeout(Duration::from_secs(600));
    let file = request.send().await.and_then(reqwest::Response::error_for_status).map_err(lost)?.bytes().await.map_err(lost)?;
    let found: String = Sha256::digest(&file).iter().map(|b| format!("{b:02x}")).collect();
    if found != release.sha256 { return Err(Failure::new("The download was damaged, so it was thrown away. Try again.")); }
    let (new, old) = (exe.with_extension("new"), exe.with_extension("old"));
    let blocked = |e: std::io::Error| Failure::new(format!("Could not replace Modarr in its folder: {e}"));
    fs::write(&new, &file).map_err(blocked)?;
    // Windows lets a running program be renamed, but not overwritten.
    let _ = fs::remove_file(&old);
    fs::rename(exe, &old).map_err(blocked)?;
    if let Err(e) = fs::rename(&new, exe) {
        let _ = fs::rename(&old, exe);
        return Err(blocked(e));
    }
    Ok(())
}

/// Installs the release and starts it. The caller then closes this copy.
pub async fn install_here(http: Client, release: Release) -> Outcome<()> {
    let exe = std::env::current_exe().map_err(|e| Failure::new(format!("Could not find Modarr's own file: {e}")))?;
    install(&http, &release, &exe).await?;
    std::process::Command::new(&exe).arg(WAIT).spawn().map(drop)
        .map_err(|e| Failure::new(format!("Version {} is in place, but did not start: {e} Close Modarr and open it again.", release.version)))
}

/// Removes what the last update left behind.
pub fn tidy() { if let Ok(exe) = std::env::current_exe() { let _ = fs::remove_file(exe.with_extension("old")); } }

#[cfg(test)]
impl Release { pub fn test() -> Self { Self { version: "99.0.0".into(), url: String::new(), sha256: String::new() } } }

#[cfg(test)]
mod tests {
    use super::*;
    /// Acts as an old copy and updates from the real page. Needs the released Modarr.exe beside Cargo.toml.
    #[tokio::test]
    #[ignore = "uses the internet"]
    async fn real_github() {
        let http = crate::auth::client();
        assert_eq!(check_github(http.clone()).await.unwrap(), None);
        let release = check(&http, LATEST, DOWNLOADS, "0.0.1").await.unwrap().unwrap();
        let exe = std::env::temp_dir().join(format!("modarr-real-{}.exe", std::process::id()));
        fs::write(&exe, "old").unwrap();
        install(&http, &release, &exe).await.unwrap();
        assert!(fs::read(&exe).unwrap() == fs::read("Modarr.exe").unwrap());
        for end in ["exe", "old"] { fs::remove_file(exe.with_extension(end)).unwrap(); }
    }
}
