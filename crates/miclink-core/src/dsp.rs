//! Real-time safe DSP. All processing is on interleaved stereo f32 buffers; no allocation in `process`.
use crate::config::{BandCfg, BandKind, FxCfg};
use std::f32::consts::PI;

pub trait Effect: Send {
    fn prepare(&mut self, sample_rate: f32);
    /// Serialized plugin state (VST3 only).
    fn save_state(&mut self) -> Option<Vec<u8>> { None }
    /// Handle to the live plugin, to open its editor (VST3 only).
    fn vst3_plugin(&self) -> Option<std::sync::Arc<std::sync::Mutex<vst3_host::Plugin>>> { None }
    /// Bypass switch: a disabled effect passes audio through untouched.
    fn set_enabled(&mut self, _on: bool) {}
    fn enabled(&self) -> bool { true }
    /// `buf` is interleaved stereo (L,R,L,R...).
    fn process(&mut self, buf: &mut [f32]);
}

pub fn db_to_lin(db: f32) -> f32 { 10f32.powf(db / 20.0) }
pub fn lin_to_db(x: f32) -> f32 { 20.0 * x.max(1e-9).log10() }

/// Build an effect from config. Vst3 isn't hosted yet.
pub fn build_effect(cfg: &FxCfg, sample_rate: f32) -> anyhow::Result<Box<dyn Effect>> {
    let mut fx: Box<dyn Effect> = match cfg {
        FxCfg::Gain { db } => Box::new(GainFx { g: db_to_lin(*db) }),
        FxCfg::Eq { bands } => Box::new(Eq::new(bands)),
        FxCfg::Gate { threshold_db, release_ms } => Box::new(Gate::new(*threshold_db, *release_ms)),
        FxCfg::Compressor { threshold_db, ratio, attack_ms, release_ms, makeup_db } => {
            Box::new(Compressor::new(*threshold_db, *ratio, *attack_ms, *release_ms, *makeup_db))
        }
        FxCfg::Vst3 { path, state } => return Ok(Box::new(Switchable { inner: Box::new(crate::vst3::Vst3Fx::load(path, state.as_deref(), sample_rate)?), on: true })),
    };
    fx.prepare(sample_rate);
    Ok(Box::new(Switchable { inner: fx, on: true }))
}

/// Wraps every effect so it can be switched off without removing it.
struct Switchable { inner: Box<dyn Effect>, on: bool }
impl Effect for Switchable {
    fn prepare(&mut self, sr: f32) { self.inner.prepare(sr) }
    fn process(&mut self, buf: &mut [f32]) { if self.on { self.inner.process(buf) } }
    fn save_state(&mut self) -> Option<Vec<u8>> { self.inner.save_state() }
    fn vst3_plugin(&self) -> Option<std::sync::Arc<std::sync::Mutex<vst3_host::Plugin>>> { self.inner.vst3_plugin() }
    fn set_enabled(&mut self, on: bool) { self.on = on }
    fn enabled(&self) -> bool { self.on }
}

struct GainFx { g: f32 }
impl Effect for GainFx {
    fn prepare(&mut self, _: f32) {}
    fn process(&mut self, buf: &mut [f32]) { for s in buf { *s *= self.g; } }
}

#[derive(Clone, Copy, Default)]
struct Coef { b0: f32, b1: f32, b2: f32, a1: f32, a2: f32 }

#[derive(Clone, Copy, Default)]
struct State { z1: f32, z2: f32 }

