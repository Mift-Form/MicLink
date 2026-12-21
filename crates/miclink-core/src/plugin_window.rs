//! A plugin's own window, shown by a separate process (this same program started with `--plugin-window`).
//!
//! Plugin windows want to be created on the main thread of a normal Windows program, on the thread that also
//! created the plugin. MicLink's main thread belongs to its own UI, and hosting the window there (or on another
//! thread) crashed the whole app. In a process of its own the plugin gets what it expects, and if it still
//! crashes only its window disappears: the audio runs on with the instance inside MicLink.
//!
//! The two sides talk in text lines over stdin/stdout; every line from the helper starts with `TAG` because
//! plugins print to stdout too. Closing stdin (MicLink exited) ends the helper.
//!   to helper:   OPEN <format> <rate> <path> <state|->  |  A <audio>  |  P <id> <value>  |  SHOW  |  CLOSE
//!   from helper: OPENED  |  ERR <text>  |  P <id> <value>  |  S <0|1: parameters moved too> <state>  |  BYE
use crate::plugin::{lock, Backend, Format, Handle, MAX_BLOCK};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

const TAG: &str = "ML|";
const WINDOW: &str = "--plugin-window";
const CHECK: &str = "--plugin-check";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn enc(b: &[u8]) -> String { if b.is_empty() { "-".into() } else { B64.encode(b) } }
fn dec(s: &str) -> Vec<u8> { if s == "-" { vec![] } else { B64.decode(s).unwrap_or_default() } }

fn helper(mode: &str) -> std::io::Result<Command> {
    let mut c = Command::new(std::env::current_exe()?);
    c.arg(mode).creation_flags(CREATE_NO_WINDOW);
    Ok(c)
}

// ================================================================= MicLink's side

struct Link {
    /// The running instance the window controls (replaced when the audio engine is rebuilt).
    target: Mutex<Handle>,
    alive: AtomicBool,
    opened: AtomicBool,
    error: Mutex<Option<String>>,
}

/// An open plugin window. Dropping it closes the window.
pub struct PluginWindow { link: Arc<Link>, tx: mpsc::Sender<String> }

impl PluginWindow {
    pub fn open(path: &str, target: Handle, rate: u32) -> anyhow::Result<PluginWindow> {
        let mut child = helper(WINDOW)?.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        // let the new window come to the front although another process (we) owns the focus
        unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(child.id()); }
        let (stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let link = Arc::new(Link { target: Mutex::new(target.clone()), alive: true.into(), opened: false.into(), error: Mutex::new(None) });
        let (tx, rx) = mpsc::channel::<String>();
        let head = format!("OPEN {} {rate} {} ", target.format.tag(), enc(path.as_bytes()));
        let l = link.clone();
        std::thread::Builder::new().name("plugin-window-tx".into()).spawn(move || {
            let state = target.save_state().unwrap_or_default(); // off the UI thread: may take a while
            drop(target);
            feed(&l, stdin, rx, format!("{head}{}", enc(&state)));
        })?;
        let l = link.clone();
        std::thread::Builder::new().name("plugin-window-rx".into()).spawn(move || listen(&l, stdout, child))?;
        Ok(PluginWindow { link, tx })
    }

    pub fn is_alive(&self) -> bool { self.link.alive.load(Relaxed) }
    pub fn take_error(&self) -> Option<String> { lock(&self.link.error).take() }
    /// Bring the window to the front.
    pub fn show(&self) { let _ = self.tx.send("SHOW".into()); }
    /// Tell the window about a parameter moved in MicLink.
    pub fn send_param(&self, id: u32, value: f32) { let _ = self.tx.send(format!("P {id} {value}")); }
    /// The audio engine was rebuilt: control this instance from now on.
    pub fn retarget(&self, h: Handle) {
        let mut t = lock(&self.link.target);
        if !Arc::ptr_eq(&t, &h) { t.set_tap(None); *t = h; }
    }
}

impl Drop for PluginWindow { fn drop(&mut self) { let _ = self.tx.send("CLOSE".into()); } }

