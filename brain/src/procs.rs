// Programs that run on their own beside the brain: the Forge (forge.mjs) started from the Lab, its lesson importer,
// and the Forge's own one-off calls (forge.mjs --kill <pod>, --status). Node starts them with spawn and keeps only the
// process id; whether one still runs is asked of the computer (process.kill(pid, 0)) and Stop sends it SIGTERM
// (process.kill(pid)). They go through `Outside` (launch, alive, kill, run_in), so tests pass fakes; `Real` uses these.
//
// A launched program is reaped on a thread of its own when it ends (Node's libuv does the same), so an ended one never
// stays behind as a zombie that would still answer "alive".

use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// One program to start: what Node's spawn gets.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Launch {
    pub exe: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    /// The whole environment it gets (Bob's own with his additions laid over, as `{ ...process.env, ... }`).
    pub env: BTreeMap<String, String>,
    /// Written to its standard input at once, the pipe then left open for ten minutes (launchForge's "yes"). None:
    /// its input is closed ('ignore').
    pub input: Option<Vec<u8>>,
    /// Its output and errors are added to the end of this file ('a'). None: both thrown away ('ignore').
    pub log: Option<PathBuf>,
    /// Its own process group (detached: true), so it carries on when Bob closes.
    pub detached: bool,
}

/// Called once with the exit code when a launched program ends (None when a signal ended it, Node's null).
pub type OnExit = Box<dyn FnOnce(Option<i32>) + Send>;

/// How long launchForge keeps the input pipe open after its "yes" (the Forge reads it when it asks).
const INPUT_OPEN: Duration = Duration::from_secs(10 * 60);

