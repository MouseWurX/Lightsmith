// Prompt parity: every request Bob's Node brain sent to its model server during a turn, rebuilt by the Rust agent
// (lightsmith_brain::agent::flow) from the same chat, settings, Effort and scripted replies, byte for byte.
//
//   Golden: cargo test --release -p lightsmith-brain --test prompts
//   Live:   BOB_APP=<bob>/app cargo test --release -p lightsmith-brain --test prompts
//           (records every case again from Bob's real brain with tests/prompts/record.mjs into a temp folder, then
//           compares against that; Node 20 or newer)
//   Record: BOB_APP=<bob>/app LIGHTSMITH_RECORD=1 cargo test --release -p lightsmith-brain --test prompts
//           (writes tests/golden/prompts/*.json)
//
// The recordings ran on a fake computer (tests/prompts/fake-pc.mjs): a frozen clock, 32 GiB of memory with 20 free, a
// home in a temp folder written as <HOME>. The test passes the same to the builder; it never reads the real computer.

use lightsmith_brain::agent::flow::{self, Clock, Script};
use lightsmith_brain::agent::{Can, Env, Os};
use lightsmith_brain::Home;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

const HERE: &str = env!("CARGO_MANIFEST_DIR");

fn read(p: &Path) -> Value {
    let text = std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())).replace("\r\n", "\n");
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// "2026-03-14T09:26:00Z" in milliseconds since 1970.
fn parse_utc(s: &str) -> i64 {
    let n = |a: usize, b: usize| s[a..b].parse::<i64>().unwrap();
    let (y, m, d, h, mi, sec) = (n(0, 4), n(5, 7), n(8, 10), n(11, 13), n(14, 16), n(17, 19));
    let (y2, m2) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    ((days * 24 + h) * 60 + mi) * 60_000 + sec * 1000
}

/// The recordings to compare with: the golden files, or (with BOB_APP) a fresh recording from Bob's real brain.
fn recordings() -> PathBuf {
    let golden = Path::new(HERE).join("tests/golden/prompts");
    let record = std::env::var("LIGHTSMITH_RECORD").as_deref() == Ok("1");
    let Ok(app) = std::env::var("BOB_APP") else {
        assert!(!record, "LIGHTSMITH_RECORD=1 needs a Bob checkout (BOB_APP)");
        eprintln!("prompts: no BOB_APP; comparing with the recorded requests in tests/golden/prompts/");
        return golden;
    };
    let out = if record { golden } else { std::env::temp_dir().join(format!("ls-prompts-live-{}", std::process::id())) };
    let ok = Command::new("node").arg(Path::new(HERE).join("tests/prompts/record.mjs")).arg(&app).arg(&out).status().expect("node runs the recorder");
    assert!(ok.success(), "the recorder failed");
    out
}

/// A home like the recorder's: config.example.json with the case's settings, and the case's files.
fn home_for(case: &Value, root: &Path) -> (Value, Home) {
    let mut cfg = read(&Path::new(HERE).join("tests/homes/fresh/config.json"));
    if let (Some(c), Some(s)) = (cfg.as_object_mut(), case.get("settings").and_then(Value::as_object)) {
        for (k, v) in s {
            c.insert(k.clone(), v.clone());
        }
    }
    let home = root.join("home");
    std::fs::create_dir_all(home.join("inn/bob")).unwrap();
    for (rel, body) in case.get("files").and_then(Value::as_object).into_iter().flatten() {
        let f = home.join(rel);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        let text = match body {
            Value::String(s) => s.clone(),
            v => serde_json::to_string_pretty(v).unwrap(),
        };
        std::fs::write(f, text).unwrap();
    }
    let file = root.join("config.json");
    std::fs::write(&file, serde_json::to_string_pretty(&cfg).unwrap()).unwrap();
    let h = Home::new(file, Some(home), &cfg);
    (cfg, h)
}

/// Where two request bodies first differ, for the failure message.
fn first_difference(want: &Value, got: &Value) -> String {
    for key in ["model", "tools", "stream", "max_tokens", "temperature", "top_p", "top_k", "min_p", "presence_penalty", "repeat_penalty", "chat_template_kwargs"] {
        if want.get(key) != got.get(key) {
            return format!("{key}: want {}, got {}", want.get(key).map(|v| v.to_string()).unwrap_or("-".into()).chars().take(300).collect::<String>(), got.get(key).map(|v| v.to_string()).unwrap_or("-".into()).chars().take(300).collect::<String>());
        }
    }
    let (w, g) = (want["messages"].as_array().cloned().unwrap_or_default(), got["messages"].as_array().cloned().unwrap_or_default());
    for i in 0..w.len().max(g.len()) {
        if w.get(i) != g.get(i) {
            let (a, b) = (w.get(i).map(|v| v.to_string()).unwrap_or("-".into()), g.get(i).map(|v| v.to_string()).unwrap_or("-".into()));
            let at = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
            let from = at.saturating_sub(80);
            return format!("message {i}, at character {at}:\n  want …{}\n  got  …{}", a.chars().skip(from).take(240).collect::<String>(), b.chars().skip(from).take(240).collect::<String>());
        }
    }
    format!("key order or other keys: want {:?}, got {:?}", want.as_object().map(|o| o.keys().collect::<Vec<_>>()), got.as_object().map(|o| o.keys().collect::<Vec<_>>()))
}

