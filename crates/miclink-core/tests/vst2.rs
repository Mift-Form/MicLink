//! Runs the VST2 host against a plugin built with an independent implementation of the interface.
use miclink_core::dsp::Effect;
use miclink_core::plugin::{scan, Format, Plugin, PluginFx};

fn dll() -> std::path::PathBuf {
    // cargo builds the example DLL into <target>/<profile>/examples; where the test itself runs depends on the cargo version
    let exe = std::env::current_exe().unwrap();
    let p = exe.ancestors().map(|a| a.join("examples").join("vst2_testplug.dll")).find(|p| p.exists()).unwrap_or_default();
    assert!(p.exists(), "the example vst2_testplug was not built");
    p
}
fn level(fx: &mut PluginFx) -> f32 { let mut b = vec![0.1f32; 960]; fx.process(&mut b); assert_eq!(b[0], b[959]); b[500] }

#[test]
fn hosts_a_vst2_plugin() {
    let path = dll().to_string_lossy().into_owned();
    let h = Plugin::load(Format::Vst2, &path, None, 48000.0).unwrap();
    assert_eq!(h.name, "MicLink Test Gain");
    let p = h.params();
    assert_eq!((p.len(), p[0].name.as_str(), p[0].text.as_str()), (1, "Gain", "100.0 %"));
    let mut fx = PluginFx(h.clone());
    assert!((level(&mut fx) - 0.1).abs() < 1e-6);
    assert!(h.take_changed_state().is_none(), "nothing changed yet");
    h.set_param(0, 1.0);
    assert!((level(&mut fx) - 0.2).abs() < 1e-6, "parameter reaches the audio");
    assert_eq!(h.params()[0].text, "200.0 %");
    let state = h.take_changed_state().expect("state after a change");
    let again = Plugin::load(Format::Vst2, &path, Some(&state), 48000.0).unwrap();
    assert!((level(&mut PluginFx(again)) - 0.2).abs() < 1e-6, "state survives a reload");
}

#[test]
fn scan_recognises_plugins_without_loading_them() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(dll(), dir.path().join("Gain.dll")).unwrap();
    std::fs::copy(r"C:\Windows\System32\version.dll", dir.path().join("NotAPlugin.dll")).unwrap();
    std::fs::write(dir.path().join("junk.dll"), b"MZ junk").unwrap();
    let s = scan(&[dir.path().to_path_buf()]);
    let mine: Vec<_> = s.plugins.iter().filter(|p| p.path.starts_with(dir.path())).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!((mine[0].name.as_str(), mine[0].format), ("Gain", Format::Vst2));
}
