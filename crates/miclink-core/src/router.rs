//! Keeps applications routed into their category channels: their output in Windows' volume mixer is set to the
//! category's cable. The preference applies to processes that exist when it is set, and other programs (another
//! mixer such as Wave Link, or the user) can change it again, so a background thread checks every ~1.5 s.
use crate::logfile;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone)]
struct Applied {
    exe: String,
    device: String,
    /// Windows reports the choice back for this process, so a later change can be noticed.
    checkable: bool,
}

#[derive(Default)]
struct State {
    /// executable name -> cpal id of the playback endpoint (cable) it must play on
    desired: HashMap<String, String>,
    /// pid -> what is currently applied by us
    applied: HashMap<u32, Applied>,
    /// executable -> recent times it was moved away from its cable
    moved: HashMap<String, Vec<Instant>>,
    warned: HashMap<String, Instant>,
    /// pid -> when Windows last refused it (helper processes of browsers have no sound of their own)
    refused: HashMap<u32, Instant>,
    errors: Vec<String>,
    notices: Vec<String>,
}

pub struct Router { state: Arc<Mutex<State>>, stop: Arc<AtomicBool> }

/// Times within a minute an app must be moved away before the user is told that something else is fighting for it.
const FIGHT: usize = 3;

fn on_device(pid: u32, device: &str) -> Option<bool> {
    crate::policy::get_app_endpoint(pid, true).ok().map(|now| now.is_some_and(|n| n.eq_ignore_ascii_case(device)))
}

fn tick(state: &Mutex<State>) {
    let (desired, applied, mut refused) = { let s = state.lock().unwrap(); (s.desired.clone(), s.applied.clone(), s.refused.clone()) };
    let procs = crate::policy::process_map();
    let alive = |pid: u32| procs.values().any(|v| v.contains(&pid));
    let mut new_applied = applied.clone();
    let (mut errors, mut routed, mut taken) = (vec![], HashMap::<&str, usize>::new(), vec![]);
    refused.retain(|pid, at| at.elapsed() < Duration::from_secs(20) && alive(*pid));
    // release what is no longer wanted
    for (pid, a) in &applied {
        if desired.get(&a.exe) != Some(&a.device) {
            if alive(*pid) { let _ = crate::policy::set_app_endpoint(*pid, None, true); }
            new_applied.remove(pid);
        } else if !alive(*pid) { new_applied.remove(pid); }
    }
    // route what is wanted
    for (exe, device) in &desired {
        let mut why = None;
        for &pid in procs.get(exe).into_iter().flatten() {
            if refused.contains_key(&pid) { continue; }
            let had = new_applied.get(&pid).filter(|a| a.device == *device).map(|a| a.checkable);
            if let Some(checkable) = had {
                if !checkable || on_device(pid, device) != Some(false) { continue; }
                if !taken.contains(exe) { taken.push(exe.clone()); }
            }
            match crate::policy::set_app_endpoint(pid, Some(device), true) {
                Ok(()) => {
                    new_applied.insert(pid, Applied { exe: exe.clone(), device: device.clone(), checkable: on_device(pid, device) == Some(true) });
                    if had.is_none() { *routed.entry(exe).or_default() += 1; }
                }
                Err(e) => { refused.insert(pid, Instant::now()); why = Some(e); }
            }
        }
        // some of its processes took it: the others have nothing to do with sound
        if let Some(e) = why { if !new_applied.values().any(|a| a.exe == *exe) { errors.push(format!("cannot route {exe}: {e}")); } }
    }
    for (exe, n) in routed { logfile::line(format!("routed {exe} ({n} processes) to its category's cable")); }
    let mut s = state.lock().unwrap();
    s.applied = new_applied;
    s.refused = refused;
    for exe in taken {
        let times = s.moved.entry(exe.clone()).or_default();
        times.retain(|t| t.elapsed() < Duration::from_secs(60));
        times.push(Instant::now());
        let n = times.len();
        if n == 1 { logfile::line(format!("something else moved {exe} to another output: put back")); }
        if n >= FIGHT && s.warned.get(&exe).is_none_or(|t| t.elapsed() > Duration::from_secs(600)) {
            let text = format!("Another program keeps moving {exe} to a different output (Elgato Wave Link?). Remove the app from that program, or close it.");
            logfile::line(&text);
            s.notices.push(text);
            s.warned.insert(exe, Instant::now());
        }
    }
    errors.sort();
    errors.dedup();
    for e in &errors { if !s.errors.contains(e) { logfile::line(e); } }
    s.errors = errors;
}

impl Router {
    pub fn start() -> Router {
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (st, sp) = (state.clone(), stop.clone());
        std::thread::Builder::new().name("miclink-router".into()).spawn(move || {
            while !sp.load(Relaxed) { tick(&st); std::thread::sleep(Duration::from_millis(1500)); }
        }).ok();
        Router { state, stop }
    }

    /// Replace the wanted routing (exe name -> playback endpoint id). Empty = release everything.
    pub fn set_desired(&self, desired: HashMap<String, String>) { self.state.lock().unwrap().desired = desired; }

    /// Things the user should know since the last call.
    pub fn take_notices(&self) -> Vec<String> { std::mem::take(&mut self.state.lock().unwrap().notices) }

    pub fn last_error(&self) -> Option<String> { self.state.lock().unwrap().errors.first().cloned() }

    /// Number of processes currently routed by us.
    pub fn routed_count(&self) -> usize { self.state.lock().unwrap().applied.len() }

    /// Put every routed app back on the system default output (call on exit so apps do not go silent).
    pub fn release_all(&self) {
        let applied: Vec<u32> = { let mut s = self.state.lock().unwrap(); s.desired.clear(); let v = s.applied.keys().copied().collect(); s.applied.clear(); v };
        for pid in applied { let _ = crate::policy::set_app_endpoint(pid, None, true); }
    }
}

impl Drop for Router { fn drop(&mut self) { self.stop.store(true, Relaxed); } }
