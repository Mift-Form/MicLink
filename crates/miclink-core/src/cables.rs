//! Client for the Virtual Cables service pipe (`\.\pipe\VirtualCables`, open to normal users): list, add and remove
//! cables at runtime. Each cable shows up in Windows as a playback and a recording device, which MicLink names after
//! the channel or output they carry: "<channel> (MicLink)". Windows makes every new USB audio device the default, so
//! `add` puts the previous default devices back.
use crate::config::CableRef;
use crate::policy::{self, Endpoint};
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

/// The devices (playback, recording) of the cable the service calls number `id`: its USB product id is 0xCB00 + id.
fn ends(id: u32, among: &[Endpoint]) -> (Option<&Endpoint>, Option<&Endpoint>) {
    let hw = format!("VID_FFFF&PID_{:04X}&", 0xCB00 + id);
    let of = |render: bool| among.iter().find(|e| e.render == render && e.hardware.to_uppercase().contains(&hw));
    (of(true), of(false))
}

/// Fill in which Windows devices belong to these cables. Nothing to do for those whose devices are still there.
pub fn locate(cables: &mut [&mut CableRef]) {
    let active = policy::endpoints();
    let there = |id: &Option<String>| id.as_ref().is_some_and(|id| active.iter().any(|e| e.id.eq_ignore_ascii_case(id)));
    let mut known = None;
    for c in cables.iter_mut().filter(|c| !there(&c.play) || !there(&c.rec)) {
        let known = known.get_or_insert_with(|| list().unwrap_or_default());
        let Some(k) = known.iter().find(|k| k.serial == c.serial) else { continue };
        let (play, rec) = ends(k.id, &active);
        if let Some(e) = play { c.play = Some(e.id.clone()); }
        if let Some(e) = rec { c.rec = Some(e.id.clone()); }
    }
}

/// Show both devices of a cable in Windows as "<label> (MicLink)". `false` = they were called that already.
pub fn set_label(device_id: &str, label: &str) -> anyhow::Result<bool> { policy::rename_endpoint(device_id, label, "MicLink") }

/// Create a cable called `name` and wait until Windows shows both endpoints, keeping the default devices unchanged.
pub fn add(name: &str) -> anyhow::Result<CableRef> {
    let name = clean_name(name);
    anyhow::ensure!(!name.is_empty(), "cable name is empty");
    let _one = crate::plugin::lock(&BUSY);
    let _quiet = crate::quiet::silence();
    let before = policy::save_defaults();
    let reply = call(serde_json::json!({"op": "add", "name": name}), SLOW);
    // after a time-out the cable may have been created all the same
    let found = match &reply { Ok(r) => parse(r), Err(_) => list().unwrap_or_default() }.into_iter().find(|c| c.name == name);
    let cable = match (found, reply) { (Some(c), _) => c, (None, Err(e)) => return Err(e), (None, Ok(_)) => anyhow::bail!("the service did not create '{name}'") };
    let mut made = CableRef { serial: cable.serial, name: cable.name, play: None, rec: None };
    for _ in 0..80 {
        // a removed cable that had this number may still be going away: the new one has its own name
        let active: Vec<Endpoint> = policy::endpoints().into_iter().filter(|e| e.device == name).collect();
        let (play, rec) = ends(cable.id, &active);
        (made.play, made.rec) = (play.map(|e| e.id.clone()), rec.map(|e| e.id.clone()));
        if made.play.is_some() && made.rec.is_some() { break; }
        std::thread::sleep(Duration::from_millis(250));
    }
    for _ in 0..3 { std::thread::sleep(Duration::from_millis(700)); let _ = policy::restore_defaults(&before); }
    Ok(made)
}

pub fn remove(serial: &str) -> anyhow::Result<()> {
    let _one = crate::plugin::lock(&BUSY);
    let _quiet = crate::quiet::silence();
    let before = policy::save_defaults();
    call(serde_json::json!({"op": "remove", "serial": serial}), SLOW)?;
    let _ = policy::restore_defaults(&before);
    std::thread::sleep(Duration::from_millis(1500)); // keep the chimes off until Windows has finished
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
    fn a_cable_finds_its_own_devices() {
        let e = |id: &str, render, pid: &str| Endpoint { id: id.into(), render, description: "x".into(), device: "MicLink".into(), hardware: format!(r"{{1}}.USB\VID_FFFF&PID_{pid}&MI_00\3&1&0&0000") };
        let all = [e("p1", true, "CB01"), e("r1", false, "cb01"), e("p17", true, "CB11"), e("r17", false, "CB11")];
        let ids = |n| { let (p, r) = ends(n, &all); (p.map(|e| e.id.as_str()), r.map(|e| e.id.as_str())) };
        assert_eq!(ids(1), (Some("p1"), Some("r1")));
        assert_eq!(ids(17), (Some("p17"), Some("r17")));
        assert_eq!(ids(2), (None, None));
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  Game  chat!! "), "Game chat");
        assert_eq!(clean_name("Music (2)"), "Music (2)");
        assert_eq!(clean_name("***"), "");
    }
}
