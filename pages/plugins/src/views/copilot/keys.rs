//! Keys and mouse buttons by name, and pressing them in the game.
//!
//! Names follow the game's own key names where it has one ("w", "lshift", "mwheel_up", "mouse5", "f1"), with or
//! without its "kb1_" and "mo1_" device prefixes, so a bind copied from the game's keybinding screen or
//! actionmaps.xml works as written. Keys are sent as scan codes, which games read (a virtual key alone is ignored by
//! many of them).
//!
//! Pressing keys works on Windows only, like the game; elsewhere every press answers that it isn't available.

/// One key or mouse input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// A keyboard scan code (set 1) and whether it is an extended key (sent with the 0xE0 prefix).
    Scan(u16, bool),
    /// Mouse buttons 1 to 5 (left, right, middle, back, forward).
    Mouse(u8),
    /// One notch of the mouse wheel, up (true) or down.
    Wheel(bool),
}

const LETTERS: [u16; 26] = [
    0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18, 0x19, 0x10, 0x13, 0x1F,
    0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C,
];

/// A key by name: "w", "LShift", "kb1_lalt", "mo1_mwheel_up", "Mouse 5", "F1". None for a name it doesn't know.
pub fn parse(name: &str) -> Option<Key> {
    let n: String = name.trim().to_ascii_lowercase().chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
    let n = n.strip_prefix("kb1_").or_else(|| n.strip_prefix("mo1_")).unwrap_or(&n).replace('_', "");
    let s = |c: u16| Some(Key::Scan(c, false));
    let e = |c: u16| Some(Key::Scan(c, true));
    if n.len() == 1 {
        let c = n.as_bytes()[0];
        return match c {
            b'a'..=b'z' => s(LETTERS[(c - b'a') as usize]),
            b'1'..=b'9' => s(0x02 + u16::from(c - b'1')),
            b'0' => s(0x0B),
            _ => None,
        };
    }
    if let Some(f) = n.strip_prefix('f').and_then(|d| d.parse::<u16>().ok()) {
        return match f {
            1..=10 => s(0x3B + f - 1),
            11 => s(0x57),
            12 => s(0x58),
            13..=24 => s(0x64 + f - 13),
            _ => None,
        };
    }
    if let Some(b) = n.strip_prefix("mouse").and_then(|d| d.parse::<u8>().ok()) {
        return (1..=5).contains(&b).then_some(Key::Mouse(b));
    }
    match n.as_str() {
        "space" => s(0x39),
        "enter" | "return" => s(0x1C),
        "tab" => s(0x0F),
        "escape" | "esc" => s(0x01),
        "backspace" => s(0x0E),
        "lshift" | "shift" | "leftshift" => s(0x2A),
        "rshift" | "rightshift" => s(0x36),
        "lctrl" | "ctrl" | "leftctrl" | "lcontrol" => s(0x1D),
        "rctrl" | "rightctrl" | "rcontrol" => e(0x1D),
        "lalt" | "alt" | "leftalt" => s(0x38),
        "ralt" | "rightalt" | "altgr" => e(0x38),
        "up" => e(0x48),
        "down" => e(0x50),
        "left" => e(0x4B),
        "right" => e(0x4D),
        "insert" => e(0x52),
        "delete" => e(0x53),
        "home" => e(0x47),
        "end" => e(0x4F),
        "pgup" | "pageup" => e(0x49),
        "pgdn" | "pagedown" => e(0x51),
        "mwheelup" | "wheelup" | "mousewheelup" => Some(Key::Wheel(true)),
        "mwheeldown" | "wheeldown" | "mousewheeldown" => Some(Key::Wheel(false)),
        _ => None,
    }
}

/// Presses keys. The app's is [`System`]; tests pass a fake.
pub trait Input: Send + 'static {
    fn down(&mut self, k: Key) -> Result<(), String>;
    fn up(&mut self, k: Key) -> Result<(), String>;
    /// Whether the key is held down right now (yours or ours).
    fn held(&self, k: Key) -> bool;
}

/// The computer's own keyboard and mouse.
#[derive(Default)]
pub struct System;

#[cfg(windows)]
mod sys {
    use super::Key;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

