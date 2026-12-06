//! Launch at startup (Settings, General; off unless turned on). Uses each system's own per-user place, so it needs no
//! administrator rights and touches nothing outside your account:
//!
//! - Windows: a "Lightsmith" value in HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run (the list Task
//!   Manager's Startup apps shows, where you can also turn it off).
//! - macOS: ~/Library/LaunchAgents/ca.mousewurx.lightsmith.plist (RunAtLoad).
//! - Linux: $XDG_CONFIG_HOME/autostart/ca.mousewurx.lightsmith.desktop (~/.config when unset), the freedesktop way
//!   every desktop reads. An AppImage is started from the AppImage itself.
//!
//! The program starts with `--hidden`: in the tray when the tray is on, else as a normal window.
//! The state is read back from the system at every start, so turning it off elsewhere shows here too.
// Each system uses only its own part; the tests check them all.
#![cfg_attr(not(test), allow(dead_code))]
use std::path::{Path, PathBuf};

pub const ID: &str = "ca.mousewurx.lightsmith";
pub const NAME: &str = "Lightsmith";
pub const HIDDEN: &str = "--hidden";

/// Quotes a path for a desktop entry's Exec= line: in double quotes, with " ` $ \ escaped.
pub fn exec_quote(p: &str) -> String {
    let mut out = String::from("\"");
    for c in p.chars() { if matches!(c, '"' | '`' | '$' | '\\') { out.push('\\'); } out.push(c); }
    out.push('"');
    out
}

/// The Linux autostart file under the user's config folder.
pub fn linux_file(config_home: &Path) -> PathBuf { config_home.join("autostart").join(format!("{}.desktop", ID)) }

pub fn linux_entry(program: &str) -> String {
    format!("[Desktop Entry]\nType=Application\nName={NAME}\nComment=Local AI assistant\nExec={} {HIDDEN}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n", exec_quote(program))
}

/// On while the file is there and hasn't been switched off in the desktop's own settings.
pub fn linux_on(text: &str) -> bool {
    !text.lines().map(|l| l.split_whitespace().collect::<String>().to_ascii_lowercase()).any(|l| l == "hidden=true" || l == "x-gnome-autostart-enabled=false")
}

pub fn mac_file(home: &Path) -> PathBuf { home.join("Library").join("LaunchAgents").join(format!("{}.plist", ID)) }

fn xml(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }

pub fn mac_plist(program: &str) -> String {
    format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>{ID}</string>\n  <key>ProgramArguments</key>\n  <array><string>{}</string><string>{HIDDEN}</string></array>\n  <key>RunAtLoad</key><true/>\n  <key>ProcessType</key><string>Interactive</string>\n</dict>\n</plist>\n", xml(program))
}

/// The Run key's value on Windows: the program in quotes, then --hidden.
pub fn windows_value(program: &str) -> String { format!("\"{}\" {}", program, HIDDEN) }

/// A file-based login item (Linux, macOS): whether it is on, and turning it on or off.
pub struct FileItem { pub file: PathBuf, pub text: String }

impl FileItem {
    pub fn on(&self) -> bool {
        match std::fs::read_to_string(&self.file) { Ok(t) => !self.file.extension().is_some_and(|e| e == "desktop") || linux_on(&t), Err(_) => false }
    }
    pub fn set(&self, on: bool) -> Result<(), String> {
        if !on {
            return match std::fs::remove_file(&self.file) { Ok(()) => Ok(()), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()), Err(e) => Err(e.to_string()) };
        }
        if let Some(d) = self.file.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
        std::fs::write(&self.file, &self.text).map_err(|e| e.to_string())
    }
}

/// This program as the login item should start it.
fn program() -> Result<String, String> {
    if let Some(a) = std::env::var_os("APPIMAGE").filter(|_| cfg!(target_os = "linux")) { return Ok(a.to_string_lossy().into_owned()); }
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).map_err(|e| format!("Couldn't find this program's own file ({}).", e))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn file_item() -> Result<FileItem, String> {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config"))).ok_or("Your home folder isn't known (HOME is not set).")?;
    Ok(FileItem { file: linux_file(&config), text: linux_entry(&program()?) })
}

