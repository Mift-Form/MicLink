//! Self-update from public GitHub releases: download the portable zip, verify its SHA-256 (published by GitHub
//! in the release asset metadata), then swap our own executables. Needs no admin rights because MicLink installs
//! into the user's profile. Drivers/cables are not touched by updates.
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

pub const VERSION: &str = match option_env!("MICLINK_VERSION") { Some(v) => v, None => env!("CARGO_PKG_VERSION") };
const REPO: &str = "Mift-Form/MicLink";
/// Files replaced on update (must be present in the portable zip).
const FILES: [&str; 2] = ["miclink-app.exe", "miclink.exe"];

#[derive(Clone, Debug)]
pub struct Release { pub version: String, pub zip_url: String, pub sha256: String }

fn parse_version(v: &str) -> Vec<u64> {
    v.trim_start_matches(['v', 'V']).split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect()
}
pub fn is_newer(candidate: &str, current: &str) -> bool { parse_version(candidate) > parse_version(current) }

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(std::time::Duration::from_secs(120))).build().into()
}

/// Latest published release if it is newer than the running version.
pub fn check() -> anyhow::Result<Option<Release>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let v: serde_json::Value = agent().get(&url).header("User-Agent", "MicLink-updater").header("Accept", "application/vnd.github+json")
        .call()?.body_mut().read_json()?;
    let tag = v["tag_name"].as_str().ok_or_else(|| anyhow::anyhow!("no tag in release"))?;
    if !is_newer(tag, VERSION) { return Ok(None); }
    let asset = v["assets"].as_array().and_then(|a| a.iter().find(|x| x["name"].as_str().is_some_and(|n| n.starts_with("MicLink-portable-") && n.ends_with(".zip"))))
        .ok_or_else(|| anyhow::anyhow!("release {tag} has no portable zip"))?;
    let digest = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).ok_or_else(|| anyhow::anyhow!("release asset has no sha256 digest"))?;
    Ok(Some(Release { version: tag.trim_start_matches('v').to_string(), zip_url: asset["browser_download_url"].as_str().unwrap_or_default().to_string(), sha256: digest.to_lowercase() }))
}

/// Download, verify and extract the new executables into `staging`. Returns the staged file paths.
pub fn stage(rel: &Release, staging: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut bytes = Vec::new();
    agent().get(&rel.zip_url).header("User-Agent", "MicLink-updater").call()?.body_mut().as_reader().read_to_end(&mut bytes)?;
    let got = hex::encode(Sha256::digest(&bytes));
    anyhow::ensure!(got == rel.sha256, "update checksum mismatch (expected {}, got {got})", rel.sha256);
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    std::fs::create_dir_all(staging)?;
    let mut out = vec![];
    for name in FILES {
        let mut f = zip.by_name(name).map_err(|_| anyhow::anyhow!("update zip is missing {name}"))?;
        let mut data = Vec::new();
        f.read_to_end(&mut data)?;
        let p = staging.join(name);
        std::fs::write(&p, data)?;
        out.push(p);
    }
    Ok(out)
}

/// Swap staged files in next to the running exe (a running exe can be renamed, not overwritten).
pub fn apply(staged: &[PathBuf]) -> anyhow::Result<()> {
    let dir = std::env::current_exe()?.parent().ok_or_else(|| anyhow::anyhow!("no exe dir"))?.to_path_buf();
    for s in staged {
        let name = s.file_name().unwrap();
        let cur = dir.join(name);
        let old = dir.join(format!("{}.old", name.to_string_lossy()));
        let _ = std::fs::remove_file(&old);
        if cur.exists() { std::fs::rename(&cur, &old)?; }
        if let Err(e) = std::fs::copy(s, &cur) {
            let _ = std::fs::rename(&old, &cur); // roll back
            return Err(e.into());
        }
    }
    Ok(())
}

/// Remove `.old` leftovers from a previous update.
pub fn cleanup() {
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
        for n in FILES { let _ = std::fs::remove_file(dir.join(format!("{n}.old"))); }
    }
}

/// check + stage + apply. Returns the new version if an update was installed (caller should restart).
pub fn update_now() -> anyhow::Result<Option<String>> {
    let Some(rel) = check()? else { return Ok(None) };
    let staging = std::env::temp_dir().join(format!("miclink-update-{}", rel.version));
    let staged = stage(&rel, &staging)?;
    apply(&staged)?;
    let _ = std::fs::remove_dir_all(&staging);
    Ok(Some(rel.version))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_compare() {
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
    }
}
