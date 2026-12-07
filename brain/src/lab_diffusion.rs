// The Playground's Diffusion brains (lab-diffusion.js): POST /api/lab/diffusion/try and /stop, and the `now` that GET
// /api/lab/diffusion shows. A diffusion brain (Dream, LLaDA, LLaDA-MoE, RND1) fills a block of blanks in over a number
// of steps; llama-server can't run them, so Brain Engine's llama-diffusion-cli does, one at a time, never while
// Gaming or a Lab job runs, and Bob's own brain leaves the card first (asked).
//
// What is writing (and the last one written) is held on the Lab; the runner is held as one of the Lab's programs, so
// the Lab going stops it. Its screen output comes in frames (the screen cleared before each); the newest frame is the
// text so far, broadcast as `lab-diffusion` at most every 0.7 seconds, and always at the start and the end.

use crate::js::{self, get};
use crate::lab_pages::find_tool;
use crate::lab_run::stop_child;
use crate::lab_steps::Kid;
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const CLEAR: &str = "\u{1b}[2J\u{1b}[H";
/// Node keeps the output under 8e6 characters by dropping all but the newest frame.
const OUT_MAX: usize = 8_000_000;

/// One question to a diffusion brain: Node's `cur` (and, once ended, `last`).
#[derive(Clone)]
pub(crate) struct Run {
    gen: u64,
    name: Value,
    prompt: String,
    step: f64,
    of: f64,
    text: String,
    state: &'static str,
    error: String,
    seconds: f64,
    at: f64,
    stopped: bool,
}

/// What the Lab holds for this page.
#[derive(Default)]
pub(crate) struct Slot {
    cur: Option<Run>,
    last: Option<Run>,
    gen: u64,
}

/// state(): what is writing, else the last one written, else null.
pub(crate) fn state(b: &Brain) -> Value {
    b.lab.diffusion(|s| view(s.cur.as_ref().or(s.last.as_ref())))
}

fn view(c: Option<&Run>) -> Value {
    match c {
        None => Value::Null,
        Some(c) => json!({
            "brain": c.name, "prompt": c.prompt, "step": js::num(c.step), "of": js::num(c.of), "text": c.text, "state": c.state,
            "error": c.error, "seconds": js::num(c.seconds),
        }),
    }
}