fn command(l: &Launch) -> Command {
    let mut c = Command::new(&l.exe);
    c.args(&l.args).current_dir(&l.cwd).env_clear().envs(&l.env);
    #[cfg(unix)]
    if l.detached {
        use std::os::unix::process::CommandExt;
        c.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP for detached (Node's flags), CREATE_NO_WINDOW otherwise
        // (windowsHide).
        c.creation_flags(if l.detached { 0x0000_0008 | 0x0000_0200 } else { 0x0800_0000 });
    }
    c
}

fn log_out(l: &Launch) -> std::io::Result<(Stdio, Stdio)> {
    match &l.log {
        Some(f) => {
            let file = std::fs::OpenOptions::new().create(true).append(true).open(f)?;
            Ok((Stdio::from(file.try_clone()?), Stdio::from(file)))
        }
        None => Ok((Stdio::null(), Stdio::null())),
    }
}

/// Starts it and returns its process id; `on_exit` runs on the reaping thread when it ends. Err is Node's words when
/// it couldn't start ("spawn <file> ENOENT").
pub fn launch(l: &Launch, on_exit: OnExit) -> Result<u32, String> {
    let (out, err) = log_out(l).map_err(|e| e.to_string())?;
    let mut c = command(l);
    c.stdin(if l.input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(out).stderr(err);
    let mut child = c.spawn().map_err(|e| crate::runner::spawn_words(&l.exe, &e))?;
    let pid = child.id();
    let mut input = child.stdin.take();
    if let (Some(i), Some(text)) = (input.as_mut(), l.input.as_ref()) {
        let _ = i.write_all(text);
        let _ = i.flush();
    }
    let _ = std::thread::Builder::new().name(format!("reap-{pid}")).spawn(move || {
        let began = Instant::now();
        let code = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st.code(),
                Ok(None) => {
                    if input.is_some() && began.elapsed() >= INPUT_OPEN {
                        input = None;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
                Err(_) => break None,
            }
        };
        drop(input);
        on_exit(code);
    });
    Ok(pid)
}

/// Runs it to its end and gives its exit code and everything it printed (out and errors together, as runForgeCmd
/// collects them). Stopped after `timeout` when one is given (code -1, as Node's), never otherwise.
pub fn run_in(l: &Launch, timeout: Option<Duration>) -> (i32, String) {
    let mut c = command(l);
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let Ok(mut child) = c.spawn() else { return (-1, String::new()) };
    let take = |r: Option<Box<dyn std::io::Read + Send>>, tx: std::sync::mpsc::Sender<Vec<u8>>| {
        std::thread::spawn(move || {
            if let Some(mut r) = r {
                let mut b = [0u8; 8192];
                while let Ok(n) = r.read(&mut b) {
                    if n == 0 || tx.send(b[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        })
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let a = take(child.stdout.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>), tx.clone());
    let b = take(child.stderr.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>), tx);
    let began = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.code().unwrap_or(-1),
            Ok(None) if timeout.is_none_or(|t| began.elapsed() < t) => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break -1;
            }
        }
    };
    let _ = (a.join(), b.join());
    let out: Vec<u8> = rx.try_iter().flatten().collect();
    (code, String::from_utf8_lossy(&out).into_owned())
}

/// lab-forge.js alive: process.kill(pid, 0) succeeds, or fails only for want of permission (EPERM).
#[cfg(unix)]
pub fn alive(pid: u32) -> bool {
    let Ok(p) = i32::try_from(pid) else { return false };
    if p <= 0 {
        return false;
    }
    // SAFETY: kill with signal 0 only asks whether the process exists; it sends nothing.
    let r = unsafe { libc::kill(p, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// lab-forge.js alive on Windows: libuv opens the process and asks whether it has ended (unproven in our lab, as we
/// have yet to test on Windows).
#[cfg(windows)]
pub fn alive(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    if pid == 0 {
        return false;
    }
    // SAFETY: the handle is checked before use and closed after.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code = 0u32;
        let ok = GetExitCodeProcess(h, &mut code) != 0;
        CloseHandle(h);
        ok && code == STILL_ACTIVE as u32
    }
}

#[cfg(not(any(unix, windows)))]
pub fn alive(_pid: u32) -> bool {
    false
}

/// process.kill(pid): SIGTERM (on Windows libuv ends the process).
#[cfg(unix)]
pub fn kill(pid: u32) {
    if let Ok(p) = i32::try_from(pid) {
        if p > 0 {
            // SAFETY: SIGTERM to one process id; never 0 or a negative id (a whole group).
            unsafe {
                libc::kill(p, libc::SIGTERM);
            }
        }
    }
}

#[cfg(windows)]
pub fn kill(pid: u32) {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};
    if pid == 0 {
        return;
    }
    // SAFETY: the handle is checked before use and closed after.
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() {
            TerminateProcess(h, 1);
            CloseHandle(h);
        }
    }
}

#[cfg(not(any(unix, windows)))]
pub fn kill(_pid: u32) {}

/// The Node program that runs Bob's scripts (selftools.js nodeCmd, process.execPath): BOB_NODE when it is set, as the
/// Lightsmith app starts the brain, else node on the PATH (unproven in our lab beyond Linux, as we have yet to test).
pub fn node_exe(env: &BTreeMap<String, String>, platform: &str) -> String {
    match env.get("BOB_NODE").filter(|v| !v.is_empty()) {
        Some(n) => n.clone(),
        None => (if platform == "win32" { "node.exe" } else { "node" }).to_string(),
    }
}

// ---------------------------------------------------------------- a command typed in the Lab console

/// A command the console runs (lab-console.js runCommand): what is typed goes to its input.
pub trait JobIn: Send {
    /// Writes to its input; Err with the reason when it isn't listening.
    fn write(&mut self, text: &str) -> Result<(), String>;
    fn pid(&self) -> u32;
}

/// Its output and errors, as they come.
pub type OnOutput = Box<dyn Fn(&[u8]) + Send + Sync>;

struct RealJob {
    input: Option<std::process::ChildStdin>,
    pid: u32,
}

impl JobIn for RealJob {
    fn write(&mut self, text: &str) -> Result<(), String> {
        let i = self.input.as_mut().ok_or("write EPIPE")?;
        i.write_all(text.as_bytes()).and_then(|_| i.flush()).map_err(|e| e.to_string())
    }
    fn pid(&self) -> u32 {
        self.pid
    }
}

/// Starts a command with its input, output and errors piped (its own process group off Windows, so Stop ends all it
/// started); `out` gets every piece it prints, `on_exit` its exit code once it has ended and both streams closed.
pub fn start_job(l: &Launch, out: OnOutput, on_exit: OnExit) -> Result<Box<dyn JobIn>, String> {
    let mut c = command(l);
    c.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| crate::runner::spawn_words(&l.exe, &e))?;
    let pid = child.id();
    let out = std::sync::Arc::new(out);
    let pipe = |r: Option<Box<dyn std::io::Read + Send>>, out: std::sync::Arc<OnOutput>| {
        std::thread::spawn(move || {
            if let Some(mut r) = r {
                let mut b = [0u8; 8192];
                while let Ok(n) = r.read(&mut b) {
                    if n == 0 {
                        break;
                    }
                    out(&b[..n]);
                }
            }
        })
    };
    let a = pipe(child.stdout.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>), out.clone());
    let b = pipe(child.stderr.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>), out);
    let input = child.stdin.take();
    let _ = std::thread::Builder::new().name(format!("job-{pid}")).spawn(move || {
        let code = child.wait().ok().and_then(|s| s.code());
        let _ = (a.join(), b.join());
        on_exit(code);
    });
    Ok(Box::new(RealJob { input, pid }))
}

/// lab-console.js killTree: taskkill /T on Windows, the process group elsewhere (SIGTERM, SIGKILL three seconds
/// later). Never 0, which would mean every process in the group.
pub fn kill_tree(pid: u32, platform: &str) -> bool {
    if pid == 0 {
        return false;
    }
    if platform == "win32" {
        if let Ok(mut c) = Command::new("taskkill").args(["/pid", &pid.to_string(), "/T", "/F"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            std::thread::spawn(move || c.wait());
        }
        return true;
    }
    #[cfg(unix)]
    {
        let Ok(p) = i32::try_from(pid) else { return false };
        // SAFETY: signals to this one process group (or the process alone when it has none); never 0 or -1.
        unsafe {
            if libc::kill(-p, libc::SIGTERM) != 0 {
                libc::kill(p, libc::SIGTERM);
            }
        }
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(3));
            // SAFETY: as above.
            unsafe {
                libc::kill(-p, libc::SIGKILL);
            }
        });
    }
    true
}
