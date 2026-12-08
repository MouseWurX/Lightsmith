// No data out: every program Lightsmith starts gets the off switches for usage data (src/no_data_out.rs).
//
// 1. `every_started_program_gets_the_switches` (always runs): a stand-in program started through the runner prints
//    its environment, and every switch must be there with its value, even when the caller asked for the opposite.
// 2. `real_tools_send_nothing` (network recording; needs the real tools, so it runs only when asked):
//      cargo test --release -p lightsmith-brain --test no_data_out -- --ignored --nocapture
//    A recorder on this computer stands in for the internet: each tool is pointed at it as its web proxy and every
//    connection it tries is written down, then refused, so nothing leaves the computer. Each tool runs twice: once
//    the way Lightsmith starts it (switches on) and once bare. The bare run shows the recorder catches the tool's
//    phone-home; the Lightsmith run must record nothing. A tool that isn't installed is skipped and said so.
//    Limit: a tool that ignores proxy settings would get past the recorder; Bob's "Where Bob connected" log
//    (Bob PR #394) watches the whole computer instead.

use lightsmith_brain::no_data_out::SWITCHES;
use lightsmith_brain::runner;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A program that prints its environment, one KEY=value a line.
fn env_printer() -> (String, Vec<String>) {
    if cfg!(windows) {
        ("cmd".into(), vec!["/c".into(), "set".into()])
    } else {
        ("/usr/bin/env".into(), vec![])
    }
}

#[test]
fn every_started_program_gets_the_switches() {
    let (exe, args) = env_printer();
    let mut env = BTreeMap::new();
    if cfg!(windows) {
        // cmd needs to know where Windows is; the value is a stand-in, not read from this computer.
        env.insert("SystemRoot".to_string(), r"C:\Windows".to_string());
    }
    env.insert("HF_HUB_DISABLE_TELEMETRY".to_string(), "0".to_string());
    env.insert("GRADIO_ANALYTICS_ENABLED".to_string(), "True".to_string());
    let ran = runner::start(&exe, &args, &env, b"", Duration::from_secs(20)).expect("the environment printer starts");
    let out = String::from_utf8_lossy(&ran.stdout).to_lowercase();
    let lines: Vec<&str> = out.lines().map(str::trim).collect();
    for s in SWITCHES {
        // Windows prints keys in their own case; the comparison ignores it.
        let want = format!("{}={}", s.key, s.value).to_lowercase();
        assert!(lines.contains(&want.as_str()), "{} is missing from what the program got:\n{out}", s.key);
    }
}

// ---------------------------------------------------------------- network recording

