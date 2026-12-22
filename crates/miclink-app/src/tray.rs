//! The icon next to the clock. MicLink keeps running there when its window is closed: a click opens the window
//! again, the menu quits. It lives on its own thread, so it answers even while the window is hidden.
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::sync::OnceLock;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_SETVERSION, NOTIFYICONDATAW, NOTIFYICONDATAW_0, NOTIFYICON_VERSION_4};
use windows::Win32::UI::WindowsAndMessaging::*;

pub enum Event { /// the user wants to see the window
    Show, Quit, /// Windows is shutting down, or an installer wants the program gone
    EndSession }

const CLASS: PCWSTR = w!("MicLink.Tray");
const FROM_ICON: u32 = WM_APP + 1;
const SHOW: u32 = WM_APP + 2;
const QUIT: u32 = WM_APP + 3;
const OPEN_ITEM: usize = 1;
const QUIT_ITEM: usize = 2;

static HANDLER: OnceLock<Box<dyn Fn(Event) + Send + Sync>> = OnceLock::new();
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static SHOWN: AtomicBool = AtomicBool::new(false);
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);

/// A test run has its own name, so it never talks to the copy the user is running.
fn title() -> PCWSTR { if std::env::var_os("MICLINK_CONFIG").is_some() { w!("MicLink test") } else { w!("MicLink") } }

/// Is the icon really there? Without it a hidden window could not be reached any more.
pub fn is_shown() -> bool { SHOWN.load(Relaxed) }

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW { NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() } }

unsafe fn add_icon(hwnd: HWND) {
    unsafe {
        let mut d = icon_data(hwnd);
        d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        d.uCallbackMessage = FROM_ICON;
        let module = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).ok();
        // resource 1 of icon.rc
        if let Ok(h) = LoadImageW(module, PCWSTR(1 as *const u16), IMAGE_ICON, GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON), LR_SHARED) { d.hIcon = HICON(h.0); }
        for (to, from) in d.szTip.iter_mut().zip("MicLink".encode_utf16()) { *to = from; }
        let ok = Shell_NotifyIconW(NIM_ADD, &d).as_bool();
        SHOWN.store(ok, Relaxed);
        d.Anonymous = NOTIFYICONDATAW_0 { uVersion: NOTIFYICON_VERSION_4 };
        if ok { let _ = Shell_NotifyIconW(NIM_SETVERSION, &d); }
    }
}

unsafe fn menu(hwnd: HWND) {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(m, MF_STRING, OPEN_ITEM, w!("Open MicLink"));
        let _ = AppendMenuW(m, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(m, MF_STRING, QUIT_ITEM, w!("Quit MicLink"));
        let _ = SetMenuDefaultItem(m, OPEN_ITEM as u32, 0);
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        let _ = SetForegroundWindow(hwnd); // or the menu would stay open when the user clicks elsewhere
        let picked = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, at.x, at.y, None, hwnd, None).0 as usize;
        let _ = DestroyMenu(m);
        match picked { OPEN_ITEM => tell(Event::Show), QUIT_ITEM => tell(Event::Quit), _ => {} }
    }
}

fn tell(e: Event) { if let Some(h) = HANDLER.get() { h(e); } }

extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            FROM_ICON => match (lp.0 & 0xFFFF) as u32 { NIN_SELECT | NIN_KEYSELECT => tell(Event::Show), WM_CONTEXTMENU => menu(hwnd), _ => {} },
            SHOW => tell(Event::Show),
            QUIT => tell(Event::Quit),
            WM_QUERYENDSESSION => return LRESULT(1),
            WM_ENDSESSION => if wp.0 != 0 { tell(Event::EndSession) },
            // Explorer started (again): its icons are gone
            m if m != 0 && m == TASKBAR_CREATED.load(Relaxed) => add_icon(hwnd),
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}
const NIN_SELECT: u32 = WM_USER;
const NIN_KEYSELECT: u32 = WM_USER + 1;

/// Shows the icon; `on` is called on the icon's thread.
pub fn start(on: impl Fn(Event) + Send + Sync + 'static) {
    if HANDLER.set(Box::new(on)).is_err() { return; }
    let _ = std::thread::Builder::new().name("tray".into()).spawn(|| unsafe {
        let module = GetModuleHandleW(None).map(|m| HINSTANCE(m.0)).unwrap_or_default();
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Relaxed);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: module, lpszClassName: CLASS, ..Default::default() });
        // a real (never shown) window: message-only ones hear neither Explorer nor the end of the session
        let Ok(hwnd) = CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, title(), WS_POPUP, 0, 0, 0, 0, None, None, Some(module), None) else { return };
        WINDOW.store(hwnd.0 as isize, Relaxed);
        add_icon(hwnd);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 { let _ = TranslateMessage(&m); DispatchMessageW(&m); }
    });
}

/// Takes the icon away (Windows would leave a dead one behind).
pub fn remove() {
    let hwnd = WINDOW.load(Relaxed);
    if hwnd != 0 { unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &icon_data(HWND(hwnd as *mut _))); } }
}

/// The copy of MicLink that is already running, and its process.
fn running() -> Option<(HWND, u32)> {
    unsafe {
        let hwnd = FindWindowW(CLASS, title()).ok()?;
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        Some((hwnd, pid))
    }
}

/// Opens the window of the running copy. False if there is none (or it has no tray icon: before 0.4).
pub fn show_running() -> bool {
    let Some((hwnd, pid)) = running() else { return false };
    unsafe { let _ = AllowSetForegroundWindow(pid); PostMessageW(Some(hwnd), SHOW, WPARAM(0), LPARAM(0)).is_ok() }
}

/// `miclink-app --quit`: ends the running copy and waits until it is gone.
pub fn quit_running() {
    let Some((hwnd, pid)) = running() else { return };
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE, false, pid);
        let _ = PostMessageW(Some(hwnd), QUIT, WPARAM(0), LPARAM(0));
        if let Ok(p) = process { WaitForSingleObject(p, 10_000); let _ = CloseHandle(p); }
    }
}
