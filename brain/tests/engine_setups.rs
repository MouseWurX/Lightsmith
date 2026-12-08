// The set-ups after a download (workshop.rs) and Bob's own installers (engine_install.rs: OpenSCAD, LibreOffice),
// through the model shop, against fake servers on this computer: never the internet, and no real program is run.
//
// As in tests/engine_installs.rs, GitHub's release list comes through `Outside::get` and every file through `Fetch`,
// which sends the hosts Bob trusts here (GitHub, its code server, NuGet, OpenSCAD's and The Document Foundation's)
// and one untrusted host to a small HTTP server. uv, Python, Bob's 3D runner and msiexec are fakes behind
// `Outside::stream` and `Outside::start_line`: each makes what the real one would leave (a private Python, Bob's own
// Python, the 3D weights' marker, LibreOffice's program folder) and every run is kept, so a test checks the commands,
// their folders and environments, and what Bob leaves: ready.json, the markers, the Downloads line.

use lightsmith_brain::outside::{Cut, Fetch, Opened, Outside, Plain, WebReply};
use lightsmith_brain::runner::{Ran, StreamRun, Streamed};
use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply, ROUTES};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A path written with "/" in this computer's separator, so expected paths read as the brain writes them on Windows.
fn sep(p: &str) -> String {
    p.replace('/', std::path::MAIN_SEPARATOR_STR)
}

fn sha256(b: &[u8]) -> String {
    lightsmith_brain::hash::sha256_hex(b)
}

/// A made-up tar archive (the fake tar unpacks it): the files inside, by path, with their text.
fn archive(files: &[(&str, &str)]) -> Vec<u8> {
    let m: serde_json::Map<String, Value> = files.iter().map(|(p, t)| (p.to_string(), json!(t))).collect();
    json!({ "files": m }).to_string().into_bytes()
}

/// A real zip (stored entries), for Bob's own unzip.
fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let crc = lightsmith_brain::zip::crc32;
    let (mut out, mut central) = (Vec::<u8>::new(), Vec::<u8>::new());
    for (name, data) in entries {
        let at = out.len() as u32;
        let head = |sig: u32, central: bool| {
            let mut h = sig.to_le_bytes().to_vec();
            if central {
                h.extend(20u16.to_le_bytes());
            }
            h.extend(20u16.to_le_bytes());
            h.extend(0x0800u16.to_le_bytes());
            h.extend(0u16.to_le_bytes());
            h.extend([0u8; 4]);
            h.extend(crc(data).to_le_bytes());
            h.extend((data.len() as u32).to_le_bytes());
            h.extend((data.len() as u32).to_le_bytes());
            h.extend((name.len() as u16).to_le_bytes());
            h.extend(0u16.to_le_bytes());
            h
        };
        out.extend(head(0x0403_4b50, false));
        out.extend(name.as_bytes());
        out.extend(*data);
        central.extend(head(0x0201_4b50, true));
        central.extend([0u8; 6]);
        central.extend((if name.ends_with('/') { 0x10u32 } else { 0 }).to_le_bytes());
        central.extend(at.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let start = out.len() as u32;
    out.extend(&central);
    out.extend(0x0605_4b50u32.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

/// The fake web: /<anything>/<name> is the file called <name>; a GitHub release link redirects to
/// githubusercontent.com as GitHub does; /bad/<name> redirects to an untrusted host.
fn serve(files: Vec<(String, Vec<u8>)>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let files = Arc::new(files);
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let files = files.clone();
            std::thread::spawn(move || answer(s, &files));
        }
    });
    port
}

fn answer(mut s: TcpStream, files: &[(String, Vec<u8>)]) {
    let mut r = BufReader::new(s.try_clone().unwrap());
    let mut first = String::new();
    if r.read_line(&mut first).is_err() {
        return;
    }
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
            break;
        }
    }
    let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
    let name = path.rsplit('/').next().unwrap_or("").to_string();
    if path.contains("/releases/download/") {
        let _ = s.write_all(format!("HTTP/1.1 302 Found\r\nlocation: https://release-assets.githubusercontent.com/dl/{name}\r\ncontent-length: 0\r\n\r\n").as_bytes());
        return;
    }
    if path.starts_with("/bad/") {
        let _ = s.write_all(format!("HTTP/1.1 302 Found\r\nlocation: https://untrusted.example/dl/{name}\r\ncontent-length: 0\r\n\r\n").as_bytes());
        return;
    }
    let Some((_, body)) = files.iter().find(|(n, _)| *n == name) else {
        let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n");
        return;
    };
    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\n\r\n", body.len()).as_bytes());
    let _ = s.write_all(body);
}

const HOSTS: [&str; 6] = ["github.com", "codeload.github.com", "api.nuget.org", "files.openscad.org", "downloadarchive.documentfoundation.org", "untrusted.example"];

