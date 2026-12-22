//! Audio engine: capture channels -> per-channel FX -> (channel x mix) crosspoint gains -> mix FX -> output device,
//! plus an optional monitor ("listening to <mix> on <device>"). The soundboard is a channel without a device: a thread
//! of ours plays the part of its callback.
//!
//! Each device runs on its own WASAPI clock. A channel's callback pushes processed stereo audio into one
//! lock-free ring per route; the mix callback pulls through a `DriftReader` (adaptive resampler). Plugins run in
//! processes of their own, which the callbacks wait on for at most part of a block.
//! Faders/mutes are atomics. FX chains live behind a `Mutex` that the audio thread only ever `try_lock`s, so
//! effects can be added/removed/replaced while audio runs. Whoever else takes it holds it only for an instant
//! (plugins are loaded and their state is saved outside it), because a contended block passes dry.
use crate::config::{ChannelCfg, Config, FxCfg, MixCfg, SourceKind};
use crate::devices;
use crate::dsp::{build_effect, flush_denormals, placeholder, Effect};
use crate::plugin::{lock, Handle};
use crate::resample::DriftReader;
use crate::soundboard;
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
    fn take(&self) -> f32 { f32::from_bits(self.0.swap(0, Relaxed)) }
}

/// Loudest sample per side since it was last read.
#[derive(Default)]
struct Peak([AF; 2]);
impl Peak {
    fn add(&self, buf: &[f32]) {
        let mut top = [0.0f32; 2];
        for f in buf.chunks_exact(2) { for (t, s) in top.iter_mut().zip(f) { *t = t.max(s.abs()); } }
        for (a, v) in self.0.iter().zip(top) { if v > a.get() { a.set(v) } }
    }
    fn take(&self) -> [f32; 2] { [self.0[0].take(), self.0[1].take()] }
}

struct Strip {
    id: String,
    rate: u32,
    volume: AF,
    muted: AtomicBool,
    peak: Peak,
    dropped: AtomicU64,
    chain: Mutex<Vec<Box<dyn Effect>>>,
}
struct Route { channel: String, mix: String, gain: AF, muted: AtomicBool, blocked: bool, rate: u32, peak: Peak, chain: Mutex<Vec<Box<dyn Effect>>> }
struct Monitor { mix: AtomicUsize, volume: AF, muted: AtomicBool, peak: Peak }

