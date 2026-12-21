//! Every plugin runs in a process of its own (this same program started with `--plugin-host`), so a plugin that
//! crashes or hangs cannot take MicLink or the other sounds with it.
//!
//! Audio goes through a block of shared memory and two events: the audio thread writes a block, signals `req` and
//! waits for `done` (or for the process to die). Everything else is one JSON message per line over stdin/stdout.
use crate::plugin::{lock, Backend, Format, Param, MAX_BLOCK};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::cell::UnsafeCell;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::*};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Threading::*;

pub(crate) const HOST: &str = "--plugin-host";
const TAG: &str = "ML|";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// A plugin that has not returned a block for this long is hung: its process is ended.
const HUNG: Duration = Duration::from_secs(3);

#[repr(C)]
struct Shared {
    req: AtomicU32,
    done: AtomicU32,
    frames: AtomicU32,
    data: UnsafeCell<[f32; MAX_BLOCK * 2]>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum ToHost {
    Load { format: String, rate: f32, path: String, shm: String, state: Option<String> },
    Set { id: u32, value: f64 },
    Save { n: u64 },
    Restore { state: String },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(crate) enum FromHost {
    Loaded { name: String, params: Vec<Param> },
    Failed { error: String },
    Text { id: u32, value: f32, text: String },
    Saved { n: u64, state: Option<String> },
    Params { params: Vec<Param> },
}

fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

/// The shared block and its events, on either side.
struct Channel { map: HANDLE, view: MEMORY_MAPPED_VIEW_ADDRESS, req: HANDLE, done: HANDLE }
// SAFETY: the handles are plain kernel objects; the block is only touched following the req/done protocol.
unsafe impl Send for Channel {}

impl Channel {
    fn new(name: &str, create: bool) -> anyhow::Result<Channel> {
        let size = std::mem::size_of::<Shared>();
        let (m, rq, dn) = (wide(name), wide(&format!("{name}-req")), wide(&format!("{name}-done")));
        unsafe {
            let map = if create { CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, size as u32, PCWSTR(m.as_ptr()))? }
                else { OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, PCWSTR(m.as_ptr()))? };
            let view = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, size);
            anyhow::ensure!(!view.Value.is_null(), "cannot map the plugin's shared memory");
            let event = |n: &[u16]| if create { CreateEventW(None, false, false, PCWSTR(n.as_ptr())) } else { OpenEventW(EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(n.as_ptr())) };
            Ok(Channel { map, view, req: event(&rq)?, done: event(&dn)? })
        }
    }
    fn shared(&self) -> &Shared { unsafe { &*(self.view.Value as *const Shared) } }
}

impl Drop for Channel {
    fn drop(&mut self) {
        unsafe { let _ = UnmapViewOfFile(self.view); let _ = CloseHandle(self.map); let _ = CloseHandle(self.req); let _ = CloseHandle(self.done); }
    }
}

// ================================================================= MicLink's side

/// Processes in this job are ended by Windows when MicLink ends, however it ends.
pub(crate) fn adopt(child: &Child) {
    static JOB: OnceLock<isize> = OnceLock::new();
    let job = *JOB.get_or_init(|| unsafe {
        let Ok(job) = CreateJobObjectW(None, None) else { return 0 };
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let _ = SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const _, std::mem::size_of_val(&info) as u32);
        job.0 as isize
    });
    if job != 0 { unsafe { let _ = AssignProcessToJobObject(HANDLE(job as *mut _), HANDLE(child.as_raw_handle())); } }
}

/// The audio thread's end.
pub(crate) struct Audio {
    ch: Channel,
    /// Kept for its process handle.
    child: Child,
    seq: u32,
    stalled: Option<Instant>,
    /// Ended by us because it stopped answering.
    hung: bool,
}

/// How a process ended, for the log; it is ended if it has not done so by itself.
pub(crate) fn exit_of(child: &mut Child) -> String {
    let t0 = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) => return format!("exit code 0x{:08x}", s.code().unwrap_or(-1) as u32),
            Ok(None) if t0.elapsed() < Duration::from_secs(3) => std::thread::sleep(Duration::from_millis(20)),
            _ => { let _ = child.kill(); let _ = child.wait(); return "it did not end and was stopped".into(); }
        }
    }
}

impl Audio {
    pub fn ending(mut self) -> String {
        if self.hung { let _ = self.child.wait(); "it stopped answering and was stopped".into() } else { exit_of(&mut self.child) }
    }

