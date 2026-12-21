//! Keeps applications routed into their category channels. The Windows per-app output preference applies to
//! processes that exist when it is set, so a background thread re-applies it as apps start (checked every ~1.5 s).
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct State {
    /// executable name -> cpal id of the playback endpoint (cable) it must play on
    desired: HashMap<String, String>,
    /// pid -> (exe, device) currently applied by us
    applied: HashMap<u32, (String, String)>,
    last_error: Option<String>,
}

pub struct Router { state: Arc<Mutex<State>>, stop: Arc<AtomicBool> }

fn tick(state: &Mutex<State>) {
    let (desired, applied) = { let s = state.lock().unwrap(); (s.desired.clone(), s.applied.clone()) };
    let procs = crate::policy::process_map();
    let alive = |pid: u32| procs.values().any(|v| v.contains(&pid));
    let mut new_applied = applied.clone();
    let mut err = None;
    // release what is no longer wanted
    for (pid, (exe, dev)) in &applied {
        if desired.get(exe) != Some(dev) {
            if alive(*pid) { let _ = crate::policy::set_app_endpoint(*pid, None, true); }
            new_applied.remove(pid);
        } else if !alive(*pid) { new_applied.remove(pid); }
    }
    // route what is wanted
    for (exe, dev) in &desired {
        for pid in procs.get(exe).into_iter().flatten().take(32) {
            if new_applied.get(pid).map(|(_, d)| d) == Some(dev) { continue; }
            match crate::policy::set_app_endpoint(*pid, Some(dev), true) {
                Ok(()) => { new_applied.insert(*pid, (exe.clone(), dev.clone())); }
                Err(e) => err = Some(e.to_string()),
            }
        }
    }
    let mut s = state.lock().unwrap();
    s.applied = new_applied;
    s.last_error = err;
}

impl Router {
    pub fn start() -> Router {
        let state = Arc::new(Mutex::new(State::default()));
        let stop = Arc::new(AtomicBool::new(false));
        let (st, sp) = (state.clone(), stop.clone());
        std::thread::Builder::new().name("miclink-router".into()).spawn(move || {
            while !sp.load(Relaxed) { tick(&st); std::thread::sleep(std::time::Duration::from_millis(1500)); }
        }).ok();
        Router { state, stop }
    }

    /// Replace the wanted routing (exe name -> playback endpoint id). Empty = release everything.
    pub fn set_desired(&self, desired: HashMap<String, String>) { self.state.lock().unwrap().desired = desired; }

    pub fn last_error(&self) -> Option<String> { self.state.lock().unwrap().last_error.clone() }

    /// Number of processes currently routed by us.
    pub fn routed_count(&self) -> usize { self.state.lock().unwrap().applied.len() }

    /// Put every routed app back on the system default output (call on exit so apps do not go silent).
    pub fn release_all(&self) {
        let applied: Vec<u32> = { let mut s = self.state.lock().unwrap(); s.desired.clear(); let v = s.applied.keys().copied().collect(); s.applied.clear(); v };
        for pid in applied { let _ = crate::policy::set_app_endpoint(pid, None, true); }
    }
}

impl Drop for Router { fn drop(&mut self) { self.stop.store(true, Relaxed); } }
