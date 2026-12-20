//! Default audio endpoints (Windows' "default device"). Uses the undocumented-but-stable `IPolicyConfig`
//! COM interface (same one SoundSwitch/nircmd use). Needed because Windows makes every newly attached USB
//! audio device the default, which includes each virtual cable we create.
use std::ffi::c_void;
use windows::core::{interface, GUID, HRESULT, IUnknown, PCWSTR};
use windows::Win32::Media::Audio::{eCapture, eCommunications, eConsole, eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

#[interface("F8679F50-850A-41CF-9C72-430F290290C8")]
unsafe trait IPolicyConfig: IUnknown {
    fn GetMixFormat(&self, a: PCWSTR, b: *mut *mut c_void) -> HRESULT;
    fn GetDeviceFormat(&self, a: PCWSTR, b: i32, c: *mut *mut c_void) -> HRESULT;
    fn ResetDeviceFormat(&self, a: PCWSTR) -> HRESULT;
    fn SetDeviceFormat(&self, a: PCWSTR, b: *mut c_void, c: *mut c_void) -> HRESULT;
    fn GetProcessingPeriod(&self, a: PCWSTR, b: i32, c: *mut i64, d: *mut i64) -> HRESULT;
    fn SetProcessingPeriod(&self, a: PCWSTR, b: *mut i64) -> HRESULT;
    fn GetShareMode(&self, a: PCWSTR, b: *mut c_void) -> HRESULT;
    fn SetShareMode(&self, a: PCWSTR, b: *mut c_void) -> HRESULT;
    fn GetPropertyValue(&self, a: PCWSTR, b: *const c_void, c: *mut c_void) -> HRESULT;
    fn SetPropertyValue(&self, a: PCWSTR, b: *const c_void, c: *mut c_void) -> HRESULT;
    fn SetDefaultEndpoint(&self, a: PCWSTR, role: i32) -> HRESULT;
    fn SetEndpointVisibility(&self, a: PCWSTR, b: i32) -> HRESULT;
}

const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

fn init_com() { unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); } }

/// cpal ids look like `wasapi:{0.0.0.00000000}.{guid}`; Windows wants the part after the colon.
pub fn endpoint_id(cpal_id: &str) -> &str { cpal_id.strip_prefix("wasapi:").unwrap_or(cpal_id) }

/// Current default endpoint (console role) as a cpal-style id, for render (`true`) or capture (`false`).
pub fn get_default(render: bool) -> Option<String> {
    init_com();
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = en.GetDefaultAudioEndpoint(if render { eRender } else { eCapture }, eConsole).ok()?;
        let id = dev.GetId().ok()?;
        let s = id.to_string().ok()?;
        windows::Win32::System::Com::CoTaskMemFree(Some(id.0 as *const c_void));
        Some(format!("wasapi:{s}"))
    }
}

/// Make `endpoint` (cpal id or raw Windows id) the default for all roles.
pub fn set_default(endpoint: &str) -> anyhow::Result<()> {
    init_com();
    let id: Vec<u16> = endpoint_id(endpoint).encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let pc: IPolicyConfig = CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)
            .map_err(|e| anyhow::anyhow!("IPolicyConfig unavailable on this Windows build: {e}"))?;
        for role in [eConsole, eMultimedia, eCommunications] {
            pc.SetDefaultEndpoint(PCWSTR(id.as_ptr()), role.0).ok()
                .map_err(|e| anyhow::anyhow!("SetDefaultEndpoint failed: {e}"))?;
        }
    }
    Ok(())
}

/// Snapshot of the default render/capture endpoints, so they can be restored after adding devices.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Defaults { pub render: Option<String>, pub capture: Option<String> }

pub fn save_defaults() -> Defaults { Defaults { render: get_default(true), capture: get_default(false) } }

/// Put the saved defaults back (only what changed). Returns how many were changed.
pub fn restore_defaults(d: &Defaults) -> anyhow::Result<usize> {
    let mut n = 0;
    if let Some(id) = &d.render { if get_default(true).as_ref() != Some(id) { set_default(id)?; n += 1; } }
    if let Some(id) = &d.capture { if get_default(false).as_ref() != Some(id) { set_default(id)?; n += 1; } }
    Ok(n)
}