struct ToFake(u16);
impl Fetch for ToFake {
    fn open(&self, method: &str, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Result<Opened, String> {
        let rest = url.strip_prefix("https://").ok_or("not https")?;
        let (host, path) = rest.split_once('/').ok_or("no path")?;
        if !(HOSTS.contains(&host) || host.ends_with(".githubusercontent.com")) {
            return Err("not the fake's address".into());
        }
        Plain.open(method, &format!("http://127.0.0.1:{}/{path}", self.0), headers, cut)
    }
}

/// One program run, as the fake saw it.
#[derive(Clone, Debug)]
struct Run {
    exe: String,
    args: Vec<String>,
    cwd: Option<PathBuf>,
    env: BTreeMap<String, String>,
    input: String,
}

#[derive(Default)]
struct Knobs {
    /// How many `uv sync` runs Smart App Control holds back (it holds a new program once, now and then).
    sac: AtomicU32,
    /// Hugging Face refuses a 3D brain.
    gated: AtomicBool,
    /// msiexec's exit code (0: it unpacks).
    msiexec: AtomicU32,
}

/// The computer's programs, faked: tar (the made-up archives), uv, Python, the 3D runner and msiexec.
struct Pc {
    pages: Mutex<BTreeMap<String, Value>>,
    runs: Mutex<Vec<Run>>,
    lines: Mutex<Vec<String>>,
    k: Knobs,
}

fn touch(p: &Path) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, "x").unwrap();
}

impl Outside for Pc {
    fn run(&self, _f: &str, _a: &[String], _t: Duration) -> Option<String> {
        None
    }
    fn get(&self, url: &str, _h: &[(String, String)]) -> Result<WebReply, String> {
        match self.pages.lock().unwrap().get(url) {
            Some(v) => Ok(WebReply { status: 200, body: v.to_string() }),
            None => Ok(WebReply { status: 404, body: "{}".into() }),
        }
    }
    fn start(&self, exe: &str, args: &[String], _env: &BTreeMap<String, String>, _input: &[u8], _t: Duration) -> Result<Ran, String> {
        if exe != "tar" || args.len() != 4 {
            return Err(format!("spawn {exe} ENOENT"));
        }
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&args[1]).map_err(|e| e.to_string())?).map_err(|_| "not an archive".to_string())?;
        for (p, t) in v["files"].as_object().unwrap() {
            let to = p.split('/').fold(PathBuf::from(&args[3]), |d, part| d.join(part));
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(&to, t.as_str().unwrap()).unwrap();
        }
        Ok(Ran { code: Some(0), stdout: vec![], stderr: vec![] })
    }
    fn stream(&self, exe: &str, args: &[String], run: &StreamRun, on_text: &mut dyn FnMut(&str)) -> Result<Streamed, String> {
        let keep = ["UV_CACHE_DIR", "UV_PYTHON", "UV_PYTHON_PREFERENCE", "UV_PYTHON_DOWNLOADS", "UV_PYTHON_INSTALL_DIR", "PYTHONUNBUFFERED", "HF_HUB_DISABLE_TELEMETRY", "HF_TOKEN", "BOB_TEST"];
        let env: BTreeMap<String, String> = run.env.iter().filter(|(k, _)| keep.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
        self.runs.lock().unwrap().push(Run { exe: exe.into(), args: args.to_vec(), cwd: run.cwd.map(Path::to_path_buf), env: env.clone(), input: String::from_utf8_lossy(run.input).into() });
        let mut say = |t: &str| {
            self.lines.lock().unwrap().push(t.to_string());
            on_text(t);
        };
        let ok = |tail: &str| Ok(Streamed { code: Some(0), tail: tail.into() });
        let name = Path::new(exe).file_name().unwrap().to_string_lossy().into_owned();
        if name == "uv" || name == "uv.exe" {
            match args.first().map(String::as_str) {
                Some("venv") => {
                    let py = if name == "uv.exe" { Path::new(&args[3]).join("Scripts").join("python.exe") } else { Path::new(&args[3]).join("bin").join("python") };
                    touch(&py);
                    return ok("Using CPython 3.12");
                }
                Some("python") => {
                    touch(&Path::new(&env["UV_PYTHON_INSTALL_DIR"]).join("cpython-3.12.10-linux-x86_64-gnu").join("bin").join("python3.12"));
                    say("Downloading cpython-3.12.10 (15.1MiB)\n");
                    return ok("");
                }
                Some("sync") if self.k.sac.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok() => {
                    say("error: 0xc0e90002 (Smart App Control)\n");
                    return Ok(Streamed { code: Some(1), tail: "error: 0xc0e90002 (Smart App Control)".into() });
                }
                _ => {
                    say("Resolved 12 packages in 1.2s\r\nDownloading torch (2.4GiB)\nnot a progress line\n");
                    return ok("Installed 12 packages");
                }
            }
        }
        if args == ["--version"] {
            say("Python 3.12.3\n");
            return ok("Python 3.12.3");
        }
        if args.first().is_some_and(|a| a.ends_with("bob-trellis.py")) {
            if self.k.gated.load(Ordering::SeqCst) {
                say("GATED facebook/dinov3\n");
                return Ok(Streamed { code: Some(2), tail: "GATED facebook/dinov3".into() });
            }
            let job: Value = serde_json::from_slice(run.input).unwrap();
            touch(&Path::new(job["models"].as_str().unwrap()).join("TRELLIS.2-4B").join("bob-pipeline.json"));
            say("PROGRESS 1/2 the picture reader\n");
            return ok("DONE");
        }
        Err(format!("spawn {exe} ENOENT"))
    }
    fn start_line(&self, exe: &str, line: &str, _env: &BTreeMap<String, String>, _t: Duration) -> Result<Ran, String> {
        self.runs.lock().unwrap().push(Run { exe: exe.into(), args: vec![line.into()], cwd: None, env: BTreeMap::new(), input: String::new() });
        if !exe.ends_with("msiexec.exe") {
            return Err(format!("spawn {exe} ENOENT"));
        }
        let code = self.k.msiexec.load(Ordering::SeqCst);
        if code != 0 {
            return Ok(Ran { code: Some(code as i32), stdout: vec![], stderr: vec![] });
        }
        let target = line.split("TARGETDIR=\"").nth(1).and_then(|t| t.strip_suffix('"')).unwrap();
        for f in ["soffice.exe", "python.exe"] {
            touch(&Path::new(target).join("program").join(f));
        }
        Ok(Ran { code: Some(0), stdout: vec![], stderr: vec![] })
    }
}

