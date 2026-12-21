//! Audio engine: capture channels -> per-channel FX -> (channel x mix) crosspoint gains -> mix FX -> output device,
//! plus an optional monitor ("listening to <mix> on <device>").
//!
//! Each device runs on its own WASAPI clock. A channel's callback pushes processed stereo audio into one
//! lock-free ring per route; the mix callback pulls through a `DriftReader` (adaptive resampler).
//! Faders/mutes are atomics. FX chains live behind a `Mutex` that the audio thread only ever `try_lock`s, so
//! effects can be added/removed/replaced while audio runs (a contended block just passes dry).
use crate::config::{Config, FxCfg, SourceKind};
use crate::devices;
use crate::dsp::{build_effect, Effect};
use crate::resample::DriftReader;
use cpal::traits::{DeviceTrait, StreamTrait};
use rtrb::{Producer, RingBuffer};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::{mpsc, Arc, Mutex};

const CHUNK: usize = 1024; // frames processed per inner block
/// Target buffered audio between two devices running on different clocks.
const TARGET_LATENCY_MS: usize = 20;
const NO_MIX: usize = usize::MAX;

#[derive(Default)]
struct AF(AtomicU32);
impl AF {
    fn new(v: f32) -> Self { AF(AtomicU32::new(v.to_bits())) }
    fn get(&self) -> f32 { f32::from_bits(self.0.load(Relaxed)) }
    fn set(&self, v: f32) { self.0.store(v.to_bits(), Relaxed) }
    fn max(&self, v: f32) { if v > self.get() { self.set(v) } }
    fn take(&self) -> f32 { f32::from_bits(self.0.swap(0, Relaxed)) }
}

struct Strip {
    id: String,
    rate: u32,
    volume: AF,
    muted: AtomicBool,
    peak: AF,
    dropped: AtomicU64,
    chain: Mutex<Vec<Box<dyn Effect>>>,
}
struct Route { channel: String, mix: String, gain: AF, muted: AtomicBool, blocked: bool, rate: u32, chain: Mutex<Vec<Box<dyn Effect>>> }
struct Monitor { mix: AtomicUsize, volume: AF, muted: AtomicBool, peak: AF }

