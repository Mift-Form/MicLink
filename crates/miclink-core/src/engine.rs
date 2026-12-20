//! Audio engine: capture channels -> per-channel FX -> (channel x mix) crosspoint gains -> mix FX -> output device.
//!
//! Each device runs on its own WASAPI clock. A channel's callback pushes processed stereo audio into one
//! lock-free ring per route; the mix callback pulls through a `DriftReader` (adaptive resampler).
//! Audio callbacks never allocate, lock or log. Controls are atomics.
use crate::config::{Config, SourceKind};
use crate::devices;
use crate::dsp::{build_effect, Effect};
use crate::resample::DriftReader;
use cpal::traits::{DeviceTrait, StreamTrait};
use rtrb::{Producer, RingBuffer};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{mpsc, Arc};

const CHUNK: usize = 1024; // frames processed per inner block
/// Target buffered audio between a capture device and an output device.
const TARGET_LATENCY_MS: usize = 20;

#[derive(Default)]
struct AF(AtomicU32);
impl AF {
    fn new(v: f32) -> Self { AF(AtomicU32::new(v.to_bits())) }
    fn get(&self) -> f32 { f32::from_bits(self.0.load(Relaxed)) }
    fn set(&self, v: f32) { self.0.store(v.to_bits(), Relaxed) }
    /// Atomic max (peak hold); only used with one writer.
    fn max(&self, v: f32) { if v > self.get() { self.set(v) } }
    fn take(&self) -> f32 { f32::from_bits(self.0.swap(0, Relaxed)) }
}

struct Strip { id: String, volume: AF, muted: AtomicBool, peak: AF, dropped: AtomicU64 }
struct Route { channel: String, mix: String, gain: AF, muted: AtomicBool }

struct Shared {
    channels: Vec<Strip>,
    mixes: Vec<Strip>,
    routes: Vec<Route>,
}

