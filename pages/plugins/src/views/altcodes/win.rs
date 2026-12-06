//! The Windows side of typing by code: a low-level keyboard and mouse hook on a thread of its own, feeding
//! [`Capture`], and `SendInput` for the Backspaces and the character.
//!
//! The hook callback only asks `Capture` and returns, so keys are never slowed (Windows drops a hook that is slow:
//! LowLevelHooksTimeout). Typing happens after the callback, on the hook's thread. Keys are never written anywhere.
//! Programs running as administrator don't receive what a normal program types (Windows UIPI); some games' anti-cheat
//! ignores typed input too.
use super::capture::{Act, Capture};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VK_BACK};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, KBDLLHOOKSTRUCT, LLKHF_INJECTED, MSG,
    WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_KEYDOWN, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_QUIT, WM_RBUTTONDOWN, WM_SYSKEYDOWN, WM_XBUTTONDOWN,
};

static CAPTURE: Mutex<Option<Capture>> = Mutex::new(None);
/// What to type once the callback has returned.
static PENDING: Mutex<Vec<Act>> = Mutex::new(Vec::new());
/// The hook thread's id, 0 when not running.
static THREAD: AtomicU32 = AtomicU32::new(0);
/// The last thing typed or refused, for the page.
pub static LAST: Mutex<Option<Act>> = Mutex::new(None);

const WM_TYPE: u32 = WM_APP + 1;

unsafe extern "system" fn keyboard(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = &*(l as *const KBDLLHOOKSTRUCT);
        let down = w as u32 == WM_KEYDOWN || w as u32 == WM_SYSKEYDOWN;
        let injected = k.flags & LLKHF_INJECTED != 0;
        let window = GetForegroundWindow() as usize;
        // try_lock: never wait inside the hook; a busy lock means the key just passes.
        if let Ok(mut g) = CAPTURE.try_lock() {
            if let Some(c) = g.as_mut() {
                let d = c.key(k.vkCode, down, injected, window, u64::from(k.time));
                if let Some(act) = d.then {
                    if let Ok(mut p) = PENDING.lock() { p.push(act); }
                    PostThreadMessageW(THREAD.load(Ordering::Relaxed), WM_TYPE, 0, 0);
                }
                if d.swallow {
                    return 1;
                }
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, w, l)
}

unsafe extern "system" fn mouse(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code >= 0 && matches!(w as u32, WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN) {
        if let Ok(mut g) = CAPTURE.try_lock() {
            if let Some(c) = g.as_mut() { c.click(); }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, w, l)
}

fn key_input(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } } }
}

/// Backspace `erase` times, then the text as UTF-16 (a pair for characters past FFFF).
fn send(erase: usize, text: &str) {
    let mut v = Vec::with_capacity(erase * 2 + text.len() * 4);
    for _ in 0..erase {
        v.push(key_input(VK_BACK, 0, 0));
        v.push(key_input(VK_BACK, 0, KEYEVENTF_KEYUP));
    }
    for u in text.encode_utf16() {
        v.push(key_input(0, u, KEYEVENTF_UNICODE));
        v.push(key_input(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
    }
    if !v.is_empty() {
        unsafe { SendInput(v.len() as u32, v.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    }
}

pub fn running() -> bool { THREAD.load(Ordering::Relaxed) != 0 }

/// Starts the hook (once). Errors name what failed.
pub fn start() -> Result<(), String> {
    if running() {
        return Ok(());
    }
    *CAPTURE.lock().map_err(|_| "busy")? = Some(Capture::default());
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("alt-codes-hook".into()).spawn(move || unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let kb = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), module, 0);
        let ms = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), module, 0);
        if kb.is_null() || ms.is_null() {
            if !kb.is_null() { UnhookWindowsHookEx(kb); }
            if !ms.is_null() { UnhookWindowsHookEx(ms); }
            let _ = tx.send(Err("Windows refused the keyboard hook".to_string()));
            return;
        }
        THREAD.store(GetCurrentThreadId(), Ordering::Relaxed);
        let _ = tx.send(Ok(()));
        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            if msg.message == WM_TYPE {
                let acts = std::mem::take(&mut *PENDING.lock().unwrap_or_else(|e| e.into_inner()));
                for a in acts {
                    match &a {
                        Act::Type { erase, text } => send(*erase, text),
                        Act::Erase(n) => send(*n, ""),
                        Act::Rejected(_) => {}
                    }
                    if !matches!(a, Act::Erase(_)) {
                        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some(a);
                    }
                }
            }
        }
        UnhookWindowsHookEx(kb);
        UnhookWindowsHookEx(ms);
        THREAD.store(0, Ordering::Relaxed);
    }).map_err(|e| e.to_string())?;
    rx.recv().map_err(|_| "the hook thread ended".to_string())?
}

/// Stops the hook and forgets any capture in progress.
pub fn stop() {
    let id = THREAD.load(Ordering::Relaxed);
    if id != 0 {
        unsafe { PostThreadMessageW(id, WM_QUIT, 0, 0) };
    }
    if let Ok(mut g) = CAPTURE.lock() { *g = None; }
}
