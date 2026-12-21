//! VST3 plugins, hosted with the `vst3-host` crate.
use crate::plugin::{lock, Backend, Param, MAX_BLOCK};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use vst3_host::prelude::*;

pub struct Vst3 {
    pub(crate) plugin: Arc<Mutex<Plugin>>,
    bufs: AudioBuffers,
    units: HashMap<u32, String>,
    _host: Vst3Host,
}

// SAFETY: the plugin is only ever touched through a Mutex; `_host` is just kept alive.
unsafe impl Send for Vst3 {}

const HIDDEN: u32 = 1 << 4; // ParameterInfo::kIsHidden

impl Vst3 {
    pub fn open(path: &str, rate: f32) -> anyhow::Result<Self> {
        let mut host = Vst3Host::builder().sample_rate(rate as f64).block_size(MAX_BLOCK).build().map_err(|e| anyhow::anyhow!("vst3 host: {e}"))?;
        let mut plugin = host.load_plugin(path).map_err(|e| anyhow::anyhow!("cannot load VST3 '{path}': {e}"))?;
        plugin.start_processing().map_err(|e| anyhow::anyhow!("vst3 start: {e}"))?;
        Ok(Vst3 { plugin: Arc::new(Mutex::new(plugin)), bufs: AudioBuffers::new(2, 2, MAX_BLOCK, rate as f64), units: HashMap::new(), _host: host })
    }

    /// Parameters moved by the user in the plugin's own window since the last call.
    pub(crate) fn take_edits(&mut self) -> Vec<(u32, f64)> {
        lock(&self.plugin).take_parameter_edits().into_iter().filter_map(|e| Some((e.id, e.value?))).collect()
    }
}

fn text_of(p: &Plugin, id: u32, value: f64, unit: &str) -> String {
    let t = p.format_parameter(id, value).unwrap_or_default().trim().to_string();
    let t = if t.is_empty() { format!("{:.0}%", value * 100.0) } else { t };
    if unit.is_empty() || t.to_lowercase().ends_with(&unit.to_lowercase()) || !t.ends_with(|c: char| c.is_ascii_digit() || c == '.') { t } else { format!("{t} {unit}") }
}

impl Backend for Vst3 {
    fn name(&self) -> String { lock(&self.plugin).info().name.clone() }

    fn process(&mut self, buf: &mut [f32]) {
        let n = buf.len() / 2;
        if n == 0 || n > MAX_BLOCK { return; }
        self.bufs.block_size = n;
        for c in 0..2 { self.bufs.inputs[c].resize(n, 0.0); self.bufs.outputs[c].resize(n, 0.0); } // within capacity: no allocation
        for (i, fr) in buf.chunks_exact(2).enumerate() { self.bufs.inputs[0][i] = fr[0]; self.bufs.inputs[1][i] = fr[1]; }
        if lock(&self.plugin).process_audio(&mut self.bufs).is_ok() {
            for (i, fr) in buf.chunks_exact_mut(2).enumerate() {
                let (l, r) = (self.bufs.outputs[0][i], self.bufs.outputs[1][i]);
                if l.is_finite() && r.is_finite() { fr[0] = l; fr[1] = r; }
            }
        }
    }

    fn params(&mut self) -> Vec<Param> {
        let p = lock(&self.plugin);
        let Ok(list) = p.get_parameters() else { return vec![] };
        self.units = list.iter().filter(|x| !x.unit.is_empty()).map(|x| (x.id, x.unit.clone())).collect();
        list.iter().filter(|x| !x.is_read_only && x.flags & HIDDEN == 0 && !x.name.trim().is_empty()).map(|x| Param {
            id: x.id, name: x.name.trim().to_string(), value: x.value as f32, text: text_of(&p, x.id, x.value, &x.unit), steps: x.step_count,
        }).collect()
    }

    fn set(&mut self, id: u32, value: f64) { let _ = lock(&self.plugin).update_parameters(|u| { u.set(id, value); Ok(()) }); }

    fn text(&mut self, id: u32, value: f64) -> String {
        text_of(&lock(&self.plugin), id, value, self.units.get(&id).map_or("", |u| u))
    }

    fn save(&mut self) -> Option<Vec<u8>> { lock(&self.plugin).save_state().ok() }
    fn load(&mut self, state: &[u8]) -> anyhow::Result<()> { lock(&self.plugin).load_state(state).map_err(|e| anyhow::anyhow!("{e}")) }
}