/// One recorded case, turn by turn. Returns how many requests matched, or what went wrong.
fn replay_case(file: &Path, default_clock: &str) -> Result<usize, String> {
    let case = read(file);
    let name = case["case"].as_str().unwrap_or("?").to_string();
    let root = std::env::temp_dir().join(format!("ls-prompts-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (cfg, home) = home_for(&case, &root);
    let env = Env {
        cfg,
        home,
        os: Os::Linux,
        home_dir: "<HOME>/home".into(),
        ram_total: 32 << 30,
        ram_free: 20 << 30,
        can: Can::default(),
        max_ctx: None,
        meaning_groups: Vec::new(),
        recalled: String::new(),
    };
    let mut clock = Clock { start_ms: parse_utc(case.get("clock").and_then(Value::as_str).unwrap_or(default_clock)), step_ms: case.get("clockStepMs").and_then(Value::as_i64).unwrap_or(0), sent: 0, zone: "UTC".into() };
    let replies = case["replies"].as_array().cloned().unwrap_or_default();
    let chats = case["chats"].as_array().cloned().unwrap_or_default();
    let requests = case["requests"].as_array().cloned().unwrap_or_default();
    let mut script = Script { replies: &replies, next: 0, results: Vec::new() };
    let mut matched = 0;
    let result = (|| {
        for (i, turn) in case["turns"].as_array().cloned().unwrap_or_default().iter().enumerate() {
            let history = chats[i].as_array().cloned().unwrap_or_default();
            script.results = chats.get(i + 1).and_then(Value::as_array).cloned().unwrap_or_default();
            let (sent, _) = flow::replay(&env, history, turn["text"].as_str().unwrap_or(""), turn["effort"].as_str().unwrap_or("low"), &mut script, &mut clock).map_err(|e| format!("{name} turn {i}: {e}"))?;
            let want: Vec<&Value> = requests.iter().filter(|r| r["turn"].as_u64() == Some(i as u64)).map(|r| &r["body"]).collect();
            for (k, w) in want.iter().enumerate() {
                let Some(g) = sent.get(k) else { return Err(format!("{name} turn {i}: Node sent {} requests, Rust {}", want.len(), sent.len())) };
                if serde_json::to_string(w).unwrap() != serde_json::to_string(g).unwrap() {
                    return Err(format!("{name} turn {i}, request {k}: {}", first_difference(w, g)));
                }
                matched += 1;
            }
            if sent.len() != want.len() {
                return Err(format!("{name} turn {i}: Node sent {} requests, Rust {}", want.len(), sent.len()));
            }
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result.map(|_| matched)
}

#[test]
fn requests_match_node_byte_for_byte() {
    let dir = recordings();
    let cases = read(&Path::new(HERE).join("tests/prompts/cases.json"));
    let clock = cases["clock"].as_str().expect("cases.json has a clock").to_string();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    assert!(!files.is_empty(), "no recordings in {}", dir.display());
    let mut failed = Vec::new();
    let mut total = 0;
    for f in &files {
        match replay_case(f, &clock) {
            Ok(n) => total += n,
            Err(e) => failed.push(e),
        }
    }
    eprintln!("prompts: {total} requests in {} cases match Node byte for byte", files.len() - failed.len());
    if dir.starts_with(std::env::temp_dir()) {
        let _ = std::fs::remove_dir_all(&dir); // a live recording, not the golden files
    }
    assert!(failed.is_empty(), "{} of {} cases differ:\n{}", failed.len(), files.len(), failed.join("\n\n"));
}

#[test]
fn clock_reads_like_en_ca() {
    assert_eq!(flow::en_ca(parse_utc("2026-03-14T09:26:00Z")), "Saturday, March 14, 2026 at 9:26 a.m.");
    assert_eq!(flow::en_ca(parse_utc("2026-12-31T00:05:00Z")), "Thursday, December 31, 2026 at 12:05 a.m.");
    assert_eq!(flow::en_ca(parse_utc("2024-02-29T12:00:00Z")), "Thursday, February 29, 2024 at 12:00 p.m.");
}

/// A setting or message this slice can't build for is refused by name, never sent differently from Node.
#[test]
fn unported_settings_and_groups_are_refused() {
    let root = std::env::temp_dir().join(format!("ls-prompts-refuse-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let case: Value = serde_json::json!({ "settings": { "userName": "Sam", "models": { "bob": "qwen3.6:27b" } } });
    let (cfg, home) = home_for(&case, &root);
    let env = |cfg: Value| Env { cfg, home: home.clone(), os: Os::Linux, home_dir: "/home/sam".into(), ram_total: 32 << 30, ram_free: 20 << 30, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new() };
    let run = |e: &Env, text: &str| {
        let mut script = Script { replies: &[], next: 0, results: Vec::new() };
        let mut clock = Clock { start_ms: 0, step_ms: 0, sent: 0, zone: "UTC".into() };
        flow::replay(e, Vec::new(), text, "low", &mut script, &mut clock).map(|(sent, _)| sent.len()).map_err(|e| e.to_string())
    };
    assert_eq!(run(&env(cfg.clone()), "Hello Bob"), Ok(1));
    let mut web = cfg.clone();
    web["webSearch"] = Value::Bool(true);
    assert_eq!(run(&env(web), "Hello Bob"), Err("not ported yet: Web search".into()));
    assert!(run(&env(cfg.clone()), "Draw me a picture of a cat").unwrap_err().contains("pictures tool group"));
    assert!(run(&env(cfg.clone()), "Read notes.txt and add the to-dos to my board").unwrap_err().contains("two or more things"));
    let _ = std::fs::remove_dir_all(&root);
}
