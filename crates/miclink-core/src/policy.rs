//! Default audio endpoints (Windows' "default device"). Uses the undocumented-but-stable `IPolicyConfig`
//! COM interface (same one SoundSwitch/nircmd use). Needed because Windows makes every newly attached USB
//! audio device the default, which includes each virtual cable we create.
#![allow(non_snake_case)] // COM method names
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

// ======================================================================= device names
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::IMMEndpoint;
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
use windows::Win32::System::Com::{STGM_READ, STGM_READWRITE};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::SHStrDupW;

/// Windows shows a device as "<description> (<device>)".
const DESCRIPTION: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 2 };
const DEVICE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xb3f8fa53_0004_438e_9003_51a46e139bfc), pid: 6 };
/// Path of the hardware an endpoint belongs to, e.g. `{1}.USB\VID_FFFF&PID_CB01&MI_00\...`.
const HARDWARE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xb3f8fa53_0004_438e_9003_51a46e139bfc), pid: 2 };

#[derive(Clone, Debug)]
pub struct Endpoint { /// cpal-style id
    pub id: String, pub render: bool, pub description: String, pub device: String, pub hardware: String }

fn text_of(s: &IPropertyStore, key: &PROPERTYKEY) -> String { unsafe { s.GetValue(key).map(|v| v.to_string()).unwrap_or_default() } }

/// The audio devices that are connected right now.
pub fn endpoints() -> Vec<Endpoint> {
    init_com();
    let mut out = vec![];
    unsafe {
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return out };
        let Ok(all) = en.EnumAudioEndpoints(windows::Win32::Media::Audio::eAll, DEVICE_STATE_ACTIVE) else { return out };
        for i in 0..all.GetCount().unwrap_or(0) {
            let Ok(d) = all.Item(i) else { continue };
            let (Ok(id), Ok(end), Ok(s)) = (d.GetId(), windows::core::Interface::cast::<IMMEndpoint>(&d), d.OpenPropertyStore(STGM_READ)) else { continue };
            let text = id.to_string().unwrap_or_default();
            windows::Win32::System::Com::CoTaskMemFree(Some(id.0 as *const c_void));
            out.push(Endpoint { id: format!("wasapi:{text}"), render: end.GetDataFlow().is_ok_and(|f| f == eRender), description: text_of(&s, &DESCRIPTION), device: text_of(&s, &DEVICE), hardware: text_of(&s, &HARDWARE) });
        }
    }
    out
}

/// Make Windows show an endpoint as "<description> (<device>)". Works without admin rights, like renaming it in the
/// Sound settings. `false` = it was called that already.
pub fn rename_endpoint(id: &str, description: &str, device: &str) -> anyhow::Result<bool> {
    init_com();
    unsafe {
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let dev = en.GetDevice(&windows::core::HSTRING::from(endpoint_id(id)))?;
        let now = dev.OpenPropertyStore(STGM_READ)?;
        if text_of(&now, &DESCRIPTION) == description && text_of(&now, &DEVICE) == device { return Ok(false); }
        let s = dev.OpenPropertyStore(STGM_READWRITE)?;
        for (key, text) in [(DESCRIPTION, description), (DEVICE, device)] {
            // must be VT_LPWSTR: with any other kind of string Windows shows the device without a name
            let mut v = PROPVARIANT { Anonymous: PROPVARIANT_0 { Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 { vt: VT_LPWSTR, Anonymous: PROPVARIANT_0_0_0 { pwszVal: SHStrDupW(&windows::core::HSTRING::from(text))? }, ..Default::default() }) } };
            let r = s.SetValue(&key, &v);
            let _ = PropVariantClear(&mut v);
            r?;
        }
        s.Commit()?;
    }
    Ok(true)
}

// ======================================================================= per-app output routing
// Windows' own "app volume and device preferences" (Settings > Sound). The factory has no public header; the layout
// below is the 21H2+ variant used by EarTrumpet (File-New-Project/EarTrumpet, AudioPolicyConfigFactoryVariantFor21H2).
use windows::core::HSTRING;
use windows::Win32::Media::Audio::{DEVICE_STATE_ACTIVE, IAudioSessionControl2, IAudioSessionManager2};
use windows::Win32::System::WinRT::RoGetActivationFactory;