struct Shared {
    channels: Vec<Strip>,
    mixes: Vec<Strip>,
    routes: Vec<Route>,
    monitor: Monitor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripKind { Channel, Mix, /// One crosspoint; its id is "<channel id>|<mix id>".
    Route }

#[derive(Clone, Debug)]
pub struct Meter { pub kind: &'static str, pub id: String, pub peak_db: f32, pub xruns: u64 }

pub struct Engine;

pub struct EngineHandle {
    /// Strips whose device could not be opened (e.g. a virtual cable still re-attaching); the rest keeps running.
    pub failures: Vec<String>,
    shared: Arc<Shared>,
    mix_ids: Vec<String>,
    stop: Option<mpsc::Sender<()>>,
    join: Option<std::thread::JoinHandle<()>>,
}

struct Opened {
    ins: Vec<(cpal::Device, u32, u16, String)>,  // device, rate, channels, id
    outs: Vec<(cpal::Device, u32, u16, String)>,
    mon: Option<(cpal::Device, u32, u16)>,
}

fn open_devices(cfg: &Config) -> anyhow::Result<Opened> {
    let mut ins = vec![];
    for c in &cfg.channels {
        let (dev, sc) = match c.kind {
            SourceKind::Capture => { let d = devices::find(c.device.as_deref(), false)?; let s = d.default_input_config()?; (d, s) }
            SourceKind::Loopback => { let d = devices::find(c.device.as_deref(), true)?; let s = d.default_output_config()?; (d, s) }
        };
        anyhow::ensure!(sc.sample_format() == cpal::SampleFormat::F32, "channel '{}': device format {:?} not supported yet (need f32)", c.id, sc.sample_format());
        let id = devices::id_of(&dev);
        ins.push((dev, sc.sample_rate(), sc.channels(), id));
    }
    let mut outs = vec![];
    for m in &cfg.mixes {
        let d = devices::find(m.device.as_deref(), true)?;
        let sc = d.default_output_config()?;
        anyhow::ensure!(sc.sample_format() == cpal::SampleFormat::F32, "mix '{}': device format {:?} not supported yet (need f32)", m.id, sc.sample_format());
        let id = devices::id_of(&d);
        outs.push((d, sc.sample_rate(), sc.channels(), id));
    }
    let mon = match &cfg.monitor {
        Some(m) => {
            let d = devices::find(m.device.as_deref(), true)?;
            let sc = d.default_output_config()?;
            anyhow::ensure!(sc.sample_format() == cpal::SampleFormat::F32, "monitor: device format {:?} not supported yet (need f32)", sc.sample_format());
            Some((d, sc.sample_rate(), sc.channels()))
        }
        None => None,
    };
    Ok(Opened { ins, outs, mon })
}

impl Engine {
    /// Open all devices and start streaming. Returns once every stream is running (or failed).
    /// Plugins are created on the calling thread (so their editors can live on the UI thread).
    pub fn start(cfg: &Config) -> anyhow::Result<EngineHandle> {
        cfg.validate()?;
        let op = open_devices(cfg)?;

        let build_chain = |fx: &[FxCfg], on: &[bool], rate: u32, what: &str| -> anyhow::Result<Vec<Box<dyn Effect>>> {
            fx.iter().enumerate().map(|(i, f)| { let mut e = build_effect(f, rate as f32)?; e.set_enabled(on.get(i).copied().unwrap_or(true)); Ok(e) }).collect::<anyhow::Result<Vec<_>>>().map_err(|e| anyhow::anyhow!("{what}: {e}"))
        };
        let mut channels = vec![];
        for (i, c) in cfg.channels.iter().enumerate() {
            channels.push(Strip { id: c.id.clone(), rate: op.ins[i].1, volume: AF::new(c.volume), muted: c.muted.into(), peak: AF::new(0.0), dropped: 0.into(), chain: Mutex::new(build_chain(&c.fx, &c.fx_on, op.ins[i].1, &format!("channel '{}'", c.id))?) });
        }
        let mut mixes = vec![];
        for (i, m) in cfg.mixes.iter().enumerate() {
            mixes.push(Strip { id: m.id.clone(), rate: op.outs[i].1, volume: AF::new(m.volume), muted: m.muted.into(), peak: AF::new(0.0), dropped: 0.into(), chain: Mutex::new(build_chain(&m.fx, &m.fx_on, op.outs[i].1, &format!("mix '{}'", m.id))?) });
        }
        // Feedback guard: a loopback channel capturing device D must never feed a mix that plays on D.
        let routes: Vec<Route> = cfg.routes.iter().map(|r| -> anyhow::Result<Route> {
            let ci = cfg.channels.iter().position(|c| c.id == r.channel).unwrap();
            let mi = cfg.mixes.iter().position(|m| m.id == r.mix).unwrap();
            let blocked = cfg.channels[ci].kind == SourceKind::Loopback && op.ins[ci].3 == op.outs[mi].3;
            let chain = build_chain(&r.fx, &r.fx_on, op.outs[mi].1, &format!("crosspoint {} -> {}", r.channel, r.mix))?;
            Ok(Route { channel: r.channel.clone(), mix: r.mix.clone(), gain: AF::new(if blocked { 0.0 } else { r.gain }), muted: (r.muted || r.enabled.unwrap_or(r.gain > 0.0) == false).into(), blocked, rate: op.outs[mi].1, chain: Mutex::new(chain) })
        }).collect::<anyhow::Result<Vec<_>>>()?;
        let mon_idx = cfg.monitor.as_ref().and_then(|m| m.mix.as_ref()).and_then(|id| cfg.mixes.iter().position(|x| &x.id == id)).unwrap_or(NO_MIX);
        let monitor = Monitor {
            mix: AtomicUsize::new(mon_idx),
            volume: AF::new(cfg.monitor.as_ref().map_or(1.0, |m| m.volume)),
            muted: cfg.monitor.as_ref().is_some_and(|m| m.muted).into(),
            peak: AF::new(0.0),
        };
        let shared = Arc::new(Shared { channels, mixes, routes, monitor });
        let mix_ids = cfg.mixes.iter().map(|m| m.id.clone()).collect();

        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<Vec<String>, String>>();
        let cfg = cfg.clone();
        let sh = shared.clone();
        // cpal streams live and die on this thread.
        let join = std::thread::Builder::new().name("miclink-engine".into()).spawn(move || {
            match build(&cfg, &sh, op) {
                Ok((streams, failures)) => {
                    let _ = ready_tx.send(Ok(failures));
                    let _ = stop_rx.recv();
                    drop(streams);
                }
                Err(e) => { let _ = ready_tx.send(Err(format!("{e:#}"))); }
            }
        })?;
        match ready_rx.recv()? {
            Ok(failures) => Ok(EngineHandle { failures, shared, mix_ids, stop: Some(stop_tx), join: Some(join) }),
            Err(e) => { let _ = join.join(); anyhow::bail!(e) }
        }
    }
}

impl EngineHandle {
    fn ch(&self, id: &str) -> anyhow::Result<&Strip> {
        self.shared.channels.iter().find(|s| s.id == id).ok_or_else(|| anyhow::anyhow!("unknown channel '{id}'"))
    }
    fn mx(&self, id: &str) -> anyhow::Result<&Strip> {
        self.shared.mixes.iter().find(|s| s.id == id).ok_or_else(|| anyhow::anyhow!("unknown mix '{id}'"))
    }
    fn strip(&self, k: StripKind, id: &str) -> anyhow::Result<&Strip> { match k { StripKind::Channel => self.ch(id), StripKind::Mix => self.mx(id), StripKind::Route => anyhow::bail!("a crosspoint is not a strip") } }
    /// The FX chain (and its sample rate) of a channel, a mix or a single crosspoint.
    fn chain_ref(&self, k: StripKind, id: &str) -> anyhow::Result<(&Mutex<Vec<Box<dyn Effect>>>, u32)> {
        match k {
            StripKind::Channel => { let s = self.ch(id)?; Ok((&s.chain, s.rate)) }
            StripKind::Mix => { let s = self.mx(id)?; Ok((&s.chain, s.rate)) }
            StripKind::Route => { let (c, m) = id.split_once('|').ok_or_else(|| anyhow::anyhow!("bad crosspoint id '{id}'"))?; let r = self.rt(c, m)?; Ok((&r.chain, r.rate)) }
        }
    }
    fn rt(&self, ch: &str, mix: &str) -> anyhow::Result<&Route> {
        self.shared.routes.iter().find(|r| r.channel == ch && r.mix == mix)
            .ok_or_else(|| anyhow::anyhow!("no route {ch} -> {mix}"))
    }
    pub fn set_channel_volume(&self, id: &str, v: f32) -> anyhow::Result<()> { self.ch(id)?.volume.set(v.max(0.0)); Ok(()) }
    pub fn set_channel_mute(&self, id: &str, m: bool) -> anyhow::Result<()> { self.ch(id)?.muted.store(m, Relaxed); Ok(()) }
    pub fn set_mix_volume(&self, id: &str, v: f32) -> anyhow::Result<()> { self.mx(id)?.volume.set(v.max(0.0)); Ok(()) }
    pub fn set_mix_mute(&self, id: &str, m: bool) -> anyhow::Result<()> { self.mx(id)?.muted.store(m, Relaxed); Ok(()) }
    pub fn set_route_gain(&self, ch: &str, mix: &str, v: f32) -> anyhow::Result<()> {
        let r = self.rt(ch, mix)?;
        if !r.blocked { r.gain.set(v.max(0.0)); }
        Ok(())
    }
    pub fn set_route_mute(&self, ch: &str, mix: &str, m: bool) -> anyhow::Result<()> { self.rt(ch, mix)?.muted.store(m, Relaxed); Ok(()) }
    /// True if this crosspoint is forced to silence to prevent a feedback loop (loopback of the very device the mix plays on).
    pub fn route_blocked(&self, ch: &str, mix: &str) -> bool { self.rt(ch, mix).map(|r| r.blocked).unwrap_or(false) }

