//! VST 2.4 host. The binary interface is declared here from its publicly known layout (no Steinberg SDK is used).
//! 64-bit effect plugins only: a 64-bit process cannot load 32-bit DLLs, and instruments have no audio input.
use crate::plugin::{lock, Backend, Param, MAX_BLOCK};
use std::ffi::{c_char, c_void};
use std::path::Path;
use std::sync::Mutex;
use windows::core::{s, PCWSTR};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_WITH_ALTERED_SEARCH_PATH};

type HostCb = unsafe extern "C" fn(*mut AEffect, i32, i32, isize, *mut c_void, f32) -> isize;
type Main = unsafe extern "C" fn(HostCb) -> *mut AEffect;

#[repr(C)]
pub struct AEffect {
    magic: i32,
    dispatcher: Option<unsafe extern "C" fn(*mut AEffect, i32, i32, isize, *mut c_void, f32) -> isize>,
    process_accum: *mut c_void,
    set_parameter: Option<unsafe extern "C" fn(*mut AEffect, i32, f32)>,
    get_parameter: Option<unsafe extern "C" fn(*mut AEffect, i32) -> f32>,
    num_programs: i32,
    num_params: i32,
    num_inputs: i32,
    num_outputs: i32,
    flags: i32,
    /// Reserved for the host: we keep our context here.
    host_ctx: isize,
    host_ctx2: isize,
    initial_delay: i32,
    real_qualities: i32,
    off_qualities: i32,
    io_ratio: f32,
    object: *mut c_void,
    user: *mut c_void,
    unique_id: i32,
    version: i32,
    process_replacing: Option<unsafe extern "C" fn(*mut AEffect, *const *const f32, *const *mut f32, i32)>,
    process_double: *mut c_void,
    future: [u8; 56],
}

const MAGIC: i32 = 0x5673_7450; // "VstP"
const FLAG_EDITOR: i32 = 1;
const FLAG_REPLACING: i32 = 1 << 4;
const FLAG_CHUNKS: i32 = 1 << 5;
const FLAG_SYNTH: i32 = 1 << 8;

mod op {
    pub const OPEN: i32 = 0;
    pub const CLOSE: i32 = 1;
    pub const SET_PROGRAM: i32 = 2;
    pub const GET_PROGRAM: i32 = 3;
    pub const PARAM_LABEL: i32 = 6;
    pub const PARAM_DISPLAY: i32 = 7;
    pub const PARAM_NAME: i32 = 8;
    pub const SAMPLE_RATE: i32 = 10;
    pub const BLOCK_SIZE: i32 = 11;
    pub const MAINS: i32 = 12;
    pub const EDIT_RECT: i32 = 13;
    pub const EDIT_OPEN: i32 = 14;
    pub const EDIT_CLOSE: i32 = 15;
    pub const EDIT_IDLE: i32 = 19;
    pub const GET_CHUNK: i32 = 23;
    pub const SET_CHUNK: i32 = 24;
    pub const CATEGORY: i32 = 35;
    pub const EFFECT_NAME: i32 = 45;
    pub const START_PROCESS: i32 = 71;
    pub const STOP_PROCESS: i32 = 72;
}
const CATEGORY_SHELL: isize = 10;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct TimeInfo {
    sample_pos: f64, sample_rate: f64, nanos: f64, ppq: f64, tempo: f64, bar_start: f64, cycle_start: f64, cycle_end: f64,
    num: i32, den: i32, smpte_offset: i32, smpte_rate: i32, to_clock: i32, flags: i32,
}

/// Host side of one plugin instance; the plugin reaches it through `AEffect::host_ctx`.
struct Ctx {
    rate: f32,
    time: std::cell::UnsafeCell<TimeInfo>, // written and read on the processing thread only
    /// Set while the host itself moves a parameter, so that is not reported back as a user edit.
    quiet: std::sync::atomic::AtomicBool,
    edits: Mutex<Vec<(u32, f64)>>,
    resize: Mutex<Option<(i32, i32)>>,
}

