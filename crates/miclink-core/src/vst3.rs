//! VST3 hosting (via `vst3-host`): plugin = an `Effect` in any strip's chain.
use crate::dsp::Effect;
use base64::Engine as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use vst3_host::prelude::*;

const MAX_BLOCK: usize = 1024;

pub struct Vst3Fx {
    plugin: Arc<Mutex<Plugin>>,
    bufs: AudioBuffers,
    _host: Vst3Host,
}

// SAFETY: the plugin is only ever touched through the Mutex; `_host` is just kept alive.
unsafe impl Send for Vst3Fx {}

impl Vst3Fx {
    /// Load on a dedicated thread: plugins must not be created on the UI thread, which owns the app's OpenGL
    /// context and COM/OLE state that plugin code can trip over (this crashed the whole app).
    pub fn load(path: &str, state_b64: Option<&str>, sample_rate: f32) -> anyhow::Result<Self> {
        // a short-lived thread with no message pump: a pump would dispatch messages to the plugin's hidden windows and crash it
        let (p, s) = (path.to_string(), state_b64.map(|x| x.to_string()));
        std::thread::Builder::new().name("vst3-load".into())
            .spawn(move || Self::load_here(&p, s.as_deref(), sample_rate))?
            .join().map_err(|_| anyhow::anyhow!("the plugin failed while loading"))?
    }

    fn load_here(path: &str, state_b64: Option<&str>, sample_rate: f32) -> anyhow::Result<Self> {
        let mut host = Vst3Host::builder().sample_rate(sample_rate as f64).block_size(MAX_BLOCK).build()
            .map_err(|e| anyhow::anyhow!("vst3 host: {e}"))?;
        let mut plugin = host.load_plugin(path).map_err(|e| anyhow::anyhow!("cannot load VST3 '{path}': {e}"))?;
        if let Some(s) = state_b64 {
            if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(s) {
                if let Err(e) = plugin.load_state(&bytes) { eprintln!("[miclink] VST3 state restore failed: {e}"); }
            }
        }
        plugin.start_processing().map_err(|e| anyhow::anyhow!("vst3 start: {e}"))?;
        Ok(Vst3Fx { plugin: Arc::new(Mutex::new(plugin)), bufs: AudioBuffers::new(2, 2, MAX_BLOCK, sample_rate as f64), _host: host })
    }
}

impl Effect for Vst3Fx {
    fn prepare(&mut self, _: f32) {}

    fn process(&mut self, buf: &mut [f32]) {
        // If the editor/control thread holds the plugin, pass this block through dry rather than block audio.
        let Ok(mut p) = self.plugin.try_lock() else { return };
        let n = buf.len() / 2;
        if n == 0 || n > MAX_BLOCK { return; }
        self.bufs.block_size = n;
        for c in 0..2 {
            self.bufs.inputs[c].resize(n, 0.0);
            self.bufs.outputs[c].resize(n, 0.0);
        }
        for (i, fr) in buf.chunks_exact(2).enumerate() {
            self.bufs.inputs[0][i] = fr[0];
            self.bufs.inputs[1][i] = fr[1];
        }
        if p.process_audio(&mut self.bufs).is_ok() {
            for (i, fr) in buf.chunks_exact_mut(2).enumerate() {
                let (l, r) = (self.bufs.outputs[0][i], self.bufs.outputs[1][i]);
                if l.is_finite() && r.is_finite() { fr[0] = l; fr[1] = r; }
            }
        }
    }

    fn save_state(&mut self) -> Option<Vec<u8>> {
        self.plugin.lock().ok()?.save_state().ok()
    }

    fn vst3_plugin(&self) -> Option<Arc<Mutex<Plugin>>> { Some(self.plugin.clone()) }
}

#[derive(Clone, Debug)]
pub struct PluginEntry { pub name: String, pub path: PathBuf }

