//! Silences Windows' "device connected / disconnected" chimes while a virtual cable is created or removed
//! (each cable looks like a USB audio device being plugged in). The two sound events are blanked in the user's
//! sound scheme and put back afterwards; a backup file lets the next start repair things if we were killed midway.
use std::path::PathBuf;
use winreg::{enums::*, RegKey, RegValue};

const EVENTS: [&str; 2] = ["DeviceConnect", "DeviceDisconnect"];

fn key_path(event: &str) -> String { format!(r"AppEvents\Schemes\Apps\.Default\{event}\.Current") }

fn backup_file() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("MicLink").join("sound_backup.json")
}

/// Restores the sounds when dropped.
pub struct Guard { saved: Vec<(String, RegValue<'static>)> }

/// Blank the chimes until the returned guard is dropped.
pub fn silence() -> Guard {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let mut saved = vec![];
    let mut backup = serde_json::Map::new();
    for ev in EVENTS {
        let Ok(key) = hkcu.open_subkey_with_flags(key_path(ev), KEY_READ | KEY_WRITE) else { continue };
        let Ok(orig) = key.get_raw_value("") else { continue };
        if let Ok(s) = key.get_value::<String, _>("") { if !s.is_empty() { backup.insert(ev.to_string(), serde_json::Value::String(s)); } }
        let empty = RegValue { bytes: vec![0, 0].into(), vtype: REG_SZ };
        if key.set_raw_value("", &empty).is_ok() { saved.push((ev.to_string(), orig)); }
    }
    if !backup.is_empty() {
        let f = backup_file();
        if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); }
        let _ = std::fs::write(&f, serde_json::Value::Object(backup).to_string());
    }
    Guard { saved }
}

impl Drop for Guard {
    fn drop(&mut self) {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        for (ev, orig) in &self.saved {
            if let Ok(key) = hkcu.open_subkey_with_flags(key_path(ev), KEY_WRITE) { let _ = key.set_raw_value("", orig); }
        }
        if !self.saved.is_empty() { let _ = std::fs::remove_file(backup_file()); }
    }
}

/// Call at start-up: if a previous run died while the chimes were blanked, put them back.
pub fn recover() {
    let f = backup_file();
    let Ok(text) = std::fs::read_to_string(&f) else { return };
    if let Ok(serde_json::Value::Object(m)) = serde_json::from_str::<serde_json::Value>(&text) {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        for (ev, v) in m {
            let (Some(path), true) = (v.as_str(), EVENTS.contains(&ev.as_str())) else { continue };
            if let Ok(key) = hkcu.open_subkey_with_flags(key_path(&ev), KEY_READ | KEY_WRITE) {
                if key.get_value::<String, _>("").map(|s| s.is_empty()).unwrap_or(false) {
                    let _ = key.set_raw_value("", &RegValue { bytes: path.encode_utf16().chain(std::iter::once(0)).flat_map(|u| u.to_le_bytes()).collect::<Vec<u8>>().into(), vtype: REG_EXPAND_SZ });
                }
            }
        }
    }
    let _ = std::fs::remove_file(&f);
}
