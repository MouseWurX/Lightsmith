// Lamplight's card server (ggml-rpc-server): lets another device's engine use this computer's graphics card. It listens
// on 127.0.0.1 only and has no passcode of its own, so another device reaches it only through the Mesh gate
// (mesh_gate.rs), which mesh_card.rs opens for one paired device at a time.

use std::io::Read;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Takes each piece of the program's output as it comes, from either stream.
pub type OnText = Box<dyn FnMut(&str) + Send>;

/// A running card server.
pub trait Server: Send {
    fn running(&mut self) -> bool;
    /// Its exit code, once it has ended by itself.
    fn code(&mut self) -> Option<i32>;
    fn stop(&mut self);
}

struct Real(Child);

impl Server for Real {
    fn running(&mut self) -> bool {
        matches!(self.0.try_wait(), Ok(None))
    }
    fn code(&mut self) -> Option<i32> {
        self.0.try_wait().ok().flatten().and_then(|c| c.code())
    }
    fn stop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for Real {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Starts it with Lightsmith's own environment and `env` on top.
pub fn start(exe: &Path, args: &[String], env: &super::Env, on_text: OnText) -> Result<Box<dyn Server>, String> {
    let mut c = Command::new(exe);
    c.args(args).envs(env).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(d) = exe.parent().filter(|d| d.is_dir()) {
        c.current_dir(d);
    }
    crate::no_data_out::apply(&mut c);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = c.spawn().map_err(|e| crate::runner::spawn_words(&exe.to_string_lossy(), &e))?;
    let on_text = Arc::new(Mutex::new(on_text));
    for mut out in [child.stdout.take().map(|o| Box::new(o) as Box<dyn Read + Send>), child.stderr.take().map(|e| Box::new(e) as Box<dyn Read + Send>)].into_iter().flatten() {
        let on_text = on_text.clone();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            while let Ok(n @ 1..) = out.read(&mut buf) {
                (on_text.lock().unwrap())(&String::from_utf8_lossy(&buf[..n]));
            }
        });
    }
    Ok(Box::new(Real(child)))
}

/// Runs it to its end (`--seed`, filling the card's store from a file here), at most `most`; its exit code.
pub fn run(exe: &Path, args: &[String], env: &super::Env, most: Duration, stopped: &dyn Fn() -> bool) -> Option<i32> {
    let mut s = start(exe, args, env, Box::new(|_| {})).ok()?;
    let began = std::time::Instant::now();
    while s.running() {
        if began.elapsed() > most || stopped() {
            s.stop();
            return None;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    s.code()
}
