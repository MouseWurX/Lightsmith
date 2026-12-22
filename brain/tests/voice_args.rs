// Voice parity: the programs lightsmith-brain would start to hear and to speak (whisper.cpp, Piper, the Kokoro and
// Chatterbox worker, Bob's own ears), what it writes to them, and every web request it would send (Ollama, an
// OpenAI-style address, the ears, xAI) must equal what Bob's own src/stt.js, tts.js, hearing.js and talk.js do for
// the same settings. Also the words read aloud (speakable), the voice per Bob (netVoiceFor) and the words heard
// (clean).
//
// tests/voice/cases.json lists the cases. With a Bob checkout (BOB_APP only), tests/voice/node-voice.mjs runs Bob's
// real functions with execFile, spawn and fetch replaced by stand-ins that record and answer at once (nothing
// starts, nothing leaves the computer); without one, tests/golden/voice-args.json stands in.
//   Record: BOB_APP=<bob>/app LIGHTSMITH_RECORD=1 cargo test --release -p lightsmith-brain --test voice_args
// The fixture folder is written as <ROOT> and Bob's app folder as <APP>; backslashes as slashes, so recordings made
// on one system check on another.

#[path = "support/bob.rs"]
mod bob;

use lightsmith_brain::voice::{self, HearPlan, SayPlan};
use lightsmith_brain::Machine;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

const HERE: &str = env!("CARGO_MANIFEST_DIR");
const UUID: &str = "0a1b2c3d-1111-4222-8333-444455556666";
const WAV: &[u8] = b"RIFF0000WAVEfmt test-wave-bytes";
const WHISPER_SAYS: &str = "[00:00:00.000 --> 00:00:02.000]  \"Hello there.\"\n";

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sub(v: &Value, root: &str) -> Value {
    match v {
        Value::String(s) => json!(s.replace("<ROOT>", root)),
        Value::Array(a) => Value::Array(a.iter().map(|x| sub(x, root)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), sub(x, root))).collect()),
        x => x.clone(),
    }
}

/// A folder as JSON text writes it (a Windows folder's \ doubled), for what a program is sent on its stdin.
fn escaped(p: &str) -> String {
    let e = serde_json::to_string(p).unwrap();
    e[1..e.len() - 1].to_string()
}

fn scrub(v: &mut Value, root: &str, app: &str) {
    match v {
        Value::String(s) => {
            // JSON text first (a worker's stdin), where Windows' \ is written \\, then the plain folders.
            for (folder, mark) in [(app, "<APP>"), (root, "<ROOT>")] {
                if !folder.is_empty() {
                    *s = s.replace(&escaped(folder), mark).replace(folder, mark);
                }
            }
            if s.contains('\\') {
                *s = s.replace("\\\\", "/").replace('\\', "/");
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| scrub(x, root, app)),
        Value::Object(o) => o.values_mut().for_each(|x| scrub(x, root, app)),
        _ => {}
    }
}

fn node_dir() -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::split_paths(&path).find(|d| d.join("node").is_file() || d.join("node.exe").is_file())
}

fn merged(base: &Value, c: &Value) -> Value {
    let mut cfg = base.clone();
    for (k, v) in c["cfg"].as_object().unwrap() {
        cfg[k] = v.clone();
    }
    cfg
}

fn program(c: &voice::Cmd) -> Value {
    json!({ "program": c.to_json() })
}
fn web(a: &voice::Ask) -> Value {
    json!({ "web": a.to_json() })
}

fn rust_hear(cfg: &Value, m: &Machine, tmp: &Path, cpus: usize) -> Value {
    let tmp_wav = tmp.join(format!("bob-{UUID}.wav")).to_string_lossy().into_owned();
    match voice::hear_plan(cfg, m, WAV, &tmp_wav, cpus) {
        Err(e) => json!({ "error": e, "seen": [] }),
        Ok(HearPlan::Whisper(c)) => json!({ "text": voice::whisper_words(WHISPER_SAYS), "seen": [program(&c)] }),
        // The stand-in answers { text: " heard " } and Ollama's { message: { content: "\"heard\"" } }: clean() makes both "heard".
        Ok(HearPlan::Web(a)) => json!({ "text": voice::clean(if a.form.is_empty() { "\"heard\"" } else { " heard " }), "seen": [web(&a)] }),
        Ok(HearPlan::Ears { model: _, language }) => {
            let root = cfg["agentDir"].as_str().unwrap();
            let ears = Path::new(root).join("ears");
            let cmd = voice::ears_cmd(cfg, m, &ears.join("gemma-4-E4B-it-Q4_0.gguf").to_string_lossy(), &ears.join("mmproj-gemma-4-E4B-it-Q8_0.gguf").to_string_lossy(), cpus);
            json!({ "text": voice::clean("heard"), "seen": [program(&cmd), web(&voice::ears_ask(cfg, WAV, &language))] })
        }
    }
}

fn rust_say(cfg: &Value, m: &Machine, c: &Value, tmp: &Path) -> Value {
    let id = &UUID[..8];
    let out = tmp.join(format!("bob-say-{id}.wav")).to_string_lossy().into_owned();
    match voice::say_plan(cfg, m, c["text"].as_str().unwrap(), c["voice"].as_str().unwrap_or(""), &out, id, Path::new("<APP>")) {
        Err(e) => json!({ "error": e, "seen": [] }),
        Ok(SayPlan::Piper(cmd)) => json!({ "bytes": 4, "seen": [program(&cmd)] }),
        Ok(SayPlan::Worker { mut cmd, job }) => {
            cmd.stdin = format!("{job}\n");
            json!({ "bytes": 4, "seen": [program(&cmd)] })
        }
    }
}

