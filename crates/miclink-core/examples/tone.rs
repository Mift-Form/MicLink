//! Plays a quiet 440 Hz tone on the default output for N seconds (default 20) through WASAPI, to test per-app routing.
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

fn main() {
    let secs: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(20);
    let host = cpal::default_host();
    let dev = host.default_output_device().expect("no default output");
    let cfg = dev.default_output_config().expect("config");
    let (rate, ch) = (cfg.sample_rate() as f32, cfg.channels() as usize);
    println!("tone pid {} on {}", std::process::id(), dev.description().map(|d| d.name().to_string()).unwrap_or_default());
    let mut t = 0f32;
    let stream = dev
        .build_output_stream(cfg.into(), move |data: &mut [f32], _: &cpal::OutputCallbackInfo| {
            for fr in data.chunks_mut(ch) {
                let v = 0.12 * (2.0 * std::f32::consts::PI * 440.0 * t / rate).sin();
                t += 1.0;
                for s in fr { *s = v; }
            }
        }, |e| eprintln!("{e}"), None)
        .expect("stream");
    stream.play().unwrap();
    std::thread::sleep(std::time::Duration::from_secs(secs));
}
