//! Minimal VST2 effect (gain) with a window, built as a DLL to test MicLink's VST2 host.
//! Clicking its window sets the gain to 25 %, like a user moving a knob.
#[macro_use]
extern crate vst;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Arc;
use vst::host::Host;
use vst::prelude::*;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

struct Shared { gain: AtomicU32, host: HostCallback }
impl PluginParameters for Shared {
    fn get_parameter(&self, _: i32) -> f32 { f32::from_bits(self.gain.load(Relaxed)) }
    fn set_parameter(&self, _: i32, v: f32) { self.gain.store(v.to_bits(), Relaxed); }
    fn get_parameter_name(&self, _: i32) -> String { "Gain".into() }
    fn get_parameter_text(&self, i: i32) -> String { format!("{:.1}", self.get_parameter(i) * 200.0) }
    fn get_parameter_label(&self, _: i32) -> String { "%".into() }
    fn get_bank_data(&self) -> Vec<u8> { self.gain.load(Relaxed).to_le_bytes().to_vec() }
    fn load_bank_data(&self, d: &[u8]) { if let Ok(b) = d.try_into() { self.gain.store(u32::from_le_bytes(b), Relaxed); } }
}
struct Plug(Arc<Shared>);
impl Plugin for Plug {
    fn new(host: HostCallback) -> Self {
        // abort, not a bad pointer: Windows swallows exceptions thrown inside timer callbacks
        unsafe extern "system" fn crash(_: HWND, _: u32, _: usize, _: u32) { std::process::abort() }
        // what some real plugins do at load time (see `a_plugin_timer_is_never_served`)
        if std::env::var_os("MICLINK_TEST_TIMER").is_some() { unsafe { SetTimer(None, 0, 10, Some(crash)); } }
        Plug(Arc::new(Shared { gain: AtomicU32::new(0.5f32.to_bits()), host }))
    }
    fn get_info(&self) -> Info { Info { name: "MicLink Test Gain".into(), unique_id: 77_001, inputs: 2, outputs: 2, parameters: 1, preset_chunks: true, ..Default::default() } }
    fn process(&mut self, b: &mut AudioBuffer<f32>) {
        let g = self.0.get_parameter(0) * 2.0;
        for (i, o) in b.zip() {
            // magic first samples make it misbehave the way real plugins do
            if i.first() == Some(&1234.5) { unsafe { std::ptr::write_volatile(std::hint::black_box(8usize) as *mut u32, 1) } }
            if i.first() == Some(&4321.0) { loop { std::thread::sleep(std::time::Duration::from_secs(1)) } }
            for (x, y) in i.iter().zip(o) { *y = x * g; }
        }
    }
    fn get_parameter_object(&mut self) -> Arc<dyn PluginParameters> { self.0.clone() }
    fn get_editor(&mut self) -> Option<Box<dyn vst::editor::Editor>> { Some(Box::new(Gui(self.0.clone(), None))) }
}
struct Gui(Arc<Shared>, Option<HWND>);
unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_LBUTTONDOWN {
            let s = &*(GetWindowLongPtrW(h, GWLP_USERDATA) as *const Shared);
            s.set_parameter(0, 0.25);
            s.host.automate(0, 0.25);
        }
        DefWindowProcW(h, m, w, l)
    }
}
impl vst::editor::Editor for Gui {
    fn size(&self) -> (i32, i32) { (400, 220) }
    fn position(&self) -> (i32, i32) { (0, 0) }
    fn is_open(&mut self) -> bool { self.1.is_some() }
    fn close(&mut self) { if let Some(h) = self.1.take() { unsafe { let _ = DestroyWindow(h); } } }
    fn open(&mut self, parent: *mut c_void) -> bool {
        unsafe {
            let bg = windows::Win32::Graphics::Gdi::CreateSolidBrush(COLORREF(0x00B0_6020));
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: w!("MicLinkTestGain"), hbrBackground: bg, ..Default::default() });
            let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("MicLinkTestGain"), w!(""), WS_CHILD | WS_VISIBLE, 0, 0, 400, 220, Some(HWND(parent)), None, None, None).unwrap();
            SetWindowLongPtrW(h, GWLP_USERDATA, Arc::as_ptr(&self.0) as isize);
            self.1 = Some(h);
        }
        true
    }
}
plugin_main!(Plug);
