//! Runs the VST2 host against a plugin built with an independent implementation of the interface, including what
//! happens when it crashes or hangs. No test harness: this program also is the plugin's process.
use miclink_core::dsp::Effect;
use miclink_core::plugin::{scan, take_notices, Format, Handle, Plugin, PluginFx};
use std::time::{Duration, Instant};

const CRASH: f32 = 1234.5;
const HANG: f32 = 4321.0;

fn dll() -> std::path::PathBuf {
    // cargo builds the example DLL into <target>/<profile>/examples; where the test itself runs depends on the cargo version
    let exe = std::env::current_exe().unwrap();
    let p = exe.ancestors().map(|a| a.join("examples").join("vst2_testplug.dll")).find(|p| p.exists()).unwrap_or_default();
    assert!(p.exists(), "the example vst2_testplug was not built");
    p
}
fn load(state: Option<&[u8]>) -> Handle { Plugin::load(Format::Vst2, &dll().to_string_lossy(), state, 48000.0).unwrap() }
/// What a 0.1 input comes out as.
fn level(h: &Handle) -> f32 { let mut b = vec![0.1f32; 960]; PluginFx(h.clone()).process(&mut b); assert_eq!(b[0], b[959]); b[500] }
fn near(a: f32, b: f32) -> bool { (a - b).abs() < 1e-6 }
/// Run audio until the output is `want` again.
fn recovers(h: &Handle, want: f32) -> Duration {
    let t0 = Instant::now();
    while !near(level(h), want) { assert!(t0.elapsed() < Duration::from_secs(20), "the plugin did not come back"); std::thread::sleep(Duration::from_millis(10)); }
    t0.elapsed()
}
fn send(h: &Handle, first: f32) -> (Duration, Vec<f32>) {
    let mut b = vec![first; 960];
    let t0 = Instant::now();
    PluginFx(h.clone()).process(&mut b);
    (t0.elapsed(), b)
}

fn hosts_a_vst2_plugin() {
    let h = load(None);
    assert_eq!(h.name, "MicLink Test Gain");
    let p = h.params();
    assert_eq!((p.len(), p[0].name.as_str(), p[0].text.as_str()), (1, "Gain", "100.0 %"));
    assert!(near(level(&h), 0.1));
    assert!(h.take_changed_state().is_none(), "nothing changed yet");
    h.set_param(0, 1.0);
    let state = h.take_changed_state().expect("state after a change"); // answered after the parameter was applied
    assert!(near(level(&h), 0.2), "parameter reaches the audio");
    assert_eq!(h.params()[0].text, "200.0 %");
    assert!(near(level(&load(Some(&state))), 0.2), "state survives a reload");
}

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

fn a_crash_is_contained_and_the_plugin_comes_back() {
    let (h, other) = (load(None), load(None));
    h.set_param(0, 1.0);
    assert!(h.take_changed_state().is_some());
    take_notices();
    let (took, out) = send(&h, CRASH);
    assert!(took < Duration::from_millis(200), "audio waited {took:?} on a crashing plugin");
    assert_eq!(out[0], CRASH, "sound passes through");
    assert!(near(level(&other), 0.1), "another plugin is unaffected");
    println!("  back after a crash in {:?}", recovers(&h, 0.2));
    assert!(take_notices().iter().any(|n| n.contains("restarted")));
    let log = std::fs::read_to_string(miclink_core::logfile::path()).unwrap();
    for want in ["CRASH 0xc0000005 in ", "vst2_testplug.dll+0x", "ended: exit code 0xc0000005", "crashed and was restarted"] { assert!(log.contains(want), "'{want}' is not in the log:\n{log}"); }
}