    /// Process `buf` in place. Left untouched if the plugin is late, hung or gone.
    pub fn process(&mut self, buf: &mut [f32], rate: f32) {
        let sh = self.ch.shared();
        if let Some(since) = self.stalled {
            if sh.done.load(Acquire) != self.seq {
                if since.elapsed() > HUNG { self.hung = true; let _ = self.child.kill(); }
                return;
            }
            self.stalled = None;
        }
        let frames = buf.len() / 2;
        // SAFETY: the host is idle (it answered the last block), so the data is ours until `req` is signalled.
        unsafe {
            std::ptr::copy_nonoverlapping(buf.as_ptr(), sh.data.get() as *mut f32, buf.len());
            sh.frames.store(frames as u32, Relaxed);
            self.seq = self.seq.wrapping_add(1);
            sh.req.store(self.seq, Release);
            let _ = ResetEvent(self.ch.done);
            let _ = SetEvent(self.ch.req);
            // most of the block's own duration: a heavy plugin may need it, a stuck one must not stall the stream
            let ms = ((frames as f32 / rate * 700.0) as u32).max(3);
            let r = WaitForMultipleObjects(&[self.ch.done, HANDLE(self.child.as_raw_handle())], false, ms);
            if r == WAIT_OBJECT_0 && sh.done.load(Acquire) == self.seq { std::ptr::copy_nonoverlapping(sh.data.get() as *const f32, buf.as_mut_ptr(), buf.len()); }
            else if r == WAIT_TIMEOUT { self.stalled = Some(Instant::now()); }
        }
    }
}

/// The controlling end: commands go out through a writer thread, so no caller ever blocks on a busy plugin.
pub(crate) struct Control {
    tx: mpsc::Sender<ToHost>,
    saves: Arc<Mutex<HashMap<u64, mpsc::Sender<Option<Vec<u8>>>>>>,
    next: u64,
}

impl Control {
    pub fn set(&self, id: u32, value: f64) { let _ = self.tx.send(ToHost::Set { id, value }); }
    pub fn restore(&self, state: &[u8]) { let _ = self.tx.send(ToHost::Restore { state: B64.encode(state) }); }
    /// Ask for the plugin's state; the answer arrives on the returned channel.
    pub fn save(&mut self) -> mpsc::Receiver<Option<Vec<u8>>> {
        let (tx, rx) = mpsc::channel();
        self.next += 1;
        lock(&self.saves).insert(self.next, tx);
        let _ = self.tx.send(ToHost::Save { n: self.next });
        rx
    }
}

/// What the process says after it has loaded: parameter texts and lists. Ends when the process does.
pub(crate) struct Events {
    lines: mpsc::Receiver<FromHost>,
    saves: Arc<Mutex<HashMap<u64, mpsc::Sender<Option<Vec<u8>>>>>>,
}

impl Events {
    /// Next event that is not the answer to a `save` (those are delivered to whoever asked). `None` = process gone.
    pub fn next(&self) -> Option<FromHost> {
        loop {
            match self.lines.recv().ok()? {
                FromHost::Saved { n, state } => { if let Some(tx) = lock(&self.saves).remove(&n) { let _ = tx.send(state.and_then(|s| B64.decode(s).ok())); } }
                other => return Some(other),
            }
        }
    }
}

pub(crate) struct Started { pub name: String, pub params: Vec<Param>, pub audio: Audio, pub control: Control, pub events: Events }

/// Start a process and load the plugin in it.
pub(crate) fn start(format: Format, path: &str, rate: f32, state: Option<&[u8]>) -> anyhow::Result<Started> {
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let shm = format!("Local\\MicLinkPlugin-{}-{}-{nanos}", std::process::id(), N.fetch_add(1, Relaxed));
    let ch = Channel::new(&shm, true)?;

    let mut child = Command::new(std::env::current_exe()?).arg(HOST).creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    adopt(&child);
    let (mut stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());

    let (tx, rx) = mpsc::channel::<ToHost>();
    std::thread::Builder::new().name("plugin-tx".into()).spawn(move || {
        for m in rx { if serde_json::to_writer(&mut stdin, &m).is_err() || stdin.write_all(b"\n").and_then(|_| stdin.flush()).is_err() { return; } }
    })?;
    let (line_tx, lines) = mpsc::channel::<FromHost>();
    std::thread::Builder::new().name("plugin-rx".into()).spawn(move || {
        for l in BufReader::new(stdout).split(b'\n') {
            let Ok(l) = l else { break };
            // plugins print to stdout too: only tagged lines are ours
            let l = String::from_utf8_lossy(&l);
            let Some(m) = l.split_once(TAG).and_then(|x| serde_json::from_str(x.1.trim()).ok()) else { continue };
            if line_tx.send(m).is_err() { break; }
        }
    })?;

    let _ = tx.send(ToHost::Load { format: format.tag().into(), rate, path: path.into(), shm, state: state.map(|s| B64.encode(s)) });
    let failed = match lines.recv_timeout(Duration::from_secs(45)) {
        Ok(FromHost::Loaded { name, params }) => {
            let saves = Arc::new(Mutex::new(HashMap::new()));
            crate::logfile::line(format!("loaded {name} from {path} (process {}, {} parameters)", child.id(), params.len()));
            let audio = Audio { ch, child, seq: 0, stalled: None, hung: false };
            let control = Control { tx, saves: saves.clone(), next: 0 };
            return Ok(Started { name, params, audio, control, events: Events { lines, saves } });
        }
        Ok(FromHost::Failed { error }) => error,
        Err(mpsc::RecvTimeoutError::Timeout) => "the plugin did not finish loading".into(),
        _ => "the plugin crashes when it is loaded".into(),
    };
    crate::logfile::line(format!("could not load {path}: {failed}; {}", exit_of(&mut child)));
    anyhow::bail!(failed)
}

