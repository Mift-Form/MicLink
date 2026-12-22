//! Small Windows settings the UI respects.
use windows::core::BOOL;
use windows::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};

/// Windows Settings > Accessibility > Visual effects > "Animation effects". False = reduced motion.
pub fn animations_enabled() -> bool {
    unsafe {
        let mut on = BOOL(1);
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut BOOL as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        on.as_bool()
    }
}

/// Held for as long as this copy of MicLink runs.
pub struct Instance(windows::Win32::Foundation::HANDLE);
impl Drop for Instance { fn drop(&mut self) { unsafe { let _ = windows::Win32::Foundation::CloseHandle(self.0); } } }

/// `None` if MicLink is already running; its window is opened instead.
pub fn claim_single_instance() -> Option<Instance> {
    use windows::core::w;
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE};
    unsafe {
        let h = CreateMutexW(None, false, w!("Local\\MicLink.Instance")).ok()?;
        if GetLastError() != ERROR_ALREADY_EXISTS { return Some(Instance(h)); }
        let _ = windows::Win32::Foundation::CloseHandle(h);
        if crate::tray::show_running() { return None; }
        if let Ok(win) = FindWindowW(w!("Window Class"), w!("MicLink")) { if IsIconic(win).as_bool() { let _ = ShowWindow(win, SW_RESTORE); } let _ = SetForegroundWindow(win); }
        None
    }
}
