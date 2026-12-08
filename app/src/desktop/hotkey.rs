//! The global shortcut (Settings, General, Global shortcut; off unless turned on): a key combination that opens the
//! quick prompt box (bob-quick --ask) over any app. The switch and the key are the brain's (globalAsk in
//! /api/harness); the window registers the key with the system. On Linux this needs X11; under Wayland the system
//! keeps global keys to itself, so the setting says so and points to the desktop's own shortcut settings.
use global_hotkey::hotkey::HotKey;
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use std::process::Child;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// Bob's key names ("CommandOrControl+Shift+Space") as the system's: Ctrl on Windows and Linux, Cmd on a Mac.
pub fn parse(key: &str) -> Result<HotKey, String> {
    key.parse::<HotKey>().map_err(|e| format!("The shortcut {} isn't one the system knows ({}).", key, e))
}

static ROUTE: Mutex<Option<(Sender<u32>, Wake)>> = Mutex::new(None);

pub struct Shortcut {
    manager: GlobalHotKeyManager,
    key: Option<(String, HotKey)>,
    pressed: Receiver<u32>,
    ask_box: Option<Child>,
}

impl Shortcut {
    /// Ready to register a key. Must run on the window's own thread (the system delivers the key there).
    pub fn new(wake: Wake) -> Result<Shortcut, String> {
        let manager = GlobalHotKeyManager::new().map_err(|e| {
            if cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some() {
                "Global shortcuts need X11. Under Wayland, add a shortcut in your desktop's keyboard settings that runs bob-quick --ask.".to_string()
            } else { format!("The system refused global shortcuts ({}).", e) }
        })?;
        let (tx, pressed) = channel();
        *ROUTE.lock().unwrap() = Some((tx, wake));
        GlobalHotKeyEvent::set_event_handler(Some(|e: GlobalHotKeyEvent| {
            if e.state == HotKeyState::Pressed {
                if let Some((tx, wake)) = ROUTE.lock().unwrap().as_ref() { let _ = tx.send(e.id); wake(); }
            }
        }));
        Ok(Shortcut { manager, key: None, pressed, ask_box: None })
    }

    /// Registers `key`, or nothing for None. Another app holding the same key is reported.
    pub fn set(&mut self, key: Option<&str>) -> Result<(), String> {
        if self.key.as_ref().map(|k| k.0.as_str()) == key { return Ok(()); }
        if let Some((_, old)) = self.key.take() { let _ = self.manager.unregister(old); }
        let Some(name) = key else { return Ok(()) };
        let hk = parse(name)?;
        self.manager.register(hk).map_err(|e| format!("Another app already uses {} ({}). Pick another key.", label(name), e))?;
        self.key = Some((name.to_string(), hk));
        Ok(())
    }

    /// True when the key was pressed since the last look.
    pub fn pressed(&self) -> bool {
        let id = self.key.as_ref().map(|k| k.1.id());
        self.pressed.try_iter().fold(false, |any, x| any || Some(x) == id)
    }

    /// Opens the quick prompt box (bob-quick beside this program), unless it is already open.
    pub fn open_ask_box(&mut self, port: u16) -> Result<(), String> {
        if let Some(c) = self.ask_box.as_mut() { if matches!(c.try_wait(), Ok(None)) { return Ok(()); } }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let quick = exe.with_file_name(format!("bob-quick{}", std::env::consts::EXE_SUFFIX));
        let child = std::process::Command::new(&quick).args(["--ask", "--port", &port.to_string()]).spawn()
            .map_err(|e| format!("Couldn't open the quick prompt box ({}: {}).", quick.display(), e))?;
        self.ask_box = Some(child);
        Ok(())
    }
}

impl Drop for Shortcut {
    fn drop(&mut self) {
        if let Some((_, k)) = self.key.take() { let _ = self.manager.unregister(k); }
        // The ask box this window opened closes with it.
        if let Some(mut c) = self.ask_box.take() { let _ = c.kill(); let _ = c.wait(); }
    }
}

/// "CommandOrControl+Shift+Space" as people say it on this system.
pub fn label(key: &str) -> String {
    let cmd = if cfg!(target_os = "macos") { "Cmd" } else { "Ctrl" };
    key.replace("CommandOrControl", cmd).replace("CmdOrCtrl", cmd)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_settings_offers_is_one_the_system_knows() {
        for k in ["CommandOrControl+Shift+Space", "CommandOrControl+Space", "CommandOrControl+Alt+B", "Alt+Shift+B"] {
            assert!(parse(k).is_ok(), "{}", k);
        }
        assert!(parse("Hyper+Nothing").is_err());
        assert_eq!(label("CommandOrControl+Alt+B"), if cfg!(target_os = "macos") { "Cmd+Alt+B" } else { "Ctrl+Alt+B" });
    }
}
