//! Getting a newer Modarr from GitHub and changing places with it. GitHub is not trusted to say what
//! is genuine: each release is signed with a key that is kept somewhere else.
use crate::auth::answer;
use crate::model::{Failure, Outcome};
use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::Client;
use ring::signature::{ED25519, UnparsedPublicKey};
use sha2::{Digest, Sha256};
use std::{fs, path::{Path, PathBuf}, time::Duration};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The newest stable release. GitHub leaves pre-releases out of it.
pub const LATEST: &str = "https://api.github.com/repos/massrider/modarr/releases/latest";
/// Every release, nightlies included, newest first.
pub const ALL: &str = "https://api.github.com/repos/massrider/modarr/releases?per_page=30";

/// Which releases to take. Stable ones bundle changes and move the middle number (0.9.0); nightlies are
/// GitHub pre-releases that carry one small change each and move the last number (0.8.1, 0.8.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel { Stable, Nightly }
impl Channel {
    pub const ALL: [Self; 2] = [Self::Stable, Self::Nightly];
    pub fn name(self) -> &'static str { match self { Self::Stable => "Stable", Self::Nightly => "Nightly" } }
}
const DOWNLOADS: &str = "https://github.com/massrider/modarr/releases/download/";
/// The public half of the key that signs releases. Whoever has the other half decides what Modarr
/// installs. Changing this means that copies already out there refuse every later update.
pub const KEY: &str = "zbnrKo1yUHgEh6N5nBOR2g2ZpDT0j4QkFqaN+unY3FU=";
/// Far larger than Modarr (7 MB) or its signature (under 100 bytes). Whatever GitHub sends is held in memory.
const LARGEST_EXE: usize = 64 << 20;
const LARGEST_SIGNATURE: usize = 4 << 10;
/// Tells the new copy to wait for the old one to close.
pub const WAIT: &str = "--updated";

#[derive(Debug, Clone, PartialEq)]
pub struct Release { pub version: String, url: String, signature: String }

fn number(version: &str) -> Option<[u32; 3]> {
    let parts: Vec<u32> = version.trim_start_matches('v').split('.').map(|n| n.parse().ok()).collect::<Option<_>>()?;
    parts.try_into().ok()
}

/// The newest stable release, or None when `own` is not older.
pub async fn check(http: &Client, latest: &str, downloads: &str, own: &str) -> Outcome<Option<Release>> {
    read(&ask(http, latest).await?, downloads, own)
}

/// The highest version of all releases, nightlies included, or None when `own` is not older.
pub async fn check_nightly(http: &Client, all: &str, downloads: &str, own: &str) -> Outcome<Option<Release>> {
    let json = ask(http, all).await?;
    let list = json.as_array().ok_or_else(|| Failure::new("GitHub's list of versions made no sense."))?;
    let tag = |r: &serde_json::Value| r["tag_name"].as_str().and_then(number);
    let Some(newest) = list.iter().filter(|r| r["draft"] != true && tag(r).is_some()).max_by_key(|r| tag(r)) else { return Ok(None) };
    read(newest, downloads, own)
}

async fn ask(http: &Client, url: &str) -> Outcome<serde_json::Value> {
    let (status, json) = answer(http.get(url).header("User-Agent", "Modarr"), "GitHub").await?;
    if status != 200 { return Err(Failure::new(format!("GitHub could not say what the newest version is ({status})."))); }
    Ok(json)
}

fn read(json: &serde_json::Value, downloads: &str, own: &str) -> Outcome<Option<Release>> {
    let odd = || Failure::new("GitHub's answer about the newest version made no sense.");
    let version = json["tag_name"].as_str().ok_or_else(odd)?.trim_start_matches('v').to_owned();
    if number(&version).ok_or_else(odd)? <= number(own).expect("our own version has three numbers") { return Ok(None); }
    let link = |name: &str| json["assets"].as_array().into_iter().flatten().find(|a| a["name"] == name)
        .and_then(|a| a["browser_download_url"].as_str()).filter(|u| u.starts_with(downloads)).map(str::to_owned);
    let signature = link("Modarr.exe.sig").ok_or_else(|| Failure::new(format!("Version {version} on GitHub is not signed, so Modarr will not install it.")))?;
    Ok(Some(Release { url: link("Modarr.exe").ok_or_else(odd)?, version, signature }))
}