#[derive(Clone, Debug)]
pub struct Meter { pub kind: &'static str, pub id: String, pub peak_db: f32, pub xruns: u64 }

pub struct Engine;

pub struct EngineHandle {
    shared: Arc<Shared>,
    stop: Option<mpsc::Sender<()>>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl Engine {
    /// Open all devices and start streaming. Returns once every stream is running (or failed).
    pub fn start(cfg: &Config) -> anyhow::Result<EngineHandle> {
        cfg.validate()?;
        let shared = Arc::new(Shared {
            channels: cfg.channels.iter().map(|c| Strip { id: c.id.clone(), volume: AF::new(c.volume), muted: c.muted.into(), peak: AF::new(0.0), dropped: 0.into() }).collect(),
            mixes: cfg.mixes.iter().map(|m| Strip { id: m.id.clone(), volume: AF::new(m.volume), muted: m.muted.into(), peak: AF::new(0.0), dropped: 0.into() }).collect(),
            routes: cfg.routes.iter().map(|r| Route { channel: r.channel.clone(), mix: r.mix.clone(), gain: AF::new(r.gain), muted: r.muted.into() }).collect(),
        });
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let cfg = cfg.clone();
        let sh = shared.clone();
        // cpal streams are not Send: they live and die on this thread.
        let join = std::thread::Builder::new().name("miclink-engine".into()).spawn(move || {
            match build(&cfg, &sh) {
                Ok(streams) => {
                    let _ = ready_tx.send(Ok(()));
                    let _ = stop_rx.recv(); // park until stop (or handle dropped)
                    drop(streams);
                }
                Err(e) => { let _ = ready_tx.send(Err(format!("{e:#}"))); }
            }
        })?;
        match ready_rx.recv()? {
            Ok(()) => Ok(EngineHandle { shared, stop: Some(stop_tx), join: Some(join) }),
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
    fn rt(&self, ch: &str, mix: &str) -> anyhow::Result<&Route> {
        self.shared.routes.iter().find(|r| r.channel == ch && r.mix == mix)
            .ok_or_else(|| anyhow::anyhow!("no route {ch} -> {mix} (routes are fixed at start)"))
    }
    pub fn set_channel_volume(&self, id: &str, v: f32) -> anyhow::Result<()> { self.ch(id)?.volume.set(v.max(0.0)); Ok(()) }
    pub fn set_channel_mute(&self, id: &str, m: bool) -> anyhow::Result<()> { self.ch(id)?.muted.store(m, Relaxed); Ok(()) }
    pub fn set_mix_volume(&self, id: &str, v: f32) -> anyhow::Result<()> { self.mx(id)?.volume.set(v.max(0.0)); Ok(()) }
    pub fn set_mix_mute(&self, id: &str, m: bool) -> anyhow::Result<()> { self.mx(id)?.muted.store(m, Relaxed); Ok(()) }
    pub fn set_route_gain(&self, ch: &str, mix: &str, v: f32) -> anyhow::Result<()> { self.rt(ch, mix)?.gain.set(v.max(0.0)); Ok(()) }
    pub fn set_route_mute(&self, ch: &str, mix: &str, m: bool) -> anyhow::Result<()> { self.rt(ch, mix)?.muted.store(m, Relaxed); Ok(()) }

    /// Peak since last call (peak-hold reset) plus drop/underrun counters.
    pub fn meters(&self) -> Vec<Meter> {
        let to_db = |p: f32| 20.0 * p.max(1e-6).log10();
        let mut v = vec![];
        for s in &self.shared.channels { v.push(Meter { kind: "channel", id: s.id.clone(), peak_db: to_db(s.peak.take()), xruns: s.dropped.load(Relaxed) }); }
        for s in &self.shared.mixes { v.push(Meter { kind: "mix", id: s.id.clone(), peak_db: to_db(s.peak.take()), xruns: s.dropped.load(Relaxed) }); }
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

fn build(cfg: &Config, sh: &Arc<Shared>) -> anyhow::Result<Vec<cpal::Stream>> {
    // Open all devices first so we know the rates.
    struct InDev { dev: cpal::Device, rate: u32, ch: u16 }
    struct OutDev { dev: cpal::Device, rate: u32, ch: u16 }
    let mut ins = vec![];
    for c in &cfg.channels {
        let (dev, sc) = match c.kind {
            SourceKind::Capture => { let d = devices::find(c.device.as_deref(), false)?; let s = d.default_input_config()?; (d, s) }
            SourceKind::Loopback => { let d = devices::find(c.device.as_deref(), true)?; let s = d.default_output_config()?; (d, s) }
        };
        anyhow::ensure!(sc.sample_format() == cpal::SampleFormat::F32, "channel '{}': device format {:?} not supported yet (need f32)", c.id, sc.sample_format());
        ins.push(InDev { dev, rate: sc.sample_rate(), ch: sc.channels() });
    }
    let mut outs = vec![];
    for m in &cfg.mixes {
        let d = devices::find(m.device.as_deref(), true)?;
        let sc = d.default_output_config()?;
        anyhow::ensure!(sc.sample_format() == cpal::SampleFormat::F32, "mix '{}': device format {:?} not supported yet (need f32)", m.id, sc.sample_format());
        outs.push(OutDev { dev: d, rate: sc.sample_rate(), ch: sc.channels() });
    }

    // One ring per route.
    let mut chan_prods: Vec<Vec<ChanOut>> = (0..cfg.channels.len()).map(|_| vec![]).collect();
    let mut mix_readers: Vec<Vec<(DriftReader, usize, u64)>> = (0..cfg.mixes.len()).map(|_| vec![]).collect();
    for (ri, r) in cfg.routes.iter().enumerate() {
        let ci = cfg.channels.iter().position(|c| c.id == r.channel).unwrap();
        let mi = cfg.mixes.iter().position(|m| m.id == r.mix).unwrap();
        let in_rate = ins[ci].rate;
        let cap = (in_rate as usize / 2) * 2; // 0.5 s of stereo samples
        let (prod, cons) = RingBuffer::new(cap);
        chan_prods[ci].push(ChanOut { prod });
        let target = in_rate as usize * TARGET_LATENCY_MS / 1000;
        mix_readers[mi].push((DriftReader::new(cons, in_rate, outs[mi].rate, target), ri, 0));
    }

    let mut streams = vec![];

    for (ci, c) in cfg.channels.iter().enumerate() {
        let mut fx: Vec<Box<dyn Effect>> = c.fx.iter().map(|f| build_effect(f, ins[ci].rate as f32)).collect::<Result<_, _>>()
            .map_err(|e| anyhow::anyhow!("channel '{}': {e}", c.id))?;
        let mut outs_p = std::mem::take(&mut chan_prods[ci]);
        let nch = ins[ci].ch as usize;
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
                for e in fx.iter_mut() { e.process(buf); }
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
            SourceKind::Capture => ins[ci].dev.default_input_config()?.into(),
            SourceKind::Loopback => ins[ci].dev.default_output_config()?.into(),
        };
        let s = ins[ci].dev.build_input_stream(conf, cb, err_cb(format!("channel '{}'", c.id)), None)
            .map_err(|e| anyhow::anyhow!("channel '{}': cannot open device: {e}", c.id))?;
        streams.push(s);
    }

    for (mi, m) in cfg.mixes.iter().enumerate() {
        let mut fx: Vec<Box<dyn Effect>> = m.fx.iter().map(|f| build_effect(f, outs[mi].rate as f32)).collect::<Result<_, _>>()
            .map_err(|e| anyhow::anyhow!("mix '{}': {e}", m.id))?;
        let mut readers = std::mem::take(&mut mix_readers[mi]);
        let mut route_gain_prev: Vec<f32> = readers.iter().map(|(_, ri, _)| { let r = &cfg.routes[*ri]; if r.muted { 0.0 } else { r.gain } }).collect();
        let nch = outs[mi].ch as usize;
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
                for (k, (rd, ri, last_ur)) in readers.iter_mut().enumerate() {
                    let t = &mut tmp[..frames * 2];
                    rd.read(t);
                    if rd.underruns > *last_ur { strip.dropped.fetch_add(rd.underruns - *last_ur, Relaxed); *last_ur = rd.underruns; }
                    let route = &sh2.routes[*ri];
                    let target = if route.muted.load(Relaxed) { 0.0 } else { route.gain.get() };
                    apply_ramp(t, &mut route_gain_prev[k], target);
                    for (d, s) in mix.iter_mut().zip(t.iter()) { *d += *s; }
                }
                for e in fx.iter_mut() { e.process(mix); }
                let target = if strip.muted.load(Relaxed) { 0.0 } else { strip.volume.get() };
                apply_ramp(mix, &mut gain_prev, target);
                for s in mix.iter_mut() { *s = s.clamp(-1.0, 1.0); }
                strip.peak.max(peak_of(mix));
                for (i, fr) in chunk.chunks_exact_mut(nch).enumerate() {
                    fr.fill(0.0);
                    if nch == 1 { fr[0] = 0.5 * (mix[i * 2] + mix[i * 2 + 1]); }
                    else { fr[0] = mix[i * 2]; fr[1] = mix[i * 2 + 1]; }
                }
            }
        };
        let conf: cpal::StreamConfig = outs[mi].dev.default_output_config()?.into();
        let s = outs[mi].dev.build_output_stream(conf, cb, err_cb(format!("mix '{}'", m.id)), None)
            .map_err(|e| anyhow::anyhow!("mix '{}': cannot open device: {e}", m.id))?;
        streams.push(s);
    }

    // Start outputs first so they are ready to pull when inputs begin to push.
    for s in streams.iter().rev() { s.play()?; }
    Ok(streams)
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
