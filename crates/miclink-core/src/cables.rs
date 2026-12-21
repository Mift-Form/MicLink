//! Client for the Virtual Cables service pipe (`\.\pipe\VirtualCables`, open to normal users): list, add and remove
//! cables at runtime. Each cable shows up in Windows as a playback device "Speakers (<name>)" and a recording
//! device "Microphone (<name>)". Windows makes every new USB audio device the default, so `add` puts the previous
//! default devices back.
use std::io::{BufRead, BufReader, Write};
use std::time::Duration;

/// Adding or removing a cable blanks the Windows chimes and puts the default devices back afterwards. Two at once
/// would save each other's temporary values and "restore" those, losing the user's sounds: strictly one at a time.
static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());

const PIPE: &str = r"\\.\pipe\VirtualCables";
/// Listing takes a tenth of a second; creating or removing a cable a few seconds.
const QUICK: Duration = Duration::from_secs(5);
const SLOW: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cable { pub id: u32, pub serial: String, pub name: String }

/// Ask the service, giving up after `limit`: a hung service must not leave MicLink waiting (and holding `BUSY`).
fn call(request: serde_json::Value, limit: Duration) -> anyhow::Result<serde_json::Value> {
    within(limit, move || exchange(&request))
}

/// Run `f` on its own thread and stop waiting for it after `limit` (the thread is left behind).
fn within<T: Send + 'static>(limit: Duration, f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> anyhow::Result<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("cable-service".into()).spawn(move || { let _ = tx.send(f()); })?;
    rx.recv_timeout(limit).map_err(|_| anyhow::anyhow!("the virtual cables service is not answering. Restart it from the Services app."))?
}

fn exchange(request: &serde_json::Value) -> anyhow::Result<serde_json::Value> {
    let mut tries = 0;
    let mut pipe = loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(PIPE) {
            Ok(f) => break f,
            Err(e) if e.raw_os_error() == Some(231) && tries < 50 => { tries += 1; std::thread::sleep(Duration::from_millis(20)); }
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

pub fn list() -> anyhow::Result<Vec<Cable>> { Ok(parse(&call(serde_json::json!({"op": "status"}), QUICK)?)) }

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
    let reply = call(serde_json::json!({"op": "add", "name": name}), SLOW);
    // after a time-out the cable may have been created all the same
    let found = match &reply { Ok(r) => parse(r), Err(_) => list().unwrap_or_default() }.into_iter().find(|c| c.name == name);
    let cable = match (found, reply) { (Some(c), _) => c, (None, Err(e)) => return Err(e), (None, Ok(_)) => anyhow::bail!("the service did not create '{name}'") };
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
    call(serde_json::json!({"op": "remove", "serial": serial}), SLOW)?;
    let _ = crate::policy::restore_defaults(&before);
    std::thread::sleep(std::time::Duration::from_millis(1500)); // keep the chimes off until Windows has finished
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_silent_service_is_given_up_on() {
        let t0 = std::time::Instant::now();
        let r = within(Duration::from_millis(100), || { std::thread::sleep(Duration::from_secs(5)); Ok(()) });
        assert!(r.unwrap_err().to_string().contains("not answering") && t0.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  Game  chat!! "), "Game chat");
        assert_eq!(clean_name("Music (2)"), "Music (2)");
        assert_eq!(clean_name("***"), "");
    }
}
