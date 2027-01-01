// The engine's life with a fake llama-server: start, the wait on /health, stop, a load that fails, one that is slow,
// one that never answers, Stop pressed while loading, and starting again after a crash the way Node does (three
// crashes in ten minutes and it waits). No model is ever run.
//
// This test runs without libtest (harness = false in Cargo.toml) so that its own program can be the fake engine:
// copied in as llama-server and started with FAKE_LLAMA_SERVER=1, it acts as one (fake_server below, after Bob's
// test/mock-llama-server.js). So `cargo test --test engine_life` needs nothing else built.

use lightsmith_brain::engine::args::Facts;
use lightsmith_brain::engine::extras::{Caps, Env};
use lightsmith_brain::engine::gguf::write_fixture;
use lightsmith_brain::engine::server::{health, Engine, Opts, Setup};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// This program, which acts as the fake engine when FAKE_LLAMA_SERVER is set.
fn fake() -> PathBuf {
    std::env::current_exe().unwrap()
}

// ---------- the fake llama-server ----------
// The same flags and /health as llama-server, no model. It says it is loading (503) for a while, prints load progress
// the way Lamplight does, then answers 200. Environment keys script it:
//   FAKE_LOAD_MS    how long it loads (default 300)
//   FAKE_SILENT_MS  how long before it listens at all (an engine that gives no answer)
//   FAKE_FAIL       1: refuses a setting and stops at once, as an engine given a bad flag does
//   FAKE_NO_RPC     1: can't reach the cards named with --rpc, and stops
//   FAKE_CRASH_MS   stops by itself (code 3) this long after /health first said it had loaded
//   FAKE_GUPPI      1: picks its own context size (65536), as Lamplight 51 and newer do
//   FAKE_PROPS      answers GET /props, with the size from -c or else its own (40960); "plans": it plans its settings
//   FAKE_RECORD     a file it adds its arguments to, one start per line
fn fake_server() {
    use std::io::{Read, Write};
    let ms = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let arg = |f: &str| argv.iter().position(|a| a == f).and_then(|i| argv.get(i + 1)).cloned().unwrap_or_default();
    if let Ok(f) = std::env::var("FAKE_RECORD") {
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(f) {
            let _ = writeln!(file, "{}", argv.join("\t"));
        }
    }
    if std::env::var("FAKE_FAIL").as_deref() == Ok("1") {
        eprintln!("error: invalid argument: --bad-flag");
        std::process::exit(1);
    }
    if std::env::var("FAKE_NO_RPC").as_deref() == Ok("1") && argv.iter().any(|a| a == "--rpc") {
        eprintln!("Failed to connect to {}", arg("--rpc"));
        std::process::exit(1);
    }
    if std::env::var("GGML_RPC_STATS").is_ok() {
        eprintln!("[link] connected over TCP");
    }
    let port: u16 = arg("--port").parse().expect("--port");
    std::thread::sleep(Duration::from_millis(ms("FAKE_SILENT_MS", 0)));
    let load = Duration::from_millis(ms("FAKE_LOAD_MS", 300));
    // A restart can come before the crashed one's port is free again, so try for up to 3 s, as a real server's
    // socket would be ready by then.
    let mut last = None;
    let listener = (0..60)
        .find_map(|_| match std::net::TcpListener::bind(("127.0.0.1", port)) {
            Ok(l) => Some(l),
            Err(e) => {
                last = Some(e);
                std::thread::sleep(Duration::from_millis(50));
                None
            }
        })
        .unwrap_or_else(|| panic!("port {port} (from {:?}): {last:?}", argv));
    // The load is timed from when it listens, as a real server only loads once it is up; starting a program and its
    // first socket can take a while on Windows, which must not eat into the load.
    let start = Instant::now();
    // Set once /health has said 200: a crash is timed from then, so it always comes after the brain saw it loaded,
    // however slowly the brain's checks reach it.
    let healthy = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    std::thread::spawn(move || {
        for p in (0..=100).step_by(10) {
            // In two pieces, as a pipe on Windows hands over eprintln's own pieces: the brain must join them.
            let mut err = std::io::stderr();
            let _ = err.write_all(b"load_progress: text_model ");
            let _ = err.flush();
            std::thread::sleep(Duration::from_millis(5));
            let _ = writeln!(err, "{p}");
            std::thread::sleep(load / 11);
        }
    });
    if let Some(crash) = std::env::var("FAKE_CRASH_MS").ok().and_then(|v| v.parse::<u64>().ok()) {
        let healthy = healthy.clone();
        std::thread::spawn(move || {
            while !healthy.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_millis(crash));
            eprintln!("CUDA error: an illegal memory access was encountered");
            std::process::exit(3);
        });
    }
    for s in listener.incoming() {
        let Ok(mut s) = s else { continue };
        let mut buf = [0u8; 2048];
        let n = s.read(&mut buf).unwrap_or(0);
        let req = String::from_utf8_lossy(&buf[..n]);
        let (code, body) = match req.split_whitespace().nth(1).unwrap_or("") {
            "/health" if start.elapsed() >= load => {
                healthy.store(true, std::sync::atomic::Ordering::SeqCst);
                ("200 OK", r#"{"status":"ok"}"#)
            }
            "/health" => ("503 Service Unavailable", r#"{"error":{"code":503,"message":"Loading model"}}"#),
            // Lamplight's GUPPI saying what it planned, whatever -c said.
            "/context" if std::env::var_os("FAKE_GUPPI").is_some() => ("200 OK", r#"{"plan":{"n_ctx":65536},"live":{"on":true}}"#),
            "/props" if std::env::var_os("FAKE_PROPS").is_some() => {
                let c = if arg("-c").is_empty() { "40960".to_string() } else { arg("-c") };
                ("200 OK", &*Box::leak(format!(r#"{{"guppi":{},"default_generation_settings":{{"n_ctx":{c}}}}}"#, std::env::var("FAKE_PROPS").as_deref() == Ok("plans")).into_boxed_str()))
            }
            _ => ("404 Not Found", "{}"),
        };
        let _ = write!(s, "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    }
}

fn main() {
    if std::env::var_os("FAKE_LLAMA_SERVER").is_some() {
        return fake_server();
    }
    let filter: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with('-')).collect();
    let tests: &[(&str, fn())] = &[
        ("starts_waits_through_loading_and_stops_cleanly", starts_waits_through_loading_and_stops_cleanly),
        ("closing_the_app_stops_every_engine_quickly", closing_the_app_stops_every_engine_quickly),
        ("an_engine_that_picks_its_own_context_is_believed", an_engine_that_picks_its_own_context_is_believed),
        ("a_test_run_loads_as_the_chat_does_and_keeps_to_its_folder", a_test_run_loads_as_the_chat_does_and_keeps_to_its_folder),
        ("from_60_the_size_comes_from_the_engine_unless_it_was_picked", from_60_the_size_comes_from_the_engine_unless_it_was_picked),
        ("the_default_size_by_name_is_the_same_load", the_default_size_by_name_is_the_same_load),
        ("a_slow_load_is_not_a_failure_while_health_says_loading", a_slow_load_is_not_a_failure_while_health_says_loading),
        ("an_engine_that_never_answers_fails_after_the_load_timeout", an_engine_that_never_answers_fails_after_the_load_timeout),
        ("an_engine_that_stops_while_loading_says_why", an_engine_that_stops_while_loading_says_why),
        ("stop_pressed_while_loading_ends_the_load", stop_pressed_while_loading_ends_the_load),
        ("after_a_crash_it_starts_again_until_three_crashes_in_ten_minutes", after_a_crash_it_starts_again_until_three_crashes_in_ten_minutes),
        ("a_crash_while_a_reply_runs_is_left_to_that_reply", a_crash_while_a_reply_runs_is_left_to_that_reply),
        ("a_model_too_big_is_split_over_lent_cards", a_model_too_big_is_split_over_lent_cards),
        ("a_split_that_fails_loads_here_instead", a_split_that_fails_loads_here_instead),
        ("a_card_taken_back_means_a_load_without_it", a_card_taken_back_means_a_load_without_it),
        ("stop_pressed_while_cards_are_asked_for_ends_the_load", stop_pressed_while_cards_are_asked_for_ends_the_load),
    ];
    let picked: Vec<_> = tests.iter().filter(|(n, _)| filter.is_empty() || filter.iter().any(|f| n.contains(f.as_str()))).collect();
    // Each test runs on its own thread at once, as libtest would; each has its own home, port and engine.
    let runs: Vec<_> = picked.iter().map(|(n, f)| (*n, std::thread::spawn(*f))).collect();
    let mut failed = 0;
    for (n, r) in runs {
        let ok = r.join().is_ok();
        println!("test {n} ... {}", if ok { "ok" } else { "FAILED" });
        failed += usize::from(!ok);
    }
    println!("\ntest result: {}. {} passed; {failed} failed", if failed == 0 { "ok" } else { "FAILED" }, picked.len() - failed);
    std::process::exit(i32::from(failed > 0));
}

/// A free port below the range a computer hands out for outgoing connections (49152 and up on Windows and Mac,
/// 32768 and up on Linux). A port taken from that range can be handed again to one of the many /health checks as its
/// own end, and Windows then refuses the fake engine that port until the check's connection has fully closed.
/// Each test gets 32 ports of its own: a trial run starts 4 above its engine's port, and a busy port means a spare up to
/// 25 above. One apart, a trial run answered for the engine of the test that waits for one that never answers.
fn free_port() -> u16 {
    use std::sync::atomic::{AtomicU16, Ordering};
    static NEXT: AtomicU16 = AtomicU16::new(0);
    const EACH: u16 = 32;
    let start = 20000 + (std::process::id() % 240) as u16 * EACH;
    loop {
        let p = start + NEXT.fetch_add(EACH, Ordering::Relaxed) % 4096;
        if std::net::TcpListener::bind(("127.0.0.1", p)).is_ok() {
            return p;
        }
    }
}

struct Home {
    _t: Temp,
    root: PathBuf,
    cfg: Value,
    record: PathBuf,
}

fn home(tag: &str, load_timeout: u64) -> Home {
    let root = std::env::temp_dir().join(format!("ls-engine-life-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let exe = root.join("home/brain-engine").join(format!("llama-server{}", std::env::consts::EXE_SUFFIX));
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    // A link, not a copy: a copy is open for writing for a moment, and a test on another thread starting its engine
    // then inherits that open file, so the kernel refuses to run it ("Text file busy").
    #[cfg(unix)]
    std::os::unix::fs::symlink(fake(), &exe).unwrap();
    #[cfg(not(unix))]
    std::fs::copy(fake(), &exe).unwrap();
    let gguf = root.join("models/Tiny-Q4_K_M.gguf");
    write_fixture(&gguf, &[("general.architecture".into(), json!("qwen3")), ("tokenizer.chat_template".into(), json!("x"))], &[], 1 << 20).unwrap();
    let cfg = json!({
        "agentDir": root.join("home"), "dataDir": root.join("home/inn/bob"), "innDir": root.join("home/inn"), "gpuVramGB": 16,
        "llamacpp": { "exe": exe, "port": free_port(), "loadTimeoutSeconds": load_timeout, "models": { "tiny": gguf } }
    });
    Home { record: root.join("starts.txt"), _t: Temp(root.clone()), root, cfg }
}

fn engine(h: &Home, more: &[(&str, &str)]) -> Engine {
    let facts = Facts { free_ram: 8e9, container_free: f64::INFINITY, total_ram: 16e9, cpus: 8, cpu_model: "Test CPU".into(), arm: false, platform: lightsmith_brain::engine::platform(), caps: Caps::default(), help: None, version: None, container_limit: None, on_battery: false, template_dir: h.root.join("templates") };
    let mut env: Env = more.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    env.insert("FAKE_RECORD".into(), h.record.to_string_lossy().into());
    env.insert("FAKE_LLAMA_SERVER".into(), "1".into());
    let mut s = Setup::new(facts, env);
    s.poll = Duration::from_millis(25);
    s.restart_delay = Duration::from_millis(100);
    s.connect = Duration::from_millis(500);
    Engine::new(s)
}

fn starts(h: &Home) -> usize {
    std::fs::read_to_string(&h.record).map(|t| t.lines().count()).unwrap_or(0)
}

fn wait_until(what: &str, f: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(20);
    while !f() {
        assert!(Instant::now() < until, "timed out waiting: {what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}


fn starts_waits_through_loading_and_stops_cleanly() {
    let h = home("start", 300);
    let e = engine(&h, &[("FAKE_LOAD_MS", "600")]);
    let o = Opts { ctx: Some(8192), cpu: false, embed: false };
    let secs = e.start(&h.cfg, "tiny", &o).unwrap();
    assert!(secs >= 0.5, "it waited for the brain to load ({secs} s)");
    let r = e.report();
    assert_eq!((r.state.as_str(), r.model.as_deref()), ("ready", Some("tiny")));
    // A pipe can hand the lines over a moment after the engine wrote them (seen on Windows), so allow a short wait.
    let until = Instant::now() + Duration::from_secs(2);
    while e.report().progress.is_none() && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(e.report().progress.is_some(), "load progress is read from the engine's own lines; state {:?}; the engine said: {:?}", e.report().state, e.last_words());
    assert!(r.args.windows(2).any(|w| w[0] == "-c" && w[1] == "8192"));
    assert_eq!(health(r.port, Duration::from_millis(500)), Some(200));
    assert!(e.is_loaded("tiny", &o) && !e.sizes_itself());
    assert!(!e.is_loaded("tiny", &Opts { ctx: Some(4096), cpu: false, embed: false }), "another chat memory size is another load");
    let l = e.loaded();
    assert_eq!((l.len(), l[0].name.as_str(), l[0].ctx, l[0].uses_card), (1, "tiny", 8192, true));
    let data = h.root.join("home/inn/bob");
    let line = std::fs::read_to_string(data.join("llama-server-args.txt")).unwrap();
    assert!(line.contains("--port") && line.contains("Tiny-Q4_K_M.gguf"), "the exact command is kept: {line}");
    assert_eq!(std::fs::read_to_string(data.join("llama-server.pid")).unwrap(), r.pid.unwrap().to_string());
    assert!(e.estimate_load(&h.cfg, "tiny") <= 2, "the load time is remembered");
    e.stop();
    assert_eq!(e.report().state, "stopped");
    assert!(e.loaded().is_empty());
    wait_until("the engine let go of its port", || health(r.port, Duration::from_millis(200)).is_none());
}


/// All three engines stop on closing (the meaning search's was once left running), and well inside the 5 seconds an
/// engine may take when asked politely: Windows can't ask, so it must not wait.
fn closing_the_app_stops_every_engine_quickly() {
    let homes = [home("close-main", 300), home("close-beside", 300), home("close-embed", 300)];
    let machine = lightsmith_brain::config::Machine::test();
    let mut b = lightsmith_brain::Brain::with_machine(lightsmith_brain::Home::new(homes[0].root.join("config.json"), Some(homes[0].root.join("home")), &homes[0].cfg), machine);
    b.engine.main = engine(&homes[0], &[]);
    b.engine.beside = engine(&homes[1], &[]);
    b.engine.embed = engine(&homes[2], &[]);
    let o = Opts { ctx: Some(8192), cpu: false, embed: false };
    let ports: Vec<u16> = [&b.engine.main, &b.engine.beside, &b.engine.embed].iter().zip(&homes).map(|(e, h)| {
        e.start(&h.cfg, "tiny", &o).unwrap();
        e.report().port
    }).collect();
    let began = Instant::now();
    b.close();
    assert!(began.elapsed() < Duration::from_secs(4), "closing took {:?}", began.elapsed());
    for p in ports {
        wait_until("every engine let go of its port", || health(p, Duration::from_millis(200)).is_none());
    }
}

fn an_engine_that_picks_its_own_context_is_believed() {
    let h = home("guppi", 300);
    let e = engine(&h, &[("FAKE_LOAD_MS", "50"), ("FAKE_GUPPI", "1")]);
    let size = |c| Opts { ctx: Some(c), cpu: false, embed: false };
    e.start(&h.cfg, "tiny", &size(8192)).unwrap();
    assert!(e.sizes_itself());
    assert_eq!(e.current(), Some(("tiny".into(), Some(65536))));
    assert_eq!((e.loaded()[0].ctx, e.report().ctx), (65536, Some(65536)));
    assert!(e.is_loaded("tiny", &size(262144)), "asking for another size is no reason to load again");
    e.stop();
    assert!(!e.sizes_itself());
}


fn a_test_run_loads_as_the_chat_does_and_keeps_to_its_folder() {
    let h = home("trial", 300);
    let chat = engine(&h, &[("FAKE_LOAD_MS", "50"), ("FAKE_GUPPI", "1")]);
    chat.start(&h.cfg, "tiny", &Opts { ctx: Some(65536), cpu: false, embed: false }).unwrap();
    let data = h.root.join("home/inn/bob");
    let before = std::fs::read_to_string(data.join("llama-server-args.txt")).unwrap();
    let mut list: Vec<_> = std::fs::read_dir(&data).unwrap().flatten().map(|f| f.file_name()).collect();
    list.sort();

    // The engine picks 65536 itself, so of 8 questions at once 4 have room.
    let e = Engine::trial(chat.setup(), h.root.join("own"));
    assert_eq!(lightsmith_brain::improve_run::load(&e, &h.cfg, "tiny", 8).unwrap(), (4, 16384));
    let plain = |a: Vec<String>| {
        let mut l: Vec<String> = vec![];
        let mut a = a.into_iter();
        while let Some(x) = a.next() {
            if ["-np", "--port"].contains(&x.as_str()) {
                a.next();
            } else {
                l.push(x);
            }
        }
        l
    };
    let args = e.report().args;
    assert!(args.windows(2).any(|w| w[0] == "-np" && w[1] == "4") && args.contains(&"-ctk".to_string()), "{args:?}");
    assert_eq!(plain(args), plain(chat.report().args), "the same settings but for how many at once");
    assert!(e.report().port != chat.report().port && chat.is_loaded("tiny", &Opts::default()), "the chat's engine is left alone");
    e.stop();
    assert!(h.root.join("own/llama-server-trial-args.txt").exists());
    let mut now: Vec<_> = std::fs::read_dir(&data).unwrap().flatten().map(|f| f.file_name()).collect();
    now.sort();
    assert_eq!((now, std::fs::read_to_string(data.join("llama-server-args.txt")).unwrap()), (list, before));

    // Out of memory at every size: it ends, and says why.
    let bad = engine(&h, &[("FAKE_FAIL", "1")]);
    let e = Engine::trial(bad.setup(), h.root.join("own"));
    assert!(lightsmith_brain::improve_run::load(&e, &h.cfg, "tiny", 4).unwrap_err().starts_with("The model didn't load"));
}

fn from_60_the_size_comes_from_the_engine_unless_it_was_picked() {
    let mut h = home("plans", 300);
    std::fs::write(h.root.join("home/brain-engine/bob-brainengine.json"), r#"{"version":"lamplight-60b12359","base":"b12359"}"#).unwrap();
    let e = engine(&h, &[("FAKE_LOAD_MS", "50"), ("FAKE_PROPS", "plans")]);
    let size = |c| Opts { ctx: Some(c), cpu: false, embed: false };
    // An automatic size is not sent, and the size shown is the server's.
    e.start(&h.cfg, "tiny", &size(32768)).unwrap();
    assert!(!e.report().args.contains(&"-c".to_string()), "{:?}", e.report().args);
    assert_eq!((e.report().ctx, e.loaded()[0].ctx), (Some(40960), 40960));
    assert!(e.is_loaded("tiny", &size(32768)) && !e.sized_otherwise(&h.cfg, "tiny", Some(32768)));
    // A size picked later is another load, and so is going back to Automatic.
    let auto = h.cfg.clone();
    h.cfg["sessionCtx"] = json!({ "normal": 131072 });
    assert!(e.sized_otherwise(&h.cfg, "tiny", Some(131072)));
    e.start(&h.cfg, "tiny", &size(131072)).unwrap();
    assert!(e.report().args.windows(2).any(|w| w[0] == "-c" && w[1] == "131072"));
    assert!(!e.sized_otherwise(&h.cfg, "tiny", Some(131072)));
    assert!(e.sized_otherwise(&auto, "tiny", Some(32768)));
    // A size typed as a flag by hand is the engine's to keep: no reason to load again and again.
    let mut typed = auto.clone();
    typed["llamacpp"]["args"] = json!(["-c", "16384"]);
    e.start(&typed, "tiny", &size(32768)).unwrap();
    assert_eq!(e.report().ctx, Some(16384));
    assert!(!e.sized_otherwise(&typed, "tiny", Some(32768)));
    e.stop();
    // An engine with that number that doesn't plan its settings is loaded again with the launcher's, once.
    let before = starts(&h);
    let e = engine(&h, &[("FAKE_LOAD_MS", "50"), ("FAKE_PROPS", "old")]);
    e.start(&auto, "tiny", &size(32768)).unwrap();
    assert!(e.report().args.windows(2).any(|w| w[0] == "-c" && w[1] == "32768") && e.report().args.contains(&"--fit".to_string()), "{:?}", e.report().args);
    e.start(&auto, "tiny", &size(32768)).unwrap();
    assert_eq!(starts(&h) - before, 3);
    e.stop();
    // On built-in graphics the launcher plans, and its size is kept too: another one is another load.
    let mut shared = auto.clone();
    shared["sharedGraphics"] = json!(true);
    let e = engine(&h, &[("FAKE_LOAD_MS", "50"), ("FAKE_GUPPI", "1")]);
    e.start(&shared, "tiny", &size(8192)).unwrap();
    assert!(e.report().args.windows(2).any(|w| w[0] == "-c" && w[1] == "8192"));
    assert!(!e.sized_otherwise(&shared, "tiny", Some(8192)) && e.sized_otherwise(&shared, "tiny", Some(16384)));
    e.stop();
    e.stop();
}


fn the_default_size_by_name_is_the_same_load() {
    let h = home("default", 300);
    let e = engine(&h, &[("FAKE_LOAD_MS", "50")]);
    e.start(&h.cfg, "tiny", &Opts::default()).unwrap();
    let args = e.report().args;
    let c: u64 = args[args.iter().position(|a| a == "-c").unwrap() + 1].parse().unwrap();
    let size = |c| Opts { ctx: Some(c), cpu: false, embed: false };
    assert!(e.is_loaded("tiny", &size(c)), "loaded with no size named, it runs at {c}");
    assert!(!e.is_loaded("tiny", &size(c * 2)));
    e.stop();
}


fn a_slow_load_is_not_a_failure_while_health_says_loading() {
    let h = home("slow", 1);
    let e = engine(&h, &[("FAKE_LOAD_MS", "2500")]);
    let secs = e.start(&h.cfg, "tiny", &Opts::default()).unwrap();
    assert!(secs >= 2.4, "a 2.5 s load with a 1 s load timeout still loads ({secs} s)");
    e.stop();
}


fn an_engine_that_never_answers_fails_after_the_load_timeout() {
    let h = home("silent", 1);
    let e = engine(&h, &[("FAKE_SILENT_MS", "60000")]);
    let t = Instant::now();
    let err = e.start(&h.cfg, "tiny", &Opts::default()).unwrap_err();
    assert!(err.contains("took too long to load"), "{err}");
    assert!(t.elapsed() < Duration::from_secs(10));
    assert_eq!(e.report().state, "stopped");
    assert!(h.root.join("home/inn/bob/llama-server-load-failed.txt").is_file());
}


fn an_engine_that_stops_while_loading_says_why() {
    let h = home("fail", 300);
    let e = engine(&h, &[("FAKE_FAIL", "1")]);
    let err = e.start(&h.cfg, "tiny", &Opts::default()).unwrap_err();
    assert!(err.contains("llama-server stopped while loading tiny (code 1)"), "{err}");
    assert!(err.contains("invalid argument"), "its last words are kept: {err}");
    let saved = std::fs::read_to_string(h.root.join("home/inn/bob/llama-server-load-failed.txt")).unwrap();
    assert!(saved.contains("invalid argument") && saved.contains("--port"));
}


fn stop_pressed_while_loading_ends_the_load() {
    let h = home("stopload", 300);
    let e = engine(&h, &[("FAKE_LOAD_MS", "5000")]);
    let e2 = e.clone();
    let cfg = h.cfg.clone();
    let t = std::thread::spawn(move || e2.start(&cfg, "tiny", &Opts::default()));
    wait_until("the load started", || e.report().state == "loading");
    assert!(e.stop_load());
    assert_eq!(t.join().unwrap().unwrap_err(), "Stopped.");
    assert_eq!(e.report().state, "stopped");
}


fn after_a_crash_it_starts_again_until_three_crashes_in_ten_minutes() {
    let h = home("crash", 300);
    let e = engine(&h, &[("FAKE_LOAD_MS", "100"), ("FAKE_CRASH_MS", "150")]);
    e.start(&h.cfg, "tiny", &Opts::default()).unwrap();
    wait_until("three starts", || starts(&h) >= 3);
    wait_until("the third crash is counted", || e.report().crashes >= 3);
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(starts(&h), 3, "no fourth start after three crashes in ten minutes");
    let notes = e.take_notes();
    assert!(notes.iter().any(|n| n.starts_with("My engine crashed 3 times in 10 minutes running the tiny brain")), "{notes:?}");
    assert_eq!(e.report().state, "stopped");
}


fn a_crash_while_a_reply_runs_is_left_to_that_reply() {
    let h = home("busy", 300);
    let e = engine(&h, &[("FAKE_LOAD_MS", "100"), ("FAKE_CRASH_MS", "100")]);
    e.start(&h.cfg, "tiny", &Opts::default()).unwrap();
    e.busy(true);
    wait_until("the crash is counted", || e.report().crashes >= 1);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(starts(&h), 1);
}

/// Other devices' cards, made up: what `open` gives each time it is asked, in turn.
struct Cards {
    lend: Mutex<Vec<Vec<String>>>,
    slow: Duration,
    seen: Mutex<Vec<String>>,
    dir: PathBuf,
}
impl lightsmith_brain::engine::server::Spread for Cards {
    fn wants(&self, _: f64) -> bool {
        true
    }
    fn open(&self, _: &Path) -> Vec<String> {
        std::thread::sleep(self.slow);
        self.seen.lock().unwrap().push("open".into());
        let mut l = self.lend.lock().unwrap();
        if l.is_empty() { vec![] } else { l.remove(0) }
    }
    fn margins(&self) -> Vec<u64> {
        vec![3000, 0]
    }
    fn live(&self) -> bool {
        false
    }
    fn env(&self) -> Env {
        [("GGML_RPC_STATS".to_string(), "10".to_string())].into()
    }
    fn link_log(&self) -> lightsmith_brain::mesh_log::LinkLog {
        lightsmith_brain::mesh_log::LinkLog::new(&json!({ "timeZone": "UTC" }), &self.dir, "borrowed card", Box::new(|_| {}))
    }
    fn failed(&self, route: bool) {
        self.seen.lock().unwrap().push(format!("failed {route}"));
    }
    fn close(&self) {}
    fn log(&self, _: &str) {}
}

fn cards(h: &Home, e: &Engine, lend: &[&[&str]], slow: u64) -> Arc<Cards> {
    let c = Arc::new(Cards { lend: Mutex::new(lend.iter().map(|l| l.iter().map(|a| a.to_string()).collect()).collect()), slow: Duration::from_millis(slow), seen: Mutex::default(), dir: h.root.clone() });
    e.set_spread(c.clone());
    c
}

fn after<'a>(args: &'a [String], f: &str) -> Option<&'a str> {
    args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).map(String::as_str)
}

fn a_model_too_big_is_split_over_lent_cards() {
    let mut h = home("split", 300);
    h.cfg["llamacpp"]["fit"] = json!(true);
    let e = engine(&h, &[]);
    cards(&h, &e, &[&["192.168.1.9:50052", "100.64.0.3:50052"]], 0);
    e.start(&h.cfg, "tiny", &Opts::default()).unwrap();
    let r = e.report();
    assert_eq!(after(&r.args, "--rpc"), Some("192.168.1.9:50052,100.64.0.3:50052"));
    assert_eq!((after(&r.args, "--fit-target"), after(&r.args, "-ub")), (Some("3000,2048,2048"), Some("512")), "{:?}", r.args);
    assert!(e.spread_now());
    wait_until("the link log has the engine's words", || std::fs::read_to_string(h.root.join("bob-net-link.log")).is_ok_and(|t| t.contains("borrowed card [link] connected over TCP")));
    e.stop();
    assert!(!e.spread_now());
    // On the processor alone nobody is asked.
    let c = cards(&h, &e, &[&["192.168.1.9:50052"]], 0);
    e.start(&h.cfg, "tiny", &Opts { cpu: true, ..Opts::default() }).unwrap();
    assert!(c.seen.lock().unwrap().is_empty() && after(&e.report().args, "--rpc").is_none());
    e.stop();
}

fn a_split_that_fails_loads_here_instead() {
    let h = home("splitfail", 300);
    let e = engine(&h, &[("FAKE_NO_RPC", "1")]);
    let c = cards(&h, &e, &[&["192.168.1.9:50052"], &["192.168.1.9:50052"]], 0);
    e.start(&h.cfg, "tiny", &Opts::default()).unwrap();
    assert_eq!(*c.seen.lock().unwrap(), ["open", "failed true"], "asked once, then loaded here");
    assert!(after(&e.report().args, "--rpc").is_none() && !e.spread_now());
    e.stop();
}

fn a_card_taken_back_means_a_load_without_it() {
    let h = home("back", 300);
    let e = engine(&h, &[]);
    cards(&h, &e, &[&["192.168.1.9:50052", "192.168.1.8:50052"], &["192.168.1.8:50052"]], 0);
    e.start(&h.cfg, "tiny", &Opts::default()).unwrap();
    e.card_taken_back();
    assert_eq!(after(&e.report().args, "--rpc"), Some("192.168.1.8:50052"));
    assert_eq!((e.report().state.as_str(), starts(&h)), ("ready", 2));
    e.stop();
    e.card_taken_back();
    assert_eq!(starts(&h), 2, "nothing is loaded, so nothing loads again");
}

fn stop_pressed_while_cards_are_asked_for_ends_the_load() {
    let h = home("splitstop", 300);
    let e = engine(&h, &[]);
    cards(&h, &e, &[&["192.168.1.9:50052"]], 5000);
    let (e2, cfg) = (e.clone(), h.cfg.clone());
    let began = Instant::now();
    let t = std::thread::spawn(move || e2.start(&cfg, "tiny", &Opts::default()));
    wait_until("the devices are being asked", || e.report().state == "loading");
    assert!(e.stop_load());
    assert_eq!(t.join().unwrap().unwrap_err(), "Stopped.");
    assert!(began.elapsed() < Duration::from_secs(4) && starts(&h) == 0);
    assert_eq!(e.report().state, "stopped");
}
