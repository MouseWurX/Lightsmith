// prompt-bench: how long the engine spends reading prompts in a real chat, with the steady prompt off and on.
//
//   prompt-bench --exe <llama-server> --gguf <brain.gguf> --out <result.json> [--ctx 32768] [--runs 1]
//
// For each setting (steadyPrompt false, then true) it makes a fresh home in the temp folder with a few garden files,
// starts Lamplight through Lightsmith's own engine launcher (engine::Engines, the same command line the app builds,
// so the steady run gets Lightsmith's Qwen 4 template), and plays three chat turns through the real chat loop
// (agent::live::Desk): a Medium turn that reads the files, a Low follow-up, and a Medium turn that writes a list.
// The model answers for real and calls the tools it wants. A small relay between the loop and the engine records
// each request's timings as the engine reports them (prompt_n read, cache_n reused, prompt_ms, predicted_n,
// predicted_ms) and the time to the first word. The engine is stopped after each setting, so both start cold.
//
// The result file holds every request's numbers and, per setting, the totals: tokens read, tokens reused, seconds
// spent reading, seconds spent writing, wall time. Nothing leaves the computer; the temp home is removed at the end.
// Docs: docs/handoffs/prompt-speed.md.

use lightsmith_brain::agent::live::Desk;
use lightsmith_brain::{config, engine, Brain, Home, Machine};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TURNS: &[(&str, &str)] = &[
    ("Read every file in my garden folder and sum up what the notes plan for each bed.", "medium"),
    ("Which bed gets the most sun?", "low"),
    ("Make me a watering list for each bed from the notes, and save it as watering.md in the garden folder.", "medium"),
];

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(exe), Some(gguf), Some(out)) = (arg(&args, "--exe"), arg(&args, "--gguf"), arg(&args, "--out")) else {
        eprintln!("prompt-bench --exe <llama-server> --gguf <brain.gguf> --out <result.json> [--ctx 32768] [--runs 1]");
        std::process::exit(2);
    };
    let ctx: u64 = arg(&args, "--ctx").and_then(|c| c.parse().ok()).unwrap_or(32768);
    let runs: usize = arg(&args, "--runs").and_then(|c| c.parse().ok()).unwrap_or(1);
    let mut results = Vec::new();
    for run in 0..runs {
        for steady in [false, true] {
            eprintln!("run {} of {runs}, steady prompt {}", run + 1, if steady { "on" } else { "off" });
            match one(&exe, &gguf, ctx, steady) {
                Ok(r) => results.push(r),
                Err(e) => {
                    eprintln!("failed: {e}");
                    results.push(json!({ "steady": steady, "error": e }));
                }
            }
            // Written after each setting, so a stop part-way keeps what finished.
            let _ = std::fs::write(&out, serde_json::to_string_pretty(&json!({ "gguf": gguf, "ctx": ctx, "runs": results })).unwrap());
        }
    }
    eprintln!("written {out}");
}

/// The numbers the engine gave for one request.
#[derive(Default, Clone)]
struct Seen {
    timings: Option<Value>,
    first_word_ms: Option<u128>,
    wall_ms: u128,
    reasoning_effort: Value,
}

fn one(exe: &str, gguf: &str, ctx: u64, steady: bool) -> Result<Value, String> {
    let root = std::env::temp_dir().join(format!("ls-prompt-bench-{}-{steady}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let garden = root.join("home/inn/garden");
    std::fs::create_dir_all(&garden).map_err(|e| e.to_string())?;
    for (name, text) in garden_files() {
        std::fs::write(garden.join(name), text).map_err(|e| e.to_string())?;
    }
    let model = "bench-brain";
    let cfg = json!({
        "userName": "Sam",
        "models": { "bob": model },
        "oneBrain": true,
        "steadyPrompt": steady,
        "llamacpp": { "exe": exe, "models": { model: { "gguf": gguf } } },
    });
    let config_file = root.join("config.json");
    std::fs::write(&config_file, serde_json::to_string_pretty(&cfg).unwrap()).map_err(|e| e.to_string())?;
    let home_dir = root.join("home");
    let home = Home::new(config_file, Some(home_dir.clone()), &cfg);
    let machine = Machine { home_dir: home_dir.clone(), ..Machine::this_computer() };
    let loaded = config::load(&home, &machine);
    let engines = engine::Engines::default();
    let started = Instant::now();
    engines.start(&loaded, model, &engine::Opts { ctx: Some(ctx), cpu: false, embed: false })?;
    let load_s = started.elapsed().as_secs_f64();
    let report = engines.main.report();
    let result = (|| {
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
        let relay = relay(report.port, seen.clone())?;
        let mut brain = Brain::with_machine(home.clone(), machine.clone());
        brain.agent_engine = Some(relay);
        let desk = Desk::for_brain(&brain);
        let rx = desk.subscribe();
        let mut turns = Vec::new();
        for (text, effort) in TURNS {
            let t0 = Instant::now();
            let r = desk.chat(&json!({ "sessionId": "main", "text": text, "effort": effort }));
            let id = r.body["turnId"].as_str().ok_or(format!("the turn didn't start: {}", r.body))?.to_string();
            let mut answer = String::new();
            let mut error = Value::Null;
            let until = Instant::now() + Duration::from_secs(1800);
            loop {
                if Instant::now() > until {
                    return Err("a turn took more than 30 minutes".into());
                }
                let Ok(ev) = rx.recv_timeout(Duration::from_millis(200)) else { continue };
                if ev["turnId"] != json!(id) {
                    continue;
                }
                match ev["type"].as_str() {
                    Some("final") => answer = ev["text"].as_str().unwrap_or("").to_string(),
                    Some("error") => error = ev["text"].clone(),
                    Some("done") => break,
                    _ => {}
                }
            }
            while desk.busy() {
                std::thread::sleep(Duration::from_millis(20));
            }
            turns.push(json!({ "text": text, "effort": effort, "seconds": t0.elapsed().as_secs_f64(), "answer": answer, "error": error }));
        }
        let seen = seen.lock().unwrap().clone();
        let n = |s: &Seen, k: &str| s.timings.as_ref().and_then(|t| t.get(k)).and_then(Value::as_f64).unwrap_or(0.0);
        let requests: Vec<Value> = seen
            .iter()
            .map(|s| json!({ "timings": s.timings, "first_word_ms": s.first_word_ms, "wall_ms": s.wall_ms, "reasoning_effort": s.reasoning_effort }))
            .collect();
        let sum = |k: &str| seen.iter().map(|s| n(s, k)).sum::<f64>();
        Ok(json!({
            "steady": steady,
            "load_seconds": load_s,
            "engine_args": report.args,
            "turns": turns,
            "requests": requests,
            "totals": {
                "requests": seen.len(),
                "prompt_tokens_read": sum("prompt_n"),
                "prompt_tokens_reused": sum("cache_n"),
                "prompt_seconds": sum("prompt_ms") / 1000.0,
                "written_tokens": sum("predicted_n"),
                "writing_seconds": sum("predicted_ms") / 1000.0,
                "first_word_seconds": seen.iter().filter_map(|s| s.first_word_ms).sum::<u128>() as f64 / 1000.0,
                "wall_seconds": seen.iter().map(|s| s.wall_ms).sum::<u128>() as f64 / 1000.0,
            },
        }))
    })();
    engines.main.stop();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// A relay on a free port: each request goes to the engine as it is, its answer comes back as it is, and each chat
/// request's timings (the stream's last chunk) and time to the first word are noted.
fn relay(engine: u16, seen: Arc<Mutex<Vec<Seen>>>) -> Result<u16, String> {
    let l = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = l.local_addr().map_err(|e| e.to_string())?.port();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let seen = seen.clone();
            std::thread::spawn(move || {
                let _ = pass(s, engine, &seen);
            });
        }
    });
    Ok(port)
}

