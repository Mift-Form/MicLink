//! Keyboard shortcuts of the soundboard: reading one from the keyboard, and naming it.
use miclink_core::soundboard::Keys;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const ALT: u8 = MOD_ALT.0 as u8;
const CTRL: u8 = MOD_CONTROL.0 as u8;
const SHIFT: u8 = MOD_SHIFT.0 as u8;

/// Down now, or pressed since it was last asked: a quick tap between two frames counts too.
fn hit(vk: u16) -> bool { unsafe { GetAsyncKeyState(vk as i32) != 0 } }
fn down(vk: VIRTUAL_KEY) -> bool { unsafe { GetAsyncKeyState(vk.0 as i32) < 0 } }

fn modifiers() -> u8 { [(VK_MENU, ALT), (VK_CONTROL, CTRL), (VK_SHIFT, SHIFT)].into_iter().filter(|(k, _)| down(*k)).fold(0, |m, (_, b)| m | b) }

/// Everything that is not a mouse button, a modifier or a lock.
fn ordinary() -> impl Iterator<Item = u16> { (0x08..=0xFEu16).filter(|k| !matches!(k, 0x10..=0x12 | 0x14 | 0x5B | 0x5C | 0x90 | 0xA0..=0xA5 | 0xE5 | 0xE7 | 0xFC)) }

pub enum Read { Nothing, Cancel, Combo(Keys), /// this key alone is needed for typing
    TooCommon }

/// Waits for a combination. Ask once per frame; `None` first, which forgets what was pressed before.
#[derive(Default)]
pub struct Capture { started: bool, pub hint: Option<&'static str> }

impl Capture {
    pub fn read(&mut self) -> Read { self.take(ordinary().filter(|k| hit(*k)).collect(), modifiers()) }

    fn take(&mut self, pressed: Vec<u16>, mods: u8) -> Read {
        if !std::mem::replace(&mut self.started, true) { return Read::Nothing; }
        let Some(&key) = pressed.first() else { return Read::Nothing };
        if key == VK_ESCAPE.0 { return Read::Cancel; }
        let k = Keys { mods, key };
        if usable(k) { Read::Combo(k) } else { Read::TooCommon }
    }
    /// What to show while waiting.
    pub fn text(&self) -> String { let m = mod_names(modifiers()); if m.is_empty() { "Press the keys…".into() } else { format!("{m}…") } }
}

/// Keys that are typed with need Ctrl or Alt, or no other program would receive them any more.
fn usable(k: Keys) -> bool { matches!(k.key, 0x70..=0x87 | 0x60..=0x6F | 0x13 | 0x91 | 0xA6..=0xB7) || k.mods & (CTRL | ALT) != 0 }

fn mod_names(m: u8) -> String { [(CTRL, "Ctrl+"), (ALT, "Alt+"), (SHIFT, "Shift+")].into_iter().filter(|(b, _)| m & b != 0).map(|(_, n)| n).collect() }

pub fn name(k: Keys) -> String {
    let key = match k.key {
        0x30..=0x39 | 0x41..=0x5A => (k.key as u8 as char).to_string(),
        0x60..=0x69 => format!("Num {}", k.key - 0x60),
        0x70..=0x87 => format!("F{}", k.key - 0x6F),
        vk => unsafe {
            // the name printed on the user's own keyboard
            let scan = MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC_EX);
            let mut buf = [0u16; 32];
            let n = GetKeyNameTextW(((scan & 0xFF) << 16 | if scan & 0xFF00 != 0 { 1 << 24 } else { 0 }) as i32, &mut buf);
            if n > 0 { String::from_utf16_lossy(&buf[..n as usize]) } else { format!("Key {vk}") }
        },
    };
    mod_names(k.mods) + &key
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typing_keys_need_a_modifier() {
        let k = |mods, key| Keys { mods, key };
        assert!(usable(k(0, 0x74)) && usable(k(0, 0x61)) && usable(k(CTRL, 0x41)) && usable(k(ALT | SHIFT, 0x31)));
        assert!(!usable(k(0, 0x41)) && !usable(k(SHIFT, 0x41)) && !usable(k(0, 0x20)));
        assert_eq!(name(k(CTRL | SHIFT, 0x74)), "Ctrl+Shift+F5");
        assert_eq!(name(k(0, 0x61)), "Num 1");
    }
    #[test]
    fn capture_waits_for_a_whole_combination() {
        let mut c = Capture::default();
        assert!(matches!(c.take(vec![0x41], CTRL), Read::Nothing), "pressed before it started");
        assert!(matches!(c.take(vec![], CTRL), Read::Nothing), "only the modifier so far");
        assert!(matches!(c.take(vec![0x41], 0), Read::TooCommon));
        assert!(matches!(c.take(vec![0x41], CTRL | ALT), Read::Combo(Keys { mods: 3, key: 0x41 })));
        assert!(matches!(c.take(vec![0x1B], 0), Read::Cancel));
    }
}
