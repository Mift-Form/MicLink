//! Audio plugins (VST3 and VST2) behind one interface: an `Effect` for the audio chain plus a `Handle` the UI,
//! the plugin's own window (see `plugin_window`) and state saving use while audio runs.
use crate::dsp::Effect;
use crate::logfile;
use crate::plugin_proc::{self, Audio, Control, FromHost};
use rtrb::Producer;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

pub const MAX_BLOCK: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format { Vst3, Vst2 }
impl Format {
    pub fn tag(self) -> &'static str { match self { Format::Vst3 => "vst3", Format::Vst2 => "vst2" } }
    pub fn from_tag(s: &str) -> Option<Self> { match s { "vst3" => Some(Format::Vst3), "vst2" => Some(Format::Vst2), _ => None } }
}

/// One automatable parameter. `value` is normalized (0..1); `text` is what the plugin itself displays for it.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Param { pub id: u32, pub name: String, pub value: f32, pub text: String, /// 0 = continuous, 1 = on/off, n = n + 1 choices
    pub steps: i32 }

/// What a plugin format has to provide.
pub trait Backend: Send {
    fn name(&self) -> String;
    /// Interleaved stereo, at most `MAX_BLOCK` frames.
    fn process(&mut self, buf: &mut [f32]);
    fn params(&mut self) -> Vec<Param>;
    fn set(&mut self, id: u32, value: f64);
    /// Display text of a parameter that has just been set to `value`.
    fn text(&mut self, id: u32, value: f64) -> String;
    fn save(&mut self) -> Option<Vec<u8>>;
    fn load(&mut self, state: &[u8]) -> anyhow::Result<()>;
}

pub fn lock<T: ?Sized>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// A live plugin, running in its own process (see `plugin_proc`), shared by the audio thread, the UI and its window.
pub struct Plugin {
    pub name: String,
    pub format: Format,
    /// The file it was loaded from.
    pub path: String,
    rate: f32,
    /// Locked by the audio thread while it processes, and briefly to replace a process that died.
    audio: Mutex<Option<Audio>>,
    control: Mutex<Option<Control>>,
    /// Copy of the parameters, so drawing the UI never asks (or waits for) the plugin.
    params: Mutex<Vec<Param>>,
    /// Latest state known, to bring a restarted plugin back where it was.
    state: Mutex<Option<Vec<u8>>>,
    /// Bumped on every change; compared with `saved` to know when the state must be saved again.
    rev: AtomicU64,
    saved: AtomicU64,
    /// While the plugin's window is open, its input audio is copied here so the window's meters move.
    tap: Mutex<Option<Producer<f32>>>,
    crashes: Mutex<Vec<Instant>>,
}
pub type Handle = Arc<Plugin>;

/// Crashes of one plugin within a minute after which it is no longer restarted.
const GIVE_UP_AFTER: usize = 3;

static NOTICES: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// Things the user should know about plugins (crashes) since the last call.
pub fn take_notices() -> Vec<String> { std::mem::take(&mut *lock(&NOTICES)) }
fn notify(text: String) { logfile::line(&text); lock(&NOTICES).push(text); }

impl Plugin {
    pub fn load(format: Format, path: &str, state: Option<&[u8]>, rate: f32) -> anyhow::Result<Handle> {
        let what = format.tag().to_uppercase();
        anyhow::ensure!(Path::new(path).exists(), "cannot load {what} '{path}': file not found");
        let s = plugin_proc::start(format, path, rate, state).map_err(|e| anyhow::anyhow!("cannot load {what} '{path}': {e:#}"))?;
        let h = Arc::new(Plugin {
            name: s.name, format, path: path.to_string(), rate, audio: Mutex::new(Some(s.audio)), control: Mutex::new(Some(s.control)),
            params: Mutex::new(s.params), state: Mutex::new(state.map(<[u8]>::to_vec)), rev: 0.into(), saved: 0.into(), tap: Mutex::new(None), crashes: Mutex::new(vec![]),
        });
        listen(Arc::downgrade(&h), s.events);
        Ok(h)
    }

