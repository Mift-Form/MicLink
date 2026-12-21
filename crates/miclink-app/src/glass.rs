//! Windows 11 "glass": the system blurs what is behind the window (acrylic backdrop) and our surfaces are
//! translucent on top of it. Falls back to plain opaque surfaces when the effect is off, unsupported, or when the
//! user has turned off Windows' "Transparency effects"; also reads the "Animation effects" setting (reduced motion).
use windows::core::{w, BOOL};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{DwmExtendFrameIntoClientArea, DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS};

const DWMWA_USE_IMMERSIVE_DARK_MODE: i32 = 20;
const DWMWA_SYSTEMBACKDROP_TYPE: i32 = 38;
const DWMSBT_NONE: i32 = 1;
const DWMSBT_TRANSIENTWINDOW: i32 = 3; // acrylic

pub fn find_window() -> Option<HWND> {
    unsafe { FindWindowW(None, w!("MicLink")).ok().filter(|h| !h.0.is_null()) }
}

/// Turn the acrylic backdrop on/off. Returns false if Windows rejected it (older builds).
pub fn set_backdrop(hwnd: HWND, on: bool, dark: bool) -> bool {
    unsafe {
        let d = BOOL(dark as i32);
        let _ = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(DWMWA_USE_IMMERSIVE_DARK_MODE), &d as *const BOOL as *const _, 4);
        let kind = if on { DWMSBT_TRANSIENTWINDOW } else { DWMSBT_NONE };
        let ok = DwmSetWindowAttribute(hwnd, DWMWINDOWATTRIBUTE(DWMWA_SYSTEMBACKDROP_TYPE), &kind as *const i32 as *const _, 4).is_ok();
        let m = if on && ok { MARGINS { cxLeftWidth: -1, cxRightWidth: -1, cyTopHeight: -1, cyBottomHeight: -1 } } else { MARGINS::default() };
        let _ = DwmExtendFrameIntoClientArea(hwnd, &m);
        ok
    }
}

/// Windows Settings > Personalization > Colors > "Transparency effects".
pub fn transparency_enabled() -> bool {
    use winreg::{enums::HKEY_CURRENT_USER, RegKey};
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_value::<u32, _>("EnableTransparency")).map(|v| v != 0).unwrap_or(true)
}

/// Windows Settings > Accessibility > Visual effects > "Animation effects". False = reduced motion.
pub fn animations_enabled() -> bool {
    unsafe {
        let mut on = BOOL(1);
        let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut BOOL as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
        on.as_bool()
    }
}
