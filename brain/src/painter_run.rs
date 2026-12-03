// Bob's painter at work: sd-cli for one picture or clip (painter.js paint) and sd-server kept with a model loaded
// (painter-server.js load and stopProcess), started through `Outside` (runner.rs) with what painter.rs builds.
// sd-server's readiness is asked of its own API (/sdcpp/v1/models/status) with a connect timeout and a read limit,
// every 0.4 s, as Node does; no call to it has a whole-request timeout.
//
// No route uses these yet: the agent's picture tools and POST /api/more-pictures stay Node's (PORT.md, "Pictures").
// Not ported: the graphics-card checks around sd-server (its memory, the headroom before a brain loads), stopping an
// sd-server left over from a crash, and the idle unload.

use crate::js::{self, get};
use crate::painter::{self, Ask};
use crate::runner::{tail, Kid};
use crate::Brain;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn sd(cfg: &Value) -> Value {
    cfg.get("painter").and_then(|p| p.get("sdcpp")).cloned().unwrap_or(json!({}))
}

fn painter_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(js::string_or_empty(get(cfg, "painterDir")))
}

/// painter.js checkOutput on a file: its first 16 bytes.
pub fn check_file(file: &Path, kind: &str) -> Result<(), String> {
    let mut buf = [0u8; 16];
    let n = std::fs::File::open(file).and_then(|mut f| f.read(&mut buf)).map_err(|_| "the file is missing".to_string())?;
    painter::check_output(&buf[..n], kind)
}

/// What sd-cli made: the file, its name, and how.
#[derive(Debug, Clone, PartialEq)]
pub struct Painted {
    pub file: PathBuf,
    pub name: String,
}

/// painter.js paint: sd-cli run once to the end. `day` is the UTC date and `id` a random id (the file's name), `seed`
/// the picture's seed.
pub fn paint_cli(b: &Brain, cfg: &Value, kind: &str, ask: &Ask, day: &str, id: &str, seed: u32) -> Result<Painted, String> {
    let s = sd(cfg);
    let out = painter::out_file(cfg, kind, day, id);
    let args = painter::cli_args(cfg, kind, ask, &out, seed, false)?;
    let exe = js::string_or_empty(get(&s, "exe"));
    let secs = js::number(get(&s, "timeoutSeconds"));
    let secs = if secs > 0.0 { secs } else if kind == "video" { 1800.0 } else { 300.0 };
    let ran = b
        .outside
        .start(&exe, &args, &b.machine.env, b"", Duration::from_secs_f64(secs))
        .map_err(|e| format!("Couldn't start the painter ({e}). Check painter.sdcpp.exe in config.json."))?;
    // Node keeps the last 4000 characters of both outputs as they come; Rust has them one after the other.
    let log = tail(&format!("{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr)), 4000);
    // Some builds pick their own extension for a clip: the newest file that starts with the name asked for.
    let base = Path::new(&out).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = painter_dir(cfg);
    let mut made: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(&dir)
        .map(|rd| rd.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&base)).map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path())).collect())
        .unwrap_or_default();
    if ran.code != Some(0) || made.is_empty() {
        return Err(format!("The painter failed (code {}). Last output: {}", ran.code.map_or("null".into(), |c| c.to_string()), tail(&log, 500)));
    }
    made.sort_by_key(|m| std::cmp::Reverse(m.0));
    let file = made.remove(0).1;
    if let Err(why) = check_file(&file, kind) {
        return Err(format!("The painter finished but {why}. Last output: {}", tail(&log, 300)));
    }
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Ok(Painted { file, name })
}

/// A painter error with Node's code (painter-server.js CODES).
#[derive(Debug, Clone, PartialEq)]
pub struct Failed {
    pub code: &'static str,
    pub message: String,
}

fn fail(code: &'static str, message: String) -> Failed {
    Failed { code, message }
}