/// Find installed .vst3 plugins in the standard Windows folders.
pub fn scan() -> Vec<PluginEntry> {
    let mut roots = vec![PathBuf::from(r"C:\Program Files\Common Files\VST3")];
    if let Some(l) = std::env::var_os("LOCALAPPDATA") { roots.push(PathBuf::from(l).join(r"Programs\Common\VST3")); }
    let mut out = vec![];
    fn walk(d: &std::path::Path, out: &mut Vec<PluginEntry>, depth: u32) {
        let Ok(rd) = std::fs::read_dir(d) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let is_vst3 = p.extension().is_some_and(|x| x.eq_ignore_ascii_case("vst3"));
            if is_vst3 {
                out.push(PluginEntry { name: p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), path: p });
            } else if p.is_dir() && depth < 4 {
                walk(&p, out, depth + 1);
            }
        }
    }
    for r in roots { walk(&r, &mut out, 0); }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

// ======================================================================= plugin editor windows
// Editor windows live on their own thread with their own message loop. Plugin GUIs (Elgato's included) can
// crash or hang when created on the app's UI thread, which owns the OpenGL context and the OLE/COM state.
use std::sync::mpsc;
use std::sync::OnceLock;

/// Moves a plugin handle to the editor thread. The plugin is only touched through its Mutex.
struct SendPlugin(Arc<Mutex<Plugin>>);
unsafe impl Send for SendPlugin {}

enum UiCmd {
    /// Create a plugin on this thread (so its window can live on the same thread, as plugins expect).
    Load(String, Option<String>, f32, mpsc::Sender<Result<Vst3Fx, String>>),
    Open(SendPlugin, mpsc::Sender<Result<(), String>>),
    CloseAll(mpsc::Sender<()>),
}

static EDITOR_THREAD: OnceLock<mpsc::Sender<UiCmd>> = OnceLock::new();

fn editor_thread() -> &'static mpsc::Sender<UiCmd> {
    EDITOR_THREAD.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<UiCmd>();
        let _ = std::thread::Builder::new().name("vst3-editors".into()).spawn(move || run_editors(rx));
        tx
    })
}

fn run_editors(rx: mpsc::Receiver<UiCmd>) {
    use windows::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE};
    let mut wins: Vec<PluginWindow> = vec![];
    loop {
        loop {
            match rx.try_recv() {
                Ok(UiCmd::Load(path, state, rate, ack)) => { let r = Vst3Fx::load_here(&path, state.as_deref(), rate).map_err(|e| format!("{e:#}")); let _ = ack.send(r); }
                Ok(UiCmd::Open(SendPlugin(p), ack)) => {
                    let link = p.lock().ok().and_then(|g| g.control_link()).map(|l| (l, "MicLink VST3".to_string()));
                    let mut w = PluginWindow::with_link(p, link);
                    let r = w.open().map_err(|e| e.to_string());
                    if r.is_ok() { wins.push(w); }
                    let _ = ack.send(r);
                }
                Ok(UiCmd::CloseAll(ack)) => { for w in wins.iter_mut() { w.close(); } wins.clear(); let _ = ack.send(()); }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => return,
            }
        }
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() { let _ = TranslateMessage(&msg); DispatchMessageW(&msg); }
        }
        for w in &wins { let _ = w.service_platform_events(); }
        wins.retain_mut(|w| if w.closed_by_user() { w.close(); false } else { true });
        std::thread::sleep(std::time::Duration::from_millis(8));
    }
}

/// Open a plugin's own editor window (on the editor thread).
pub fn open_editor(plugin: Arc<Mutex<Plugin>>) -> Result<(), String> {
    let (ack, rx) = mpsc::channel();
    editor_thread().send(UiCmd::Open(SendPlugin(plugin), ack)).map_err(|_| "editor thread stopped".to_string())?;
    rx.recv_timeout(std::time::Duration::from_secs(15)).map_err(|_| "the plugin editor did not open in time".to_string())?
}

/// Close every editor window. Call before plugins are destroyed (engine restart).
pub fn close_editors() {
    if EDITOR_THREAD.get().is_none() { return; }
    let (ack, rx) = mpsc::channel();
    if editor_thread().send(UiCmd::CloseAll(ack)).is_ok() { let _ = rx.recv_timeout(std::time::Duration::from_secs(5)); }
}