    /// Which mix the monitor follows (`None` = silence). Live, no restart.
    pub fn set_monitor_mix(&self, mix: Option<&str>) -> anyhow::Result<()> {
        let idx = match mix { Some(id) => self.mix_ids.iter().position(|m| m == id).ok_or_else(|| anyhow::anyhow!("unknown mix '{id}'"))?, None => NO_MIX };
        self.shared.monitor.mix.store(idx, Relaxed);
        Ok(())
    }
    pub fn set_monitor_volume(&self, v: f32) { self.shared.monitor.volume.set(v.max(0.0)); }
    pub fn set_monitor_mute(&self, m: bool) { self.shared.monitor.muted.store(m, Relaxed); }

    // ---- live FX editing (no restart; plugins keep their state)
    pub fn fx_add(&self, k: StripKind, id: &str, cfg: &FxCfg) -> anyhow::Result<()> {
        let s = self.chain_ref(k, id)?;
        let fx = build_effect(cfg, s.1 as f32)?; // heavy work (plugin load) outside the lock
        s.0.lock().unwrap().push(fx);
        Ok(())
    }
    pub fn fx_remove(&self, k: StripKind, id: &str, index: usize) -> anyhow::Result<()> {
        let s = self.chain_ref(k, id)?;
        let old = { let mut c = s.0.lock().unwrap(); (index < c.len()).then(|| c.remove(index)) };
        drop(old); // teardown off the audio thread
        Ok(())
    }
    pub fn fx_replace(&self, k: StripKind, id: &str, index: usize, cfg: &FxCfg) -> anyhow::Result<()> {
        let s = self.chain_ref(k, id)?;
        let mut fx = build_effect(cfg, s.1 as f32)?;
        let old = { let mut c = s.0.lock().unwrap(); if index < c.len() { fx.set_enabled(c[index].enabled()); Some(std::mem::replace(&mut c[index], fx)) } else { None } };
        drop(old);
        Ok(())
    }
    /// Switch one effect on or off (bypass) while audio runs.
    pub fn fx_set_enabled(&self, k: StripKind, id: &str, index: usize, on: bool) -> anyhow::Result<()> {
        let s = self.chain_ref(k, id)?;
        if let Some(e) = s.0.lock().unwrap().get_mut(index) { e.set_enabled(on); }
        Ok(())
    }
    /// Serialized state of each effect in the chain (`Some` for plugins that have state).
    pub fn fx_states(&self, k: StripKind, id: &str) -> Vec<Option<Vec<u8>>> {
        match self.chain_ref(k, id) { Ok(s) => s.0.lock().unwrap().iter_mut().map(|e| e.save_state()).collect(), Err(_) => vec![] }
    }
    pub fn fx_plugin(&self, k: StripKind, id: &str, index: usize) -> Option<Arc<Mutex<vst3_host::Plugin>>> {
        self.chain_ref(k, id).ok()?.0.lock().ok()?.get(index)?.vst3_plugin()
    }