unsafe fn put_str(p: *mut c_void, s: &str) {
    if p.is_null() { return; }
    std::ptr::copy_nonoverlapping(s.as_ptr(), p as *mut u8, s.len());
    *(p as *mut u8).add(s.len()) = 0;
}

unsafe extern "C" fn host_callback(e: *mut AEffect, opcode: i32, index: i32, value: isize, ptr: *mut c_void, opt: f32) -> isize {
    use std::sync::atomic::Ordering::Relaxed;
    // while the plugin is still being constructed there is no effect or no context yet
    let ctx = if e.is_null() || (*e).host_ctx == 0 { None } else { Some(&*((*e).host_ctx as *const Ctx)) };
    match opcode {
        0 => { if let Some(c) = ctx { if !c.quiet.load(Relaxed) { lock(&c.edits).push((index as u32, opt as f64)); } } 0 } // automate
        1 => 2400, // VST version
        2 => 0,    // current shell id
        7 => ctx.map_or(0, |c| c.time.get() as isize), // time info
        15 => { if let Some(c) = ctx { *lock(&c.resize) = Some((index, value as i32)); 1 } else { 0 } } // size window
        16 => ctx.map_or(48000, |c| c.rate as isize),
        17 => MAX_BLOCK as isize,
        23 => 0, // process level: unknown
        32 => { put_str(ptr, "MicLink"); 1 }
        33 => { put_str(ptr, "MicLink"); 1 }
        34 => 1,
        37 => { // can do
            if ptr.is_null() { return 0; }
            let q = std::ffi::CStr::from_ptr(ptr as *const c_char).to_bytes();
            matches!(q, b"sizeWindow" | b"startStopProcess" | b"sendVstTimeInfo") as isize
        }
        38 => 1, // language: English
        _ => 0,
    }
}

pub struct Vst2 {
    fx: *mut AEffect,
    ctx: *mut Ctx,
    ins: Vec<Vec<f32>>,
    outs: Vec<Vec<f32>>,
    in_ptrs: Vec<*const f32>,
    out_ptrs: Vec<*mut f32>,
    name: String,
}
// SAFETY: every call into the plugin goes through `&mut self`, serialized by the Mutex in `plugin::Plugin`.
unsafe impl Send for Vst2 {}

