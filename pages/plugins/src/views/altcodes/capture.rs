//! Typing a character by its code anywhere: tap Right Ctrl, type the code in hexadecimal (it shows as you type),
//! then press Enter or Space. The code is taken back with Backspace and the character is typed in its place.
//!
//! This is the decision logic only, with no system calls, so every case is tested on every system. The Windows
//! keyboard hook (`win.rs`) feeds it key events and carries out what it returns.
//!
//! What makes it safe to take the code back with Backspace: we only do so when every key since the tap went through
//! us, in the same window, with no mouse click and no shortcut in between. Anything else ends the capture and leaves
//! your text exactly as it is. Nothing is ever recorded: the only thing kept is the up to 6 hex digits of a capture
//! in progress.
//!
//! Lessons from Bob's tray app (Dec 4 2026) built in: Right Ctrl is never blocked, so Right Ctrl shortcuts still work;
//! a digit that would make an impossible code is not accepted; Enter or Space with no code pass through untouched;
//! a click, a shortcut, another window or any other key ends the capture without erasing anything.

/// Windows virtual-key codes the logic cares about (the hook passes the rest through untouched).
pub mod vk {
    pub const BACK: u32 = 0x08;
    pub const RETURN: u32 = 0x0D;
    pub const ESCAPE: u32 = 0x1B;
    pub const SPACE: u32 = 0x20;
    pub const SHIFT: u32 = 0x10;
    pub const CONTROL: u32 = 0x11;
    pub const MENU: u32 = 0x12;
    pub const LSHIFT: u32 = 0xA0;
    pub const RSHIFT: u32 = 0xA1;
    pub const LCONTROL: u32 = 0xA2;
    pub const RCONTROL: u32 = 0xA3;
    pub const LMENU: u32 = 0xA4;
    pub const RMENU: u32 = 0xA5;
    pub const LWIN: u32 = 0x5B;
    pub const RWIN: u32 = 0x5C;
    pub const NUMPAD0: u32 = 0x60;
}

/// Longest code: 10FFFF has 6 digits.
pub const MAX_DIGITS: usize = 6;
/// A capture left alone this long ends by itself, leaving the text as it is.
pub const TIMEOUT_MS: u64 = 30_000;

/// What the hook does with the key it just saw, and what to do after.
#[derive(Debug, PartialEq, Eq)]
pub struct Decision {
    /// Keep the key from reaching the app.
    pub swallow: bool,
    pub then: Option<Act>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Act {
    /// Press Backspace `erase` times, then type `text`.
    Type { erase: usize, text: String },
    /// Press Backspace this many times.
    Erase(usize),
    /// The code isn't a character; the digits are left for you to fix.
    Rejected(String),
}

const PASS: Decision = Decision { swallow: false, then: None };

#[derive(Debug, Default)]
pub struct Capture {
    /// Right Ctrl is down and nothing else has been pressed since.
    armed: bool,
    /// The capture in progress: the digits typed so far, the window, and when it started.
    on: Option<(String, usize, u64)>,
    ctrl: bool,
    alt: bool,
    win: bool,
}

/// The hex digit a key types, if any. Letters only count without Ctrl, Alt or Win (checked by the caller).
fn hex(vk: u32) -> Option<char> {
    match vk {
        0x30..=0x39 => char::from_digit(vk - 0x30, 10),
        0x41..=0x46 => char::from_digit(vk - 0x41 + 10, 16),
        v if (vk::NUMPAD0..vk::NUMPAD0 + 10).contains(&v) => char::from_digit(v - vk::NUMPAD0, 10),
        _ => None,
    }
}

/// The character a code names, or None for codes that aren't characters (surrogates, past 10FFFF, nothing).
pub fn character(code: &str) -> Option<char> {
    let n = u32::from_str_radix(code, 16).ok()?;
    if n == 0 { return None; }
    char::from_u32(n)
}

impl Capture {
    pub fn capturing(&self) -> bool { self.on.is_some() }

    fn end(&mut self) { self.on = None; }