#[cfg(target_os = "macos")]
fn file_item() -> Result<FileItem, String> {
    let home = std::env::var_os("HOME").map(PathBuf::from).ok_or("Your home folder isn't known (HOME is not set).")?;
    Ok(FileItem { file: mac_file(&home), text: mac_plist(&program()?) })
}

#[cfg(not(windows))]
pub fn is_on() -> Result<bool, String> { Ok(file_item()?.on()) }

#[cfg(not(windows))]
pub fn set(on: bool) -> Result<(), String> { file_item()?.set(on) }

#[cfg(windows)]
mod win {
    use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
    use windows_sys::Win32::System::Registry::*;

    const RUN: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    fn wide(s: &str) -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() }

    fn open(write: bool) -> Result<HKEY, String> {
        let mut key: HKEY = std::ptr::null_mut();
        let access = if write { KEY_SET_VALUE | KEY_QUERY_VALUE } else { KEY_QUERY_VALUE };
        let r = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), 0, access, &mut key) };
        if r == ERROR_SUCCESS { Ok(key) } else { Err(format!("Couldn't open your startup list (error {}).", r)) }
    }

    pub fn is_on() -> Result<bool, String> {
        let key = open(false)?;
        let r = unsafe { RegQueryValueExW(key, wide(super::NAME).as_ptr(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
        unsafe { RegCloseKey(key) };
        Ok(r == ERROR_SUCCESS)
    }

    pub fn set(on: bool) -> Result<(), String> {
        let key = open(true)?;
        let name = wide(super::NAME);
        let r = if on {
            let value = wide(&super::windows_value(&super::program()?));
            unsafe { RegSetValueExW(key, name.as_ptr(), 0, REG_SZ, value.as_ptr() as *const u8, (value.len() * 2) as u32) }
        } else {
            match unsafe { RegDeleteValueW(key, name.as_ptr()) } { ERROR_FILE_NOT_FOUND => ERROR_SUCCESS, r => r }
        };
        unsafe { RegCloseKey(key) };
        if r == ERROR_SUCCESS { Ok(()) } else { Err(format!("Couldn't change your startup list (error {}).", r)) }
    }
}

#[cfg(windows)]
pub use win::{is_on, set};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_desktop_entry_quotes_the_program_and_starts_hidden() {
        let e = linux_entry("/opt/My Apps/light$smith");
        assert!(e.contains("Exec=\"/opt/My Apps/light\\$smith\" --hidden\n"), "{}", e);
        assert!(linux_on(&e));
        assert!(!linux_on(&format!("{}Hidden=true\n", e)));
        assert!(!linux_on(&e.replace("X-GNOME-Autostart-enabled=true", "X-GNOME-Autostart-enabled = false")));
        assert_eq!(linux_file(Path::new("/h/.config")), PathBuf::from("/h/.config/autostart/ca.mousewurx.lightsmith.desktop"));
    }

    #[test]
    fn the_launch_agent_and_the_run_value_start_hidden() {
        let p = mac_plist("/Applications/A&B.app/Contents/MacOS/lightsmith");
        assert!(p.contains("<string>/Applications/A&amp;B.app/Contents/MacOS/lightsmith</string><string>--hidden</string>"));
        assert!(p.contains("<key>RunAtLoad</key><true/>"));
        assert_eq!(mac_file(Path::new("/Users/x")), PathBuf::from("/Users/x/Library/LaunchAgents/ca.mousewurx.lightsmith.plist"));
        assert_eq!(windows_value("C:\\Program Files\\Lightsmith\\lightsmith.exe"), "\"C:\\Program Files\\Lightsmith\\lightsmith.exe\" --hidden");
    }

    #[test]
    fn a_file_item_turns_on_and_off_in_a_folder_it_is_given() {
        let dir = std::env::temp_dir().join(format!("lightsmith-startup-{}", std::process::id()));
        let item = FileItem { file: linux_file(&dir), text: linux_entry("/x/lightsmith") };
        assert!(!item.on());
        item.set(true).unwrap();
        assert!(item.on());
        item.set(false).unwrap();
        assert!(!item.on());
        item.set(false).unwrap(); // already off is fine
        let _ = std::fs::remove_dir_all(dir);
    }
}
