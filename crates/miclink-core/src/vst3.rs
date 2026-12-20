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
    pub fn load(path: &str, state_b64: Option<&str>, sample_rate: f32) -> anyhow::Result<Self> {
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