/// GET on sd-server: (status, JSON body or null). Connect timeout, and a read limit so a wedged socket can't hold
/// the caller.
pub fn get_json(port: u16, path: &str, connect: Duration) -> Option<(u16, Value)> {
    let mut s = TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], port)), connect).ok()?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n").as_bytes()).ok()?;
    let mut got = Vec::new();
    let _ = s.read_to_end(&mut got);
    let text = String::from_utf8_lossy(&got);
    let status = text.split_whitespace().nth(1)?.parse().ok()?;
    let body = text.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
    Some((status, serde_json::from_str(body).unwrap_or(Value::Null)))
}

/// painter-server.js probe: sd-server's own word on its model.
pub fn probe(port: u16) -> (String, Option<String>) {
    match get_json(port, "/sdcpp/v1/models/status", Duration::from_secs(3)) {
        None => ("down".into(), None),
        Some((404, _)) => ("noapi".into(), None),
        Some((503, _)) => ("loading".into(), None),
        Some((st, body)) => {
            let state = body.get("state").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| if (200..300).contains(&st) { "ready".into() } else { "down".into() });
            (state, body.get("error").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))))
        }
    }
}

/// sd-server kept with one kind of model loaded.
pub struct SdServer {
    pub kid: Option<Box<dyn Kid>>,
    pub port: u16,
    pub kind: String,
    /// How often its status is asked while it loads.
    pub poll: Duration,
}

impl Default for SdServer {
    fn default() -> Self {
        SdServer { kid: None, port: 0, kind: String::new(), poll: Duration::from_millis(400) }
    }
}

impl SdServer {
    /// painter-server.js load: sd-server started on `port` with the kind's model, waited for until it says ready.
    pub fn load(&mut self, b: &Brain, cfg: &Value, kind: &str, port: u16) -> Result<(), Failed> {
        let exe = painter::server_exe(cfg).ok_or_else(|| fail("painter_unavailable", "sd-server is not available.".into()))?;
        self.stop();
        let args = painter::server_args(cfg, kind, port, false).map_err(|e| fail("painter_unavailable", e))?;
        let data = PathBuf::from(js::string_or_empty(get(cfg, "dataDir")));
        let _ = std::fs::write(data.join("sd-server-args.txt"), painter::args_line(&exe, &args));
        let kid = b.outside.keep(&exe, &args, &b.machine.env).map_err(|e| fail("painter_load_failed", format!("Couldn't start sd-server ({e}).")))?;
        let _ = std::fs::write(data.join("sd-server.pid"), kid.pid().to_string());
        self.kid = Some(kid);
        self.port = port;
        self.kind = kind.to_string();
        let s = sd(cfg);
        let secs = js::number(get(&s, "loadTimeoutSeconds"));
        let deadline = Duration::from_secs_f64(if secs > 0.0 { secs } else { 300.0 });
        let since = Instant::now();
        let r = loop {
            let kid = self.kid.as_mut().expect("just started");
            if kid.ended().is_some() {
                break Err(fail("painter_load_failed", format!("sd-server stopped while loading the {kind} model. Last output: {}", tail(&kid.log(), 500))));
            }
            let (state, error) = probe(port);
            match state.as_str() {
                "ready" => break Ok(()),
                "noapi" => break Err(fail("painter_unavailable", "This sd-server build is too old (no /sdcpp/v1 API); pictures will use sd-cli.".into())),
                "error" => break Err(fail("painter_load_failed", format!("sd-server couldn't load the {kind} model: {}", error.unwrap_or_else(|| tail(&kid.log(), 300))))),
                "empty" if since.elapsed() > Duration::from_secs(15) => {
                    break Err(fail("painter_load_failed", format!("sd-server started without the {kind} model loaded. Last output: {}", tail(&kid.log(), 300))))
                }
                _ => {}
            }
            if since.elapsed() > deadline {
                break Err(fail("painter_timeout", format!("The {kind} model took too long to load.")));
            }
            std::thread::sleep(self.poll);
        };
        if r.is_err() {
            self.stop();
        }
        r
    }

    /// Whether it is running and says its model is ready.
    pub fn ready(&mut self) -> bool {
        self.kid.as_mut().is_some_and(|k| k.ended().is_none()) && probe(self.port).0 == "ready"
    }