    pub fn params(&self) -> Vec<Param> { lock(&self.params).clone() }

    /// Not running: it crashed and is being restarted, or was given up on. Sound passes through.
    pub fn is_down(&self) -> bool { lock(&self.control).is_none() }

    /// Returns at once; the plugin's own wording of the value follows shortly.
    pub fn set_param(&self, id: u32, value: f64) {
        let value = value.clamp(0.0, 1.0);
        if let Some(p) = lock(&self.params).iter_mut().find(|p| p.id == id) { p.value = value as f32; }
        if let Some(c) = lock(&self.control).as_ref() { c.set(id, value); }
        self.rev.fetch_add(1, Relaxed);
    }

    /// `None` if the plugin does not answer within a second.
    pub fn save_state(&self) -> Option<Vec<u8>> {
        let answer = lock(&self.control).as_mut()?.save();
        let s = answer.recv_timeout(Duration::from_secs(1)).ok()??;
        *lock(&self.state) = Some(s.clone());
        Some(s)
    }

    pub fn load_state(&self, state: &[u8]) -> anyhow::Result<()> {
        *lock(&self.state) = Some(state.to_vec());
        lock(&self.control).as_ref().ok_or_else(|| anyhow::anyhow!("{} is not running", self.name))?.restore(state);
        self.rev.fetch_add(1, Relaxed);
        Ok(())
    }

    /// The state, only if something changed since the last call.
    pub fn take_changed_state(&self) -> Option<Vec<u8>> {
        let rev = self.rev.load(Relaxed);
        if rev == self.saved.load(Relaxed) { return None; }
        let s = self.save_state()?;
        self.saved.store(rev, Relaxed);
        Some(s)
    }

    pub fn set_tap(&self, p: Option<Producer<f32>>) { *lock(&self.tap) = p; }
}

/// Follow what the plugin's process reports; when it dies, start another.
fn listen(plugin: Weak<Plugin>, events: plugin_proc::Events) {
    let _ = std::thread::Builder::new().name("plugin-events".into()).spawn(move || {
        while let Some(e) = events.next() {
            let Some(p) = plugin.upgrade() else { return };
            match e {
                FromHost::Text { id, value, text } => {
                    if let Some(x) = lock(&p.params).iter_mut().find(|x| x.id == id) { if x.value == value { x.text = text; } }
                }
                FromHost::Params { params } => *lock(&p.params) = params,
                _ => {}
            }
        }
        // the plugin is still wanted, so its process did not end on our request
        if let Some(p) = plugin.upgrade() { restart(p); }
    });
}

fn restart(p: Handle) {
    *lock(&p.control) = None;
    let old = lock(&p.audio).take();
    if let Some(a) = old { logfile::line(format!("process of {} ended: {}", p.name, a.ending())); }
    let n = { let mut c = lock(&p.crashes); c.retain(|t| t.elapsed() < Duration::from_secs(60)); c.push(Instant::now()); c.len() };
    let name = &p.name;
    if n > GIVE_UP_AFTER {
        notify(format!("{name} keeps crashing and was switched off. Sound passes through without it."));
        return;
    }
    let state = lock(&p.state).clone();
    match plugin_proc::start(p.format, &p.path, p.rate, state.as_deref()) {
        Ok(s) => {
            *lock(&p.params) = s.params;
            *lock(&p.control) = Some(s.control);
            *lock(&p.audio) = Some(s.audio);
            listen(Arc::downgrade(&p), s.events);
            notify(format!("{name} crashed and was restarted."));
        }
        Err(e) => notify(format!("{name} crashed and could not be restarted: {e:#}")),
    }
}

/// Create a plugin on the calling thread.
pub(crate) fn open(format: Format, path: &str, rate: f32) -> anyhow::Result<Box<dyn Backend>> {
    Ok(match format {
        Format::Vst3 => Box::new(crate::vst3::Vst3::open(path, rate)?),
        Format::Vst2 => Box::new(crate::vst2::Vst2::open(path, rate)?),
    })
}