/// Sends commands, and what the plugin currently hears (about 50 times a second), to the helper.
fn feed(link: &Link, mut stdin: std::process::ChildStdin, rx: mpsc::Receiver<String>, open: String) {
    let (mut cons, mut tapped): (Option<rtrb::Consumer<f32>>, Option<Handle>) = (None, None);
    let mut run = || -> std::io::Result<()> {
        writeln!(stdin, "{open}")?;
        while link.alive.load(Relaxed) {
            match rx.recv_timeout(Duration::from_millis(20)) {
                Ok(l) => { writeln!(stdin, "{l}")?; if l == "CLOSE" { break; } for l in rx.try_iter() { writeln!(stdin, "{l}")?; } }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            if !link.opened.load(Relaxed) { continue; }
            let now = lock(&link.target).clone();
            if !tapped.as_ref().is_some_and(|t| Arc::ptr_eq(t, &now)) {
                let (p, c) = rtrb::RingBuffer::new(48_000);
                now.set_tap(Some(p));
                (cons, tapped) = (Some(c), Some(now));
            }
            if let Some(c) = cons.as_mut() {
                let n = c.slots() / 2 * 2;
                if n > 0 { if let Ok(chunk) = c.read_chunk(n) { let b: Vec<u8> = chunk.into_iter().flat_map(|s| s.to_le_bytes()).collect(); writeln!(stdin, "A {}", enc(&b))?; } }
            }
        }
        Ok(())
    };
    let _ = run();
    if let Some(t) = tapped { t.set_tap(None); }
    // dropping stdin tells the helper to quit
}

fn listen(link: &Link, stdout: std::process::ChildStdout, mut child: Child) {
    let mut bye = false;
    for line in BufReader::new(stdout).split(b'\n') {
        let Ok(line) = line else { break };
        let line = String::from_utf8_lossy(&line);
        let Some(m) = line.trim_end().split_once(TAG).map(|x| x.1) else { continue };
        let mut w = m.split(' ');
        match w.next() {
            Some("OPENED") => link.opened.store(true, Relaxed),
            Some("ERR") => { *lock(&link.error) = Some(m[3..].trim().to_string()); bye = true; }
            Some("BYE") => bye = true,
            Some("P") => if let (Some(id), Some(v)) = (w.next().and_then(|x| x.parse().ok()), w.next().and_then(|x| x.parse().ok())) {
                let t = lock(&link.target).clone();
                t.set_param(id, v);
            },
            Some("S") => {
                // Moved parameters were already applied one by one. Anything else (a preset, a loaded file) only
                // exists in the state, so apply that when the two instances really differ.
                let moved = w.next() == Some("1");
                let state = dec(w.next().unwrap_or("-"));
                let t = lock(&link.target).clone();
                if !moved && !state.is_empty() && t.save_state().is_some_and(|cur| cur != state) { let _ = t.load_state(&state); }
            }
            _ => {}
        }
    }
    if !bye { *lock(&link.error) = Some("The plugin's window closed unexpectedly (the plugin crashed). The effect itself keeps running.".into()); }
    link.alive.store(false, Relaxed);
    let t0 = Instant::now();
    while matches!(child.try_wait(), Ok(None)) {
        if t0.elapsed() > Duration::from_secs(3) { let _ = child.kill(); let _ = child.wait(); break; }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Load a plugin in a throwaway process first: one that crashes there would have taken MicLink down with it.
pub fn check(format: Format, path: &str) -> anyhow::Result<()> {
    let mut child = helper(CHECK)?.arg(format.tag()).arg(path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let out = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || BufReader::new(out).split(b'\n').map_while(Result::ok).filter_map(|l| String::from_utf8_lossy(&l).trim_end().split_once(TAG).map(|x| x.1.to_string())).last());
    let t0 = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait()? { break s; }
        if t0.elapsed() > Duration::from_secs(45) { let _ = child.kill(); let _ = child.wait(); anyhow::bail!("the plugin did not finish loading"); }
        std::thread::sleep(Duration::from_millis(10));
    };
    match reader.join().ok().flatten().as_deref() {
        Some("OK") if status.success() => Ok(()),
        Some(m) if m.starts_with("ERR ") => anyhow::bail!("{}", &m[4..]),
        _ => anyhow::bail!("the plugin crashes when it is loaded, so it was not added"),
    }
}

// ================================================================= the helper process

/// Call first thing in `main`: runs the helper and returns `true` if this process was started as one.
pub fn run_if_helper() -> bool {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(|s| s.as_str()) {
        Some(CHECK) => {
            init_thread();
            say(&match check_here(&args) { Ok(()) => "OK".to_string(), Err(e) => format!("ERR {}", one_line(&format!("{e:#}"))) });
            // no destructors: a plugin that only crashes while unloading is usable
            exit_now()
        }
        Some(WINDOW) => {
            if let Err(e) = window_main() { say(&format!("ERR {}", one_line(&format!("{e:#}")))); }
            exit_now()
        }
        _ => false,
    }
}

fn exit_now() -> ! {
    use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
    unsafe { let _ = TerminateProcess(GetCurrentProcess(), 0); }
    std::process::exit(0)
}

fn init_thread() { unsafe { let _ = windows::Win32::System::Ole::OleInitialize(None); } }
fn one_line(s: &str) -> String { s.replace(['\r', '\n'], " ") }
fn say(s: &str) { let mut o = std::io::stdout().lock(); let _ = writeln!(o, "{TAG}{s}"); let _ = o.flush(); }

fn check_here(args: &[String]) -> anyhow::Result<()> {
    let format = args.get(2).and_then(|f| Format::from_tag(f)).ok_or_else(|| anyhow::anyhow!("bad format"))?;
    let mut b = crate::plugin::open(format, args.get(3).map_or("", |s| s), 48000.0)?;
    let _ = b.params();
    let state = b.save();
    let mut buf = vec![0.0f32; 960];
    for i in 0..20 { for (k, s) in buf.iter_mut().enumerate() { *s = 0.1 * ((i * 480 + k / 2) as f32 * 0.05).sin(); } b.process(&mut buf); }
    if let Some(s) = state { b.load(&s)?; }
    std::mem::forget(b);
    Ok(())
}

/// The plugin with its window, whatever the format.
enum Gui { Vst3(Box<crate::vst3::Vst3>, vst3_host::PluginWindow), Vst2(Box<crate::vst2::Vst2>, vst2_window::Window) }

impl Gui {
    fn open(format: Format, path: &str, rate: f32, state: &[u8]) -> anyhow::Result<Gui> {
        match format {
            Format::Vst3 => {
                let mut b = Box::new(crate::vst3::Vst3::open(path, rate)?);
                if !state.is_empty() { let _ = b.load(state); }
                let mut w = vst3_host::PluginWindow::new(b.plugin.clone());
                w.open().map_err(|_| anyhow::anyhow!("{} has no window of its own. Use the controls in MicLink.", b.name()))?;
                Ok(Gui::Vst3(b, w))
            }
            Format::Vst2 => {
                // Windows scales the picture for them: most VST2 plugins know nothing about high-DPI screens
                unsafe { use windows::Win32::UI::HiDpi::*; let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_UNAWARE); }
                let mut b = Box::new(crate::vst2::Vst2::open(path, rate)?);
                if !state.is_empty() { let _ = b.load(state); }
                anyhow::ensure!(b.has_editor(), "{} has no window of its own. Use the controls in MicLink.", b.name());
                let w = vst2_window::Window::open(&mut b)?;
                Ok(Gui::Vst2(b, w))
            }
        }
    }
    fn backend(&mut self) -> &mut dyn Backend { match self { Gui::Vst3(b, _) => &mut **b, Gui::Vst2(b, _) => &mut **b } }
    fn take_edits(&mut self) -> Vec<(u32, f64)> { match self { Gui::Vst3(b, _) => b.take_edits(), Gui::Vst2(b, _) => b.take_edits() } }
    /// Periodic work; false once the user closed the window.
    fn tick(&mut self) -> bool {
        match self {
            Gui::Vst3(_, w) => { let _ = w.service_platform_events(); !w.closed_by_user() }
            Gui::Vst2(b, w) => w.tick(b),
        }
    }
    fn close(&mut self) { match self { Gui::Vst3(_, w) => w.close(), Gui::Vst2(b, w) => w.close(b) } }
}

fn window_main() -> anyhow::Result<()> {
    init_thread();
    let (tx, rx) = mpsc::channel::<String>();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) { if tx.send(l).is_err() { return; } }
        drop(tx);
        // MicLink is gone. The main thread normally ends by itself; make sure even a hung plugin does not linger.
        std::thread::sleep(Duration::from_secs(3));
        exit_now();
    });
    let first = rx.recv()?;
    let w: Vec<&str> = first.split(' ').collect();
    anyhow::ensure!(w.len() == 5 && w[0] == "OPEN", "bad request");
    let format = Format::from_tag(w[1]).ok_or_else(|| anyhow::anyhow!("bad format"))?;
    let (rate, path) = (w[2].parse::<f32>()?, String::from_utf8(dec(w[3]))?);
    let mut gui = Gui::open(format, &path, rate, &dec(w[4]))?;
    dress_windows(&format!("{} - MicLink", gui.backend().name()));
    raise_windows();
    say("OPENED");

    let (mut last_state, mut moved) = (gui.backend().save(), false);
    let (mut last_audio, mut last_check) = (Instant::now(), Instant::now());
    let mut buf: Vec<f32> = Vec::with_capacity(MAX_BLOCK * 2);
    'run: loop {
        pump();
        loop {
            let l = match rx.try_recv() { Ok(l) => l, Err(mpsc::TryRecvError::Empty) => break, Err(_) => break 'run };
            let mut w = l.split(' ');
            match w.next() {
                Some("A") => {
                    let bytes = dec(w.next().unwrap_or("-"));
                    for block in bytes.chunks(480 * 8) {
                        buf.clear();
                        buf.extend(block.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])));
                        gui.backend().process(&mut buf);
                    }
                    last_audio = Instant::now();
                }
                Some("P") => if let (Some(id), Some(v)) = (w.next().and_then(|x| x.parse().ok()), w.next().and_then(|x| x.parse().ok())) { gui.backend().set(id, v); moved = true; },
                Some("SHOW") => raise_windows(),
                Some("CLOSE") => break 'run,
                _ => {}
            }
        }
        // no audio (device stopped, effect switched off): silence keeps meters falling and parameter changes flowing
        if last_audio.elapsed() > Duration::from_millis(80) { buf.clear(); buf.resize(480 * 2, 0.0); gui.backend().process(&mut buf); last_audio = Instant::now() - Duration::from_millis(60); }
        // only the last position of each parameter matters
        let mut edits: Vec<(u32, f64)> = vec![];
        for (id, v) in gui.take_edits() { match edits.iter_mut().find(|e| e.0 == id) { Some(e) => e.1 = v, None => edits.push((id, v)) } }
        for (id, v) in edits { say(&format!("P {id} {v}")); moved = true; }
        if last_check.elapsed() > Duration::from_millis(700) { send_state(&mut gui, &mut last_state, &mut moved); last_check = Instant::now(); }
        if !gui.tick() { break; }
        std::thread::sleep(Duration::from_millis(8));
    }
    send_state(&mut gui, &mut last_state, &mut moved);
    say("BYE"); // everything is delivered: a crash while closing no longer matters
    gui.close();
    Ok(())
}