/// diffusionArgs: LLaDA brains fill in block by block (32 words a block); Dream and RND1 go by timesteps.
pub fn diffusion_args(gguf: &str, arch: &str, prompt: &str, steps: u64, length: u64) -> Vec<String> {
    let a = arch.to_lowercase();
    // The runner's whole block: the prompt and the answer together.
    let room = (length + 256).clamp(256, 2048).to_string();
    let mut v: Vec<String> = ["-m", gguf, "-p", prompt, "-ub", &room, "-b", &room, "-c", &room, "--diffusion-steps", &steps.to_string(), "--temp", "0", "--seed", "1", "--diffusion-visual"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let rest: &[&str] = if a.starts_with("llada") {
        &["--diffusion-block-length", "32"]
    } else if a == "rnd1" {
        &["--diffusion-eps", "0.001", "--diffusion-algorithm", "1"]
    } else {
        &["--diffusion-eps", "0.001", "--diffusion-algorithm", "4"]
    };
    v.extend(rest.iter().map(|s| s.to_string()));
    v
}

/// readFrames: the newest frame's step, steps and text (blanks as spaces). A frame with no step line is the answer.
pub fn read_frames(out: &str) -> (f64, f64, String) {
    let (mut step, mut of, mut text) = (0.0, 0.0, String::new());
    for f in out.split(CLEAR).skip(1) {
        match step_line(f) {
            Some((at, s, o)) => {
                step = s;
                of = o;
                text = match f[at..].find('\n') {
                    Some(nl) => f[at + nl + 1..].to_string(),
                    None => f.to_string(), // indexOf gives -1, and slice(0) is the whole frame
                };
            }
            None => text = f.to_string(),
        }
    }
    let t = text.trim_start_matches('\n');
    let t = t.strip_prefix(' ').unwrap_or(t);
    (step, of, t.trim_end_matches(js_space).to_string())
}

/// JavaScript's \s.
fn js_space(c: char) -> bool {
    c.is_whitespace() || c == '\u{feff}'
}

/// /diffusion step: (\d+)\/(\d+)/: where it starts, and its two numbers.
fn step_line(f: &str) -> Option<(usize, f64, f64)> {
    const KEY: &str = "diffusion step: ";
    let mut from = 0;
    while let Some(i) = f[from..].find(KEY) {
        let at = from + i;
        let rest = &f[at + KEY.len()..];
        let a: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if !a.is_empty() && rest[a.len()..].starts_with('/') {
            let b: String = rest[a.len() + 1..].chars().take_while(char::is_ascii_digit).collect();
            if !b.is_empty() {
                return Some((at, a.parse().unwrap_or(f64::NAN), b.parse().unwrap_or(f64::NAN)));
            }
        }
        from = at + 1;
    }
    None
}

/// The brains whose file says they are diffusion brains (Diffusion.brains).
fn arch_of(gguf: &str) -> Option<String> {
    let archs = &crate::voice::tables()["diffusion"]["archs"];
    let info = crate::engine::gguf::info(Path::new(gguf))?;
    archs.as_array()?.iter().any(|a| a.as_str() == Some(info.arch.to_lowercase().as_str())).then_some(info.arch)
}

fn tell(b: &Brain) {
    let now = state(b);
    b.lab.broadcast(b, json!({ "type": "lab-diffusion", "now": now }));
}

/// Diffusion.start. Err is the words Node throws.
fn start(b: &Brain, c: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    if b.lab.diffusion(|s| s.cur.is_some()) {
        return Err("A diffusion brain is already writing. Wait for it, or stop it.".into());
    }
    if b.lab.busy() {
        return Err("The Lab is busy with a job. Wait for it, or stop it.".into());
    }
    if cfg.get("session") == Some(&json!("light")) {
        return Err("Gaming is on, so the Lab waits. Switch the session to Normal to run it.".into());
    }
    let (found, exe) = find_tool(&cfg, &b.machine, "diffusion");
    if !found {
        return Err(js::string_or_empty(crate::voice::tables()["labTools"]["diffusion"].get("missing")));
    }
    let want = js::string_or_empty(get(c, "brain"));
    let brain = crate::lab::lab_brains(&cfg, &b.machine).into_iter().find(|x| js::string(x.get("id")) == want);
    let Some((brain, arch)) = brain.and_then(|x| arch_of(&js::string_or_empty(get(&x, "gguf"))).map(|a| (x, a))) else {
        return Err("Pick one of the diffusion brains.".into());
    };
    let q = js::slice(js::string_or_empty(get(c, "prompt")).trim_matches(js_space), 2000);
    if q.is_empty() {
        return Err("Type something to ask.".into());
    }
    // STEPS.includes(Number(steps)) ? Number(steps) : 64, and likewise LENGTHS with 256.
    let pick = |k: &str, list: &str, d: u64| {
        let n = js::number(get(c, k));
        crate::voice::tables()["diffusion"][list].as_array().into_iter().flatten().filter_map(Value::as_u64).find(|x| *x as f64 == n).unwrap_or(d)
    };
    let steps = pick("steps", "steps", 64);
    let length = pick("length", "lengths", 256);
    if let Some(ask) = crate::lab_run::card_check(b, get(c, "unload") == Some(&json!(true))) {
        return Ok(ask);
    }
    let gen = b.lab.diffusion(|s| {
        s.gen += 1;
        s.cur = Some(Run { gen: s.gen, name: brain["name"].clone(), prompt: q.clone(), step: 0.0, of: steps as f64, text: String::new(), state: "running", error: String::new(), seconds: 0.0, at: js::now_ms(), stopped: false });
        s.gen
    });
    let args = diffusion_args(&js::string_or_empty(get(&brain, "gguf")), &arch, &q, steps, length);
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let child = crate::lab_run::command(&exe, &args, &crate::lab_run::child_env(b)).current_dir(dir).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    tell(b);
    let started = json!({ "started": state(b) });
    match child {
        // Node's 'error' event: the runner didn't start.
        Err(_) => end(b, gen, String::new(), String::new(), Some(-1)),
        Ok(child) => watch(b, child, gen),
    }
    Ok(started)
}

/// Reads the runner's screen and waits for it, in threads of their own that hold the Lab weakly.
fn watch(b: &Brain, mut child: std::process::Child, gen: u64) {
    let (mut out_pipe, mut err_pipe) = (child.stdout.take(), child.stderr.take());
    let kid = Arc::new(Mutex::new(Kid(child)));
    b.lab.hold_kid("diffusion", kid.clone());
    let weak = Arc::downgrade(&kid);
    drop(kid);
    let lab = b.lab.downgrade();
    let mut t = b.twin();
    t.lab = crate::lab_run::Lab::default();
    let err = Arc::new(Mutex::new(String::new()));
    let err_in = err.clone();
    let err_thread = std::thread::spawn(move || {
        let Some(p) = err_pipe.as_mut() else { return };
        let mut buf = [0u8; 4096];
        while let Ok(n) = p.read(&mut buf) {
            if n == 0 {
                break;
            }
            let mut e = err_in.lock().unwrap_or_else(|e| e.into_inner());
            e.push_str(&String::from_utf8_lossy(&buf[..n]));
            // (err + d).slice(-4000)
            let units: Vec<u16> = e.encode_utf16().collect();
            if units.len() > 4000 {
                *e = String::from_utf16_lossy(&units[units.len() - 4000..]);
            }
        }
    });
    std::thread::spawn(move || {
        let mut out = String::new();
        let mut last = Instant::now();
        if let Some(p) = out_pipe.as_mut() {
            let mut buf = [0u8; 8192];
            while let Ok(n) = p.read(&mut buf) {
                if n == 0 {
                    break;
                }
                out.push_str(&String::from_utf8_lossy(&buf[..n]));
                if out.len() > OUT_MAX {
                    let keep = out.rfind(CLEAR).map_or(0, |i| i + CLEAR.len());
                    out = format!("{CLEAR}{}", &out[keep..]);
                }
                let Some(l) = lab.upgrade() else { return };
                let (step, of, text) = read_frames(&out);
                l.diffusion(|s| {
                    if let Some(c) = s.cur.as_mut().filter(|c| c.gen == gen) {
                        if step != 0.0 && !step.is_nan() {
                            c.step = step;
                        }
                        if of != 0.0 && !of.is_nan() {
                            c.of = of;
                        }
                        c.text = text;
                    }
                });
                if last.elapsed() > Duration::from_millis(700) {
                    last = Instant::now();
                    t.lab = l;
                    tell(&t);
                    t.lab = crate::lab_run::Lab::default();
                }
            }
        }
        let code = loop {
            let Some(k) = weak.upgrade() else { return };
            let st = k.lock().unwrap_or_else(|e| e.into_inner()).0.try_wait();
            drop(k);
            match st {
                Ok(Some(s)) => break s.code(),
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(_) => break Some(-1),
            }
        };
        let _ = err_thread.join();
        let Some(l) = lab.upgrade() else { return };
        l.forget_kid("diffusion", &weak);
        t.lab = l;
        let err = err.lock().unwrap_or_else(|e| e.into_inner()).clone();
        end(&t, gen, out, err, code);
    });
}

/// end(code): done, stopped or failed, then kept as the last one.
fn end(b: &Brain, gen: u64, out: String, err: String, code: Option<i32>) {
    let (_, _, text) = read_frames(&out);
    let ended = b.lab.diffusion(|s| {
        let Some(mut c) = s.cur.take_if(|c| c.gen == gen) else { return false };
        c.seconds = js::round((js::now_ms() - c.at) / 1000.0);
        if c.stopped {
            c.state = "stopped";
            c.error = "You stopped it.".into();
        } else if code == Some(0) && !text.is_empty() {
            c.state = "done";
            c.text = text;
            c.step = c.of;
        } else {
            c.state = "failed";
            let e = err.trim_matches(js_space);
            let tail = if e.is_empty() { String::new() } else { format!(" ({})", js::slice(e.split('\n').next_back().unwrap_or("").trim_end_matches('\r'), 200)) };
            c.error = format!("The diffusion runner stopped{tail}.");
        }
        s.last = Some(c);
        true
    });
    if ended {
        tell(b);
    }
}

/// Diffusion.stop: true when a runner was writing.
fn stop(b: &Brain) -> bool {
    let Some(kid) = b.lab.kid("diffusion") else { return false };
    let mut had = false;
    b.lab.diffusion(|s| {
        if let Some(c) = s.cur.as_mut() {
            c.stopped = true;
            had = true;
        }
    });
    if had {
        // child.kill(): asked to end without waiting for it here.
        std::thread::spawn(move || stop_child(&mut kid.lock().unwrap_or_else(|e| e.into_inner()).0, Duration::from_secs(5)));
    }
    had
}

/// diffusionRoute's POST half.
pub fn post(b: &Brain, c: &Call) -> Reply {
    if !crate::lab::lab_on(&b.cfg()) {
        return Reply::err(403, "The Computer Science Lab is off.");
    }
    if !c.local {
        return Reply::err(403, "Diffusion brains run on this replicant matrix itself, not from the phone.");
    }
    let body = crate::lab_jobs::body(c);
    match c.path.as_str() {
        "/api/lab/diffusion/try" => match start(b, &body) {
            Ok(v) => Reply::ok(v),
            Err(e) => Reply::err(400, &e),
        },
        _ => Reply::ok(json!({ "stopped": stop(b) })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_read_as_node_reads_them() {
        assert_eq!(read_frames(""), (0.0, 0.0, String::new()));
        assert_eq!(read_frames("loading"), (0.0, 0.0, String::new()));
        let out = format!("load{CLEAR}diffusion step: 1/4 [=   ] 25%\n The      \n{CLEAR}diffusion step: 2/4 [==  ] 50%\n The sky  \n");
        assert_eq!(read_frames(&out), (2.0, 4.0, "The sky".into()));
        let out = format!("{out}{CLEAR}\n\n The sky is blue. \n");
        assert_eq!(read_frames(&out), (2.0, 4.0, "The sky is blue.".into()));
        // A step line with nothing after it: the whole frame is the text.
        assert_eq!(read_frames(&format!("{CLEAR}diffusion step: 3/8 [===]")), (3.0, 8.0, "diffusion step: 3/8 [===]".into()));
        // Only the first whole match counts.
        assert_eq!(read_frames(&format!("{CLEAR}diffusion step: x/1 diffusion step: 5/9\nab")), (5.0, 9.0, "ab".into()));
    }

    #[test]
    fn the_runner_gets_its_block() {
        let a = diffusion_args("m.gguf", "LLaDA-MoE", "hi", 64, 512);
        assert_eq!(a[4..10], ["-ub", "768", "-b", "768", "-c", "768"]);
        assert_eq!(a[a.len() - 2..], ["--diffusion-block-length", "32"]);
        let a = diffusion_args("m.gguf", "rnd1", "hi", 32, 128);
        assert_eq!((a[5].as_str(), &a[a.len() - 4..]), ("384", &["--diffusion-eps", "0.001", "--diffusion-algorithm", "1"].map(String::from)[..]));
        let a = diffusion_args("m.gguf", "dream", "hi", 32, 2000);
        assert_eq!((a[5].as_str(), a[a.len() - 1].as_str()), ("2048", "4"));
    }
}