    /// A key went down (`down`) or up. `injected` keys are ones a program typed (including ours): they pass and
    /// change nothing. `window` is the window in front; `now` is milliseconds from any fixed point.
    pub fn key(&mut self, vk: u32, down: bool, injected: bool, window: usize, now: u64) -> Decision {
        if injected {
            return PASS;
        }
        match vk {
            vk::CONTROL | vk::LCONTROL | vk::RCONTROL => self.ctrl = down,
            vk::MENU | vk::LMENU | vk::RMENU => self.alt = down,
            vk::LWIN | vk::RWIN => self.win = down,
            _ => {}
        }
        if let Some((_, w, since)) = &self.on {
            if *w != window || now.saturating_sub(*since) > TIMEOUT_MS {
                self.end();
            }
        }
        // The trigger: Right Ctrl pressed and let go on its own.
        if vk == vk::RCONTROL {
            if down {
                if self.capturing() { self.end(); }
                self.armed = !self.alt && !self.win;
            } else if std::mem::take(&mut self.armed) {
                self.on = Some((String::new(), window, now));
            }
            return PASS;
        }
        if down {
            self.armed = false;
        }
        let Some((digits, _, _)) = &mut self.on else { return PASS };
        if !down || matches!(vk, vk::SHIFT | vk::LSHIFT | vk::RSHIFT) {
            return PASS; // key releases, and Shift (for A to F)
        }
        if self.ctrl || self.alt || self.win {
            self.end(); // a shortcut: not ours
            return PASS;
        }
        match vk {
            vk::RETURN | vk::SPACE => {
                if digits.is_empty() {
                    self.end();
                    return PASS;
                }
                let code = std::mem::take(digits);
                self.end();
                let erase = code.len();
                match character(&code) {
                    Some(c) => Decision { swallow: true, then: Some(Act::Type { erase, text: c.to_string() }) },
                    None => Decision { swallow: true, then: Some(Act::Rejected(code.to_ascii_uppercase())) },
                }
            }
            vk::ESCAPE => {
                let n = digits.len();
                self.end();
                if n == 0 { PASS } else { Decision { swallow: true, then: Some(Act::Erase(n)) } }
            }
            vk::BACK => {
                if digits.pop().is_none() { self.end(); }
                PASS // the real Backspace takes the digit off the screen
            }
            _ => match hex(vk) {
                Some(d) => {
                    let mut next = digits.clone();
                    next.push(d);
                    let fits = next.len() <= MAX_DIGITS && u32::from_str_radix(&next, 16).is_ok_and(|n| n <= 0x10FFFF);
                    if fits {
                        *digits = next;
                        PASS
                    } else {
                        Decision { swallow: true, then: None } // keep the screen and the code the same
                    }
                }
                None => {
                    self.end(); // any other key: the text is yours again
                    PASS
                }
            },
        }
    }

