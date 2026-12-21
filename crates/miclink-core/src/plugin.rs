//! Audio plugins (VST3 and VST2) behind one interface: an `Effect` for the audio chain plus a `Handle` the UI,
//! the plugin's own window (see `plugin_window`) and state saving use while audio runs.
use crate::dsp::Effect;
use rtrb::Producer;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub const MAX_BLOCK: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format { Vst3, Vst2 }
impl Format {
    pub fn tag(self) -> &'static str { match self { Format::Vst3 => "vst3", Format::Vst2 => "vst2" } }
    pub fn from_tag(s: &str) -> Option<Self> { match s { "vst3" => Some(Format::Vst3), "vst2" => Some(Format::Vst2), _ => None } }
}

/// One automatable parameter. `value` is normalized (0..1); `text` is what the plugin itself displays for it.
#[derive(Clone, Debug, Default)]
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

/// A live plugin instance shared by the audio thread, the UI and its window.
pub struct Plugin {
    pub name: String,
    pub format: Format,
    /// The file it was loaded from.
    pub path: String,
    inner: Mutex<Box<dyn Backend>>,
    /// Copy of the parameters, so drawing the UI never touches (or delays) the running plugin.
    params: Mutex<Vec<Param>>,
    /// Bumped on every change; compared with `saved` to know when the state must be saved again.
    rev: AtomicU64,
    saved: AtomicU64,
    /// While the plugin's window is open, its input audio is copied here so the window's meters move.
    tap: Mutex<Option<Producer<f32>>>,
}
pub type Handle = Arc<Plugin>;

impl Plugin {
    pub fn load(format: Format, path: &str, state: Option<&[u8]>, rate: f32) -> anyhow::Result<Handle> {
        // A short-lived thread: plugins must not be created on the UI thread, which owns the app's OpenGL context
        // and OLE state. No message pump here either: some plugins crash when their hidden windows are pumped.
        let (p, s) = (path.to_string(), state.map(|x| x.to_vec()));
        std::thread::Builder::new().name("plugin-load".into())
            .spawn(move || Self::load_here(format, &p, s.as_deref(), rate))?
            .join().map_err(|_| anyhow::anyhow!("the plugin failed while loading"))?
    }

    fn load_here(format: Format, path: &str, state: Option<&[u8]>, rate: f32) -> anyhow::Result<Handle> {
        let mut b = open(format, path, rate)?;
        if let Some(s) = state { if let Err(e) = b.load(s) { eprintln!("[miclink] plugin state restore failed: {e}"); } }
        let params = b.params();
        Ok(Arc::new(Plugin { name: b.name(), format, path: path.to_string(), inner: Mutex::new(b), params: Mutex::new(params), rev: 0.into(), saved: 0.into(), tap: Mutex::new(None) }))
    }

    pub fn params(&self) -> Vec<Param> { lock(&self.params).clone() }

    pub fn set_param(&self, id: u32, value: f64) {
        let value = value.clamp(0.0, 1.0);
        let text = { let mut b = lock(&self.inner); b.set(id, value); b.text(id, value) };
        if let Some(p) = lock(&self.params).iter_mut().find(|p| p.id == id) { p.value = value as f32; p.text = text; }
        self.rev.fetch_add(1, Relaxed);
    }

    pub fn save_state(&self) -> Option<Vec<u8>> { lock(&self.inner).save() }

    pub fn load_state(&self, state: &[u8]) -> anyhow::Result<()> {
        let params = { let mut b = lock(&self.inner); b.load(state)?; b.params() };
        *lock(&self.params) = params;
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
        // The UI holds the plugin for microseconds at a time (setting a parameter). Waiting that long is inaudible;
        // skipping the block, i.e. a burst of unprocessed sound, is not. Give up after 1.5 ms so audio never stalls.
        let mut t0 = None;
        let mut b = loop {
            if let Ok(g) = self.0.inner.try_lock() { break g; }
            if t0.get_or_insert_with(Instant::now).elapsed() > Duration::from_micros(1500) { return; }
            std::hint::spin_loop();
        };
        b.process(buf);
    }

    fn plugin(&self) -> Option<Handle> { Some(self.0.clone()) }
}

// ---------------------------------------------------------------- plugins that are not safe to load (yet)

static BLOCKED: Mutex<Option<HashSet<String>>> = Mutex::new(None);
/// A blocked plugin is never loaded into this process (it is being checked in a helper process, or crashed there).
pub fn set_blocked(path: &str, on: bool) {
    let mut b = lock(&BLOCKED);
    let set = b.get_or_insert_with(HashSet::new);
    if on { set.insert(path.to_lowercase()); } else { set.remove(&path.to_lowercase()); }
}
pub fn is_blocked(path: &str) -> bool { lock(&BLOCKED).as_ref().is_some_and(|s| s.contains(&path.to_lowercase())) }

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
