//! Client for the Virtual Cables service pipe (`\.\pipe\VirtualCables`, open to normal users): list, add and remove
//! cables at runtime. Each cable shows up in Windows as a playback device "Speakers (<name>)" and a recording
//! device "Microphone (<name>)". Windows makes every new USB audio device the default, so `add` puts the previous
//! default devices back.
use std::io::{BufRead, BufReader, Write};

/// Adding or removing a cable blanks the Windows chimes and puts the default devices back afterwards. Two at once
/// would save each other's temporary values and "restore" those, losing the user's sounds: strictly one at a time.
static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());

const PIPE: &str = r"\\.\pipe\VirtualCables";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cable { pub id: u32, pub serial: String, pub name: String }

fn call(request: serde_json::Value) -> anyhow::Result<serde_json::Value> {
    let mut tries = 0;
    let mut pipe = loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(PIPE) {
            Ok(f) => break f,
            Err(e) if e.raw_os_error() == Some(231) && tries < 50 => { tries += 1; std::thread::sleep(std::time::Duration::from_millis(20)); }
            Err(e) => anyhow::bail!("the virtual cables service is not running ({e}). Start it from the Services app or reinstall MicLink."),
        }
    };
    pipe.write_all(format!("{request}\n").as_bytes())?;
    let mut line = String::new();
    BufReader::new(&pipe).read_line(&mut line)?;
    let v: serde_json::Value = serde_json::from_str(line.trim())?;
    if let Some(err) = v["error"].as_str() { anyhow::bail!("virtual cables: {err}"); }
    Ok(v)
}

fn parse(v: &serde_json::Value) -> Vec<Cable> {
    v["cables"].as_array().map(|a| a.iter().filter_map(|c| Some(Cable { id: c["id"].as_u64()? as u32, serial: c["serial"].as_str()?.to_string(), name: c["name"].as_str()?.to_string() })).collect()).unwrap_or_default()
}

pub fn list() -> anyhow::Result<Vec<Cable>> { Ok(parse(&call(serde_json::json!({"op": "status"}))?)) }

/// Names allowed by the service: letters, digits, hyphens, underscores, parentheses and single spaces.
pub fn clean_name(s: &str) -> String {
    let mut out = String::new();
    let mut last_space = false;
    for ch in s.chars() {
        let ok = ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '(' | ')');
        if ok { out.push(ch); last_space = false; } else if ch.is_whitespace() && !last_space && !out.is_empty() { out.push(' '); last_space = true; }
    }
    out.trim().to_string()
}

/// Windows names of the two endpoints for a cable.
pub fn playback_name(cable: &str) -> String { format!("Speakers ({cable})") }
pub fn recording_name(cable: &str) -> String { format!("Microphone ({cable})") }

/// Create a cable called `name` and wait until Windows shows both endpoints, keeping the default devices unchanged.
pub fn add(name: &str) -> anyhow::Result<Cable> {
    let name = clean_name(name);
    anyhow::ensure!(!name.is_empty(), "cable name is empty");
    let _one = crate::plugin::lock(&BUSY);
    let _quiet = crate::quiet::silence();
    let before = crate::policy::save_defaults();
    let reply = call(serde_json::json!({"op": "add", "name": name}))?;
    let cable = parse(&reply).into_iter().find(|c| c.name == name).ok_or_else(|| anyhow::anyhow!("the service did not create '{name}'"))?;
    let (play, rec) = (playback_name(&name), recording_name(&name));
    for _ in 0..40 {
        let devs = crate::devices::list().unwrap_or_default();
        if devs.iter().any(|d| d.name == play) && devs.iter().any(|d| d.name == rec) { break; }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    for _ in 0..3 { std::thread::sleep(std::time::Duration::from_millis(700)); let _ = crate::policy::restore_defaults(&before); }
    Ok(cable)
}

pub fn remove(serial: &str) -> anyhow::Result<()> {
    let _one = crate::plugin::lock(&BUSY);
    let _quiet = crate::quiet::silence();
    let before = crate::policy::save_defaults();
    call(serde_json::json!({"op": "remove", "serial": serial}))?;
    let _ = crate::policy::restore_defaults(&before);
    std::thread::sleep(std::time::Duration::from_millis(1500)); // keep the chimes off until Windows has finished
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  Game  chat!! "), "Game chat");
        assert_eq!(clean_name("Music (2)"), "Music (2)");
        assert_eq!(clean_name("***"), "");
    }
}