struct Shared {
    channels: Vec<Strip>,
    mixes: Vec<Strip>,
    routes: Vec<Route>,
    monitor: Monitor,
    /// A device in use disappeared (unplugged, removed).
    lost: AtomicBool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StripKind { Channel, Mix, /// One crosspoint; its id is "<channel id>|<mix id>".
    Route }

#[derive(Clone, Debug)]
pub struct Meter { /// "channel", "mix", "monitor" or "route" (one crosspoint, id "<channel id>|<mix id>")
    pub kind: &'static str, pub id: String, /// the louder side
    pub peak_db: f32, /// left, right
    pub sides_db: [f32; 2], pub xruns: u64 }

pub struct Engine;

pub struct EngineHandle {
    /// Strips whose device could not be opened (e.g. a virtual cable still re-attaching); the rest keeps running.
    pub failures: Vec<String>,
    /// Effects that could not be loaded (their slot passes audio through).
    pub fx_failures: Vec<String>,
    shared: Arc<Shared>,
    mix_ids: Vec<String>,
    running: Mutex<Option<(mpsc::Sender<()>, std::thread::JoinHandle<()>)>>,
}

struct Opened {
    ins: Vec<(Option<cpal::Device>, u32, u16, String)>,  // device (none: the soundboard), rate, channels, id
    outs: Vec<(cpal::Device, u32, u16, String)>,
    mon: Option<(cpal::Device, u32, u16)>,
}

/// Open what can be opened; strips whose device fails are taken out of `cfg` and reported, the rest keeps working.
fn open_devices(cfg: &mut Config, failures: &mut Vec<String>) -> anyhow::Result<Opened> {
    let mut ins = vec![];
    let mut open_in = |c: &ChannelCfg| -> anyhow::Result<()> {
        if c.soundboard { ins.push((None, soundboard::RATE, 2, String::new())); return Ok(()); }
        let (dev, sc) = match c.kind {
            SourceKind::Capture => { let d = devices::find(c.device.as_deref(), false)?; let s = d.default_input_config()?; (d, s) }
            SourceKind::Loopback => { let d = devices::find(c.device.as_deref(), true)?; let s = d.default_output_config()?; (d, s) }
        };
        anyhow::ensure!(sc.sample_format() == cpal::SampleFormat::F32, "channel '{}': device format {:?} not supported yet (need f32)", c.id, sc.sample_format());
        let id = devices::id_of(&dev);
        ins.push((Some(dev), sc.sample_rate(), sc.channels(), id));
        Ok(())
    };
    cfg.channels.retain(|c| match open_in(c) { Ok(()) => true, Err(e) => { failures.push(format!("{}: {e:#}", c.name)); false } });
    let mut outs = vec![];
    let mut open_out = |m: &MixCfg| -> anyhow::Result<()> {
        let d = devices::find(m.device.as_deref(), true)?;
        let sc = d.default_output_config()?;
        anyhow::ensure!(sc.sample_format() == cpal::SampleFormat::F32, "mix '{}': device format {:?} not supported yet (need f32)", m.id, sc.sample_format());
        let id = devices::id_of(&d);
        outs.push((d, sc.sample_rate(), sc.channels(), id));
        Ok(())
    };
    cfg.mixes.retain(|m| match open_out(m) { Ok(()) => true, Err(e) => { failures.push(format!("{}: {e:#}", m.name)); false } });
    let (chans, mixes) = (&cfg.channels, &cfg.mixes);
    cfg.routes.retain(|r| chans.iter().any(|c| c.id == r.channel) && mixes.iter().any(|m| m.id == r.mix));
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
    pub fn start(cfg: &Config) -> anyhow::Result<EngineHandle> { Self::start_after(cfg, || {}) }

    /// Like `start`, but calls `before_streams` once everything slow (devices, plugins) is ready: stop the previous
    /// engine there and the sound is interrupted only for a moment.
    pub fn start_after(cfg: &Config, before_streams: impl FnOnce()) -> anyhow::Result<EngineHandle> {
        cfg.validate()?;
        let (mut cfg, mut failures, mut fx_failures) = (cfg.clone(), vec![], vec![]);
        let op = open_devices(&mut cfg, &mut failures)?;

        // an effect that cannot be built is left out (audio passes through its slot), it must not silence everything
        let mut build_chain = |fx: &[FxCfg], on: &[bool], rate: u32| -> Vec<Box<dyn Effect>> {
            fx.iter().enumerate().map(|(i, f)| {
                let mut e = build_effect(f, rate as f32).unwrap_or_else(|e| { fx_failures.push(format!("{e:#}")); placeholder(None) });
                e.set_enabled(on.get(i).copied().unwrap_or(true));
                e
            }).collect()
        };
        let mut channels = vec![];
        for (i, c) in cfg.channels.iter().enumerate() {
            channels.push(Strip { id: c.id.clone(), rate: op.ins[i].1, volume: AF::new(c.volume), muted: c.muted.into(), peak: Peak::default(), dropped: 0.into(), chain: Mutex::new(build_chain(&c.fx, &c.fx_on, op.ins[i].1)) });
        }
        let mut mixes = vec![];
        for (i, m) in cfg.mixes.iter().enumerate() {
            mixes.push(Strip { id: m.id.clone(), rate: op.outs[i].1, volume: AF::new(m.volume), muted: m.muted.into(), peak: Peak::default(), dropped: 0.into(), chain: Mutex::new(build_chain(&m.fx, &m.fx_on, op.outs[i].1)) });
        }
        // Feedback guard: a loopback channel capturing device D must never feed a mix that plays on D.
        let routes: Vec<Route> = cfg.routes.iter().map(|r| {
            let ci = cfg.channels.iter().position(|c| c.id == r.channel).unwrap();
            let mi = cfg.mixes.iter().position(|m| m.id == r.mix).unwrap();
            let blocked = cfg.channels[ci].kind == SourceKind::Loopback && op.ins[ci].3 == op.outs[mi].3;
            let chain = build_chain(&r.fx, &r.fx_on, op.outs[mi].1);
            Route { channel: r.channel.clone(), mix: r.mix.clone(), gain: AF::new(if blocked { 0.0 } else { r.gain }), muted: (r.muted || r.enabled.unwrap_or(r.gain > 0.0) == false).into(), blocked, rate: op.outs[mi].1, peak: Peak::default(), chain: Mutex::new(chain) }
        }).collect();
        let mon_idx = cfg.monitor.as_ref().and_then(|m| m.mix.as_ref()).and_then(|id| cfg.mixes.iter().position(|x| &x.id == id)).unwrap_or(NO_MIX);
        let monitor = Monitor {
            mix: AtomicUsize::new(mon_idx),
            volume: AF::new(cfg.monitor.as_ref().map_or(1.0, |m| m.volume)),
            muted: cfg.monitor.as_ref().is_some_and(|m| m.muted).into(),
            peak: Peak::default(),
        };
        let shared = Arc::new(Shared { channels, mixes, routes, monitor, lost: false.into() });
        let mix_ids = cfg.mixes.iter().map(|m| m.id.clone()).collect();

        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<Vec<String>, String>>();
        before_streams();
        let sh = shared.clone();
        // cpal streams (and the soundboard's thread) live and die on this thread.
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
            Ok(more) => { failures.extend(more); Ok(EngineHandle { failures, fx_failures, shared, mix_ids, running: Mutex::new(Some((stop_tx, join))) }) }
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
        lock(s.0).push(fx);
        Ok(())
    }
    /// Reserve the next slot for a plugin that is still loading; `fx_fulfil` puts it in place.
    pub fn fx_reserve(&self, k: StripKind, id: &str, token: u64) -> anyhow::Result<u32> {
        let s = self.chain_ref(k, id)?;
        lock(s.0).push(placeholder(Some(token)));
        Ok(s.1)
    }
    /// Swap a finished effect in for its stand-in. `false` if that slot no longer exists.
    pub fn fx_fulfil(&self, token: u64, mut fx: Box<dyn Effect>, on: bool) -> bool {
        fx.set_enabled(on);
        for c in self.chains() {
            let mut c = lock(c);
            if let Some(slot) = c.iter_mut().find(|e| e.token() == Some(token)) { let old = std::mem::replace(slot, fx); drop(c); drop(old); return true; }
        }
        false
    }
    fn chains(&self) -> impl Iterator<Item = &Mutex<Vec<Box<dyn Effect>>>> {
        self.shared.channels.iter().chain(&self.shared.mixes).map(|s| &s.chain).chain(self.shared.routes.iter().map(|r| &r.chain))
    }
    pub fn fx_remove(&self, k: StripKind, id: &str, index: usize) -> anyhow::Result<()> {
        let s = self.chain_ref(k, id)?;
        let old = { let mut c = lock(s.0); (index < c.len()).then(|| c.remove(index)) };
        std::thread::spawn(move || drop(old)); // unloading a plugin can be slow: neither here nor on the audio thread
        Ok(())
    }
    pub fn fx_replace(&self, k: StripKind, id: &str, index: usize, cfg: &FxCfg) -> anyhow::Result<()> {
        let s = self.chain_ref(k, id)?;
        if lock(s.0).get_mut(index).is_some_and(|e| e.update(cfg)) { return Ok(()); }
        let mut fx = build_effect(cfg, s.1 as f32)?;
        let old = { let mut c = lock(s.0); if index < c.len() { fx.set_enabled(c[index].enabled()); Some(std::mem::replace(&mut c[index], fx)) } else { None } };
        drop(old);
        Ok(())
    }
    /// Switch one effect on or off (bypass) while audio runs.
    pub fn fx_set_enabled(&self, k: StripKind, id: &str, index: usize, on: bool) -> anyhow::Result<()> {
        let s = self.chain_ref(k, id)?;
        if let Some(e) = lock(s.0).get_mut(index) { e.set_enabled(on); }
        Ok(())
    }
    /// The live plugin in a slot. `path` guards against slots that moved while a new engine is on its way.
    pub fn fx_plugin(&self, k: StripKind, id: &str, index: usize, path: &str) -> Option<Handle> { lock(self.chain_ref(k, id).ok()?.0).get(index)?.plugin().filter(|p| p.path == path) }
    /// A device in use disappeared since the last call: the engine must be rebuilt.
    pub fn device_lost(&self) -> bool { self.shared.lost.swap(false, Relaxed) }
    /// Sample rate a strip's effects run at.
    pub fn fx_rate(&self, k: StripKind, id: &str) -> Option<u32> { self.chain_ref(k, id).ok().map(|c| c.1) }

    /// Apply every setting that needs no rebuild: faders, mutes and effect switches.
    pub fn sync_live(&self, cfg: &Config) {
        let on = |chain: &Mutex<Vec<Box<dyn Effect>>>, flags: &[bool]| for (i, e) in lock(chain).iter_mut().enumerate() { e.set_enabled(flags.get(i).copied().unwrap_or(true)); };
        for c in &cfg.channels { if let Ok(s) = self.ch(&c.id) { s.volume.set(c.volume.max(0.0)); s.muted.store(c.muted, Relaxed); on(&s.chain, &c.fx_on); } }
        for m in &cfg.mixes { if let Ok(s) = self.mx(&m.id) { s.volume.set(m.volume.max(0.0)); s.muted.store(m.muted, Relaxed); on(&s.chain, &m.fx_on); } }
        for r in &cfg.routes { if let Ok(s) = self.rt(&r.channel, &r.mix) {
            if !s.blocked { s.gain.set(r.gain.max(0.0)); }
            s.muted.store(r.muted || !r.enabled.unwrap_or(r.gain > 0.0), Relaxed);
            on(&s.chain, &r.fx_on);
        } }
    }

    /// Peak since last call (peak-hold reset) plus drop/underrun counters. The monitor appears as kind "monitor".
    pub fn meters(&self) -> Vec<Meter> {
        let read = |kind, id: String, peak: &Peak, xruns| { let sides_db = peak.take().map(|p| 20.0 * p.max(1e-6).log10()); Meter { kind, id, peak_db: sides_db[0].max(sides_db[1]), sides_db, xruns } };
        let mut v = vec![];
        for s in &self.shared.channels { v.push(read("channel", s.id.clone(), &s.peak, s.dropped.load(Relaxed))); }
        for s in &self.shared.mixes { v.push(read("mix", s.id.clone(), &s.peak, s.dropped.load(Relaxed))); }
        for r in &self.shared.routes { v.push(read("route", format!("{}|{}", r.channel, r.mix), &r.peak, 0)); }
        v.push(read("monitor", "monitor".into(), &self.shared.monitor.peak, 0));
        v
    }

    /// Close every stream. Returns when the devices are released; the handle itself stays usable (but silent).
    pub fn stop(&self) {
        let r = lock(&self.running).take();
        if let Some((tx, join)) = r { let _ = tx.send(()); let _ = join.join(); }
    }
}
impl Drop for EngineHandle { fn drop(&mut self) { self.stop(); } }

// ---------------------------------------------------------------- stream construction

fn err_cb(sh: Arc<Shared>, who: String) -> impl FnMut(cpal::Error) + Send + 'static {
    move |e| {
        // cpal passes AUDCLNT_E_DEVICE_INVALIDATED (0x88890004) on as a plain OS error
        if matches!(e.kind(), cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated) || e.to_string().contains("-2004287484") { sh.lost.store(true, Relaxed); }
        // only the same message about the same device is held back: nothing else may be lost behind it
        static LAST: Mutex<Vec<(String, std::time::Instant)>> = Mutex::new(Vec::new());
        let text = format!("audio stream error on {who}: {e}");
        if let Ok(mut last) = LAST.lock() {
            last.retain(|(_, t)| t.elapsed().as_secs() < 30);
            if !last.iter().any(|(m, _)| *m == text) { crate::logfile::line(&text); last.push((text, std::time::Instant::now())); }
        }
    }
}

