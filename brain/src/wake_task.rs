// "Wake Lightsmith for schedules" (Bob's installer/bob-schedule.ps1): a Windows Task Scheduler entry, off unless it is
// switched on. Lightsmith runs its own schedules while it is open; this is only for when it isn't.
//
// The task belongs to the person who switched it on: it runs as them, without admin rights and only while they are
// signed in. Every 15 minutes it starts the brain program with --wake, which looks at the schedules, and, when one is
// due and Lightsmith isn't open, opens Lightsmith minimized so it can do it. The task never runs a job itself and holds
// no folder but the program's own. Windows only; Mac and Linux run schedules while the app is open.

use crate::config::Machine;
use crate::outside::Outside;
use std::path::Path;
use std::time::Duration;

pub const NAME: &str = "Lightsmith schedules";
/// A schedule due within this long is worth waking for.
pub const SOON: f64 = 120_000.0;

fn quoted(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// The PowerShell that adds the task (`core`: the brain program) or takes it away. It says "done" at its end.
pub fn script(core: Option<&Path>) -> String {
    let name = quoted(NAME);
    let head = format!("$ErrorActionPreference='Stop'; $n={name}; ");
    let Some(core) = core else {
        return format!("{head}if (Get-ScheduledTask -TaskPath '\\' -TaskName $n -ErrorAction SilentlyContinue) {{ Unregister-ScheduledTask -TaskPath '\\' -TaskName $n -Confirm:$false }}; 'done'");
    };
    let exe = quoted(&core.to_string_lossy());
    // conhost --headless keeps the look from flashing a console window.
    format!(
        "{head}$exe={exe}; $me=[System.Security.Principal.WindowsIdentity]::GetCurrent().Name; \
$act=New-ScheduledTaskAction -Execute (Join-Path $env:SystemRoot 'System32\\conhost.exe') -Argument ('--headless \"'+$exe+'\" --wake'); \
$trig=New-ScheduledTaskTrigger -Once -At (Get-Date).AddMinutes(1) -RepetitionInterval (New-TimeSpan -Minutes 15); \
$set=New-ScheduledTaskSettingsSet -StartWhenAvailable -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -MultipleInstances IgnoreNew -ExecutionTimeLimit (New-TimeSpan -Minutes 5); \
$who=New-ScheduledTaskPrincipal -UserId $me -LogonType Interactive -RunLevel Limited; \
$task=New-ScheduledTask -Action $act -Trigger $trig -Settings $set -Principal $who -Description 'Opens Lightsmith when one of its schedules is due and it is not open. Switch it off in Lightsmith, Tools, Schedules.'; \
Register-ScheduledTask -TaskPath '\\' -TaskName $n -InputObject $task -Force | Out-Null; 'done'"
    )
}

/// Adds or removes the task. `exists` says whether a file is there.
pub fn set(out: &dyn Outside, m: &Machine, on: bool, exists: &dyn Fn(&Path) -> bool) -> Result<(), String> {
    if m.os() != "win" {
        return Err("This works on Windows only. On this computer, schedules run while Lightsmith is open.".into());
    }
    let core = m.app_dir.join("bob-core.exe");
    if on && !(exists(&core) && exists(&m.app_dir.join("lightsmith.exe"))) {
        return Err("This needs Lightsmith's own program files, and they weren't found beside each other.".into());
    }
    let script = script(on.then_some(core.as_path()));
    let args = ["-NoProfile", "-NonInteractive", "-EncodedCommand", &crate::phone::encode(&script)].map(String::from);
    match out.run("powershell.exe", &args, Duration::from_secs(60)) {
        Some(t) if t.lines().any(|l| l.trim() == "done") => Ok(()),
        _ if on => Err("Windows didn't add the scheduled task. Nothing was changed.".into()),
        _ => Err("Windows didn't remove the scheduled task. It is still there, under Task Scheduler, \"Lightsmith schedules\".".into()),
    }
}

/// Whether a schedule waits to run (the Schedules Hand is on and one is due now or in two minutes).
pub fn due(cfg: &serde_json::Value, m: &Machine, now: f64) -> bool {
    let on = crate::hands::hand_on(cfg, "schedules", m.os());
    !crate::schedules::Schedules { cfg, m }.due(now + SOON, on, &[]).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Out(Mutex<Vec<Vec<String>>>, Option<&'static str>);
    impl Outside for Out {
        fn run(&self, file: &str, args: &[String], _: Duration) -> Option<String> {
            assert_eq!(file, "powershell.exe");
            self.0.lock().unwrap().push(args.to_vec());
            self.1.map(String::from)
        }
        fn get(&self, _: &str, _: &[(String, String)]) -> Result<crate::outside::WebReply, String> {
            Err("no web in a test".into())
        }
    }
    fn win() -> Machine {
        let mut m = Machine::test();
        m.platform = "win32".into();
        m.app_dir = "C:\\Apps\\It's here".into();
        m
    }

    #[test]
    fn the_task_is_the_persons_own_and_only_on_windows() {
        let out = Out(Mutex::new(vec![]), Some("done\r\n"));
        assert!(set(&out, &Machine::test(), true, &|_| true).unwrap_err().contains("Windows only"));
        assert!(set(&out, &win(), true, &|_| false).is_err());
        assert!(out.0.lock().unwrap().is_empty());
        set(&out, &win(), true, &|_| true).unwrap();
        set(&out, &win(), false, &|_| false).unwrap();
        assert_eq!(out.0.lock().unwrap().len(), 2);
        let s = script(Some(Path::new("C:\\It's\\bob-core.exe")));
        assert!(s.contains("$exe='C:\\It''s\\bob-core.exe'") && s.contains("-RunLevel Limited") && s.contains("--wake"));
        assert!(set(&Out(Mutex::new(vec![]), None), &win(), true, &|_| true).unwrap_err().contains("Nothing was changed"));
    }

    #[test]
    fn only_a_due_schedule_wakes_the_app() {
        let dir = std::env::temp_dir().join(format!("ls-wake-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (m, now) = (Machine::test(), 1_800_000_000_000.0);
        let cfg = |on: bool| serde_json::json!({ "dataDir": dir.to_string_lossy(), "hands": { "enabled": true, "schedules": { "on": on } } });
        assert!(!due(&cfg(true), &m, now));
        let c = cfg(true);
        crate::schedules::Schedules { cfg: &c, m: &m }.add("Tidy", serde_json::json!({ "kind": "chat", "task": "x" }), &serde_json::json!({ "type": "interval", "everyMinutes": 60 }), true, now).unwrap();
        assert!(!due(&c, &m, now + 10.0 * 60_000.0));
        assert!(due(&c, &m, now + 59.0 * 60_000.0), "two minutes ahead counts");
        assert!(!due(&cfg(false), &m, now + 90.0 * 60_000.0), "the Hand is off");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
