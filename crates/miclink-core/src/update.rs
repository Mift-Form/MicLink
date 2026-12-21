//! Self-update from public GitHub releases: download the portable zip, check that it was signed with MicLink's
//! release key, then swap our own executables. Needs no admin rights because MicLink installs into the user's
//! profile. Drivers/cables are not touched by updates.
//!
//! The signature covers the version and the file, so neither a file published by someone without the key nor an old
//! signed build presented as a new one is installed.
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

pub const VERSION: &str = match option_env!("MICLINK_VERSION") { Some(v) => v, None => env!("CARGO_PKG_VERSION") };
const REPO: &str = "Mift-Form/MicLink";
/// Public half of the release key (the private half is a secret of the repository's release workflow).
const PUBLIC_KEY: &str = "811e077bbbb395eff65d3cb3bf5951bc6a635e7d6a8ed38b5a79fa9b0d1d7c4c";
/// Files replaced on update (must be present in the portable zip).
const FILES: [&str; 2] = ["miclink-app.exe", "miclink.exe"];

#[derive(Clone, Debug)]
pub struct Release { pub version: String, pub zip_url: String, pub sig_url: String }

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
    let asset = |end: &str| v["assets"].as_array().and_then(|a| a.iter().find(|x| x["name"].as_str().is_some_and(|n| n.starts_with("MicLink-portable-") && n.ends_with(end))))
        .and_then(|x| x["browser_download_url"].as_str()).map(str::to_string);
    let zip_url = asset(".zip").ok_or_else(|| anyhow::anyhow!("release {tag} has no portable zip"))?;
    let sig_url = asset(".zip.sig").ok_or_else(|| anyhow::anyhow!("release {tag} is not signed: not installed"))?;
    Ok(Some(Release { version: tag.trim_start_matches('v').to_string(), zip_url, sig_url }))
}

fn signed_message(version: &str, bytes: &[u8]) -> Vec<u8> { format!("MicLink {version} {}", hex::encode(Sha256::digest(bytes))).into_bytes() }

fn key_bytes<const N: usize>(text: &str) -> anyhow::Result<[u8; N]> {
    hex::decode(text.trim()).ok().and_then(|b| b.try_into().ok()).ok_or_else(|| anyhow::anyhow!("not a {N} byte hexadecimal value"))
}

pub fn public_key_of(secret: &str) -> anyhow::Result<String> { Ok(hex::encode(SigningKey::from_bytes(&key_bytes(secret)?).verifying_key().to_bytes())) }

pub fn sign(secret: &str, version: &str, bytes: &[u8]) -> anyhow::Result<String> {
    Ok(hex::encode(SigningKey::from_bytes(&key_bytes(secret)?).sign(&signed_message(version, bytes)).to_bytes()))
}

fn verify_with(public: &str, version: &str, bytes: &[u8], signature: &str) -> anyhow::Result<()> {
    let key = VerifyingKey::from_bytes(&key_bytes(public)?)?;
    key.verify_strict(&signed_message(version, bytes), &Signature::from_bytes(&key_bytes(signature)?))
        .map_err(|_| anyhow::anyhow!("the update's signature does not match: not installed"))
}

/// Is `bytes` the download of `version`, signed with the release key?
pub fn verify(version: &str, bytes: &[u8], signature: &str) -> anyhow::Result<()> { verify_with(PUBLIC_KEY, version, bytes, signature) }

/// Download, verify and extract the new executables into `staging`. Returns the staged file paths.
pub fn stage(rel: &Release, staging: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let get = |url: &str| -> anyhow::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        agent().get(url).header("User-Agent", "MicLink-updater").call()?.body_mut().as_reader().read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    let bytes = get(&rel.zip_url)?;
    verify(&rel.version, &bytes, &String::from_utf8(get(&rel.sig_url)?)?)?;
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
    fn only_the_right_key_version_and_file_pass() {
        let (mine, other) = ("11".repeat(32), "22".repeat(32));
        let public = public_key_of(&mine).unwrap();
        let sig = sign(&mine, "1.2.3", b"the zip").unwrap();
        assert!(verify_with(&public, "1.2.3", b"the zip", &sig).is_ok());
        assert!(verify_with(&public, "1.2.4", b"the zip", &sig).is_err(), "old build presented as newer");
        assert!(verify_with(&public, "1.2.3", b"another zip", &sig).is_err());
        assert!(verify_with(&public, "1.2.3", b"the zip", &sign(&other, "1.2.3", b"the zip").unwrap()).is_err());
        assert!(verify_with(&public, "1.2.3", b"the zip", "nonsense").is_err());
        assert!(key_bytes::<32>(PUBLIC_KEY).is_ok());
    }

    #[test]
    fn version_compare() {
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(!is_newer("0.2.0", "0.2.0"));
        assert!(!is_newer("0.1.9", "0.2.0"));
    }
}