impl Vst2 {
    pub fn open(path: &str, rate: f32) -> anyhow::Result<Self> {
        match probe_file(Path::new(path)) {
            Some(true) => {}
            Some(false) => anyhow::bail!("'{path}' is a 32-bit plugin. MicLink is 64-bit and can only load 64-bit plugins."),
            None => anyhow::bail!("'{path}' is not a VST2 plugin"),
        }
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            // the DLL is deliberately never unloaded: plugins leave threads and window classes behind
            let lib = LoadLibraryExW(PCWSTR(wide.as_ptr()), None, LOAD_WITH_ALTERED_SEARCH_PATH).map_err(|e| anyhow::anyhow!("cannot load VST2 '{path}': {e}"))?;
            let main = GetProcAddress(lib, s!("VSTPluginMain")).or_else(|| GetProcAddress(lib, s!("main"))).ok_or_else(|| anyhow::anyhow!("'{path}' has no VST2 entry point"))?;
            let main: Main = std::mem::transmute(main);
            let fx = main(host_callback);
            anyhow::ensure!(!fx.is_null() && (*fx).magic == MAGIC && (*fx).dispatcher.is_some(), "'{path}' did not start as a VST2 plugin");
            let ctx = Box::into_raw(Box::new(Ctx {
                rate,
                // transport "playing", tempo and time signature valid
                time: TimeInfo { sample_rate: rate as f64, tempo: 120.0, num: 4, den: 4, flags: 1 << 1 | 1 << 9 | 1 << 10 | 1 << 13, ..Default::default() }.into(),
                quiet: false.into(), edits: Mutex::new(vec![]), resize: Mutex::new(None),
            }));
            (*fx).host_ctx = ctx as isize;
            let stem = Path::new(path).file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let mut v = Vst2 { fx, ctx, ins: vec![], outs: vec![], in_ptrs: vec![], out_ptrs: vec![], name: stem };
            v.call(op::OPEN, 0, 0, std::ptr::null_mut(), 0.0);
            // from here on an early return runs Drop, which closes the plugin
            anyhow::ensure!(v.call(op::CATEGORY, 0, 0, std::ptr::null_mut(), 0.0) != CATEGORY_SHELL, "'{path}' is a plugin shell (several plugins in one file), which is not supported");
            anyhow::ensure!((*fx).flags & FLAG_SYNTH == 0 && (*fx).num_inputs > 0 && (*fx).num_outputs > 0, "'{}' is an instrument, not an audio effect", v.name);
            anyhow::ensure!((*fx).flags & FLAG_REPLACING != 0 && (*fx).process_replacing.is_some(), "'{}' is too old (no processReplacing)", v.name);
            let n = v.string(op::EFFECT_NAME, 0);
            if !n.is_empty() { v.name = n; }
            v.call(op::SAMPLE_RATE, 0, 0, std::ptr::null_mut(), rate);
            v.call(op::BLOCK_SIZE, 0, MAX_BLOCK as isize, std::ptr::null_mut(), 0.0);
            v.ins = vec![vec![0.0; MAX_BLOCK]; (*fx).num_inputs as usize];
            v.outs = vec![vec![0.0; MAX_BLOCK]; (*fx).num_outputs as usize];
            v.in_ptrs = v.ins.iter().map(|b| b.as_ptr()).collect();
            v.out_ptrs = v.outs.iter_mut().map(|b| b.as_mut_ptr()).collect();
            v.call(op::MAINS, 0, 1, std::ptr::null_mut(), 0.0);
            v.call(op::START_PROCESS, 0, 0, std::ptr::null_mut(), 0.0);
            Ok(v)
        }
    }

    fn call(&mut self, op: i32, index: i32, value: isize, ptr: *mut c_void, opt: f32) -> isize {
        unsafe { ((*self.fx).dispatcher.unwrap())(self.fx, op, index, value, ptr, opt) }
    }

    fn string(&mut self, op: i32, index: i32) -> String {
        let mut b = [0u8; 512]; // the specification says 8-64 bytes; real plugins write more
        self.call(op, index, 0, b.as_mut_ptr() as *mut c_void, 0.0);
        let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        String::from_utf8_lossy(&b[..n]).trim().to_string()
    }

    fn ctx(&self) -> &Ctx { unsafe { &*self.ctx } }
    fn count(&self) -> i32 { unsafe { (*self.fx).num_params.clamp(0, 2000) } }
    fn get(&self, i: i32) -> f32 { unsafe { (*self.fx).get_parameter.map_or(0.0, |f| f(self.fx, i)) } }

    // ---- plugin window (used by the helper process only)
    pub(crate) fn has_editor(&self) -> bool { unsafe { (*self.fx).flags & FLAG_EDITOR != 0 } }
    pub(crate) fn take_edits(&mut self) -> Vec<(u32, f64)> { std::mem::take(&mut *lock(&self.ctx().edits)) }
    pub(crate) fn take_resize(&mut self) -> Option<(i32, i32)> { lock(&self.ctx().resize).take() }
    pub(crate) fn editor_size(&mut self) -> Option<(i32, i32)> {
        let mut r: *const [i16; 4] = std::ptr::null(); // top, left, bottom, right
        self.call(op::EDIT_RECT, 0, 0, &mut r as *mut _ as *mut c_void, 0.0);
        if r.is_null() { return None; }
        let r = unsafe { *r };
        let (w, h) = (r[3] as i32 - r[1] as i32, r[2] as i32 - r[0] as i32);
        (w > 0 && h > 0).then_some((w, h))
    }
    pub(crate) fn editor_open(&mut self, hwnd: *mut c_void) { self.call(op::EDIT_OPEN, 0, 0, hwnd, 0.0); }
    pub(crate) fn editor_idle(&mut self) { self.call(op::EDIT_IDLE, 0, 0, std::ptr::null_mut(), 0.0); }
    pub(crate) fn editor_close(&mut self) { self.call(op::EDIT_CLOSE, 0, 0, std::ptr::null_mut(), 0.0); }
}

