use vst3_host::prelude::*;
fn run(set: Option<f64>) -> f32 {
    let p = r"C:\Program Files\Common Files\VST3\Elgato\ElgatoEq.vst3";
    let mut host = Vst3Host::builder().sample_rate(48000.0).block_size(1024).build().unwrap();
    let mut pl = host.load_plugin(p).unwrap();
    pl.start_processing().unwrap();
    if let Some(v) = set {
        // Band 2: peak-ish, frequency & gain
        pl.update_parameters(|u| { u.set(917724590, v); u.set(1721727117, 0.3); u.set(1344253783, 0.0); Ok(()) }).unwrap();
    }
    let n = 1024;
    let mut b = AudioBuffers::new(2, 2, n, 48000.0);
    let mut rms_out = 0.0f64; let mut cnt = 0;
    for blk in 0..40 {
        for i in 0..n { let v = 0.1 * (2.0 * std::f32::consts::PI * 1000.0 * (blk * n + i) as f32 / 48000.0).sin(); b.inputs[0][i] = v; b.inputs[1][i] = v; }
        pl.process_audio(&mut b).unwrap();
        if blk > 20 { for i in 0..n { rms_out += (b.outputs[0][i] as f64).powi(2); cnt += 1; } }
    }
    (rms_out / cnt as f64).sqrt() as f32
}
#[test]
fn param_changes_audio() {
    if !std::path::Path::new(r"C:\Program Files\Common Files\VST3\Elgato\ElgatoEq.vst3").exists() { eprintln!("skip: Elgato EQ not installed"); return; }
    let base = run(None); let lo = run(Some(0.0)); let hi = run(Some(1.0));
    println!("rms default {base:.5}  gain=0.0 {lo:.5}  gain=1.0 {hi:.5}");
    assert!((hi - lo).abs() > 0.005 * base, "parameters do not reach the DSP");
}