fn rust_xai(c: &Value) -> Value {
    if c["hear"] == true {
        let a = voice::xai_hear(WAV, "xai-test", c["language"].as_str().unwrap_or(""));
        return json!({ "text": "heard", "seen": [web(&a)] });
    }
    match voice::xai_say(c["say"].as_str().unwrap(), "xai-test", c.get("voice"), c["language"].as_str().unwrap_or("")) {
        Ok(a) => json!({ "bytes": 4, "seen": [web(&a)] }),
        Err(e) => json!({ "error": e, "seen": [] }),
    }
}

fn diff(a: &Value, b: &Value, at: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => x.keys().chain(y.keys()).find_map(|k| match (x.get(k), y.get(k)) {
            (Some(l), Some(r)) => diff(l, r, &format!("{at}/{k}")),
            (l, r) => Some(format!("{at}/{k}: node {l:?}, rust {r:?}")),
        }),
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x.iter().zip(y).enumerate().find_map(|(i, (l, r))| diff(l, r, &format!("{at}/{i}"))),
        _ if a == b => None,
        _ => Some(format!("{at}: node {a}, rust {b}")),
    }
}

#[test]
fn voice_programs_and_requests_match_node() {
    let cases: Value = serde_json::from_str(&std::fs::read_to_string(Path::new(HERE).join("tests/voice/cases.json")).unwrap()).unwrap();
    let app = bob::app("src/tts.js");
    let record = std::env::var("LIGHTSMITH_RECORD").as_deref() == Ok("1");
    assert!(!record || app.is_some(), "LIGHTSMITH_RECORD=1 needs a Bob checkout (BOB_APP)");
    let t = Temp(std::env::temp_dir().join(format!("ls-voice-args-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&t.0);
    std::fs::create_dir_all(&t.0).unwrap();
    let root = t.0.to_string_lossy().into_owned();
    for f in cases["files"].as_array().unwrap() {
        let p = t.0.join(f.as_str().unwrap());
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "").unwrap();
    }
    let tmp = t.0.join("tmp");
    std::fs::create_dir_all(&tmp).unwrap();
    let mut all = sub(&cases, &root);
    all["root"] = json!(root);
    let golden_dir = Path::new(HERE).join("tests/golden");
    let golden_file = golden_dir.join("voice-args.json");
    let against = bob::against(app.as_deref(), &golden_dir);
    eprintln!("voice args: {against}");
    let app_str = app.as_ref().map(|a| a.to_string_lossy().into_owned()).unwrap_or_default();
    let node: Value = match &app {
        Some(app) => {
            let input = t.0.join("cases.json");
            std::fs::write(&input, serde_json::to_string_pretty(&all).unwrap()).unwrap();
            let out = t.0.join("out.json");
            let path = node_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            let exe = if cfg!(windows) { "node.exe" } else { "node" };
            let st = Command::new(Path::new(&path).join(exe))
                .arg(Path::new(HERE).join("tests/voice/node-voice.mjs"))
                .arg(app)
                .arg(&input)
                .arg(&out)
                .env_clear()
                .env("PATH", &path)
                .status()
                .expect("node on the PATH (Node 20 or newer)");
            assert!(st.success(), "node-voice.mjs failed");
            let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
            scrub(&mut v, &root, &app_str);
            if record {
                bob::record(&golden_dir, app);
                std::fs::write(&golden_file, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
            }
            v
        }
        None => match std::fs::read_to_string(&golden_file) {
            Ok(t) => serde_json::from_str(&t).unwrap(),
            Err(_) => {
                eprintln!("voice args: nothing recorded yet and no Bob checkout");
                return;
            }
        },
    };
    // A made-up Linux computer with the one environment key a case reads.
    let mut m = Machine::test();
    m.env.insert("VOICE_TEST_KEY".into(), "env-key".into());
    let cpus = all["cpus"].as_u64().unwrap() as usize;
    let mut failures = vec![];
    let mut compared = 0;
    let mut check = |kind: &str, name: &str, want: &Value, mut got: Value| {
        scrub(&mut got, &root, &app_str);
        compared += 1;
        // Bob's messages in Lightsmith's plain words (voice.rs BOB_WORDS).
        let want = &lightsmith_brain::voice::reworded_value(want);
        if let Some(d) = diff(want, &got, "") {
            failures.push(format!("{kind} {name}: {d}"));
        }
    };
    for c in all["hear"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        check("hear", name, &node["hear"][name], rust_hear(&merged(&all["base"], c), &m, &tmp, cpus));
    }
    for c in all["say"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        check("say", name, &node["say"][name], rust_say(&merged(&all["base"], c), &m, c, &tmp));
    }
    for c in all["xai"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        check("xai", name, &node["xai"][name], rust_xai(c));
    }
    let words: Vec<Value> = all["words"].as_array().unwrap().iter().map(|w| json!(voice::speakable(w.as_str().unwrap()))).collect();
    check("speakable", "all", &node["words"], json!(words));
    let names: Vec<Value> = all["names"].as_array().unwrap().iter().map(|n| json!(voice::net_voice_for(&n["cfg"], n["name"].as_str().unwrap()))).collect();
    check("netVoiceFor", "all", &node["names"], json!(names));
    let cleaned: Vec<Value> = all["clean"].as_array().unwrap().iter().map(|s| json!(voice::clean(s.as_str().unwrap()))).collect();
    check("clean", "all", &node["clean"], json!(cleaned));
    eprintln!("voice args: {compared} cases compared");
    assert!(failures.is_empty(), "Rust differs from Node ({against}):\n  {}", failures.join("\n  "));
}
