// "Stay awake for Discord" (keep-awake.js; off unless switched on). Going idle never drops Discord, but the computer
// going to sleep does. While the bot is connected one small helper asks the system not to sleep; the screen may still
// turn off and lock. Each helper ends by itself once the app is gone, so a crash never keeps the computer awake.
//   Windows: PowerShell holding SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED).
//   Mac: caffeinate -i, tied to the app's own process.
//   Linux: systemd-inhibit --what=sleep (without systemd it says so in the log and does nothing).

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

pub fn command(platform: &str, pid: u32) -> Option<(&'static str, Vec<String>)> {
    let s = |l: &[&str]| l.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    match platform {
        "win32" => {
            let ps = format!("$s='[DllImport(\"kernel32.dll\")] public static extern uint SetThreadExecutionState(uint f);';$k=Add-Type -MemberDefinition $s -Name P -Namespace W -PassThru;while(Get-Process -Id {pid} -ErrorAction SilentlyContinue){{[void]$k::SetThreadExecutionState([uint32]2147483649);Start-Sleep -Seconds 50}}");
            Some(("powershell.exe", s(&["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &ps])))
        }
        "darwin" => Some(("caffeinate", s(&["-i", "-w", &pid.to_string()]))),
        "linux" => Some(("systemd-inhibit", s(&["--what=sleep", "--who=Lightsmith", "--why=Connected to Discord", "--mode=block", "sh", "-c", &format!("while kill -0 {pid} 2>/dev/null; do sleep 50; done")]))),
        _ => None,
    }
}

#[derive(Default)]
pub struct Awake(Mutex<Option<Child>>);

impl Awake {
    /// Safe to call often. What changed, for the log.
    pub fn set(&self, want: bool, platform: &str) -> Option<String> {
        let mut kid = self.0.lock().unwrap();
        if kid.as_mut().is_some_and(|c| !matches!(c.try_wait(), Ok(None))) {
            *kid = None; // it ended by itself
        }
        if want && kid.is_none() {
            let (exe, args) = command(platform, std::process::id())?;
            let mut c = Command::new(exe);
            c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            }
            return Some(match c.spawn() {
                Ok(c) => {
                    *kid = Some(c);
                    "keeping the computer awake while connected to Discord".into()
                }
                Err(e) => format!("couldn't keep the computer awake: {}", e.kind()),
            });
        }
        if !want {
            let mut c = kid.take()?;
            let _ = c.kill();
            let _ = c.wait();
            return Some("the computer may sleep again".into());
        }
        None
    }
}

impl Drop for Awake {
    fn drop(&mut self) {
        self.set(false, "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_helper_ends_with_the_app() {
        for p in ["win32", "darwin", "linux"] {
            let (_, args) = command(p, 4242).unwrap();
            assert!(args.iter().any(|a| a.contains("4242")), "{p}");
        }
        assert!(command("android", 1).is_none());
        assert_eq!(Awake::default().set(false, "linux"), None);
    }
}