struct ChanOut { prod: Producer<f32> }

/// Feeds the soundboard into its channel at the pace of the clock, until dropped. Like a microphone it never pauses, so
/// what reads it never runs dry and the tail of an effect is heard to its end.
struct Feeder { stop: Arc<AtomicBool>, thread: Option<std::thread::JoinHandle<()>> }

impl Feeder {
    fn start(mut feed: impl FnMut(&[f32]) + Send + 'static) -> std::io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let ended = stop.clone();
        let thread = std::thread::Builder::new().name("soundboard".into()).spawn(move || {
            use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL};
            unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL); }
            let (t0, mut sent, mut buf) = (std::time::Instant::now(), 0u64, vec![0.0f32; CHUNK * 2]);
            while !ended.load(Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(5));
                let due = (t0.elapsed().as_nanos() * soundboard::RATE as u128 / 1_000_000_000) as u64;
                sent = sent.max(due.saturating_sub(soundboard::RATE as u64 / 10)); // the computer slept: do not catch up
                while sent < due {
                    let n = ((due - sent) as usize).min(CHUNK);
                    let block = &mut buf[..n * 2];
                    block.fill(0.0);
                    soundboard::board().render(block);
                    feed(block);
                    sent += n as u64;
                }
            }
        })?;
        Ok(Feeder { stop, thread: Some(thread) })
    }
}
impl Drop for Feeder { fn drop(&mut self) { self.stop.store(true, Relaxed); if let Some(t) = self.thread.take() { let _ = t.join(); } } }