fn pass(mut client: TcpStream, engine: u16, seen: &Mutex<Vec<Seen>>) -> std::io::Result<()> {
    let mut raw = Vec::new();
    let mut buf = [0u8; 65536];
    let (head_end, len) = loop {
        let n = client.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&raw[..at]).to_ascii_lowercase();
            let len = head.lines().find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
            break (at + 4, len);
        }
    };
    while raw.len() < head_end + len {
        let n = client.read(&mut buf)?;
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
    }
    let chat = raw.starts_with(b"POST /v1/chat/completions");
    let body: Value = if chat { serde_json::from_slice(&raw[head_end..]).unwrap_or(Value::Null) } else { Value::Null };
    let t0 = Instant::now();
    let mut up = TcpStream::connect(("127.0.0.1", engine))?;
    up.write_all(&raw)?;
    let mut note = Seen { reasoning_effort: body.pointer("/chat_template_kwargs/reasoning_effort").cloned().unwrap_or(Value::Null), ..Default::default() };
    let mut text = String::new();
    loop {
        let n = up.read(&mut buf)?;
        if n == 0 {
            break;
        }
        client.write_all(&buf[..n])?;
        if chat {
            text.push_str(&String::from_utf8_lossy(&buf[..n]));
            if note.first_word_ms.is_none() && (text.contains("\"content\":\"") || text.contains("\"reasoning_content\":\"") || text.contains("\"tool_calls\"")) {
                note.first_word_ms = Some(t0.elapsed().as_millis());
            }
        }
    }
    if chat && body["stream"] != false {
        note.wall_ms = t0.elapsed().as_millis();
        for line in text.lines() {
            if let Some(d) = line.trim().strip_prefix("data:") {
                if let Ok(v) = serde_json::from_str::<Value>(d.trim()) {
                    if let Some(t) = v.get("timings") {
                        note.timings = Some(t.clone());
                    }
                }
            }
        }
        seen.lock().unwrap().push(note);
    }
    Ok(())
}

/// The bench's garden: a few short files and one long notes file, so the chat grows to several thousand tokens.
fn garden_files() -> Vec<(&'static str, String)> {
    let beds = ["north", "south", "east", "west", "herb", "berry"];
    let mut notes = String::from("# Garden notes\n\n");
    for (i, b) in beds.iter().enumerate() {
        notes.push_str(&format!("## The {b} bed\n\n"));
        for week in 1..=12 {
            notes.push_str(&format!(
                "Week {week}: the {b} bed had {} hours of sun on average. Watered {} times, {} litres each. Plants: {}. Notes: {}.\n",
                3 + (i * 2 + week) % 7,
                2 + (week + i) % 3,
                4 + (week * 3 + i) % 6,
                ["tomato and basil", "beans and peas", "carrots and onions", "lettuce and spinach", "thyme, sage and mint", "strawberries"][i],
                ["leaves look healthy", "some yellowing at the base", "soil dry by noon", "slugs found, set beer traps", "mulched with straw", "first flowers"][(week + i) % 6]
            ));
        }
        notes.push('\n');
    }
    vec![
        ("notes.md", notes),
        ("plan.md", "# Plan\nWater every morning before 9. Rotate the beans to the east bed next year. Try a drip line on the south bed.\n".into()),
        ("seeds.txt", "tomato\nbean\npea\ncarrot\nonion\nlettuce\nspinach\nbasil\nthyme\nsage\nmint\nstrawberry\n".into()),
        ("tools.txt", "hose (20 m)\nwatering can (10 l)\nhand trowel\npruning shears\n".into()),
    ]
}