    /// Peak since last call (peak-hold reset) plus drop/underrun counters. The monitor appears as kind "monitor".
    pub fn meters(&self) -> Vec<Meter> {
        let to_db = |p: f32| 20.0 * p.max(1e-6).log10();
        let mut v = vec![];
        for s in &self.shared.channels { v.push(Meter { kind: "channel", id: s.id.clone(), peak_db: to_db(s.peak.take()), xruns: s.dropped.load(Relaxed) }); }
        for s in &self.shared.mixes { v.push(Meter { kind: "mix", id: s.id.clone(), peak_db: to_db(s.peak.take()), xruns: s.dropped.load(Relaxed) }); }
        v.push(Meter { kind: "monitor", id: "monitor".into(), peak_db: to_db(self.shared.monitor.peak.take()), xruns: 0 });
        v
    }

    pub fn stop(mut self) { self.shutdown(); }
    fn shutdown(&mut self) {
        if let Some(tx) = self.stop.take() { let _ = tx.send(()); }
        if let Some(j) = self.join.take() { let _ = j.join(); }
    }
}
impl Drop for EngineHandle { fn drop(&mut self) { self.shutdown(); } }

// ---------------------------------------------------------------- stream construction

fn err_cb(who: String) -> impl FnMut(cpal::Error) + Send + 'static {
    move |e| eprintln!("[miclink] stream error on {who}: {e}")
}

struct ChanOut { prod: Producer<f32> }

fn build(cfg: &Config, sh: &Arc<Shared>, op: Opened) -> anyhow::Result<(Vec<cpal::Stream>, Vec<String>)> {
    let mut failures: Vec<String> = vec![];
    let (ins, outs) = (&op.ins, &op.outs);

    // One ring per route.
    let mut chan_prods: Vec<Vec<ChanOut>> = (0..cfg.channels.len()).map(|_| vec![]).collect();
    // (reader, route index, last underrun count, blocked)
    let mut mix_readers: Vec<Vec<(DriftReader, usize, u64, bool)>> = (0..cfg.mixes.len()).map(|_| vec![]).collect();
    for (ri, r) in cfg.routes.iter().enumerate() {
        let ci = cfg.channels.iter().position(|c| c.id == r.channel).unwrap();
        let mi = cfg.mixes.iter().position(|m| m.id == r.mix).unwrap();
        let in_rate = ins[ci].1;
        let (prod, cons) = RingBuffer::new((in_rate as usize / 2) * 2); // 0.5 s of stereo samples
        chan_prods[ci].push(ChanOut { prod });
        let target = in_rate as usize * TARGET_LATENCY_MS / 1000;
        mix_readers[mi].push((DriftReader::new(cons, in_rate, outs[mi].1, target), ri, 0, sh.routes[ri].blocked));
    }

    // Monitor: one ring per mix (only the followed mix pushes into it).
    let mut mon_prods: Vec<Option<Producer<f32>>> = (0..cfg.mixes.len()).map(|_| None).collect();
    let mut mon_readers: Vec<DriftReader> = vec![];
    let mut mon_blocked: Vec<bool> = vec![false; cfg.mixes.len()];
    if let Some((_, mon_rate, _)) = &op.mon {
        let mon_id = devices::id_of(&op.mon.as_ref().unwrap().0);
        for mi in 0..cfg.mixes.len() {
            let (p, c) = RingBuffer::new((outs[mi].1 as usize / 2) * 2);
            mon_prods[mi] = Some(p);
            mon_readers.push(DriftReader::new(c, outs[mi].1, *mon_rate, outs[mi].1 as usize * TARGET_LATENCY_MS / 1000));
            // listening to a mix that contains a loopback of the monitor's own device would feed back
            mon_blocked[mi] = cfg.routes.iter().any(|r| {
                r.mix == cfg.mixes[mi].id && cfg.channels.iter().position(|c| c.id == r.channel)
                    .is_some_and(|ci| cfg.channels[ci].kind == SourceKind::Loopback && ins[ci].3 == mon_id)
            });
        }
    }

    let mut streams = vec![];

    for (ci, c) in cfg.channels.iter().enumerate() {
        let mut outs_p = std::mem::take(&mut chan_prods[ci]);
        let nch = ins[ci].2 as usize;
        let sh2 = sh.clone();
        let mut scratch = vec![0.0f32; CHUNK * 2];
        let mut gain_prev = if c.muted { 0.0 } else { c.volume };
        let cb = move |data: &[f32], _: &cpal::InputCallbackInfo| {
            let strip = &sh2.channels[ci];
            for chunk in data.chunks(CHUNK * nch) {
                let frames = chunk.len() / nch;
                let buf = &mut scratch[..frames * 2];
                for (i, fr) in chunk.chunks_exact(nch).enumerate() {
                    let (l, r) = if nch == 1 { (fr[0], fr[0]) } else { (fr[0], fr[1]) };
                    buf[i * 2] = l;
                    buf[i * 2 + 1] = r;
                }
                if let Ok(mut chain) = strip.chain.try_lock() { for e in chain.iter_mut() { e.process(buf); } }
                let target = if strip.muted.load(Relaxed) { 0.0 } else { strip.volume.get() };
                apply_ramp(buf, &mut gain_prev, target);
                strip.peak.max(peak_of(buf));
                for o in outs_p.iter_mut() {
                    if o.prod.slots() >= buf.len() {
                        for &s in buf.iter() { let _ = o.prod.push(s); }
                    } else {
                        strip.dropped.fetch_add(1, Relaxed);
                    }
                }
            }
        };
        let conf: cpal::StreamConfig = match c.kind {
            SourceKind::Capture => ins[ci].0.default_input_config()?.into(),
            SourceKind::Loopback => ins[ci].0.default_output_config()?.into(),
        };
        match ins[ci].0.build_input_stream(conf, cb, err_cb(format!("channel '{}'", c.id)), None) {
            Ok(s) => streams.push(s),
            Err(e) => failures.push(format!("channel '{}': cannot open device: {e}", c.id)),
        }
    }

    for (mi, m) in cfg.mixes.iter().enumerate() {
        let mut readers = std::mem::take(&mut mix_readers[mi]);
        let mut route_gain_prev: Vec<f32> = readers.iter().map(|(_, ri, _, bl)| { let r = &cfg.routes[*ri]; if r.muted || *bl || !r.enabled.unwrap_or(r.gain > 0.0) { 0.0 } else { r.gain } }).collect();
        let mut mon_prod = mon_prods[mi].take();
        let nch = outs[mi].2 as usize;
        let sh2 = sh.clone();
        let mut mixbuf = vec![0.0f32; CHUNK * 2];
        let mut tmp = vec![0.0f32; CHUNK * 2];
        let mut gain_prev = if m.muted { 0.0 } else { m.volume };
        let cb = move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
            let strip = &sh2.mixes[mi];
            for chunk in data.chunks_mut(CHUNK * nch) {
                let frames = chunk.len() / nch;
                let mix = &mut mixbuf[..frames * 2];
                mix.fill(0.0);
                for (k, (rd, ri, last_ur, _)) in readers.iter_mut().enumerate() {
                    let t = &mut tmp[..frames * 2];
                    rd.read(t);
                    if rd.underruns > *last_ur { strip.dropped.fetch_add(rd.underruns - *last_ur, Relaxed); *last_ur = rd.underruns; }
                    let route = &sh2.routes[*ri];
                    if let Ok(mut ch) = route.chain.try_lock() { for e in ch.iter_mut() { e.process(t); } } // effects on this crosspoint only
                    let target = if route.muted.load(Relaxed) || route.blocked { 0.0 } else { route.gain.get() };
                    apply_ramp(t, &mut route_gain_prev[k], target);
                    for (d, s) in mix.iter_mut().zip(t.iter()) { *d += *s; }
                }
                if let Ok(mut chain) = strip.chain.try_lock() { for e in chain.iter_mut() { e.process(mix); } }
                let target = if strip.muted.load(Relaxed) { 0.0 } else { strip.volume.get() };
                apply_ramp(mix, &mut gain_prev, target);
                for s in mix.iter_mut() { *s = s.clamp(-1.0, 1.0); }
                strip.peak.max(peak_of(mix));
                if let Some(p) = mon_prod.as_mut() {
                    if sh2.monitor.mix.load(Relaxed) == mi && p.slots() >= mix.len() { for &s in mix.iter() { let _ = p.push(s); } }
                }
                for (i, fr) in chunk.chunks_exact_mut(nch).enumerate() {
                    fr.fill(0.0);
                    if nch == 1 { fr[0] = 0.5 * (mix[i * 2] + mix[i * 2 + 1]); }
                    else { fr[0] = mix[i * 2]; fr[1] = mix[i * 2 + 1]; }
                }
            }
        };
        let conf: cpal::StreamConfig = outs[mi].0.default_output_config()?.into();
        match outs[mi].0.build_output_stream(conf, cb, err_cb(format!("mix '{}'", m.id)), None) {
            Ok(s) => streams.push(s),
            Err(e) => failures.push(format!("mix '{}': cannot open device: {e}", m.id)),
        }
    }