/// A stand-in internet: a web proxy on this computer that writes down where each connection wanted to go and refuses it.
struct Recorder {
    port: u16,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Recorder {
    fn start() -> Recorder {
        let l = TcpListener::bind("127.0.0.1:0").expect("a free port");
        let port = l.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s = seen.clone();
        std::thread::spawn(move || {
            for c in l.incoming().map_while(Result::ok) {
                let mut first = String::new();
                let _ = c.set_read_timeout(Some(Duration::from_secs(5)));
                let mut r = BufReader::new(c.try_clone().unwrap());
                let _ = r.read_line(&mut first);
                // "CONNECT host:443 HTTP/1.1" or "GET http://host/path HTTP/1.1": the second word is where it goes.
                let to = first.split_whitespace().nth(1).unwrap_or("").to_string();
                // A tool calling itself on this computer (Gradio checks its own page) is not data going out.
                let local = ["127.0.0.1", "localhost", "[::1]"].iter().any(|h| to.trim_start_matches("http://").starts_with(h));
                if !to.is_empty() && !local {
                    s.lock().unwrap().push(to);
                }
                let mut c = c;
                let _ = c.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        Recorder { port, seen }
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.seen.lock().unwrap())
    }
}

/// One tool and a command that makes it phone home without needing the internet for its own job.
struct Tool {
    name: &'static str,
    exe: &'static str,
    args: &'static [&'static str],
    /// Seconds the tool's phone-home may take after it ends (some send from a background thread).
    settle: u64,
}

const TOOLS: &[Tool] = &[
    // npm checks for a newer npm on start when its cache has no record of a check (a fresh cache each run).
    Tool { name: "npm", exe: if cfg!(windows) { "npm.cmd" } else { "npm" }, args: &["--version"], settle: 3 },
    // Hugging Face's own telemetry call, as transformers and diffusers make it.
    Tool {
        name: "Hugging Face (huggingface_hub)",
        exe: if cfg!(windows) { "python" } else { "python3" },
        args: &["-c", "import time\nfrom huggingface_hub.utils import send_telemetry\nsend_telemetry('lightsmith-check')\ntime.sleep(3)"],
        settle: 1,
    },
    // Gradio's start-up analytics.
    Tool {
        name: "Gradio",
        exe: if cfg!(windows) { "python" } else { "python3" },
        args: &["-c", "import time, gradio\ngradio.Interface(lambda x: x, 'text', 'text').launch(prevent_thread_lock=True, server_name='127.0.0.1')\ntime.sleep(5)"],
        settle: 1,
    },
];

/// The environment a tool gets in this test: this computer's own (it is a real-tool test), with the recorder as its
/// web proxy and a fresh npm cache.
fn tool_env(port: u16, scratch: &std::path::Path) -> BTreeMap<String, String> {
    let mut env: BTreeMap<String, String> = std::env::vars().filter(|(k, _)| !k.to_lowercase().contains("proxy")).collect();
    for s in SWITCHES {
        env.remove(s.key);
    }
    let proxy = format!("http://127.0.0.1:{port}");
    for k in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "http_proxy", "https_proxy", "all_proxy", "npm_config_proxy", "npm_config_https_proxy"] {
        env.insert(k.into(), proxy.clone());
    }
    env.insert("NO_PROXY".into(), String::new());
    env.insert("npm_config_cache".into(), scratch.join("npm-cache").to_string_lossy().into_owned());
    env.insert("HF_HOME".into(), scratch.join("hf").to_string_lossy().into_owned());
    env
}

#[test]
#[ignore = "network recording with the real tools: cargo test -p lightsmith-brain --test no_data_out -- --ignored --nocapture"]
fn real_tools_send_nothing() {
    let rec = Recorder::start();
    let mut leaks = Vec::new();
    let mut checked = 0;
    for t in TOOLS {
        let scratch = std::env::temp_dir().join(format!("lightsmith-no-data-out-{}-{}", std::process::id(), checked));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).unwrap();
        let env = tool_env(rec.port, &scratch);
        let args: Vec<String> = t.args.iter().map(|a| a.to_string()).collect();

        // Bare: the switches taken back out, so the tool behaves as it does on its own.
        let mut bare = std::process::Command::new(t.exe);
        bare.args(&args).env_clear().envs(&env);
        let bare_ran = bare.output();
        std::thread::sleep(Duration::from_secs(t.settle));
        let bare_seen = rec.take();
        match &bare_ran {
            Err(_) => {
                println!("{}: not installed here, skipped", t.name);
                let _ = std::fs::remove_dir_all(&scratch);
                continue;
            }
            Ok(o) if !o.status.success() && bare_seen.is_empty() => {
                println!("{}: couldn't run here ({}), skipped", t.name, String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or(""));
                let _ = std::fs::remove_dir_all(&scratch);
                continue;
            }
            _ => {}
        }

        // As Lightsmith starts it.
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).unwrap();
        let _ = runner::start(t.exe, &args, &env, b"", Duration::from_secs(120));
        std::thread::sleep(Duration::from_secs(t.settle));
        let ours = rec.take();
        println!("{}: on its own it tried {:?}; started by Lightsmith it tried {:?}", t.name, bare_seen, ours);
        if !ours.is_empty() {
            leaks.push(format!("{} tried {:?}", t.name, ours));
        }
        checked += 1;
        let _ = std::fs::remove_dir_all(&scratch);
    }
    assert!(leaks.is_empty(), "programs Lightsmith started still tried to send data: {leaks:?}");
}