pub struct PluginFx(pub Handle);

impl Effect for PluginFx {
    fn prepare(&mut self, _: f32) {}

    fn process(&mut self, buf: &mut [f32]) {
        if buf.is_empty() || buf.len() > MAX_BLOCK * 2 { return; }
        if let Ok(mut t) = self.0.tap.try_lock() {
            if let Some(p) = t.as_mut() { if let Ok(chunk) = p.write_chunk_uninit(buf.len()) { chunk.fill_from_iter(buf.iter().copied()); } }
        }
        // only contended while a dead process is being replaced: pass the sound through
        if let Ok(mut a) = self.0.audio.try_lock() { if let Some(a) = a.as_mut() { a.process(buf, self.0.rate); } }
    }

    fn plugin(&self) -> Option<Handle> { Some(self.0.clone()) }
}

// ---------------------------------------------------------------- finding installed plugins

#[derive(Clone, Debug)]
pub struct PluginEntry { pub name: String, pub path: PathBuf, pub format: Format }

#[derive(Clone, Debug, Default)]
pub struct Scan { pub plugins: Vec<PluginEntry>, /// 32-bit VST2 files found (a 64-bit program cannot load them)
    pub skipped_32bit: usize }

fn walk(dir: &Path, depth: u32, visit: &mut dyn FnMut(&Path) -> bool) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if !visit(&p) && depth < 5 && e.file_type().is_ok_and(|t| t.is_dir()) { walk(&p, depth + 1, visit); }
    }
}

fn has_ext(p: &Path, ext: &str) -> bool { p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext)) }
fn stem(p: &Path) -> String { p.file_stem().unwrap_or_default().to_string_lossy().into_owned() }

/// Folders VST2 plugins are usually installed in (VST2 never had a single official one).
pub fn vst2_dirs() -> Vec<PathBuf> {
    use winreg::{enums::*, RegKey};
    let mut v: Vec<PathBuf> = vec![];
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        if let Ok(p) = RegKey::predef(root).open_subkey(r"SOFTWARE\VST").and_then(|k| k.get_value::<String, _>("VSTPluginsPath")) { v.push(PathBuf::from(p)); }
    }
    for p in [r"C:\Program Files\VSTPlugins", r"C:\Program Files\Steinberg\VSTPlugins", r"C:\Program Files\Common Files\VST2", r"C:\Program Files\Common Files\Steinberg\VST2"] { v.push(PathBuf::from(p)); }
    v
}

/// Find installed plugins. Nothing is loaded or executed: VST2 files are recognised from their export table.
pub fn scan(extra_vst2_dirs: &[PathBuf]) -> Scan {
    let mut out = Scan::default();
    let mut roots = vec![PathBuf::from(r"C:\Program Files\Common Files\VST3")];
    if let Some(l) = std::env::var_os("LOCALAPPDATA") { roots.push(PathBuf::from(l).join(r"Programs\Common\VST3")); }
    for r in roots {
        walk(&r, 0, &mut |p| {
            let hit = has_ext(p, "vst3");
            if hit { out.plugins.push(PluginEntry { name: stem(p), path: p.to_path_buf(), format: Format::Vst3 }); }
            hit
        });
    }
    let mut seen = HashSet::new();
    for r in vst2_dirs().iter().chain(extra_vst2_dirs) {
        walk(r, 0, &mut |p| {
            if !has_ext(p, "dll") { return false; }
            if !seen.insert(p.to_string_lossy().to_lowercase()) { return true; }
            match crate::vst2::probe_file(p) {
                Some(true) => out.plugins.push(PluginEntry { name: stem(p), path: p.to_path_buf(), format: Format::Vst2 }),
                Some(false) => out.skipped_32bit += 1,
                None => {}
            }
            true
        });
    }
    out.plugins.sort_by_key(|p| p.name.to_lowercase());
    out
}
