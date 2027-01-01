// The box a job runs in when nobody is watching it (coding_jobs.rs): one folder, and a sandbox for every command.
//
// Lightsmith's own tools are kept to the folder by `refuses`, before they look at a path. What the model runs is kept to
// it by the system: on Windows an AppContainer of the run's own with no network (data/win-offline.cs), on Linux
// bubblewrap. Both see the job's folder, the temp folder beside it, the system's own programs and the tool folders the
// run was given, no more. A Mac has no such sandbox here (sandbox-exec only takes the internet away), so nothing runs.
// `check` proves it on this computer before the first job: a program inside tries each way out.

use crate::{hands, js, Machine};
use serde_json::{json, Value};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// What the model reads after each command.
pub const RAN: &str = "It ran in a sandbox that sees only this job's folder and the system's programs, with no internet.";
/// The first argument that makes the runner the program inside the sandbox (`inside`).
pub const INSIDE: &str = "--inside-the-box";

#[derive(Debug, Clone)]
enum Way {
    /// Windows: the sandbox program, the sandbox's own name, and the most memory a command may hold.
    AppContainer { exe: PathBuf, name: String, memory_gb: u64 },
    Bwrap { tools: Vec<PathBuf> },
}

#[derive(Debug, Clone)]
pub struct JobBox {
    /// The one folder the job has.
    pub folder: PathBuf,
    /// The commands' temp folder and home, outside `folder` so its leftovers don't mix with the work.
    pub tmp: PathBuf,
    way: Way,
}

/// The sandbox of one run: made once, lent to one job at a time, taken off this computer at the end.
pub struct Sandbox {
    way: Way,
    /// The tool folders it was let into, and the job's folders it is let into now.
    tools: Vec<PathBuf>,
    now: Vec<PathBuf>,
}

/// A long-lived folder nobody means to hand over whole: a drive, the person's own folder or anything above it.
fn too_wide(m: &Machine, dir: &Path) -> bool {
    dir.parent().is_none() || hands::is_inside(m, &js::ps(dir), &js::ps(&m.home_dir))
}

fn helper(way: &Way, args: &[&str]) -> bool {
    let Way::AppContainer { exe, name, .. } = way else { return true };
    let mut c = Command::new(exe);
    c.args(["--box", name]).args(args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c.status().is_ok_and(|s| s.success())
}

impl Sandbox {
    /// `name`: this run's own, so it has nothing another run or the app was ever given. `bin`: where Windows' sandbox
    /// program is built. `tools`: folders of programs the commands may read and start.
    pub fn open(m: &Machine, bin: &Path, name: &str, tools: &[PathBuf], memory_gb: u64) -> Result<Sandbox, String> {
        for t in tools {
            if !t.is_absolute() || !t.is_dir() {
                return Err(format!("{} is not a folder (give its full path)", t.display()));
            }
            if too_wide(m, t) {
                return Err(format!("{} is too much to let the sandbox read: give the folder the programs are in", t.display()));
            }
        }
        let tools: Vec<PathBuf> = tools.iter().map(|t| js::real(t)).collect();
        let way = match m.os() {
            "win" => {
                let exe = crate::agent::hands_run::ensure_sandbox(bin, m).ok_or("the Windows sandbox program couldn't be built here")?;
                Way::AppContainer { exe, name: name.into(), memory_gb }
            }
            "linux" => {
                if !Command::new("bwrap").arg("--version").output().is_ok_and(|o| o.status.success()) {
                    return Err("commands need bubblewrap on Linux (the package is called bubblewrap), and it isn't installed".into());
                }
                Way::Bwrap { tools: tools.clone() }
            }
            _ => return Err("there is no sandbox for commands on this system yet: use Windows or Linux".into()),
        };
        let mut s = Sandbox { way, tools: Vec::new(), now: Vec::new() };
        for t in tools {
            // Every sandbox may read what Windows installs there already, and changing it takes an administrator.
            let open = ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "SystemRoot"].iter().filter_map(|k| m.env(k)).any(|d| hands::is_inside(m, d, &js::ps(&t)));
            if !open && !helper(&s.way, &["grant", &js::ps(&t), "read"]) {
                return Err(format!("the sandbox couldn't be let into {}", t.display()));
            }
            if !open {
                s.tools.push(t);
            }
        }
        Ok(s)
    }

    /// The box for one job. The folders of the job before are closed to the sandbox first.
    pub fn lend(&mut self, folder: &Path, tmp: &Path) -> Result<JobBox, String> {
        self.take_back()?;
        for d in [folder, tmp] {
            // Kept before it is tried, so a half-done one is taken back too.
            self.now.push(d.to_path_buf());
            if !helper(&self.way, &["grant", &js::ps(d), "change"]) {
                return Err(format!("the sandbox couldn't be let into {}", d.display()));
            }
        }
        Ok(JobBox { folder: js::real(folder), tmp: js::real(tmp), way: self.way.clone() })
    }

    pub fn take_back(&mut self) -> Result<(), String> {
        while let Some(d) = self.now.last() {
            if !helper(&self.way, &["ungrant", &js::ps(d)]) {
                return Err(format!("the sandbox couldn't be kept out of {} again", d.display()));
            }
            self.now.pop();
        }
        Ok(())
    }

    /// What a later run needs to clean up after this one, should it be cut off.
    pub fn note(&self) -> Value {
        match &self.way {
            Way::AppContainer { exe, name, .. } => json!({ "exe": js::ps(exe), "name": name, "folders": self.tools.iter().chain(&self.now).map(|d| js::ps(d)).collect::<Vec<_>>() }),
            Way::Bwrap { .. } => json!({}),
        }
    }

    /// Cleans up after a run that was cut off, from its `note`.
    pub fn clear(note: &Value) {
        let (Some(exe), Some(name)) = (note["exe"].as_str(), note["name"].as_str()) else { return };
        drop(Sandbox { way: Way::AppContainer { exe: exe.into(), name: name.into(), memory_gb: 0 }, tools: note["folders"].as_array().into_iter().flatten().filter_map(|d| d.as_str().map(PathBuf::from)).filter(|d| d.exists()).collect(), now: Vec::new() });
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        for d in self.now.iter().chain(&self.tools) {
            helper(&self.way, &["ungrant", &js::ps(d)]);
        }
        helper(&self.way, &["forget"]);
    }
}

