//! A plain text log next to the setup file (`%APPDATA%\MicLink\logs\miclink.log`), shared by MicLink and the
//! processes it starts for plugins: what was loaded, what failed and, above all, what crashed and where.
use std::fmt::Display;
use std::io::Write;
use std::path::PathBuf;
use windows::core::PCWSTR;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::Diagnostics::Debug::{SetUnhandledExceptionFilter, EXCEPTION_POINTERS};
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleExW, GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT};

/// Past this size the file is set aside as `miclink.old.log` and a new one started.
const MAX_BYTES: u64 = 1_000_000;

pub fn dir() -> PathBuf { crate::config::Config::default_path().parent().map(PathBuf::from).unwrap_or_default().join("logs") }
pub fn path() -> PathBuf { dir().join("miclink.log") }

pub fn line(message: impl Display) {
    let _ = std::fs::create_dir_all(dir());
    let file = path();
    if std::fs::metadata(&file).is_ok_and(|m| m.len() > MAX_BYTES) { let _ = std::fs::rename(&file, dir().join("miclink.old.log")); }
    let role = match std::env::args().nth(1).as_deref() { Some("--plugin-host") => "plugin", Some("--plugin-window") => "window", _ => "app" };
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let text = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03} [{role} {}] {}\r\n", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds, std::process::id(), message.to_string().replace(['\r', '\n'], " "));
    // one write per line: lines of different processes do not mix
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&file) { let _ = f.write_all(text.as_bytes()); }
}

/// Record panics and native crashes of this process. Call again after loading a plugin: some replace the handler.
pub fn catch_crashes() {
    static PANICS: std::sync::Once = std::sync::Once::new();
    PANICS.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |p| { line(format!("PANIC {p}")); before(p); }));
    });
    unsafe { SetUnhandledExceptionFilter(Some(crashed)); }
}

unsafe extern "system" fn crashed(info: *const EXCEPTION_POINTERS) -> i32 {
    unsafe {
        if let Some(r) = info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) {
            let at = r.ExceptionAddress as usize;
            let mut module = HMODULE::default();
            let mut name = [0u16; 520];
            let found = GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, PCWSTR(at as *const u16), &mut module).is_ok();
            let len = if found { GetModuleFileNameW(Some(module), &mut name) as usize } else { 0 };
            let place = if len > 0 { format!("{}+0x{:x}", String::from_utf16_lossy(&name[..len]), at - module.0 as usize) } else { format!("0x{at:x}") };
            line(format!("CRASH 0x{:08x} in {place}", r.ExceptionCode.0 as u32));
        }
    }
    0 // go on as without us: Windows records the crash too
}