    fn send(i: INPUT) -> Result<(), String> {
        // SAFETY: one fully set INPUT, its size as Windows expects.
        let n = unsafe { SendInput(1, &i, std::mem::size_of::<INPUT>() as i32) };
        if n == 1 { Ok(()) } else { Err("Windows didn't take the key press (another program may be blocking input).".into()) }
    }

    fn key(scan: u16, ext: bool, up: bool) -> INPUT {
        let mut flags = KEYEVENTF_SCANCODE;
        if ext { flags |= KEYEVENTF_EXTENDEDKEY; }
        if up { flags |= KEYEVENTF_KEYUP; }
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: 0, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
    }

    fn mouse(flags: u32, data: i32) -> INPUT {
        INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: 0, dy: 0, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
    }

    pub fn press(k: Key, up: bool) -> Result<(), String> {
        match k {
            Key::Scan(c, ext) => send(key(c, ext, up)),
            Key::Wheel(dir) => if up { Ok(()) } else { send(mouse(MOUSEEVENTF_WHEEL, if dir { 120 } else { -120 })) },
            Key::Mouse(b) => {
                let (d, u, data) = match b {
                    1 => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
                    2 => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0),
                    3 => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
                    4 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 1),
                    _ => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 2),
                };
                send(mouse(if up { u } else { d }, data))
            }
        }
    }

    pub fn held(k: Key) -> bool {
        let vk: i32 = match k {
            Key::Mouse(1) => 0x01,
            Key::Mouse(2) => 0x02,
            Key::Mouse(3) => 0x04,
            Key::Mouse(4) => 0x05,
            Key::Mouse(_) => 0x06,
            Key::Wheel(_) => return false,
            // SAFETY: a plain lookup with no pointers.
            Key::Scan(c, ext) => unsafe { MapVirtualKeyW(if ext { 0xE000 | u32::from(c) } else { u32::from(c) }, MAPVK_VSC_TO_VK_EX) as i32 },
        };
        // SAFETY: a plain query with no pointers.
        vk != 0 && unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0
    }
}

pub const UNAVAILABLE: &str = "Pressing keys works on Windows only, like the game.";

impl Input for System {
    #[cfg(windows)]
    fn down(&mut self, k: Key) -> Result<(), String> { sys::press(k, false) }
    #[cfg(windows)]
    fn up(&mut self, k: Key) -> Result<(), String> { sys::press(k, true) }
    #[cfg(windows)]
    fn held(&self, k: Key) -> bool { sys::held(k) }
    #[cfg(not(windows))]
    fn down(&mut self, _k: Key) -> Result<(), String> { Err(UNAVAILABLE.into()) }
    #[cfg(not(windows))]
    fn up(&mut self, _k: Key) -> Result<(), String> { Err(UNAVAILABLE.into()) }
    #[cfg(not(windows))]
    fn held(&self, _k: Key) -> bool { false }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_games_key_names_and_plain_ones_both_work() {
        assert_eq!(parse("w"), Some(Key::Scan(0x11, false)));
        assert_eq!(parse("kb1_w"), parse("W"));
        assert_eq!(parse("kb1_lshift"), Some(Key::Scan(0x2A, false)));
        assert_eq!(parse("Right Alt"), Some(Key::Scan(0x38, true)));
        assert_eq!(parse("mo1_mwheel_up"), Some(Key::Wheel(true)));
        assert_eq!(parse("Mouse wheel down"), Some(Key::Wheel(false)));
        assert_eq!(parse("Mouse 5"), Some(Key::Mouse(5)));
        assert_eq!(parse("mouse6"), None);
        assert_eq!(parse("F1"), Some(Key::Scan(0x3B, false)));
        assert_eq!(parse("f12"), Some(Key::Scan(0x58, false)));
        assert_eq!(parse("0"), Some(Key::Scan(0x0B, false)));
        assert_eq!(parse("9"), Some(Key::Scan(0x0A, false)));
        assert_eq!(parse("a"), Some(Key::Scan(0x1E, false)));
        assert_eq!(parse("z"), Some(Key::Scan(0x2C, false)));
        assert_eq!(parse("nonsense"), None);
        assert_eq!(parse(""), None);
    }
}