fn build(cfg: &Config, sh: &Arc<Shared>, op: Opened) -> anyhow::Result<((Vec<cpal::Stream>, Vec<Feeder>), Vec<String>)> {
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
    let mut board = None;

    for (ci, c) in cfg.channels.iter().enumerate() {
        let mut outs_p = std::mem::take(&mut chan_prods[ci]);
        let nch = ins[ci].2 as usize;
        let sh2 = sh.clone();
        let mut scratch = vec![0.0f32; CHUNK * 2];
        let mut gain_prev = if c.muted { 0.0 } else { c.volume };
        let mut feed = move |data: &[f32]| {
            flush_denormals();
            let strip = &sh2.channels[ci];
            for chunk in data.chunks(CHUNK * nch) {
                let frames = chunk.len() / nch;
                let buf = &mut scratch[..frames * 2];
                for (i, fr) in chunk.chunks_exact(nch).enumerate() {
                    let (l, r) = if nch == 1 { (fr[0], fr[0]) } else { (fr[0], fr[1]) };
                    buf[i * 2] = l;
                    buf[i * 2 + 1] = r;
                }
                run_chain(&strip.chain, buf);
                let target = if strip.muted.load(Relaxed) { 0.0 } else { strip.volume.get() };
                apply_ramp(buf, &mut gain_prev, target);
                strip.peak.add(buf);
                for o in outs_p.iter_mut() {
                    if !push(&mut o.prod, buf) { strip.dropped.fetch_add(1, Relaxed); }
                }
            }
        };
        let Some(dev) = &ins[ci].0 else { board = Some(feed); continue };
        let conf: cpal::StreamConfig = match c.kind {
            SourceKind::Capture => dev.default_input_config()?.into(),
            SourceKind::Loopback => dev.default_output_config()?.into(),
        };
        match dev.build_input_stream(conf, move |data: &[f32], _: &cpal::InputCallbackInfo| feed(data), err_cb(sh.clone(), format!("channel '{}'", c.id)), None) {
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
            flush_denormals();
            let strip = &sh2.mixes[mi];
            for chunk in data.chunks_mut(CHUNK * nch) {
                let frames = chunk.len() / nch;
                let mix = &mut mixbuf[..frames * 2];
                mix.fill(0.0);
                for (k, (rd, ri, last_ur, _)) in readers.iter_mut().enumerate() {
                    let route = &sh2.routes[*ri];
                    let target = if route.muted.load(Relaxed) || route.blocked { 0.0 } else { route.gain.get() };
                    // most crosspoints of a table are off: keep their ring empty and skip the work
                    if target == 0.0 && route_gain_prev[k] == 0.0 { rd.flush(); continue; }
                    let t = &mut tmp[..frames * 2];
                    if !rd.read(t) { continue; } // still filling up after being off: nothing to mix yet
                    if rd.underruns > *last_ur { strip.dropped.fetch_add(rd.underruns - *last_ur, Relaxed); *last_ur = rd.underruns; }
                    run_chain(&route.chain, t); // effects on this crosspoint only
                    apply_ramp(t, &mut route_gain_prev[k], target);
                    route.peak.add(t);
                    for (d, s) in mix.iter_mut().zip(t.iter()) { *d += *s; }
                }
                run_chain(&strip.chain, mix);
                let target = if strip.muted.load(Relaxed) { 0.0 } else { strip.volume.get() };
                apply_ramp(mix, &mut gain_prev, target);
                for s in mix.iter_mut() { *s = s.clamp(-1.0, 1.0); }
                strip.peak.add(mix);
                if let Some(p) = mon_prod.as_mut() {
                    if sh2.monitor.mix.load(Relaxed) == mi { push(p, mix); }
                }
                for (i, fr) in chunk.chunks_exact_mut(nch).enumerate() {
                    fr.fill(0.0);
                    if nch == 1 { fr[0] = 0.5 * (mix[i * 2] + mix[i * 2 + 1]); }
                    else { fr[0] = mix[i * 2]; fr[1] = mix[i * 2 + 1]; }
                }
            }
        };
        let conf: cpal::StreamConfig = outs[mi].0.default_output_config()?.into();
        match outs[mi].0.build_output_stream(conf, cb, err_cb(sh.clone(), format!("mix '{}'", m.id)), None) {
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
                if sel < readers.len() && !mon_blocked[sel] { let _ = readers[sel].read(t); } else { t.fill(0.0); }
                let target = if mon.muted.load(Relaxed) { 0.0 } else { mon.volume.get() };
                apply_ramp(t, &mut gain_prev, target);
                for s in t.iter_mut() { *s = s.clamp(-1.0, 1.0); }
                mon.peak.add(t);
                for (i, fr) in chunk.chunks_exact_mut(nch).enumerate() {
                    fr.fill(0.0);
                    if nch == 1 { fr[0] = 0.5 * (t[i * 2] + t[i * 2 + 1]); } else { fr[0] = t[i * 2]; fr[1] = t[i * 2 + 1]; }
                }
            }
        };
        let conf: cpal::StreamConfig = dev.default_output_config()?.into();
        match dev.build_output_stream(conf, cb, err_cb(sh.clone(), "monitor".into()), None) {
            Ok(s) => streams.push(s),
            Err(e) => failures.push(format!("monitor: cannot open device: {e}")),
        }
    }

    // Start outputs first so they are ready to pull when inputs begin to push.
    for s in streams.iter().rev() { if let Err(e) = s.play() { failures.push(format!("cannot start a stream: {e}")); } }
    let feeder = board.and_then(|feed| Feeder::start(feed).map_err(|e| failures.push(format!("soundboard: {e}"))).ok());
    Ok(((streams, feeder.into_iter().collect()), failures))
}

/// Run a strip's effects. Others hold the chain for microseconds (adding, switching, looking a plugin up): waiting
/// that long is inaudible, passing a block unprocessed is not. Gives up after 1.5 ms so audio never stalls.
fn run_chain(chain: &Mutex<Vec<Box<dyn Effect>>>, buf: &mut [f32]) {
    let mut waiting = None;
    let mut chain = loop {
        if let Ok(g) = chain.try_lock() { break g; }
        if waiting.get_or_insert_with(std::time::Instant::now).elapsed() > std::time::Duration::from_micros(1500) { return; }
        std::hint::spin_loop();
    };
    for e in chain.iter_mut() { e.process(buf); }
}

/// Push a whole block or nothing.
fn push(p: &mut Producer<f32>, b: &[f32]) -> bool {
    match p.write_chunk_uninit(b.len()) { Ok(c) => { c.fill_from_iter(b.iter().copied()); true } Err(_) => false }
}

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
    fn peaks_are_kept_per_side_until_read() {
        let p = Peak::default();
        p.add(&[0.1, -0.5, -0.3, 0.2]);
        p.add(&[0.2, 0.0]);
        assert_eq!(p.take(), [0.3, 0.5]);
        assert_eq!(p.take(), [0.0, 0.0]);
    }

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