impl Drop for Vst2 {
    fn drop(&mut self) {
        self.call(op::STOP_PROCESS, 0, 0, std::ptr::null_mut(), 0.0);
        self.call(op::MAINS, 0, 0, std::ptr::null_mut(), 0.0);
        self.call(op::CLOSE, 0, 0, std::ptr::null_mut(), 0.0); // frees the AEffect
        unsafe { drop(Box::from_raw(self.ctx)); }
    }
}

impl Backend for Vst2 {
    fn name(&self) -> String { self.name.clone() }

    fn process(&mut self, buf: &mut [f32]) {
        let n = buf.len() / 2;
        if n == 0 || n > MAX_BLOCK { return; }
        if self.ins.len() == 1 {
            for (d, fr) in self.ins[0].iter_mut().zip(buf.chunks_exact(2)) { *d = 0.5 * (fr[0] + fr[1]); }
        } else {
            let (a, b) = self.ins.split_at_mut(1);
            for ((l, r), fr) in a[0].iter_mut().zip(b[0].iter_mut()).zip(buf.chunks_exact(2)) { *l = fr[0]; *r = fr[1]; }
        }
        for o in &mut self.outs { o[..n].fill(0.0); }
        unsafe {
            ((*self.fx).process_replacing.unwrap())(self.fx, self.in_ptrs.as_ptr(), self.out_ptrs.as_ptr(), n as i32);
            let t = &mut *self.ctx().time.get();
            t.sample_pos += n as f64;
            t.ppq = t.sample_pos / t.sample_rate * t.tempo / 60.0;
        }
        let (l, r) = (&self.outs[0], &self.outs[if self.outs.len() > 1 { 1 } else { 0 }]);
        for ((fr, l), r) in buf.chunks_exact_mut(2).zip(l).zip(r) { if l.is_finite() && r.is_finite() { fr[0] = *l; fr[1] = *r; } }
    }

    fn params(&mut self) -> Vec<Param> {
        (0..self.count()).map(|i| {
            let value = self.get(i);
            let name = self.string(op::PARAM_NAME, i);
            Param { id: i as u32, name: if name.is_empty() { format!("Parameter {}", i + 1) } else { name }, value, text: self.text(i as u32, value as f64), steps: 0 }
        }).collect()
    }

    fn set(&mut self, id: u32, value: f64) {
        use std::sync::atomic::Ordering::Relaxed;
        if id as i64 >= self.count() as i64 { return; }
        self.ctx().quiet.store(true, Relaxed);
        unsafe { if let Some(f) = (*self.fx).set_parameter { f(self.fx, id as i32, value as f32); } }
        self.ctx().quiet.store(false, Relaxed);
    }

    /// VST2 can only describe the current value, which is what was just set.
    fn text(&mut self, id: u32, value: f64) -> String {
        let (v, unit) = (self.string(op::PARAM_DISPLAY, id as i32), self.string(op::PARAM_LABEL, id as i32));
        if v.is_empty() { format!("{:.0}%", value * 100.0) } else if unit.is_empty() || v.ends_with(&unit) { v } else { format!("{v} {unit}") }
    }