#[interface("ab3d4648-e242-459f-b02f-541c70306324")]
unsafe trait IAudioPolicyConfigFactory: IUnknown {
    // IInspectable methods (declared by hand: windows-core has no `IInspectable_Impl`)
    fn get_iids(&self) -> HRESULT; fn get_runtime_class_name(&self) -> HRESULT; fn get_trust_level(&self) -> HRESULT;
    fn m01(&self) -> HRESULT; fn m02(&self) -> HRESULT; fn m03(&self) -> HRESULT; fn m04(&self) -> HRESULT; fn m05(&self) -> HRESULT;
    fn m06(&self) -> HRESULT; fn m07(&self) -> HRESULT; fn m08(&self) -> HRESULT; fn m09(&self) -> HRESULT; fn m10(&self) -> HRESULT;
    fn m11(&self) -> HRESULT; fn m12(&self) -> HRESULT; fn m13(&self) -> HRESULT; fn m14(&self) -> HRESULT; fn m15(&self) -> HRESULT;
    fn m16(&self) -> HRESULT; fn m17(&self) -> HRESULT; fn m18(&self) -> HRESULT; fn m19(&self) -> HRESULT;
    fn SetPersistedDefaultAudioEndpoint(&self, pid: u32, flow: i32, role: i32, device: *mut c_void) -> HRESULT;
    fn GetPersistedDefaultAudioEndpoint(&self, pid: u32, flow: i32, role: i32, device: *mut *mut c_void) -> HRESULT;
    fn ClearAllPersistedApplicationDefaultEndpoints(&self) -> HRESULT;
}

const MMDEVAPI: &str = r"\\?\SWD#MMDEVAPI#";
const RENDER_SUFFIX: &str = "#{e6327cad-dcec-4949-ae8a-991e976a79d2}";
const CAPTURE_SUFFIX: &str = "#{2eef81be-33fa-4800-9670-1cd474972c3f}";

fn policy_factory() -> anyhow::Result<IAudioPolicyConfigFactory> {
    init_com();
    unsafe {
        RoGetActivationFactory::<IAudioPolicyConfigFactory>(&HSTRING::from("Windows.Media.Internal.AudioPolicyConfig"))
            .map_err(|e| anyhow::anyhow!("per-app audio routing is not available on this Windows build: {e}"))
    }
}

fn long_id(cpal_id: &str, render: bool) -> HSTRING {
    HSTRING::from(format!("{MMDEVAPI}{}{}", endpoint_id(cpal_id), if render { RENDER_SUFFIX } else { CAPTURE_SUFFIX }))
}

/// Send process `pid`'s audio to `device` (cpal id), or back to the system default with `None`.
pub fn set_app_endpoint(pid: u32, device: Option<&str>, render: bool) -> anyhow::Result<()> {
    let f = policy_factory()?;
    let h = device.map(|d| long_id(d, render));
    let ptr: *mut c_void = match &h { Some(h) => unsafe { std::mem::transmute_copy::<HSTRING, *mut c_void>(h) }, None => std::ptr::null_mut() };
    let flow = if render { 0 } else { 1 };
    unsafe {
        for role in [1, 0] { f.SetPersistedDefaultAudioEndpoint(pid, flow, role, ptr).ok().map_err(|e| anyhow::anyhow!("SetPersistedDefaultAudioEndpoint({pid}): {e}"))?; }
    }
    Ok(())
}

/// Endpoint currently persisted for `pid` (cpal-style id), `None` = follows the system default.
pub fn get_app_endpoint(pid: u32, render: bool) -> anyhow::Result<Option<String>> {
    let f = policy_factory()?;
    let mut out: *mut c_void = std::ptr::null_mut();
    unsafe { f.GetPersistedDefaultAudioEndpoint(pid, if render { 0 } else { 1 }, 1, &mut out).ok()?; }
    if out.is_null() { return Ok(None); }
    let h: HSTRING = unsafe { std::mem::transmute::<*mut c_void, HSTRING>(out) };
    let s = h.to_string_lossy();
    let inner = s.strip_prefix(MMDEVAPI).unwrap_or(&s);
    let inner = inner.strip_suffix(RENDER_SUFFIX).or_else(|| inner.strip_suffix(CAPTURE_SUFFIX)).unwrap_or(inner);
    Ok(if inner.is_empty() { None } else { Some(format!("wasapi:{inner}")) })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppInfo { pub pid: u32, pub exe: String, pub name: String, pub path: String }

fn exe_of(pid: u32) -> Option<String> {
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut n = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_FORMAT(0), windows::core::PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = windows::Win32::Foundation::CloseHandle(h);
        r.ok()?;
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        std::path::Path::new(&path).file_name().map(|f| f.to_string_lossy().to_lowercase())
    }
}

fn pretty(exe: &str) -> String {
    let stem = exe.strip_suffix(".exe").unwrap_or(exe);
    let mut c = stem.chars();
    match c.next() { Some(f) => f.to_uppercase().collect::<String>() + c.as_str(), None => String::new() }
}

