//! Reproduces how the app uses a VST3 plugin, step by step, to find which step crashes.
//! usage: vst3_crash_test <path.vst3> <mode>    mode: load | process | editor | all
use miclink_core::dsp::Effect;
use miclink_core::vst3::Vst3Fx;
use std::time::{Duration, Instant};

unsafe extern "system" fn veh(info: *mut windows::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS) -> i32 {
    use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT};
    unsafe {
        let rec = &*(*info).ExceptionRecord;
        if rec.ExceptionCode.0 as u32 == 0xC0000005 {
            let addr = rec.ExceptionAddress as usize;
            let mut h = windows::Win32::Foundation::HMODULE::default();
            let _ = GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, windows::core::PCWSTR(addr as *const u16), &mut h);
            let mut buf = [0u16; 400];
            let n = GetModuleFileNameW(Some(h), &mut buf) as usize;
            eprintln!("ACCESS VIOLATION in {} +0x{:x} (thread {:?}), reading/writing 0x{:x}", String::from_utf16_lossy(&buf[..n]), addr - h.0 as usize, std::thread::current().name(), rec.ExceptionInformation[1]);
        }
    }
    0
}

fn main() {
    unsafe { windows::Win32::System::Diagnostics::Debug::AddVectoredExceptionHandler(1, Some(veh)); }
    if std::env::var_os("STA").is_some() {
        // the app main thread is a COM single-threaded apartment (winit/OLE): do the same here
        unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
        println!("(main thread = STA)");
    }
    let args: Vec<String> = std::env::args().collect();
    let path = args.get(1).cloned().unwrap_or_else(|| r"C:\Program Files\Common Files\VST3\Elgato\ElgatoEq.vst3".into());
    let mode = args.get(2).cloned().unwrap_or_else(|| "all".into());
    println!("[1] loading {path}");
    let mut fx = Vst3Fx::load(&path, None, 48000.0).expect("load");
    println!("[1] loaded");
    if mode == "load" { return; }

    let plugin = fx.vst3_plugin().expect("plugin handle");
    // audio thread: variable block sizes like WASAPI callbacks (10 ms = 480 frames, sometimes 441/528)
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let s2 = stop.clone();
    let audio = std::thread::spawn(move || {
        let mut n = 0u64;
        let sizes = [480usize, 480, 441, 528, 480];
        let mut buf = vec![0.0f32; 1100];
        while !s2.load(std::sync::atomic::Ordering::Relaxed) {
            let frames = sizes[(n % 5) as usize];
            for (i, f) in buf[..frames * 2].chunks_exact_mut(2).enumerate() { let v = 0.2 * ((n as f32 * 480.0 + i as f32) * 0.05).sin(); f[0] = v; f[1] = v; }
            fx.process(&mut buf[..frames * 2]);
            n += 1;
            std::thread::sleep(Duration::from_millis(10));
        }
        println!("[2] processed {n} blocks without crashing");
    });
    if mode == "process" { std::thread::sleep(Duration::from_secs(4)); stop.store(true, std::sync::atomic::Ordering::Relaxed); audio.join().unwrap(); return; }

    if mode == "editor2" {
        println!("[E] opening the editor on the dedicated editor thread");
        let t0 = Instant::now();
        let r = miclink_core::vst3::open_editor(plugin.clone());
        println!("[E] open_editor -> {:?} after {:?}", r, t0.elapsed());
        std::thread::sleep(Duration::from_secs(4));
        let t1 = Instant::now();
        miclink_core::vst3::close_editors();
        println!("[E] close_editors took {:?}", t1.elapsed());
        stop.store(true, std::sync::atomic::Ordering::Relaxed); audio.join().unwrap();
        println!("[E] done");
        return;
    }
    if mode == "state" {
        println!("[S] save_state while processing, 40 times");
        for i in 0..40 { let st = plugin.lock().unwrap().save_state(); if i == 0 { println!("[S] state bytes: {:?}", st.as_ref().map(|s| s.len())); } std::thread::sleep(Duration::from_millis(100)); }
        let st = plugin.lock().unwrap().save_state().unwrap();
        println!("[S] reload a second instance from the saved state");
        use base64::Engine as _;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&st);
        let mut fx2 = Vst3Fx::load(&path, Some(&b64), 48000.0).expect("reload with state");
        let mut b = vec![0.1f32; 960];
        for _ in 0..200 { fx2.process(&mut b); }
        println!("[S] second instance processed fine");
        stop.store(true, std::sync::atomic::Ordering::Relaxed); audio.join().unwrap(); return;
    }
    println!("[3] opening the editor window while audio runs");
    let link = plugin.lock().ok().and_then(|p| p.control_link()).map(|l| (l, "test".to_string()));
    let mut w = vst3_host::PluginWindow::with_link(plugin.clone(), link);
    match w.open() { Ok(()) => println!("[3] editor opened"), Err(e) => println!("[3] editor failed: {e}") }
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(5) {
        let _ = w.service_platform_events();
        if w.closed_by_user() { break; }
        std::thread::sleep(Duration::from_millis(30));
    }
    println!("[3] closing editor");
    w.close();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    audio.join().unwrap();
    println!("[4] done");
}
