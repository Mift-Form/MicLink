use miclink_core::config::{BandCfg, BandKind};

fn main() {
    for a in miclink_core::policy::window_apps().into_iter().take(8) {
        match miclink_core::policy::icon_rgba(&a.path, 64) {
            Some((w, h, px)) => {
                let opaque = px.chunks_exact(4).filter(|p| p[3] > 200).count();
                let any = px.chunks_exact(4).filter(|p| p[3] > 0).count();
                println!("{:<22} {}x{}  visible px {:>5} (opaque {:>5})  {}", a.name, w, h, any, opaque, a.path);
            }
            None => println!("{:<22} NO ICON  {}", a.name, a.path),
        }
    }
    let band = BandCfg { kind: BandKind::Peak, freq: 1000.0, gain_db: 12.0, q: 1.0 };
    println!("EQ +12 dB @1k -> {:.2} dB at 1 kHz, {:.2} dB at 100 Hz", miclink_core::dsp::eq_response_db(&[band], 48000.0, 1000.0), miclink_core::dsp::eq_response_db(&[band], 48000.0, 100.0));
}