// ================================================================= the plugin's process

fn say(m: &FromHost) {
    let mut o = std::io::stdout().lock();
    if let Ok(j) = serde_json::to_string(m) { let _ = writeln!(o, "\n{TAG}{j}"); let _ = o.flush(); }
}

/// Body of the `--plugin-host` process. Returns when MicLink lets go of it.
pub(crate) fn host_main() {
    unsafe {
        use windows::Win32::System::Diagnostics::Debug::*;
        // a crash must end the process at once, not wait behind an error dialog
        let _ = SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
    }
    let (tx, rx) = mpsc::channel::<ToHost>();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) { if let Ok(m) = serde_json::from_str(&l) { if tx.send(m).is_err() { return; } } }
        drop(tx);
        // MicLink is gone. The main thread normally ends by itself; make sure even a hung plugin does not linger.
        std::thread::sleep(Duration::from_secs(3));
        crate::plugin_window::exit_now();
    });
    let Ok(ToHost::Load { format, rate, path, shm, state }) = rx.recv() else { return };
    // Load on a short-lived thread and never run a message loop: some plugins (Elgato EQ) create hidden windows
    // and timers that crash or hang them when served; those windows go away with the thread that made them.
    let opened = || -> anyhow::Result<(Box<dyn Backend>, Channel)> {
        let format = Format::from_tag(&format).ok_or_else(|| anyhow::anyhow!("bad format"))?;
        let b = std::thread::spawn(move || -> anyhow::Result<Box<dyn Backend>> {
            let mut b = crate::plugin::open(format, &path, rate)?;
            if let Some(s) = state.and_then(|s| B64.decode(s).ok()) { if let Err(e) = b.load(&s) { crate::logfile::line(format!("plugin state restore failed: {e}")); } }
            Ok(b)
        }).join().map_err(|_| anyhow::anyhow!("the plugin failed while loading"))??;
        Ok((b, Channel::new(&shm, false)?))
    };
    let (mut backend, ch) = match opened() { Ok(x) => x, Err(e) => return say(&FromHost::Failed { error: format!("{e:#}") }) };
    crate::logfile::catch_crashes(); // again: the plugin may have put its own handler in place
    let (name, params) = (backend.name(), backend.params());

    let backend = Arc::new(Mutex::new(backend));
    let b = backend.clone();
    std::thread::spawn(move || {
        let ch = ch;
        unsafe { let mut task = 0; let _ = AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task); }
        crate::dsp::flush_denormals();
        loop {
            if unsafe { WaitForSingleObject(ch.req, INFINITE) } != WAIT_OBJECT_0 { return; }
            let sh = ch.shared();
            let seq = sh.req.load(Acquire);
            let n = (sh.frames.load(Relaxed) as usize).min(MAX_BLOCK) * 2;
            // SAFETY: MicLink does not touch the data until `done` answers this request.
            let buf = unsafe { std::slice::from_raw_parts_mut(sh.data.get() as *mut f32, n) };
            lock(&b).process(buf);
            sh.done.store(seq, Release);
            unsafe { let _ = SetEvent(ch.done); }
        }
    });
    say(&FromHost::Loaded { name, params });

    for m in rx {
        match m {
            ToHost::Set { id, value } => {
                let text = { let mut b = lock(&backend); b.set(id, value); b.text(id, value) };
                say(&FromHost::Text { id, value: value as f32, text });
            }
            ToHost::Save { n } => { let state = lock(&backend).save().map(|s| B64.encode(s)); say(&FromHost::Saved { n, state }); }
            ToHost::Restore { state } => {
                let params = {
                    let mut b = lock(&backend);
                    if let Some(s) = B64.decode(state).ok() { if let Err(e) = b.load(&s) { crate::logfile::line(format!("plugin state restore failed: {e}")); } }
                    b.params()
                };
                say(&FromHost::Params { params });
            }
            ToHost::Load { .. } => {}
        }
    }
}