fn send_state(gui: &mut Gui, last: &mut Option<Vec<u8>>, moved: &mut bool) {
    let now = gui.backend().save();
    if now != *last { if let Some(s) = &now { say(&format!("S {} {}", *moved as u8, enc(s))); } *last = now; }
    *moved = false;
}

fn pump() {
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe { let mut m = MSG::default(); while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { let _ = TranslateMessage(&m); DispatchMessageW(&m); } }
}

/// Visible top-level windows of this thread.
fn my_windows() -> Vec<windows::Win32::Foundation::HWND> {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> windows::core::BOOL { unsafe { if IsWindowVisible(h).as_bool() { (*(l.0 as *mut Vec<HWND>)).push(h); } } true.into() }
    let mut v: Vec<HWND> = vec![];
    unsafe { let _ = EnumThreadWindows(windows::Win32::System::Threading::GetCurrentThreadId(), Some(each), LPARAM(&mut v as *mut _ as isize)); }
    v
}

fn dress_windows(title: &str) {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::*;
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let icon = windows::Win32::System::LibraryLoader::GetModuleHandleW(None).ok().and_then(|m| LoadIconW(Some(m.into()), windows::core::PCWSTR(1 as *const u16)).ok());
        for h in my_windows() {
            let _ = SetWindowTextW(h, windows::core::PCWSTR(wide.as_ptr()));
            if let Some(i) = icon { for k in [ICON_SMALL, ICON_BIG] { SendMessageW(h, WM_SETICON, Some(WPARAM(k as usize)), Some(LPARAM(i.0 as isize))); } }
        }
    }
}