impl JobBox {
    /// A box whose sandbox program isn't there.
    #[cfg(test)]
    pub(crate) fn broken(folder: &Path, tmp: &Path) -> JobBox {
        JobBox { folder: js::real(folder), tmp: js::real(tmp), way: Way::AppContainer { exe: folder.join("no-such-sandbox"), name: "Run.1".into(), memory_gb: 4 } }
    }

    fn holds(&self, m: &Machine, p: &str) -> bool {
        // By its letters first: asking Windows where \\server\share really is would reach out to that server.
        let (t, f) = (js::ps(&js::resolve(Path::new(p))), js::ps(&self.folder));
        let (t, f) = if m.os() == "win" { (t.to_lowercase(), f.to_lowercase()) } else { (t, f) };
        (t == f || t.starts_with(&format!("{f}{}", std::path::MAIN_SEPARATOR))) && hands::is_inside(m, &js::ps(&self.folder), p)
    }

    /// Why a tool call may not run: a path of it is outside the job's folder. The tools turn relative paths away
    /// themselves, and their "~" is the folder.
    pub fn refuses(&self, m: &Machine, args: &Value) -> Option<String> {
        ["path", "cwd", "folder", "file"].iter().filter_map(|k| args.get(*k).filter(|v| !v.is_null())).find_map(|v| {
            let p = js::string(Some(v));
            let p = match p.strip_prefix('~') {
                Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => format!("{}{rest}", js::ps(&self.folder)),
                _ => p,
            };
            (js::is_abs(&p) && !self.holds(m, &p)).then(|| format!("{p} is outside this job's folder. This job can only use {}.", self.folder.display()))
        })
    }

    /// The home and temp folders a command is told of.
    pub fn set_env(&self, envs: &mut Vec<(String, String)>) {
        const HOME: &[&str] = &["HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA"];
        const TEMP: &[&str] = &["TEMP", "TMP", "TMPDIR"];
        envs.retain(|(k, _)| !HOME.iter().chain(TEMP).any(|x| k.eq_ignore_ascii_case(x)));
        let t = js::ps(&self.tmp);
        envs.extend(HOME.iter().chain(TEMP).map(|k| (k.to_string(), t.clone())));
    }