fn a_hang_costs_one_late_block_and_the_plugin_comes_back() {
    let h = load(None);
    h.set_param(0, 1.0);
    assert!(h.take_changed_state().is_some());
    let (took, out) = send(&h, HANG);
    assert!(took < Duration::from_millis(100), "audio waited {took:?} on a hung plugin");
    assert_eq!(out[0], HANG);
    let t0 = Instant::now();
    for _ in 0..100 { assert!(near(level(&h), 0.1)); }
    assert!(t0.elapsed() < Duration::from_millis(50), "later blocks still waited");
    println!("  back after a hang in {:?}", recovers(&h, 0.2));
}

fn a_plugin_that_keeps_crashing_is_switched_off() {
    let h = load(None);
    take_notices();
    for i in 0..4 {
        send(&h, CRASH);
        let t0 = Instant::now();
        // wait for the restart (or, the last time, the decision not to)
        loop {
            std::thread::sleep(Duration::from_millis(20));
            let notes = take_notices();
            if notes.iter().any(|n| n.contains(if i < 3 { "restarted" } else { "switched off" })) { break; }
            assert!(t0.elapsed() < Duration::from_secs(20), "crash {i}: {notes:?}");
        }
    }
    assert!(h.is_down() && near(level(&h), 0.1));
}

fn a_missing_file_is_a_clear_error() {
    let e = Plugin::load(Format::Vst2, r"C:\gone\nothing.dll", None, 48000.0).err().unwrap().to_string();
    assert!(e.contains("not found"), "{e}");
}

/// Like Elgato EQ, the test plugin can leave a timer behind that crashes whoever serves it.
fn a_plugin_timer_is_never_served() {
    std::env::set_var("MICLINK_TEST_TIMER", "1");
    take_notices();
    let h = load(None);
    std::env::remove_var("MICLINK_TEST_TIMER");
    h.set_param(0, 1.0);
    std::thread::sleep(Duration::from_millis(500));
    assert!(h.take_changed_state().is_some() && near(level(&h), 0.2));
    assert!(take_notices().is_empty() && !h.is_down(), "the host ran the plugin's timer");
}

/// Time for one 10 ms block to go to the plugin's process and back.
fn round_trip_is_short() {
    let h = load(None);
    let mut fx = PluginFx(h);
    let mut measure = |n: usize, pause: Duration| {
        let mut t: Vec<Duration> = (0..n).map(|_| { std::thread::sleep(pause); let mut b = vec![0.1f32; 960]; let t0 = Instant::now(); fx.process(&mut b); t0.elapsed() }).collect();
        t.sort();
        println!("  round trip, {n} blocks every {pause:?}: median {:?}, 99% {:?}, worst {:?}", t[n / 2], t[n * 99 / 100], t[n - 1]);
        t[n * 99 / 100]
    };
    measure(5000, Duration::ZERO);
    let paced = measure(500, Duration::from_millis(10));
    assert!(paced < Duration::from_millis(2), "too slow for audio: {paced:?}");
}

fn main() {
    if miclink_core::plugin_window::run_if_helper() { return; }
    // keeps the log of these runs out of the user's one; the plugin processes inherit it
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("MICLINK_CONFIG", home.path().join("config.json"));
    let tests: &[(&str, fn())] = &[
        ("hosts_a_vst2_plugin", hosts_a_vst2_plugin),
        ("scan_recognises_plugins_without_loading_them", scan_recognises_plugins_without_loading_them),
        ("a_crash_is_contained_and_the_plugin_comes_back", a_crash_is_contained_and_the_plugin_comes_back),
        ("a_hang_costs_one_late_block_and_the_plugin_comes_back", a_hang_costs_one_late_block_and_the_plugin_comes_back),
        ("a_plugin_that_keeps_crashing_is_switched_off", a_plugin_that_keeps_crashing_is_switched_off),
        ("a_missing_file_is_a_clear_error", a_missing_file_is_a_clear_error),
        ("a_plugin_timer_is_never_served", a_plugin_timer_is_never_served),
        ("round_trip_is_short", round_trip_is_short),
    ];
    for (name, test) in tests {
        println!("test {name} ...");
        test(); // a failed assertion ends the program with a non-zero code
        println!("test {name} ... ok");
    }
}