    /// 'C' + the plugin's own chunk, or 'P' + program number + raw parameter values.
    fn save(&mut self) -> Option<Vec<u8>> {
        if unsafe { (*self.fx).flags } & FLAG_CHUNKS != 0 {
            let mut p: *const u8 = std::ptr::null();
            let n = self.call(op::GET_CHUNK, 0, 0, &mut p as *mut _ as *mut c_void, 0.0);
            if n > 0 && !p.is_null() {
                let mut v = vec![b'C'];
                v.extend_from_slice(unsafe { std::slice::from_raw_parts(p, n as usize) });
                return Some(v);
            }
        }
        let mut v = vec![b'P'];
        v.extend((self.call(op::GET_PROGRAM, 0, 0, std::ptr::null_mut(), 0.0) as i32).to_le_bytes());
        for i in 0..self.count() { v.extend(self.get(i).to_le_bytes()); }
        Some(v)
    }

    fn load(&mut self, state: &[u8]) -> anyhow::Result<()> {
        match state.split_first() {
            Some((b'C', data)) => {
                anyhow::ensure!(unsafe { (*self.fx).flags } & FLAG_CHUNKS != 0, "the plugin no longer accepts this kind of state");
                self.call(op::SET_CHUNK, 0, data.len() as isize, data.as_ptr() as *mut c_void, 0.0);
            }
            Some((b'P', data)) if data.len() >= 4 => {
                let num = |b: &[u8]| [b[0], b[1], b[2], b[3]];
                let prog = i32::from_le_bytes(num(data));
                if prog >= 0 && prog < unsafe { (*self.fx).num_programs } { self.call(op::SET_PROGRAM, 0, prog as isize, std::ptr::null_mut(), 0.0); }
                for (i, b) in data[4..].chunks_exact(4).enumerate() { self.set(i as u32, f32::from_le_bytes(num(b)) as f64); }
            }
            _ => anyhow::bail!("unknown VST2 state"),
        }
        Ok(())
    }
}

/// Is this DLL a VST2 plugin? Reads only the PE headers and export names, never runs it.
/// `Some(true)` = 64-bit plugin, `Some(false)` = plugin of another architecture, `None` = not a plugin.
pub fn probe_file(path: &Path) -> Option<bool> {
    use std::os::windows::fs::FileExt;
    let f = std::fs::File::open(path).ok()?;
    let read = |off: u64, n: usize| -> Option<Vec<u8>> { let mut b = vec![0; n]; f.seek_read(&mut b, off).ok().filter(|&g| g == n)?; Some(b) };
    let u16a = |b: &[u8], o: usize| Some(u16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?));
    let u32a = |b: &[u8], o: usize| Some(u32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?));
    let dos = read(0, 64)?;
    if &dos[..2] != b"MZ" { return None; }
    let pe = u32a(&dos, 60)? as u64;
    let head = read(pe, 24)?;
    if &head[..4] != b"PE\0\0" { return None; }
    let (machine, nsec, optlen) = (u16a(&head, 4)?, u16a(&head, 6)? as usize, u16a(&head, 20)? as usize);
    let opt = read(pe + 24, optlen)?;
    let export_rva = u32a(&opt, if u16a(&opt, 0)? == 0x20b { 112 } else { 96 })?;
    if export_rva == 0 { return None; }
    let secs = read(pe + 24 + optlen as u64, nsec * 40)?;
    let to_off = |rva: u32| secs.chunks_exact(40).find_map(|s| {
        let (va, raw_len, raw) = (u32a(s, 12)?, u32a(s, 16)?, u32a(s, 20)?);
        (rva >= va && rva - va < raw_len).then(|| (rva - va) as u64 + raw as u64)
    });
    let dir = read(to_off(export_rva)?, 40)?;
    let count = (u32a(&dir, 24)? as usize).min(20_000);
    let names = read(to_off(u32a(&dir, 32)?)?, count * 4)?;
    let hit = names.chunks_exact(4).any(|b| {
        let Some(off) = u32a(b, 0).and_then(to_off) else { return false };
        let mut buf = [0u8; 16];
        let n = f.seek_read(&mut buf, off).unwrap_or(0);
        buf[..n].starts_with(b"VSTPluginMain\0") || buf[..n].starts_with(b"main\0")
    });
    hit.then_some(machine == 0x8664)
}