    if let Some((dev, _, nch)) = &op.mon {
        let nch = *nch as usize;
        let sh2 = sh.clone();
        let mut readers = mon_readers;
        let mut tmp = vec![0.0f32; CHUNK * 2];
        let mut last_sel = NO_MIX;
        let mut gain_prev = 1.0f32;
        let cb = move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
            let mon = &sh2.monitor;
            let sel = mon.mix.load(Relaxed);
            if sel != last_sel { if sel < readers.len() { readers[sel].flush(); } last_sel = sel; }
            for chunk in data.chunks_mut(CHUNK * nch) {
                let frames = chunk.len() / nch;
                let t = &mut tmp[..frames * 2];
                if sel < readers.len() && !mon_blocked[sel] { readers[sel].read(t); } else { t.fill(0.0); }
                let target = if mon.muted.load(Relaxed) { 0.0 } else { mon.volume.get() };
                apply_ramp(t, &mut gain_prev, target);
                for s in t.iter_mut() { *s = s.clamp(-1.0, 1.0); }
                mon.peak.max(peak_of(t));
                for (i, fr) in chunk.chunks_exact_mut(nch).enumerate() {
                    fr.fill(0.0);
                    if nch == 1 { fr[0] = 0.5 * (t[i * 2] + t[i * 2 + 1]); } else { fr[0] = t[i * 2]; fr[1] = t[i * 2 + 1]; }
                }
            }
        };
        let conf: cpal::StreamConfig = dev.default_output_config()?.into();
        match dev.build_output_stream(conf, cb, err_cb("monitor".into()), None) {
            Ok(s) => streams.push(s),
            Err(e) => failures.push(format!("monitor: cannot open device: {e}")),
        }
    }

    // Start outputs first so they are ready to pull when inputs begin to push.
    for s in streams.iter().rev() { if let Err(e) = s.play() { failures.push(format!("cannot start a stream: {e}")); } }
    Ok((streams, failures))
}

fn peak_of(b: &[f32]) -> f32 { b.iter().fold(0.0f32, |m, x| m.max(x.abs())) }

/// Multiply interleaved stereo by a gain that moves linearly from `*prev` to `target` over the block (no zipper noise).
fn apply_ramp(buf: &mut [f32], prev: &mut f32, target: f32) {
    let n = (buf.len() / 2).max(1) as f32;
    if (*prev - target).abs() < 1e-6 {
        if target != 1.0 { for s in buf.iter_mut() { *s *= target; } }
    } else {
        let step = (target - *prev) / n;
        let mut g = *prev;
        for fr in buf.chunks_exact_mut(2) { g += step; fr[0] *= g; fr[1] *= g; }
    }
    *prev = target;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ramp_is_smooth_and_reaches_target() {
        let mut b = vec![1.0f32; 200];
        let mut prev = 0.0;
        apply_ramp(&mut b, &mut prev, 1.0);
        assert_eq!(prev, 1.0);
        assert!(b[0] < 0.05 && (b[198] - 1.0).abs() < 1e-5);
        assert!(b.windows(2).all(|w| w[1] >= w[0]));
    }
}