    /// painter-server.js stopProcess: stopped and waited for.
    pub fn stop(&mut self) {
        if let Some(mut k) = self.kid.take() {
            k.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::{Outside, WebReply};
    use crate::runner::Ran;
    use std::collections::BTreeMap;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    struct FakeKid {
        ended: Arc<Mutex<Option<Option<i32>>>>,
    }
    impl Kid for FakeKid {
        fn send(&mut self, _t: &str) -> bool {
            true
        }
        fn line(&mut self, _w: Duration) -> Option<String> {
            None
        }
        fn ended(&mut self) -> Option<Option<i32>> {
            *self.ended.lock().unwrap()
        }
        fn err(&self) -> String {
            String::new()
        }
        fn log(&self) -> String {
            "loading model\nout of memory".into()
        }
        fn pid(&self) -> u32 {
            4242
        }
        fn stop(&mut self) {
            *self.ended.lock().unwrap() = Some(None);
        }
    }

    struct Fake {
        ran: fn(&[String]) -> Ran,
        /// Each sd-server started ends at once, with code 1.
        dies: Mutex<bool>,
        started: Mutex<Vec<Vec<String>>>,
    }
    impl Outside for Fake {
        fn run(&self, _f: &str, _a: &[String], _t: Duration) -> Option<String> {
            None
        }
        fn get(&self, _u: &str, _h: &[(String, String)]) -> Result<WebReply, String> {
            Err("no web in tests".into())
        }
        fn start(&self, _e: &str, args: &[String], _env: &BTreeMap<String, String>, _i: &[u8], _t: Duration) -> Result<Ran, String> {
            self.started.lock().unwrap().push(args.to_vec());
            Ok((self.ran)(args))
        }
        fn keep(&self, _e: &str, args: &[String], _env: &BTreeMap<String, String>) -> Result<Box<dyn Kid>, String> {
            self.started.lock().unwrap().push(args.to_vec());
            let ended = if *self.dies.lock().unwrap() { Some(Some(1)) } else { None };
            Ok(Box::new(FakeKid { ended: Arc::new(Mutex::new(ended)) }))
        }
    }

    fn setup(tag: &str, ran: fn(&[String]) -> Ran) -> (Brain, Value, PathBuf, Arc<Fake>) {
        let root = std::env::temp_dir().join(format!("ls-paint-run-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let painter_dir = root.join("painter");
        std::fs::create_dir_all(&painter_dir).unwrap();
        std::fs::create_dir_all(root.join("data")).unwrap();
        for f in ["sd-cli", "sd-server", "z.gguf", "ae.safetensors", "llm.gguf"] {
            std::fs::write(root.join(f), b"made-up").unwrap();
        }
        let p = |f: &str| js::ps(&root.join(f));
        let cfg = json!({
            "painterDir": js::ps(&painter_dir), "dataDir": p("data"),
            "painter": { "sdcpp": { "exe": p("sd-cli"), "picture": { "diffusionModel": p("z.gguf"), "vae": p("ae.safetensors"), "llm": p("llm.gguf"), "steps": 8 } } }
        });
        let fake = Arc::new(Fake { ran, dies: Mutex::new(false), started: Mutex::new(vec![]) });
        let h = crate::Home::from_env(&|k| match k {
            "BOB_CONFIG" => Some(p("config.json")),
            "BOB_AGENT_DIR" => Some(p("home")),
            _ => None,
        })
        .unwrap();
        let mut b = Brain::with_machine(h, crate::Machine::test());
        b.outside = fake.clone();
        (b, cfg, root, fake)
    }

    fn out_of(args: &[String]) -> String {
        args[args.iter().position(|a| a == "-o").unwrap() + 1].clone()
    }

    #[test]
    fn sd_cli_paints_and_its_file_is_checked() {
        let (b, cfg, root, fake) = setup("cli", |args| {
            std::fs::write(out_of(args), [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0]).unwrap();
            Ran { code: Some(0), ..Default::default() }
        });
        let ask = Ask { prompt: "a lighthouse".into(), ..Default::default() };
        let r = paint_cli(&b, &cfg, "picture", &ask, "2026-12-03", "abcdef1234", 7).unwrap();
        assert_eq!(r.name, "2026-12-03-abcdef12.png");
        let args = fake.started.lock().unwrap()[0].clone();
        assert!(args.windows(2).any(|w| w == ["-p", "a lighthouse"]) && args.windows(2).any(|w| w == ["-s", "7"]));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sd_cli_failing_says_why_in_nodes_words() {
        let (b, cfg, root, _) = setup("cli-fail", |_| Ran { code: Some(1), stdout: b"step 1/8 -".to_vec(), stderr: b"\nout of memory".to_vec() });
        let ask = Ask { prompt: "x".into(), ..Default::default() };
        let e = paint_cli(&b, &cfg, "picture", &ask, "2026-12-03", "abcdef12", 1).unwrap_err();
        assert_eq!(e, "The painter failed (code 1). Last output: step 1/8 -\nout of memory");
        let (b, cfg, root2, _) = setup("cli-bad", |args| {
            std::fs::write(out_of(args), b"not a picture").unwrap();
            Ran { code: Some(0), stdout: b"done".to_vec(), ..Default::default() }
        });
        let e = paint_cli(&b, &cfg, "picture", &ask, "2026-12-03", "abcdef12", 1).unwrap_err();
        assert_eq!(e, "The painter finished but it isn't a picture file. Last output: done");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&root2);
    }

    /// A stand-in for sd-server's API on a free port, answering each status ask with the next of `answers`.
    fn api(answers: Vec<&'static str>) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for (i, s) in l.incoming().flatten().enumerate() {
                let mut s = s;
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf);
                let a = answers[i.min(answers.len() - 1)];
                let (code, body) = a.split_once(' ').unwrap();
                let _ = write!(s, "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        port
    }

    #[test]
    fn sd_server_is_waited_for_until_its_model_is_ready() {
        let (b, cfg, root, fake) = setup("server", |_| Ran::default());
        let port = api(vec!["503 {}", r#"200 {"state":"loading"}"#, r#"200 {"state":"ready"}"#]);
        let mut sv = SdServer { poll: Duration::from_millis(5), ..Default::default() };
        sv.load(&b, &cfg, "picture", port).unwrap();
        assert!(sv.ready());
        let args = fake.started.lock().unwrap()[0].clone();
        assert_eq!(args[args.len() - 4..], ["--listen-ip".to_string(), "127.0.0.1".into(), "--listen-port".into(), port.to_string()]);
        let line = std::fs::read_to_string(root.join("data").join("sd-server-args.txt")).unwrap();
        assert!(line.replace("\r\n", "\n").ends_with(&format!("--listen-port {port}\n")));
        assert_eq!(std::fs::read_to_string(root.join("data").join("sd-server.pid")).unwrap(), "4242");
        sv.stop();
        assert!(sv.kid.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sd_server_failing_to_load_is_stopped_with_nodes_words() {
        let (b, cfg, root, _) = setup("server-err", |_| Ran::default());
        let mut sv = SdServer { poll: Duration::from_millis(5), ..Default::default() };
        let e = sv.load(&b, &cfg, "picture", api(vec![r#"200 {"state":"error","error":"bad weights"}"#])).unwrap_err();
        assert_eq!((e.code, e.message.as_str()), ("painter_load_failed", "sd-server couldn't load the picture model: bad weights"));
        assert!(sv.kid.is_none(), "stopped after failing");
        let e = sv.load(&b, &cfg, "picture", api(vec!["404 {}"])).unwrap_err();
        assert_eq!(e.code, "painter_unavailable");
        let e = sv.load(&b, &cfg, "video", 1).unwrap_err();
        assert_eq!((e.code, e.message.as_str()), ("painter_unavailable", "No video model is set for the painter."));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sd_server_that_dies_while_loading_gives_its_last_output() {
        let (b, cfg, root, fake) = setup("server-died", |_| Ran::default());
        *fake.dies.lock().unwrap() = true;
        let mut sv = SdServer { poll: Duration::from_millis(5), ..Default::default() };
        let e = sv.load(&b, &cfg, "picture", api(vec!["503 {}"])).unwrap_err();
        assert_eq!(e.message, "sd-server stopped while loading the picture model. Last output: loading model\nout of memory");
        let _ = std::fs::remove_dir_all(&root);
    }
}