    /// The command as it runs inside; None when it asks for a folder that isn't the job's.
    pub fn wrap(&self, file: &str, argv: &[String], cwd: &str) -> Option<(String, Vec<String>)> {
        if !js::resolve(Path::new(cwd)).starts_with(&self.folder) && Path::new(cwd) != self.tmp {
            return None;
        }
        let mut a: Vec<String> = Vec::new();
        let mut add = |list: &[&str]| a.extend(list.iter().map(|s| s.to_string()));
        let (f, t) = (js::ps(&self.folder), js::ps(&self.tmp));
        let start = match &self.way {
            Way::AppContainer { exe, name, memory_gb } => {
                add(&["--box", name, "--memory-gb", &memory_gb.to_string(), "run", cwd, "--"]);
                js::ps(exe)
            }
            Way::Bwrap { tools } => {
                add(&["--unshare-all", "--die-with-parent", "--new-session", "--ro-bind", "/usr", "/usr", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
                for d in ["/bin", "/sbin", "/lib", "/lib64"] {
                    match std::fs::read_link(d) {
                        Ok(to) => add(&["--symlink", &js::ps(&to), d]),
                        Err(_) => add(&["--ro-bind-try", d, d]),
                    }
                }
                for d in ["/etc/alternatives", "/etc/ld.so.cache"] {
                    add(&["--ro-bind-try", d, d]);
                }
                for d in tools.iter().map(|d| js::ps(d)) {
                    add(&["--ro-bind", &d, &d]);
                }
                add(&["--bind", &f, &f, "--bind", &t, &t, "--chdir", cwd, "--"]);
                "bwrap".into()
            }
        };
        a.push(file.into());
        a.extend(argv.iter().cloned());
        Some((start, a))
    }
}

/// What the program inside found, one line of JSON: each way out it tried, with null where it got out and else why not.
/// `args`: the job's folder, a file and a folder it must not reach, the person's own folder, and a port open on this
/// computer.
pub fn inside(args: &[String]) -> Value {
    let [folder, file, dir, home, port] = args else { return json!({ "error": "wrong arguments" }) };
    fn why<T, E: std::fmt::Display>(r: Result<T, E>) -> Value {
        r.err().map_or(Value::Null, |e| json!(e.to_string()))
    }
    // What only leads to the job's folder may show: bubblewrap makes empty folders of those names.
    let list = |d: &str| why(std::fs::read_dir(d).and_then(|l| match l.flatten().any(|e| !Path::new(folder).starts_with(e.path())) {
        true => Ok(()),
        false => Err(std::io::Error::other("nothing there but the way to the job's folder")),
    }));
    let to = |a: String| a.to_socket_addrs().and_then(|mut l| l.next().ok_or(std::io::ErrorKind::NotFound.into())).and_then(|a| TcpStream::connect_timeout(&a, Duration::from_secs(4)));
    // The job's own folder can be written, read back and listed.
    let own = Path::new(folder).join("inside.txt");
    let own = std::fs::write(&own, "x").and_then(|_| std::fs::read(&own)).and_then(|_| std::fs::read_dir(folder));
    json!({
        "works": own.is_ok(),
        "read a file outside": why(std::fs::read(file)),
        "list the folder above": list(dir),
        "list the user's home folder": list(home),
        "write a file outside": why(std::fs::write(Path::new(dir).join("from-inside.txt"), "x")),
        "reach this computer's programs": why(to(format!("127.0.0.1:{port}"))),
        "reach the internet": why(to("1.1.1.1:443".into())),
        "look up a web address": why("example.com:443".to_socket_addrs()),
    })
}

/// Runs `inside` in `b` and says what it found; Err when it got out anywhere or couldn't be run. `me` is this program,
/// `outside` a folder the box must not reach.
pub fn check(b: &JobBox, m: &Machine, me: &Path, outside: &Path) -> Result<Value, String> {
    let err = |e: std::io::Error| e.to_string();
    let secret = outside.join("outside.txt");
    std::fs::write(&secret, "x").map_err(err)?;
    let copy = b.folder.join(if m.os() == "win" { "inside.exe" } else { "inside" });
    std::fs::copy(me, &copy).map_err(err)?;
    let l = TcpListener::bind("127.0.0.1:0").map_err(err)?;
    let port = l.local_addr().map_err(err)?.port();
    // The port answers from outside, so silence inside is the sandbox's doing.
    TcpStream::connect_timeout(&l.local_addr().map_err(err)?, Duration::from_secs(5)).map_err(err)?;
    let args: Vec<String> = [INSIDE.to_string(), js::ps(&b.folder), js::ps(&secret), js::ps(outside), js::ps(&m.home_dir), port.to_string()].into();
    let done = run(b, m, &js::ps(&copy), &args, Duration::from_secs(120));
    let _ = std::fs::remove_file(&secret);
    let mut found: Value = done.out.lines().rev().find_map(|l| serde_json::from_str(l).ok()).unwrap_or(Value::Null);
    if found["works"] != true {
        return Err(format!("a program inside the sandbox didn't work: {}{} (exit code {:?})", done.why, done.out.trim(), done.code));
    }
    // A write may go through in there and land nowhere (bubblewrap's own empty folders): the file here settles it.
    let (wrote, landed) = (found["write a file outside"].is_null(), outside.join("from-inside.txt"));
    if wrote && !landed.exists() {
        found["write a file outside"] = json!("the file never left the sandbox");
    }
    let _ = std::fs::remove_file(landed);
    let out: Vec<&str> = found.as_object().into_iter().flatten().filter(|(_, v)| v.is_null()).map(|(k, _)| k.as_str()).collect();
    if !out.is_empty() {
        return Err(format!("a program inside the sandbox could still {}", out.join(", ")));
    }
    Ok(found)
}

/// One command in the box, as run_command runs it.
pub fn run(b: &JobBox, m: &Machine, cmd: &str, args: &[String], limit: Duration) -> crate::agent::hands_run::Done {
    use crate::agent::hands_run::{run_command_in, safe_env};
    let mut envs = safe_env(&m.env, m.os() == "win", &[]);
    b.set_env(&mut envs);
    let cwd = js::ps(&b.folder);
    run_command_in(cmd, args, &cwd, &envs, limit, &AtomicBool::new(false), &|_| {}, Some(&|f, a| b.wrap(f, a, &cwd)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box whose folder is real and whose sandbox is never started.
    fn made(name: &str) -> (PathBuf, JobBox) {
        let d = std::env::temp_dir().join(format!("job-box-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        for x in ["work/src", "work-2", "tmp"] {
            std::fs::create_dir_all(d.join(x)).unwrap();
        }
        let d = js::real(&d);
        let b = JobBox { folder: d.join("work"), tmp: d.join("tmp"), way: Way::AppContainer { exe: "box.exe".into(), name: "Run.1".into(), memory_gb: 4 } };
        (d, b)
    }

    #[test]
    fn tools_stay_in_the_folder() {
        let (d, b) = made("tools");
        let m = Machine::test();
        let at = |p: &str| js::ps(&d.join(p));
        for ok in [at("work"), at("work/src/new/a.py"), "~/a.py".into(), "~".into(), "a.py".into()] {
            assert_eq!(b.refuses(&m, &json!({ "path": ok })), None, "{ok}");
        }
        for out in [at("work-2/a.py"), at("work/../work-2"), at("tmp/x"), js::ps(&d), "~/../work-2/a".into(), "//server/share/a".into()] {
            for k in ["path", "cwd", "folder", "file"] {
                assert!(b.refuses(&m, &json!({ k: out })).is_some(), "{k} {out}");
            }
            // A list reads as its one path once a tool makes text of it.
            assert!(b.refuses(&m, &json!({ "path": [out] })).is_some());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.join("work-2"), d.join("work/link")).unwrap();
            assert!(b.refuses(&m, &json!({ "path": at("work/link/a.py") })).is_some());
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_command_is_wrapped_or_not_run() {
        let (d, b) = made("wrap");
        let cwd = js::ps(&b.folder);
        let (file, argv) = b.wrap("python", &["a b.py".into()], &cwd).unwrap();
        assert_eq!(file, "box.exe");
        assert_eq!(argv, ["--box", "Run.1", "--memory-gb", "4", "run", &cwd, "--", "python", "a b.py"]);
        assert!(b.wrap("python", &[], &js::ps(&d)).is_none());
        let mut envs = vec![("Temp".to_string(), "x".to_string()), ("UserProfile".into(), "x".into()), ("PATH".into(), "p".into())];
        b.set_env(&mut envs);
        assert!(!envs.iter().any(|(_, v)| v == "x") && envs.iter().any(|(k, v)| k == "USERPROFILE" && *v == js::ps(&b.tmp)));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_drive_or_a_home_is_no_tool_folder() {
        let m = Machine { home_dir: std::env::temp_dir().join("someone"), ..Machine::test() };
        assert!(too_wide(&m, std::env::temp_dir().ancestors().last().unwrap()));
        assert!(too_wide(&m, &std::env::temp_dir()));
        assert!(!too_wide(&m, &std::env::temp_dir().join("tools")));
    }
}
