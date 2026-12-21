//! Drift-compensating reader: pulls stereo frames from a ring written by another device's clock.
//! Two different audio devices never run at exactly the same rate, so the read ratio is nudged
//! by how full the ring is (a tiny P-controller) to keep latency constant without clicks.
use rtrb::Consumer;

pub struct DriftReader {
    cons: Consumer<f32>,
    base_ratio: f64, // in_rate / out_rate
    target: f64,     // desired fill, in samples
    prev: [f32; 2],
    next: [f32; 2],
    pos: f64,
    primed: bool,
    pub underruns: u64,
}

impl DriftReader {
    pub fn new(cons: Consumer<f32>, in_rate: u32, out_rate: u32, target_frames: usize) -> Self {
        DriftReader {
            cons,
            base_ratio: in_rate as f64 / out_rate as f64,
            target: (target_frames * 2) as f64,
            prev: [0.0; 2],
            next: [0.0; 2],
            pos: 1.0,
            primed: false,
            underruns: 0,
        }
    }

    /// Drop everything buffered and wait to re-prime (used when switching which mix is monitored).
    pub fn flush(&mut self) {
        let n = self.cons.slots();
        if let Ok(c) = self.cons.read_chunk(n) { c.commit_all(); }
        self.primed = false;
        self.pos = 1.0;
    }

    fn pop_frame(&mut self) -> Option<[f32; 2]> {
        if self.cons.slots() < 2 { return None; }
        Some([self.cons.pop().ok()?, self.cons.pop().ok()?])
    }

    /// Fill `out` (interleaved stereo) with resampled audio; silence on underrun.
    /// `false` while the buffer is still filling up (then `out` is silent).
    pub fn read(&mut self, out: &mut [f32]) -> bool {
        // Wait until the ring has built up its target latency, then play.
        if !self.primed {
            if (self.cons.slots() as f64) < self.target { out.fill(0.0); return false; }
            self.primed = true;
        }
        let fill = self.cons.slots() as f64;
        // +-0.5% max correction; slow and smooth so pitch shift is inaudible.
        let corr = ((fill - self.target) / self.target.max(1.0)).clamp(-1.0, 1.0) * 0.005;
        let ratio = self.base_ratio * (1.0 + corr);
        for fr in out.chunks_exact_mut(2) {
            while self.pos >= 1.0 {
                match self.pop_frame() {
                    Some(f) => { self.prev = self.next; self.next = f; self.pos -= 1.0; }
                    None => { self.underruns += 1; self.primed = false; fr.fill(0.0); self.pos = 1.0; break; }
                }
            }
            if !self.primed { fr.fill(0.0); continue; }
            let t = self.pos as f32;
            fr[0] = self.prev[0] + (self.next[0] - self.prev[0]) * t;
            fr[1] = self.prev[1] + (self.next[1] - self.prev[1]) * t;
            self.pos += ratio;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtrb::RingBuffer;

    #[test]
    fn same_rate_is_transparent() {
        let (mut p, c) = RingBuffer::new(16384);
        let mut r = DriftReader::new(c, 48000, 48000, 256);
        for i in 0..4000 { let v = (i as f32) * 1e-4; p.push(v).unwrap(); p.push(-v).unwrap(); }
        let mut out = vec![0.0; 2000];
        r.read(&mut out);
        // After the 1-frame interpolation lag, output follows the ramp monotonically.
        for w in out[8..].chunks_exact(2).collect::<Vec<_>>().windows(2) { assert!(w[1][0] >= w[0][0]); }
        assert_eq!(r.underruns, 0);
    }

    #[test]
    fn upsampling_44k_to_48k_consumes_fewer_frames() {
        let (mut p, c) = RingBuffer::new(1 << 16);
        let mut r = DriftReader::new(c, 44100, 48000, 256);
        for _ in 0..20000 { p.push(0.1).unwrap(); p.push(0.1).unwrap(); }
        let before = r.cons.slots();
        let mut out = vec![0.0; 2 * 4800];
        r.read(&mut out);
        let used = (before - r.cons.slots()) / 2;
        assert!((used as i64 - 4410).abs() < 60, "consumed {used} frames for 4800 out");
    }

    #[test]
    fn underrun_gives_silence_and_counts() {
        let (mut p, c) = RingBuffer::new(4096);
        let mut r = DriftReader::new(c, 48000, 48000, 64);
        for _ in 0..200 { p.push(0.5).unwrap(); p.push(0.5).unwrap(); }
        let mut out = vec![0.0; 2 * 1000];
        r.read(&mut out);
        assert!(r.underruns >= 1);
        assert!(out[out.len() - 2..].iter().all(|&x| x == 0.0));
    }
}