    /// A mouse button went down: the cursor may have moved, so the digits can't safely be taken back.
    pub fn click(&mut self) {
        self.armed = false;
        self.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 7;

    /// Taps Right Ctrl, then presses `keys` (down and up), returning what the last key down decided.
    fn run(c: &mut Capture, keys: &[u32]) -> Vec<Decision> {
        c.key(vk::RCONTROL, true, false, W, 0);
        c.key(vk::RCONTROL, false, false, W, 1);
        keys.iter().map(|&k| { let d = c.key(k, true, false, W, 2); c.key(k, false, false, W, 3); d }).collect()
    }

    fn typed(erase: usize, s: &str) -> Decision { Decision { swallow: true, then: Some(Act::Type { erase, text: s.into() }) } }

    #[test]
    fn a_code_becomes_its_character_with_the_digits_taken_back() {
        let mut c = Capture::default();
        let d = run(&mut c, &[0x32, 0x32, 0x44, 0x30, vk::RETURN]);
        assert!(d[..4].iter().all(|d| *d == PASS), "digits show as you type");
        assert_eq!(d[4], typed(4, "\u{22D0}"));
        assert!(!c.capturing());
        let d = run(&mut c, &[vk::NUMPAD0 + 2, vk::NUMPAD0, 0x31, 0x34, vk::SPACE]);
        assert_eq!(d[4], typed(4, "\u{2014}"), "numpad digits and Space work too");
        let d = run(&mut c, &[0x31, 0x46, 0x36, 0x30, 0x30, vk::RETURN]);
        assert_eq!(d[5], typed(5, "\u{1F600}"), "codes past FFFF are fine");
    }

    #[test]
    fn right_ctrl_shortcuts_still_work_and_never_start_a_capture() {
        let mut c = Capture::default();
        assert_eq!(c.key(vk::RCONTROL, true, false, W, 0), PASS, "Right Ctrl is never blocked");
        assert_eq!(c.key(0x43, true, false, W, 1), PASS);
        c.key(0x43, false, false, W, 2);
        c.key(vk::RCONTROL, false, false, W, 3);
        assert!(!c.capturing(), "Right Ctrl+C is a copy, not a tap");
        c.key(vk::RMENU, true, false, W, 4);
        c.key(vk::RCONTROL, true, false, W, 5);
        c.key(vk::RCONTROL, false, false, W, 6);
        assert!(!c.capturing(), "AltGr sends Right Ctrl on some layouts: never a tap");
    }

    #[test]
    fn enter_and_space_with_no_code_pass_through() {
        let mut c = Capture::default();
        assert_eq!(run(&mut c, &[vk::RETURN]), vec![PASS]);
        assert!(!c.capturing());
        assert_eq!(run(&mut c, &[vk::SPACE]), vec![PASS]);
    }

    #[test]
    fn escape_takes_the_code_back_and_backspace_edits_it() {
        let mut c = Capture::default();
        let d = run(&mut c, &[0x41, 0x42, vk::ESCAPE]);
        assert_eq!(d[2], Decision { swallow: true, then: Some(Act::Erase(2)) });
        let d = run(&mut c, &[0x32, 0x30, 0x31, 0x39, vk::BACK, 0x34, vk::RETURN]);
        assert_eq!(d[4], PASS, "the real Backspace removes the digit on screen");
        assert_eq!(d[6], typed(4, "\u{2014}"));
        let d = run(&mut c, &[vk::BACK]);
        assert_eq!(d[0], PASS);
        assert!(!c.capturing(), "Backspace with no digits is just a Backspace");
    }

    #[test]
    fn impossible_codes_are_refused_and_left_on_screen() {
        let mut c = Capture::default();
        let d = run(&mut c, &[0x31, 0x31, 0x30, 0x30, 0x30, 0x30]);
        assert_eq!(d[5], Decision { swallow: true, then: None }, "110000 would pass 10FFFF");
        let d = run(&mut c, &[0x31, 0x30, 0x46, 0x46, 0x46, 0x46, 0x46, vk::RETURN]);
        assert_eq!(d[6], Decision { swallow: true, then: None }, "no seventh digit");
        assert_eq!(d[7], typed(6, "\u{10FFFF}"));
        let d = run(&mut c, &[0x44, 0x38, 0x30, 0x30, vk::RETURN]);
        assert_eq!(d[4], Decision { swallow: true, then: Some(Act::Rejected("D800".into())) }, "a surrogate is not a character");
        let d = run(&mut c, &[0x30, vk::RETURN]);
        assert_eq!(d[1], Decision { swallow: true, then: Some(Act::Rejected("0".into())) });
    }

    #[test]
    fn anything_unexpected_ends_the_capture_without_erasing() {
        for interrupt in [0x47u32 /* G */, 0x09 /* Tab */, 0x25 /* Left */] {
            let mut c = Capture::default();
            let d = run(&mut c, &[0x32, interrupt, vk::RETURN]);
            assert_eq!(d, vec![PASS, PASS, PASS], "key {interrupt:#x}");
        }
        let mut c = Capture::default();
        run(&mut c, &[0x32, 0x30]);
        c.click();
        assert_eq!(c.key(vk::RETURN, true, false, W, 4), PASS, "a click may have moved the cursor");
        run(&mut c, &[0x32, 0x30]);
        assert_eq!(c.key(vk::RETURN, true, false, W + 1, 4), PASS, "another window is in front");
        run(&mut c, &[0x32, 0x30]);
        assert_eq!(c.key(vk::RETURN, true, false, W, TIMEOUT_MS + 10), PASS, "a forgotten capture times out");
        run(&mut c, &[0x32]);
        c.key(vk::LCONTROL, true, false, W, 4);
        assert_eq!(c.key(0x43, true, false, W, 5), PASS, "Ctrl+C is a shortcut, not the digit C");
        assert!(!c.capturing());
    }

    #[test]
    fn shift_is_fine_for_letters_and_injected_keys_are_ignored() {
        let mut c = Capture::default();
        c.key(vk::RCONTROL, true, false, W, 0);
        c.key(vk::RCONTROL, false, false, W, 1);
        c.key(vk::LSHIFT, true, false, W, 2);
        assert_eq!(c.key(0x41, true, false, W, 3), PASS);
        c.key(vk::LSHIFT, false, false, W, 4);
        assert_eq!(c.key(vk::BACK, true, true, W, 5), PASS, "our own Backspaces change nothing");
        assert_eq!(c.key(0x39, true, false, W, 6), PASS);
        assert_eq!(c.key(vk::RETURN, true, false, W, 7), typed(2, "\u{A9}"));
    }
}