/// Whether the holder of the key made exactly this file, as exactly this version. The version is part
/// of it so that an old release, holes and all, cannot be passed off as a new one.
pub fn is_genuine(key: &str, version: &str, file: &[u8], signature: &str) -> bool {
    let sha256: String = Sha256::digest(file).iter().map(|b| format!("{b:02x}")).collect();
    let (Ok(key), Ok(signature)) = (STANDARD.decode(key), STANDARD.decode(signature.trim())) else { return false };
    UnparsedPublicKey::new(&ED25519, key).verify(format!("Modarr {version} {sha256}").as_bytes(), &signature).is_ok()
}
pub async fn check_github(http: Client, channel: Channel) -> Outcome<Option<Release>> {
    match channel { Channel::Stable => check(&http, LATEST, DOWNLOADS, VERSION).await, Channel::Nightly => check_nightly(&http, ALL, DOWNLOADS, VERSION).await }
}

/// Downloads the release and puts it where `exe` is. The old file stays beside it until the next start.
pub async fn install(http: &Client, release: &Release, exe: &Path, key: &str) -> Outcome<()> {
    let lost = |e: reqwest::Error| Failure::new(format!("The download failed: {}", e.without_url()));
    let get = async |url: &str, most: usize| {
        let request = http.get(url).header("User-Agent", "Modarr").timeout(Duration::from_secs(600));
        let mut response = request.send().await.and_then(reqwest::Response::error_for_status).map_err(lost)?;
        let mut body = Vec::new();
        while let Some(part) = response.chunk().await.map_err(lost)? {
            if body.len() + part.len() > most { return Err(Failure::new("The download is too big to be Modarr, so it was thrown away.")); }
            body.extend_from_slice(&part);
        }
        Ok(body)
    };
    let (signature, file) = (get(&release.signature, LARGEST_SIGNATURE).await?, get(&release.url, LARGEST_EXE).await?);
    if !is_genuine(key, &release.version, &file, &String::from_utf8_lossy(&signature)) {
        return Err(Failure::new("The download is damaged or did not come from Modarr's maker, so it was thrown away."));
    }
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

/// Installs the release without starting it: it runs from the next start on. Returns where it is.
pub async fn install_quietly(http: Client, release: Release) -> Outcome<PathBuf> {
    let exe = std::env::current_exe().map_err(|e| Failure::new(format!("Could not find Modarr's own file: {e}")))?;
    install(&http, &release, &exe, KEY).await?;
    Ok(exe)
}

/// Starts the copy that was put in place. The caller then closes this one.
pub fn start(exe: &Path, version: &str) -> Outcome<()> {
    std::process::Command::new(exe).arg(WAIT).spawn().map(drop)
        .map_err(|e| Failure::new(format!("Version {version} is in place, but did not start: {e} Close Modarr and open it again.")))
}

/// Removes what the last update left behind. Called once this copy is the only one, so no update is under way.
pub fn tidy() { if let Ok(exe) = std::env::current_exe() { tidy_at(&exe); } }
/// The old copy, and a download that was cut off halfway.
pub fn tidy_at(exe: &Path) { for end in ["old", "new"] { let _ = fs::remove_file(exe.with_extension(end)); } }

#[cfg(test)]
impl Release { pub fn test() -> Self { Self { version: "99.0.0".into(), url: String::new(), signature: String::new() } } }

#[cfg(test)]
mod tests {
    use super::*;
    /// Asks this very code whether the release about to go out would be accepted. release.sh runs it.
    #[test]
    #[ignore = "needs a signed Modarr.exe beside Cargo.toml"]
    fn signed_release() {
        let (file, signature) = (fs::read("Modarr.exe").unwrap(), fs::read_to_string("Modarr.exe.sig").unwrap());
        assert!(is_genuine(KEY, VERSION, &file, &signature));
        assert!(!is_genuine(KEY, "99.0.0", &file, &signature));
    }
    /// Acts as an old copy and updates from the real page. Needs the released Modarr.exe beside Cargo.toml.
    #[tokio::test]
    #[ignore = "uses the internet"]
    async fn real_github() {
        let http = crate::auth::client();
        assert_eq!(check_github(http.clone(), Channel::Stable).await.unwrap(), None);
        // Nightly sees the stable ones too, and the highest of all is never below this one.
        assert!(check_nightly(&http, ALL, DOWNLOADS, "0.0.1").await.unwrap().is_some_and(|r| number(&r.version) >= number(VERSION)));
        let release = check(&http, LATEST, DOWNLOADS, "0.0.1").await.unwrap().unwrap();
        let exe = std::env::temp_dir().join(format!("modarr-real-{}.exe", std::process::id()));
        fs::write(&exe, "old").unwrap();
        install(&http, &release, &exe, KEY).await.unwrap();
        assert!(fs::read(&exe).unwrap() == fs::read("Modarr.exe").unwrap());
        for end in ["exe", "old"] { fs::remove_file(exe.with_extension(end)).unwrap(); }
    }
}