impl Coef {
    /// RBJ audio-EQ-cookbook biquad.
    fn design(b: &BandCfg, fs: f32) -> Coef {
        let f = b.freq.clamp(10.0, fs * 0.49);
        let q = b.q.max(0.1);
        let a = 10f32.powf(b.gain_db / 40.0);
        let w = 2.0 * PI * f / fs;
        let (sw, cw) = w.sin_cos();
        let alpha = sw / (2.0 * q);
        let (b0, b1, b2, a0, a1, a2) = match b.kind {
            BandKind::Peak => (1.0 + alpha * a, -2.0 * cw, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cw, 1.0 - alpha / a),
            BandKind::LowPass => ((1.0 - cw) / 2.0, 1.0 - cw, (1.0 - cw) / 2.0, 1.0 + alpha, -2.0 * cw, 1.0 - alpha),
            BandKind::HighPass => ((1.0 + cw) / 2.0, -(1.0 + cw), (1.0 + cw) / 2.0, 1.0 + alpha, -2.0 * cw, 1.0 - alpha),
            BandKind::LowShelf => {
                let s = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cw + s),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cw),
                    a * ((a + 1.0) - (a - 1.0) * cw - s),
                    (a + 1.0) + (a - 1.0) * cw + s,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cw),
                    (a + 1.0) + (a - 1.0) * cw - s,
                )
            }
            BandKind::HighShelf => {
                let s = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cw + s),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cw),
                    a * ((a + 1.0) + (a - 1.0) * cw - s),
                    (a + 1.0) - (a - 1.0) * cw + s,
                    2.0 * ((a - 1.0) - (a + 1.0) * cw),
                    (a + 1.0) - (a - 1.0) * cw - s,
                )
            }
        };
        Coef { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
    }
    /// Transposed direct form II.
    #[inline]
    fn tick(&self, s: &mut State, x: f32) -> f32 {
        let y = self.b0 * x + s.z1;
        s.z1 = self.b1 * x - self.a1 * y + s.z2;
        s.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

pub struct Eq { bands: Vec<BandCfg>, coefs: Vec<Coef>, st: Vec<[State; 2]> }
impl Eq {
    pub fn new(bands: &[BandCfg]) -> Self {
        Eq { bands: bands.to_vec(), coefs: vec![Coef::default(); bands.len()], st: vec![[State::default(); 2]; bands.len()] }
    }
}
impl Effect for Eq {
    fn prepare(&mut self, fs: f32) {
        for (c, b) in self.coefs.iter_mut().zip(&self.bands) { *c = Coef::design(b, fs); }
    }
    fn process(&mut self, buf: &mut [f32]) {
        for fr in buf.chunks_exact_mut(2) {
            for (c, s) in self.coefs.iter().zip(self.st.iter_mut()) {
                fr[0] = c.tick(&mut s[0], fr[0]);
                fr[1] = c.tick(&mut s[1], fr[1]);
            }
        }
    }
}

fn time_coef(ms: f32, fs: f32) -> f32 { (-1.0 / (ms.max(0.01) * 0.001 * fs)).exp() }

pub struct Gate { thr: f32, rel_ms: f32, rel: f32, env: f32, gain: f32, fs: f32 }
impl Gate {
    pub fn new(threshold_db: f32, release_ms: f32) -> Self {
        Gate { thr: db_to_lin(threshold_db), rel_ms: release_ms, rel: 0.0, env: 0.0, gain: 0.0, fs: 48000.0 }
    }
}
impl Effect for Gate {
    fn prepare(&mut self, fs: f32) { self.fs = fs; self.rel = time_coef(self.rel_ms, fs); }
    fn process(&mut self, buf: &mut [f32]) {
        let atk = time_coef(2.0, self.fs); // fast open, avoids clipping first syllable
        for fr in buf.chunks_exact_mut(2) {
            let lvl = fr[0].abs().max(fr[1].abs());
            self.env = if lvl > self.env { lvl } else { self.env * self.rel };
            let target = if self.env >= self.thr { 1.0 } else { 0.0 };
            let c = if target > self.gain { atk } else { self.rel };
            self.gain = target + (self.gain - target) * c;
            fr[0] *= self.gain;
            fr[1] *= self.gain;
        }
    }
}

pub struct Compressor { thr_db: f32, ratio: f32, atk_ms: f32, rel_ms: f32, makeup: f32, atk: f32, rel: f32, env_db: f32 }
impl Compressor {
    pub fn new(thr_db: f32, ratio: f32, atk_ms: f32, rel_ms: f32, makeup_db: f32) -> Self {
        Compressor { thr_db, ratio: ratio.max(1.0), atk_ms, rel_ms, makeup: db_to_lin(makeup_db), atk: 0.0, rel: 0.0, env_db: -120.0 }
    }
}
impl Effect for Compressor {
    fn prepare(&mut self, fs: f32) { self.atk = time_coef(self.atk_ms, fs); self.rel = time_coef(self.rel_ms, fs); }
    fn process(&mut self, buf: &mut [f32]) {
        for fr in buf.chunks_exact_mut(2) {
            let l = lin_to_db(fr[0].abs().max(fr[1].abs()));
            let c = if l > self.env_db { self.atk } else { self.rel };
            self.env_db = l + (self.env_db - l) * c;
            let over = self.env_db - self.thr_db;
            let red_db = if over > 0.0 { over * (1.0 - 1.0 / self.ratio) } else { 0.0 };
            let g = db_to_lin(-red_db) * self.makeup;
            fr[0] *= g;
            fr[1] *= g;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, fs: f32, n: usize, amp: f32) -> Vec<f32> {
        (0..n).flat_map(|i| { let v = amp * (2.0 * PI * freq * i as f32 / fs).sin(); [v, v] }).collect()
    }
    fn rms(b: &[f32]) -> f32 { (b.iter().map(|x| x * x).sum::<f32>() / b.len() as f32).sqrt() }

    #[test]
    fn eq_peak_boosts_target_freq_only() {
        let fs = 48000.0;
        let band = BandCfg { kind: BandKind::Peak, freq: 1000.0, gain_db: 12.0, q: 1.0 };
        let mut at = build_effect(&FxCfg::Eq { bands: vec![band] }, fs).unwrap();
        let mut far = build_effect(&FxCfg::Eq { bands: vec![band] }, fs).unwrap();
        let mut a = sine(1000.0, fs, 48000, 0.1);
        let mut b = sine(100.0, fs, 48000, 0.1);
        at.process(&mut a);
        far.process(&mut b);
        let boost = lin_to_db(rms(&a[24000..]) / (0.1 / 2f32.sqrt()));
        assert!((boost - 12.0).abs() < 0.5, "boost at 1k = {boost} dB");
        let off = lin_to_db(rms(&b[24000..]) / (0.1 / 2f32.sqrt()));
        assert!(off.abs() < 0.5, "100 Hz should be ~untouched, got {off} dB");
    }

    #[test]
    fn highpass_cuts_low_freq() {
        let fs = 48000.0;
        let band = BandCfg { kind: BandKind::HighPass, freq: 200.0, gain_db: 0.0, q: 0.707 };
        let mut fx = build_effect(&FxCfg::Eq { bands: vec![band] }, fs).unwrap();
        let mut b = sine(30.0, fs, 48000, 0.5);
        fx.process(&mut b);
        assert!(rms(&b[24000..]) < 0.5 / 2f32.sqrt() * 0.05);
    }

    #[test]
    fn gate_closes_below_threshold() {
        let fs = 48000.0;
        let mut g = build_effect(&FxCfg::Gate { threshold_db: -30.0, release_ms: 50.0 }, fs).unwrap();
        let mut quiet = sine(440.0, fs, 48000, 0.001);
        g.process(&mut quiet);
        assert!(rms(&quiet[24000..]) < 1e-5);
        let mut loud = sine(440.0, fs, 48000, 0.5);
        g.process(&mut loud);
        assert!(rms(&loud[24000..]) > 0.3);
    }

    #[test]
    fn compressor_reduces_level() {
        let fs = 48000.0;
        let mut c = build_effect(&FxCfg::Compressor { threshold_db: -20.0, ratio: 4.0, attack_ms: 1.0, release_ms: 50.0, makeup_db: 0.0 }, fs).unwrap();
        let mut s = sine(440.0, fs, 48000, 0.8);
        c.process(&mut s);
        assert!(rms(&s[24000..]) < 0.8 / 2f32.sqrt() * 0.6);
    }

    #[test]
    fn vst3_is_a_clear_error() {
        assert!(build_effect(&FxCfg::Vst3 { path: "x.vst3".into(), state: None }, 48000.0).is_err());
    }
}

/// Magnitude response (dB) of a chain of EQ bands at `f` Hz, for drawing the curve.
pub fn eq_response_db(bands: &[BandCfg], fs: f32, f: f32) -> f32 {
    let w = 2.0 * PI * f / fs;
    let (sw, cw) = w.sin_cos();
    let (s2, c2) = (2.0 * w).sin_cos();
    bands.iter().map(|b| {
        let c = Coef::design(b, fs);
        let (nr, ni) = (c.b0 + c.b1 * cw + c.b2 * c2, -(c.b1 * sw + c.b2 * s2));
        let (dr, di) = (1.0 + c.a1 * cw + c.a2 * c2, -(c.a1 * sw + c.a2 * s2));
        10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-12)).max(1e-12).log10()
    }).sum()
}