struct Home_ {
    root: PathBuf,
    brain: Brain,
    pc: Arc<Pc>,
}

impl Drop for Home_ {
    fn drop(&mut self) {
        // Nothing left running: every download stopped before the folder goes.
        let _ = call(&self.brain, "/api/models/cancel", json!({}));
        std::thread::sleep(Duration::from_millis(50));
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A home on a made-up computer: Linux, or Windows (BOB_PLATFORM).
fn home(tag: &str, port: u16, win: bool) -> Home_ {
    let root = std::env::temp_dir().join(format!("ls-setups-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join(sep("home/inn/bob"))).unwrap();
    std::fs::write(root.join("config.json"), "{}").unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(root.join("config.json").to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(root.join("home").to_string_lossy().into()),
        _ => None,
    })
    .unwrap();
    let mut m = Machine::test();
    if win {
        m.env.insert("BOB_PLATFORM".into(), "win".into());
    }
    m.env.insert("HF_TOKEN".into(), "hf_test".into());
    let mut brain = Brain::with_machine(h, m);
    brain.fetch = Arc::new(ToFake(port));
    let pc = Arc::new(Pc { pages: Mutex::new(BTreeMap::new()), runs: Mutex::new(vec![]), lines: Mutex::new(vec![]), k: Knobs::default() });
    brain.outside = pc.clone();
    Home_ { root, brain, pc }
}

fn call(b: &Brain, path: &str, body: Value) -> Reply {
    let mut c = Call::get(path);
    c.method = "POST".into();
    c.body = Some(body);
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    let r = find(&groups, "POST", path).expect("a ported route");
    (r.handle)(b, &c)
}

fn models(b: &Brain) -> Value {
    let get = find(&["models".to_string()], "GET", "/api/models").expect("GET /api/models");
    (get.handle)(b, &Call::get("/api/models")).body
}

fn line(b: &Brain, id: &str) -> Value {
    models(b)["downloads"].as_array().unwrap().iter().find(|d| d["id"] == id).cloned().unwrap_or(Value::Null)
}

fn engine_row(b: &Brain, id: &str) -> Value {
    models(b)["engines"].as_array().unwrap().iter().find(|e| e["id"] == id).cloned().unwrap_or(Value::Null)
}

fn finished(l: &Value) -> bool {
    matches!(l["state"].as_str(), Some("done" | "failed" | "cancelled")) || l["tries"].as_u64().unwrap_or(0) > 0
}

fn wait_done(b: &Brain, id: &str) -> Value {
    let t0 = Instant::now();
    loop {
        let l = line(b, id);
        if finished(&l) {
            return l;
        }
        assert!(t0.elapsed() < Duration::from_secs(60), "waited too long; the line is {l}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A download through the shop, to its end; the line is taken off the list after.
fn get_engine(h: &Home_, id: &str) -> Value {
    let r = call(&h.brain, "/api/models/download", json!({ "id": id }));
    assert_eq!(r.status, 200, "{}", r.body);
    let l = wait_done(&h.brain, id);
    call(&h.brain, "/api/models/cancel", json!({ "id": id }));
    call(&h.brain, "/api/models/remove", json!({ "id": id }));
    l
}

fn read(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default().replace("\r\n", "\n")
}

fn json_of(p: &Path) -> Value {
    serde_json::from_str(&read(p)).unwrap_or(Value::Null)
}

const UV_TAG: &str = "0.9.9";

/// uv's newest release with this computer's file (the audio workshop, the voices and the 3D workshop all start from it).
fn uv_release(pc: &Pc, name: &str, body: &[u8]) {
    let a = json!({ "name": name, "size": body.len(), "id": 7, "updated_at": "2026-11-30T10:00:00Z", "digest": format!("sha256:{}", sha256(body)), "browser_download_url": format!("https://github.com/astral-sh/uv/releases/download/{UV_TAG}/{name}") });
    pc.pages.lock().unwrap().insert("https://api.github.com/repos/astral-sh/uv/releases?per_page=15".into(), json!([{ "tag_name": UV_TAG, "assets": [a] }]));
}

fn linux_uv() -> (String, Vec<u8>) {
    ("uv-x86_64-unknown-linux-gnu.tar.gz".into(), archive(&[("uv-x86_64-unknown-linux-gnu/uv", "uv"), ("uv-x86_64-unknown-linux-gnu/uvx", "uvx")]))
}

fn win_uv() -> (String, Vec<u8>) {
    ("uv-x86_64-pc-windows-msvc.zip".into(), archive(&[("uv.exe", "uv"), ("uvx.exe", "uvx")]))
}

/// Kokoro on a Linux with no Python 3.12 or 3.11: uv comes from its release, Bob gets his own Python with `uv python
/// install`, makes Kokoro's private Python with it and installs the pinned package; ready.json marks it. Chatterbox
/// next finds that Python, writes its overrides and adds its mark beside Kokoro's.
#[test]
fn the_voices_get_bobs_own_python_and_their_marks() {
    let (uv_name, uv_body) = linux_uv();
    let port = serve(vec![(uv_name.clone(), uv_body.clone())]);
    let h = home("voices", port, false);
    uv_release(&h.pc, &uv_name, &uv_body);
    let l = get_engine(&h, "engine:kokoro");
    assert_eq!((l["state"].clone(), l["note"].clone()), (json!("done"), json!(format!("{uv_name} ({UV_TAG})"))), "{l}");
    let ws = h.root.join(sep("home/audio-workshop"));
    let own = h.root.join(sep("home/python/cpython-3.12.10-linux-x86_64-gnu/bin/python3.12"));
    assert!(ws.join("uv").exists() && own.exists());
    let runs = h.pc.runs.lock().unwrap().clone();
    let uv = ws.join("uv").to_string_lossy().into_owned();
    let words: Vec<Vec<String>> = runs.iter().map(|r| r.args.clone()).collect();
    assert_eq!(words, vec![
        vec!["python".to_string(), "install".into(), "3.12.10".into()],
        vec!["venv".to_string(), "--python".into(), own.to_string_lossy().into(), ws.join("venv-kokoro").to_string_lossy().into()],
        vec!["pip".to_string(), "install".into(), "--python".into(), ws.join(sep("venv-kokoro/bin/python")).to_string_lossy().into(), "kokoro-onnx==0.6.1".into(), "soundfile==0.13.1".into()],
    ]);
    assert!(runs.iter().all(|r| r.exe == uv && r.cwd.as_deref() == Some(ws.as_path())));
    // Bob's own Python comes into his folder; uv may then use it from there, and never downloads one by itself.
    assert_eq!(runs[0].env.get("UV_PYTHON_INSTALL_DIR"), Some(&h.root.join(sep("home/python")).to_string_lossy().into_owned()));
    assert_eq!(runs[0].env.get("UV_PYTHON_DOWNLOADS").map(String::as_str), Some("automatic"));
    assert_eq!(runs[1].env.get("UV_PYTHON_PREFERENCE").map(String::as_str), Some("managed"));
    assert_eq!(runs[1].env.get("UV_PYTHON_DOWNLOADS").map(String::as_str), Some("never"));
    assert_eq!(runs[1].env.get("UV_PYTHON"), Some(&own.to_string_lossy().into_owned()));
    assert_eq!(runs[1].env.get("BOB_TEST").map(String::as_str), Some("1"), "Bob's own environment goes along");
    let ready = json_of(&ws.join("ready.json"));
    assert_eq!((ready["kokoro"].clone(), ready["python"].clone()), (json!(true), json!(own.to_string_lossy())), "{ready}");
    assert!(ready["at"].as_str().is_some_and(|a| a.ends_with('Z')));
    assert_eq!(json_of(&ws.join("bob-kokoro.json"))["version"], UV_TAG);
    assert_eq!(engine_row(&h.brain, "kokoro")["installed"], true);

    // Chatterbox: Bob's own Python is found now; the overrides go beside uv, and Kokoro's mark stays.
    h.pc.runs.lock().unwrap().clear();
    let l = get_engine(&h, "engine:chatterbox");
    assert_eq!(l["state"], "done", "{l}");
    let runs = h.pc.runs.lock().unwrap().clone();
    assert_eq!(runs.len(), 3, "{runs:?}");
    assert_eq!(runs[2].args[4..], ["chatterbox-tts==0.1.7", "--override", &ws.join("chatterbox-overrides.txt").to_string_lossy(), "--extra-index-url", "https://download.pytorch.org/whl/cu128", "--index-strategy", "unsafe-best-match"]);
    assert_eq!(read(&ws.join("chatterbox-overrides.txt")), "torch==2.7.1\ntorchaudio==2.7.1\n");
    let ready = json_of(&ws.join("ready.json"));
    assert_eq!((ready["kokoro"].clone(), ready["chatterbox"].clone()), (json!(true), json!(true)), "{ready}");
}

/// The audio workshop: ACE-Step's code from GitHub's code server at its pinned commit (unpacked by Bob's own unzip
/// and moved up out of its folder), `uv sync` in it (held back once by Smart App Control, then tried again), and the
/// sound effects' Python. Each step's mark goes into ready.json as it is done; uv's progress lines show as they come.
#[test]
fn the_audio_workshop_sets_up_music_and_sound_effects() {
    let (uv_name, uv_body) = linux_uv();
    let commit = lightsmith_brain::releases::setup_pins()["audio"]["pins"]["ACE_STEP_15_COMMIT"].as_str().unwrap().to_string();
    let ace = zip_of(&[(&format!("ACE-Step-1.5-{commit}/"), b""), (&format!("ACE-Step-1.5-{commit}/pyproject.toml"), b"[project]"), (&format!("ACE-Step-1.5-{commit}/acestep/__init__.py"), b"")]);
    let port = serve(vec![(uv_name.clone(), uv_body.clone()), (commit.clone(), ace)]);
    let h = home("audio", port, false);
    uv_release(&h.pc, &uv_name, &uv_body);
    // A Python Bob got before is here already.
    let own = h.root.join(sep("home/python/cpython-3.12.7-linux-x86_64-gnu/bin/python3.12"));
    touch(&own);
    h.pc.k.sac.store(1, Ordering::SeqCst);
    let l = get_engine(&h, "engine:audio");
    assert_eq!(l["state"], "done", "{l}");
    let ws = h.root.join(sep("home/audio-workshop"));
    assert_eq!(read(&ws.join(sep("ace-step-1.5/pyproject.toml"))), "[project]");
    assert!(!ws.join("ace-tmp").exists() && !ws.join("ace-step-1.5.zip").exists());
    let runs = h.pc.runs.lock().unwrap().clone();
    let firsts: Vec<&str> = runs.iter().map(|r| r.args[0].as_str()).collect();
    assert_eq!(firsts, ["sync", "sync", "venv", "pip", "pip"], "held back once, then tried again");
    assert_eq!(runs[0].cwd.as_deref(), Some(ws.join("ace-step-1.5").as_path()));
    assert_eq!(runs[0].args, ["sync", "--python", &own.to_string_lossy()]);
    assert_eq!(runs[3].args[3..], [ws.join(sep("venv/bin/python")).to_string_lossy().as_ref(), "torch==2.7.1", "torchaudio==2.7.1", "--index-url", "https://download.pytorch.org/whl/cu128"]);
    assert_eq!(runs[4].args[4..], ["diffusers", "transformers", "accelerate", "scipy"]);
    let ready = json_of(&ws.join("ready.json"));
    assert_eq!((ready["music"].clone(), ready["sfx"].clone(), ready["python"].clone()), (json!(true), json!(true), json!(own.to_string_lossy())), "{ready}");
    assert_eq!(engine_row(&h.brain, "audio")["installed"], true);

    // Held back twice: Node's plain words, and no more tries. ACE-Step's code already there is not fetched again.
    h.pc.runs.lock().unwrap().clear();
    h.pc.k.sac.store(2, Ordering::SeqCst);
    let l = get_engine(&h, "engine:audio");
    assert_eq!(l["state"], "failed", "{l}");
    assert_eq!(l["error"], "Windows Smart App Control blocked a downloaded program. Press Try again: Windows sometimes checks a new program once. If it keeps happening, installing Python 3.12 from https://www.python.org/downloads/source/ also works, and I use that one instead.");
    let firsts: Vec<String> = h.pc.runs.lock().unwrap().iter().map(|r| r.args[0].clone()).collect();
    assert_eq!(firsts, ["sync", "sync"]);
}

/// The pins Bob's own build names, with this test's downloads in place of the real ones.
fn pins_with(f: impl FnOnce(&mut Value)) -> Value {
    let mut p = lightsmith_brain::releases::setup_pins();
    f(&mut p);
    p
}

/// Windows: no Python on the computer (the py launcher missing), so Bob downloads the Python Software Foundation's
/// package from NuGet, checks its sha256, unpacks it with his own unzip and keeps its tools folder as his Python.
#[test]
fn on_windows_bobs_own_python_comes_from_nuget() {
    let (uv_name, uv_body) = win_uv();
    let pkg = zip_of(&[("tools/python.exe", b"MZ python"), ("tools/Lib/os.py", b"# os"), ("python.nuspec", b"<x/>")]);
    let port = serve(vec![(uv_name.clone(), uv_body.clone()), ("python.3.12.10.nupkg".into(), pkg.clone())]);
    let h = home("nuget", port, true);
    uv_release(&h.pc, &uv_name, &uv_body);
    h.brain.shop().use_pins(pins_with(|p| {
        p["audio"]["ownPython"]["sha256"] = json!(sha256(&pkg));
        p["audio"]["ownPython"]["bytes"] = json!(pkg.len());
    }));
    let l = get_engine(&h, "engine:kokoro");
    assert_eq!(l["state"], "done", "{l}");
    let py = h.root.join(sep("home/python/python.exe"));
    assert_eq!(read(&py), "MZ python");
    assert_eq!(read(&h.root.join(sep("home/python/Lib/os.py"))), "# os");
    assert!(!h.root.join(sep("home/python.nupkg.part")).exists() && !h.root.join(sep("home/python.download")).exists());
    let mark = json_of(&h.root.join(sep("home/python/bob-python.json")));
    assert_eq!((mark["version"].clone(), mark["from"].clone()), (json!("3.12.10"), json!("https://api.nuget.org/v3-flatcontainer/python/3.12.10/python.3.12.10.nupkg")));
    let runs = h.pc.runs.lock().unwrap().clone();
    // py -3.12 and py -3.11 asked first (no launcher here), then uv with only the computer's own Python allowed.
    assert_eq!((runs[0].exe.as_str(), runs[0].args[0].as_str(), runs[1].args[0].as_str()), ("py", "-3.12", "-3.11"));
    let uv_runs: Vec<&Run> = runs.iter().filter(|r| r.exe.ends_with("uv.exe")).collect();
    assert_eq!(uv_runs.len(), 2);
    assert_eq!(uv_runs[0].env.get("UV_PYTHON_PREFERENCE").map(String::as_str), Some("only-system"));
    assert!(!uv_runs[0].env.contains_key("UV_PYTHON_INSTALL_DIR"));
    assert_eq!(uv_runs[1].args[3], h.root.join(sep("home/audio-workshop/venv-kokoro")).join("Scripts").join("python.exe").to_string_lossy());

    // A package that came through damaged is refused (and not tried again: it names Python).
    std::fs::remove_dir_all(h.root.join(sep("home/python"))).unwrap();
    h.brain.shop().use_pins(pins_with(|p| p["audio"]["ownPython"]["sha256"] = json!("0".repeat(64))));
    let l = get_engine(&h, "engine:kokoro");
    assert_eq!((l["state"].clone(), l["error"].clone()), (json!("failed"), json!("The Python download came through damaged (checksum didn't match). Press Try again.")), "{l}");
    assert!(!h.root.join(sep("home/python.nupkg.part")).exists());
}

fn wheel(name: &str, body: &[u8]) -> Value {
    json!({ "name": name, "url": format!("https://github.com/MouseWurX/Bob/releases/download/model3d-addons-t/{name}"), "sha256": sha256(body), "bytes": body.len() })
}

/// The 3D workshop on a Windows PC: a Python 3.12 Bob got before, a private Python with PyTorch, the add-on wheels from
/// Bob's own release (through GitHub's redirect, each checked) installed without their dependencies, the other
/// packages, TRELLIS.2's code at its commit, and the weights through Bob's runner; ready.json last. A gated model
/// gets Node's words, and the code already there is not fetched again.
#[test]
fn the_3d_workshop_sets_up_and_says_when_a_model_is_gated() {
    let (uv_name, uv_body) = win_uv();
    let commit = lightsmith_brain::releases::setup_pins()["model3d"]["trellis"].as_str().unwrap().to_string();
    let code = zip_of(&[(&format!("TRELLIS.2-{commit}/trellis2/__init__.py"), b"# trellis"), (&format!("TRELLIS.2-{commit}/setup.py"), b"")]);
    let (w1, w2) = (b"wheel one".to_vec(), b"wheel two".to_vec());
    let port = serve(vec![(uv_name.clone(), uv_body.clone()), (commit.clone(), code), ("a-1-py3-none-any.whl".into(), w1.clone()), ("b-1-cp312-win_amd64.whl".into(), w2.clone())]);
    let h = home("model3d", port, true);
    uv_release(&h.pc, &uv_name, &uv_body);
    h.brain.shop().use_pins(pins_with(|p| p["model3d"]["addons"] = json!({ "release": "model3d-addons-t", "win-x64": [wheel("a-1-py3-none-any.whl", &w1), wheel("b-1-cp312-win_amd64.whl", &w2)] })));
    let own = h.root.join(sep("home/python/python.exe"));
    touch(&own);
    let l = get_engine(&h, "engine:model3d");
    assert_eq!(l["state"], "done", "{l}");
    let shop = h.root.join(sep("home/3d-workshop"));
    let vpy = shop.join("venv").join("Scripts").join("python.exe").to_string_lossy().into_owned();
    let runs = h.pc.runs.lock().unwrap().clone();
    assert_eq!(runs[0].args, ["--version"], "the Python found is checked for 3.12");
    assert_eq!(runs[1].args, ["venv", "--python", &own.to_string_lossy(), &shop.join("venv").to_string_lossy()]);
    assert_eq!(runs[1].env.get("UV_CACHE_DIR"), Some(&shop.join("cache").to_string_lossy().into_owned()));
    assert!(!runs[1].env.contains_key("UV_PYTHON"));
    assert_eq!(runs[2].args[4..], ["torch==2.7.1", "torchvision==0.22.1", "xformers==0.0.31.post1", "--index-url", "https://download.pytorch.org/whl/cu128"]);
    let wdir = shop.join("wheels");
    assert_eq!(runs[3].args, ["pip", "install", "--python", &vpy, "--no-deps", &wdir.join("a-1-py3-none-any.whl").to_string_lossy(), &wdir.join("b-1-cp312-win_amd64.whl").to_string_lossy()]);
    assert_eq!(read(&wdir.join("b-1-cp312-win_amd64.whl")), "wheel two");
    assert!(runs[4].args.contains(&"triton-windows>=3.3,<3.4".to_string()) && runs[4].args.ends_with(&["--index-strategy".to_string(), "unsafe-best-match".into()]));
    assert_eq!(read(&shop.join(sep("trellis2/trellis2/__init__.py"))), "# trellis");
    assert_eq!(json_of(&shop.join(sep("trellis2/bob-trellis2.json")))["commit"], commit);
    let weights = &runs[5];
    assert_eq!((weights.exe.as_str(), weights.args[0].as_str()), (vpy.as_str(), Path::new("/nonexistent-app").join("model3d").join("bob-trellis.py").to_string_lossy().as_ref()));
    assert_eq!((weights.env.get("HF_TOKEN").map(String::as_str), weights.env.get("PYTHONUNBUFFERED").map(String::as_str)), (Some("hf_test"), Some("1")));
    let job: Value = serde_json::from_str(&weights.input).unwrap();
    assert_eq!((job["action"].clone(), job["models"].clone()), (json!("download"), json!(h.root.join(sep("home/models/bob/3d")).to_string_lossy())));
    let ready = json_of(&shop.join("ready.json"));
    assert_eq!((ready["ready"].clone(), ready["python"].clone(), ready["release"].clone(), ready["trellis"].clone()), (json!(true), json!(own.to_string_lossy()), json!("model3d-addons-t"), json!(commit)), "{ready}");
    assert!(read(&shop.join("ready.json")).contains("\n  \"ready\": true"), "two-space JSON, as Node writes it");
    assert_eq!(engine_row(&h.brain, "model3d")["installed"], true);
    assert!(h.pc.lines.lock().unwrap().iter().any(|l| l.contains("PROGRESS 1/2")));

    // Gated: Node's words; the code there is kept and not fetched again.
    std::fs::remove_file(shop.join("ready.json")).unwrap();
    h.pc.k.gated.store(true, Ordering::SeqCst);
    h.pc.runs.lock().unwrap().clear();
    let l = get_engine(&h, "engine:model3d");
    assert!(l["error"].as_str().unwrap().starts_with("Everything is set up except one part: Hugging Face refused one of the 3D brains"), "{l}");
    assert!(!shop.join("ready.json").exists());
}

/// OpenSCAD on Windows: only its pinned download from files.openscad.org, checked, then unpacked by Bob's own unzip
/// into a side folder that is moved into place, and marked. Node unzips into the folder it has just made, which its
/// unzip refuses ("already exists"); the port fixes that on purpose (see PORT.md). Installing again replaces the
/// folder. A pin on another host is no pin, and a download redirected off the site is stopped.
#[test]
fn openscad_comes_only_from_its_pinned_download() {
    let z = zip_of(&[("openscad-2021.01/openscad.exe", b"MZ scad")]);
    let port = serve(vec![("OpenSCAD-test-x86-64.zip".into(), z.clone())]);
    let h = home("openscad", port, true);
    let pin = |url: &str| json!({ "version": "2021.01", "url": url, "sha256": sha256(&z), "bytes": z.len() });
    h.brain.shop().use_pins(pins_with(|p| p["openscad"]["win-x64"] = pin("https://files.openscad.org/OpenSCAD-test-x86-64.zip")));
    let l = get_engine(&h, "engine:openscad");
    let folder = h.root.join("home").join("openscad");
    assert_eq!((l["state"].clone(), l["note"].clone(), l["error"].clone()), (json!("done"), json!("OpenSCAD-test-x86-64.zip (2021.01)"), Value::Null), "{l}");
    assert_eq!(std::fs::read(folder.join("openscad-2021.01").join("openscad.exe")).unwrap(), b"MZ scad");
    let mark = json_of(&folder.join("bob-openscad.json"));
    assert_eq!((mark["version"].clone(), mark["asset"].clone()), (json!("2021.01"), json!("OpenSCAD-test-x86-64.zip")));
    assert!(!h.root.join("home").join("openscad-download").exists() && !h.root.join("home").join("openscad.unzip").exists());
    assert_eq!(engine_row(&h.brain, "openscad")["installed"], true, "{}", engine_row(&h.brain, "openscad"));
    // Again: the folder is replaced, a file left from before goes.
    std::fs::write(folder.join("old.txt"), "old").unwrap();
    let l = get_engine(&h, "engine:openscad");
    assert_eq!(l["state"], "done", "{l}");
    assert!(!folder.join("old.txt").exists() && folder.join("openscad-2021.01").join("openscad.exe").exists());

    h.brain.shop().use_pins(pins_with(|p| p["openscad"]["win-x64"] = pin("https://example.com/OpenSCAD-test-x86-64.zip")));
    let l = get_engine(&h, "engine:openscad");
    assert_eq!(l["error"], "OpenSCAD isn't pinned to a checked download for this replicant matrix in this build of Bob yet, so I won't download it. Install it from openscad.org yourself and Bob finds it by himself.");
    h.brain.shop().use_pins(pins_with(|p| p["openscad"]["win-x64"] = pin("https://files.openscad.org/bad/OpenSCAD-test-x86-64.zip")));
    let l = get_engine(&h, "engine:openscad");
    assert_eq!(l["error"], "The download was redirected somewhere I don't trust. Stopped.");
}

/// LibreOffice on Windows: the pinned installer from The Document Foundation's archive, checked, then unpacked with
/// msiexec /a into Bob's folder with its argument line exactly as Node writes it (quotes round the values only), and
/// marked. msiexec failing gets Node's words with its exit code; a pin on another host is refused.
#[test]
fn libreoffice_unpacks_with_msiexec_and_its_line_as_written() {
    let msi = b"an msi".to_vec();
    let port = serve(vec![("LibreOffice_test_Win_x86-64.msi".into(), msi.clone())]);
    let h = home("office", port, true);
    let pin = |url: &str| json!({ "version": "26.8.2.2", "url": url, "sha256": sha256(&msi), "bytes": msi.len() });
    h.brain.shop().use_pins(pins_with(|p| p["office"] = pin("https://downloadarchive.documentfoundation.org/libreoffice/old/26.8.2.2/win/x86_64/LibreOffice_test_Win_x86-64.msi")));
    let l = get_engine(&h, "engine:libreoffice");
    assert_eq!((l["state"].clone(), l["note"].clone()), (json!("done"), json!("LibreOffice_test_Win_x86-64.msi (26.8.2.2)")), "{l}");
    let folder = h.root.join(sep("home/libreoffice"));
    let ran = h.pc.runs.lock().unwrap().clone();
    assert_eq!(ran.len(), 1);
    assert!(ran[0].exe.ends_with("msiexec.exe") && ran[0].exe.starts_with("C:\\Windows"), "{}", ran[0].exe);
    let msi_path = h.root.join(sep("home/libreoffice-download/LibreOffice_test_Win_x86-64.msi"));
    assert_eq!(ran[0].args[0], format!("/a \"{}\" /qn TARGETDIR=\"{}\"", msi_path.to_string_lossy(), folder.to_string_lossy()));
    assert!(folder.join(sep("program/soffice.exe")).exists() && !h.root.join(sep("home/libreoffice-download")).exists());
    let mark = json_of(&folder.join("bob-libreoffice.json"));
    assert_eq!((mark["version"].clone(), mark["asset"].clone()), (json!("26.8.2.2"), json!("LibreOffice_test_Win_x86-64.msi")));
    assert_eq!(engine_row(&h.brain, "libreoffice")["installed"], true);

    h.pc.k.msiexec.store(1639, Ordering::SeqCst);
    let l = get_engine(&h, "engine:libreoffice");
    assert_eq!(l["error"], "Windows couldn't unpack LibreOffice (1639). You can install it from libreoffice.org instead: I find it by myself.");
    h.brain.shop().use_pins(pins_with(|p| p["office"] = pin("https://files.openscad.org/LibreOffice_test_Win_x86-64.msi")));
    let l = get_engine(&h, "engine:libreoffice");
    assert!(l["error"].as_str().unwrap().starts_with("LibreOffice isn't pinned to a checked version"), "{l}");
}

/// A .zip engine on a Linux without the unzip program: Bob's own unzip, then the files are moved in.
#[test]
fn a_zip_engine_on_linux_without_unzip_uses_bobs_own() {
    let tested = lightsmith_brain::releases::tested_llama();
    let name = format!("llama-{tested}-bin-ubuntu-x64.zip");
    let z = zip_of(&[("build/bin/llama-server", b"server"), ("build/bin/libggml.so", b"ggml"), ("build/bin/libllama.so", b"llama")]);
    let port = serve(vec![(name.clone(), z.clone())]);
    let h = home("ownunzip", port, false);
    let a = json!({ "name": name, "size": z.len(), "id": 1, "updated_at": "2026-11-30T10:00:00Z", "digest": format!("sha256:{}", sha256(&z)), "browser_download_url": format!("https://github.com/ggml-org/llama.cpp/releases/download/{tested}/{name}") });
    h.pc.pages.lock().unwrap().insert(format!("https://api.github.com/repos/ggml-org/llama.cpp/releases/tags/{tested}"), json!({ "tag_name": tested, "assets": [a] }));
    let l = get_engine(&h, "engine:llamacpp");
    assert_eq!(l["state"], "done", "{l}");
    let dir = h.root.join(sep("home/llama.cpp"));
    assert_eq!(read(&dir.join("llama-server")), "server");
    assert!(dir.join("libllama.so").exists() && !h.root.join(sep("home/llama.cpp.unzip")).exists() && !dir.join(format!("{name}.part")).exists());
    assert!(h.pc.runs.lock().unwrap().is_empty(), "no outside program ran");
}