fn raise_windows() {
    use windows::Win32::UI::WindowsAndMessaging::*;
    for h in my_windows() { unsafe { if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); } let _ = SetForegroundWindow(h); } }
}

/// The frame window a VST2 plugin draws into.
mod vst2_window {
    use crate::vst2::Vst2;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use windows::core::w;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;

    static CLOSED: AtomicBool = AtomicBool::new(false);
    const STYLE: WINDOW_STYLE = WINDOW_STYLE(WS_CAPTION.0 | WS_SYSMENU.0 | WS_MINIMIZEBOX.0 | WS_CLIPCHILDREN.0);

    unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if m == WM_CLOSE { CLOSED.store(true, Relaxed); return LRESULT(0); }
        unsafe { DefWindowProcW(h, m, w, l) }
    }

    pub struct Window { hwnd: HWND, idle: std::time::Instant }

    fn fit(hwnd: HWND, (w, h): (i32, i32)) {
        let mut r = RECT { left: 0, top: 0, right: w, bottom: h };
        unsafe { let _ = AdjustWindowRectEx(&mut r, STYLE, false, WINDOW_EX_STYLE(0)); let _ = SetWindowPos(hwnd, None, 0, 0, r.right - r.left, r.bottom - r.top, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE); }
    }

    impl Window {
        pub fn open(p: &mut Vst2) -> anyhow::Result<Window> {
            unsafe {
                let inst = GetModuleHandleW(None)?;
                let wc = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: inst.into(), lpszClassName: w!("MicLinkVst2"), hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() };
                RegisterClassW(&wc);
                let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), w!("MicLinkVst2"), w!("Plugin"), STYLE, CW_USEDEFAULT, CW_USEDEFAULT, 480, 320, None, None, Some(inst.into()), None)?;
                if let Some(s) = p.editor_size() { fit(hwnd, s); }
                p.editor_open(hwnd.0);
                if let Some(s) = p.editor_size() { fit(hwnd, s); } // some plugins only know their size once open
                let _ = ShowWindow(hwnd, SW_SHOW);
                Ok(Window { hwnd, idle: std::time::Instant::now() })
            }
        }
        pub fn tick(&mut self, p: &mut Vst2) -> bool {
            if self.idle.elapsed().as_millis() >= 30 { p.editor_idle(); self.idle = std::time::Instant::now(); }
            if let Some(s) = p.take_resize() { fit(self.hwnd, s); }
            !CLOSED.load(Relaxed)
        }
        pub fn close(&mut self, p: &mut Vst2) { p.editor_close(); unsafe { let _ = DestroyWindow(self.hwnd); } }
    }
}
