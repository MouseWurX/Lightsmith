//! The brain's side: start the helper program, send it pictures, read its answers.
//!
//! The helper is restarted once if it dies mid-request (the engine crashed, or it was killed); a second failure in a
//! row is reported. The helper is stopped when the [`Helper`] is dropped, so no process outlives its owner.
use crate::engine::Engine;
use crate::protocol::{write_describe, write_quit, write_threads};
use crate::{Frame, Options};
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

/// Where the helper and its files are, and how many threads it starts with.
#[derive(Clone, Debug)]
pub struct HelperSpec {
    pub exe: PathBuf,
    pub engine: PathBuf,
    pub weights: PathBuf,
    pub threads: usize,
    /// Extra arguments, used by tests to start the helper's stand-in engine.
    pub extra: Vec<String>,
}

/// One answer: the engine's record and how long the pass took inside the helper.
#[derive(Clone, Debug)]
pub struct Seen {
    pub record: Value,
    pub ms: f64,
}

struct Running {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

pub struct Helper {
    spec: HelperSpec,
    run: Option<Running>,
    next_id: u64,
    /// Times the helper was started again after it died.
    pub restarts: u32,
}

impl Helper {
    /// Starts the helper and waits for it to load the model.
    pub fn start(spec: HelperSpec) -> Result<Helper, String> {
        let mut h = Helper { spec, run: None, next_id: 1, restarts: 0 };
        h.launch()?;
        Ok(h)
    }

    fn launch(&mut self) -> Result<(), String> {
        let mut cmd = Command::new(&self.spec.exe);
        cmd.arg("serve")
            .arg("--engine").arg(&self.spec.engine)
            .arg("--weights").arg(&self.spec.weights)
            .arg("--threads").arg(self.spec.threads.to_string())
            .args(&self.spec.extra)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn().map_err(|e| format!("can't start the vision helper {} ({e})", self.spec.exe.display()))?;
        let stdin = child.stdin.take().ok_or("the vision helper has no input pipe")?;
        let mut stdout = BufReader::new(child.stdout.take().ok_or("the vision helper has no output pipe")?);
        // The helper says it is ready once the model is loaded, or why it can't load it.
        let mut line = String::new();
        let ready = stdout.read_line(&mut line).map_err(|e| e.to_string()).and_then(|_| serde_json::from_str::<Value>(line.trim()).map_err(|_| format!("the vision helper stopped before it was ready{}", if line.trim().is_empty() { String::new() } else { format!(": {}", line.trim()) })));
        match ready {
            Ok(v) if v["ready"] == true => {
                self.run = Some(Running { child, stdin, stdout });
                Ok(())
            }
            Ok(v) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(v["error"].as_str().unwrap_or("the vision helper could not load the model").to_string())
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(e)
            }
        }
    }

    fn stop(&mut self) {
        if let Some(mut r) = self.run.take() {
            let _ = write_quit(&mut r.stdin);
            drop(r.stdin);
            let until = Instant::now() + Duration::from_secs(2);
            loop {
                match r.child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(20)),
                    _ => {
                        let _ = r.child.kill();
                        let _ = r.child.wait();
                        break;
                    }
                }
            }
        }
    }

    /// The helper's process id, while it runs.
    pub fn pid(&self) -> Option<u32> {
        self.run.as_ref().map(|r| r.child.id())
    }

    /// One request and its answer. `Err(None)` means the pipe broke (the helper died); `Err(Some(e))` is the
    /// helper's own error.
    fn ask(&mut self, send: &dyn Fn(&mut ChildStdin, u64) -> std::io::Result<()>) -> Result<Value, Option<String>> {
        let id = self.next_id;
        self.next_id += 1;
        let r = self.run.as_mut().ok_or(None)?;
        send(&mut r.stdin, id).map_err(|_| None)?;
        let mut line = String::new();
        match r.stdout.read_line(&mut line) {
            Ok(n) if n > 0 => {}
            _ => return Err(None),
        }
        let v: Value = serde_json::from_str(line.trim()).map_err(|_| None)?;
        if v["id"].as_u64() != Some(id) {
            return Err(None);
        }
        if v["ok"] == true { Ok(v) } else { Err(Some(v["error"].as_str().unwrap_or("the vision helper failed").to_string())) }
    }

    /// Ask, and if the helper died, start it again once and ask again.
    fn ask_again(&mut self, send: &dyn Fn(&mut ChildStdin, u64) -> std::io::Result<()>) -> Result<Value, String> {
        match self.ask(send) {
            Ok(v) => Ok(v),
            Err(Some(e)) => Err(e),
            Err(None) => {
                self.stop();
                self.restarts += 1;
                self.launch().map_err(|e| format!("the vision helper stopped and could not start again ({e})"))?;
                match self.ask(send) {
                    Ok(v) => Ok(v),
                    Err(Some(e)) => Err(e),
                    Err(None) => {
                        self.stop();
                        Err("the vision helper stopped twice in a row on this picture".into())
                    }
                }
            }
        }
    }

    pub fn look(&mut self, frame: &Frame, options: &Options) -> Result<Seen, String> {
        let v = self.ask_again(&|w, id| write_describe(w, id, frame, options))?;
        Ok(Seen { record: v["record"].clone(), ms: v["ms"].as_f64().unwrap_or(0.0) })
    }

    pub fn threads(&mut self, threads: usize) -> Result<(), String> {
        self.spec.threads = threads;
        self.ask_again(&|w, id| write_threads(w, id, threads)).map(|_| ())
    }
}

impl Engine for Helper {
    fn describe(&mut self, frame: &Frame, options: &Options) -> Result<Value, String> {
        self.look(frame, options).map(|s| s.record)
    }

    fn set_threads(&mut self, threads: usize) {
        let _ = self.threads(threads);
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.stop();
    }
}