/// Apps that currently have an audio session on any playback device (one entry per executable).
pub fn audio_apps() -> Vec<AppInfo> {
    init_com();
    let mut out: Vec<AppInfo> = vec![];
    unsafe {
        let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return out };
        let Ok(coll) = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return out };
        for i in 0..coll.GetCount().unwrap_or(0) {
            let Ok(dev) = coll.Item(i) else { continue };
            let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
            let Ok(se) = mgr.GetSessionEnumerator() else { continue };
            for j in 0..se.GetCount().unwrap_or(0) {
                let Ok(ctl) = se.GetSession(j) else { continue };
                let Ok(c2) = windows::core::Interface::cast::<IAudioSessionControl2>(&ctl) else { continue };
                let Ok(pid) = c2.GetProcessId() else { continue };
                if pid == 0 || c2.IsSystemSoundsSession().0 == 0 { continue; }
                let Some(exe) = exe_of(pid) else { continue };
                if !out.iter().any(|a| a.exe == exe) { out.push(AppInfo { pid, name: pretty(&exe), path: exe_path_of(pid).unwrap_or_default(), exe }); }
            }
        }
    }
    out
}

/// Every process id currently running the given executable (e.g. a browser has many).
pub fn pids_of(exe: &str) -> Vec<u32> {
    use windows::Win32::System::ProcessStatus::EnumProcesses;
    let mut ids = vec![0u32; 4096];
    let mut bytes = 0u32;
    unsafe { if EnumProcesses(ids.as_mut_ptr(), (ids.len() * 4) as u32, &mut bytes).is_err() { return vec![]; } }
    ids.truncate(bytes as usize / 4);
    ids.into_iter().filter(|&p| p != 0 && exe_of(p).as_deref() == Some(exe)).collect()
}

/// Apps that own a visible top-level window (what the user thinks of as "running apps").
pub fn window_apps() -> Vec<AppInfo> {
    use windows::core::BOOL;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextLengthW, GetWindowThreadProcessId, IsWindowVisible};
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> BOOL {
        unsafe {
            if IsWindowVisible(h).as_bool() && GetWindowTextLengthW(h) > 0 {
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, Some(&mut pid));
                (*(l.0 as *mut Vec<u32>)).push(pid);
            }
        }
        BOOL(1)
    }
    let mut pids: Vec<u32> = vec![];
    unsafe { let _ = EnumWindows(Some(cb), LPARAM(&mut pids as *mut Vec<u32> as isize)); }
    let mut out: Vec<AppInfo> = vec![];
    for pid in pids {
        if let Some(exe) = exe_of(pid) {
            if !out.iter().any(|a| a.exe == exe) { out.push(AppInfo { pid, name: pretty(&exe), path: exe_path_of(pid).unwrap_or_default(), exe }); }
        }
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

/// All running processes grouped by executable name (lowercase), computed once per call.
pub fn process_map() -> std::collections::HashMap<String, Vec<u32>> {
    use windows::Win32::System::ProcessStatus::EnumProcesses;
    let mut ids = vec![0u32; 4096];
    let mut bytes = 0u32;
    let mut map: std::collections::HashMap<String, Vec<u32>> = Default::default();
    unsafe { if EnumProcesses(ids.as_mut_ptr(), (ids.len() * 4) as u32, &mut bytes).is_err() { return map; } }
    ids.truncate(bytes as usize / 4);
    for p in ids { if p != 0 { if let Some(e) = exe_of(p) { map.entry(e).or_default().push(p); } } }
    map
}

/// Full path of a process image.
pub fn exe_path_of(pid: u32) -> Option<String> {
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1040];
        let mut n = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_FORMAT(0), windows::core::PWSTR(buf.as_mut_ptr()), &mut n);
        let _ = windows::Win32::Foundation::CloseHandle(h);
        r.ok()?;
        Some(String::from_utf16_lossy(&buf[..n as usize]))
    }
}

/// The shell icon of an executable as premultiplied RGBA pixels (`size` x `size`, crisp, with alpha).
pub fn icon_rgba(path: &str, size: i32) -> Option<(usize, usize, Vec<u8>)> {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS};
    use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY};
    if path.is_empty() { return None; }
    let path = path.replace('/', "\\");
    let path = path.as_str();
    init_com();
    unsafe {
        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
        let hbmp = f.GetImage(SIZE { cx: size, cy: size }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let mut bm = BITMAP::default();
        GetObjectW(hbmp.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut BITMAP as *mut c_void));
        let (w, h) = (bm.bmWidth, bm.bmHeight);
        if w <= 0 || h <= 0 { let _ = DeleteObject(hbmp.into()); return None; }
        let mut bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB.0, ..Default::default() }, ..Default::default() };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let hdc = GetDC(None);
        let n = GetDIBits(hdc, hbmp, 0, h as u32, Some(buf.as_mut_ptr() as *mut c_void), &mut bi, DIB_RGB_COLORS);
        ReleaseDC(None, hdc);
        let _ = DeleteObject(hbmp.into());
        if n == 0 { return None; }
        for px in buf.chunks_exact_mut(4) { px.swap(0, 2); } // BGRA -> RGBA
        Some((w as usize, h as usize, buf))
    }
}
