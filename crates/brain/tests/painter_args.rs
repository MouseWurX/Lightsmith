// Picture parity: what lightsmith-brain would start to paint (sd-cli for one picture or clip, sd-server to keep a
// model loaded) and the request sd-server's own API would get must equal what Bob's src/painter.js,
// src/painter-server.js and src/tuning.js do for the same settings. Also the memory-saving flags for each card size
// (paintFlags), whether painting is set up, a clip's frame count and the check on a made file.
//
// tests/painter/cases.json lists the cases. With a Bob checkout (BOB_APP only), tests/painter/node-painter.mjs runs
// Bob's real functions with spawn replaced by a stand-in that records and writes a small file at once (nothing
// starts, nothing leaves the computer); without one, tests/golden/painter-args.json stands in.
//   Record: BOB_APP=<bob>/app LIGHTSMITH_RECORD=1 cargo test --release -p lightsmith-brain --test painter_args
// The fixture folder is written as <ROOT>; backslashes as slashes, so recordings made on one system check on another.

#[path = "support/bob.rs"]
mod bob;

use lightsmith_brain::painter::{self, Ask, Flags};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

const HERE: &str = env!("CARGO_MANIFEST_DIR");
const UUID: &str = "0a1b2c3d-1111-4222-8333-444455556666";
const DAY: &str = "2026-01-02";
/// Math.floor(0.5 * 2 ** 31)
const SEED: u32 = 1 << 30;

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

fn scrub(v: &mut Value, root: &str) {
    match v {
        Value::String(s) => {
            if s.contains(root) {
                *s = s.replace(root, "<ROOT>");
            }
            if s.contains('\\') {
                *s = s.replace('\\', "/");
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| scrub(x, root)),
        Value::Object(o) => o.values_mut().for_each(|x| scrub(x, root)),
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

fn ask_of(a: &Value) -> Ask {
    Ask {
        prompt: a["prompt"].as_str().unwrap_or("").into(),
        negative: a["negative"].as_str().unwrap_or("").into(),
        width: a["width"].as_f64(),
        height: a["height"].as_f64(),
        seconds: a["seconds"].as_f64(),
        image: a["image"].as_str().map(String::from),
        strength: a.get("strength").cloned(),
        refs: a["refs"].as_array().map(|r| r.iter().map(|x| x.as_str().unwrap().to_string()).collect()).unwrap_or_default(),
    }
}

fn flags_json(f: &Flags) -> Value {
    json!({ "extra": f.extra, "clipOnCpu": f.clip_on_cpu, "size": f.size.map(|s| s as u64), "fit": f.fit })
}

fn rust_paint(cfg: &Value, c: &Value, port: u16) -> Value {
    let kind = c["kind"].as_str().unwrap();
    let broken = c["broken"] == true;
    let ask = ask_of(&c["ask"]);
    let mut r = json!({});
    if c["noCli"] != true {
        let out = painter::out_file(cfg, kind, DAY, UUID);
        r["cli"] = match painter::cli_args(cfg, kind, &ask, &out, SEED, broken) {
            Ok(args) => json!({ "exe": cfg["painter"]["sdcpp"]["exe"], "args": args, "file": out }),
            Err(e) => json!({ "error": e }),
        };
    }
    r["serverExe"] = json!(painter::server_exe(cfg));
    let server = painter::server_args(cfg, kind, port, broken);
    r["server"] = match &server {
        Ok(a) => json!(a),
        Err(e) => json!({ "error": e }),
    };
    let spec = cfg["painter"]["sdcpp"].get(kind).cloned().unwrap_or(Value::Null);
    r["flags"] = flags_json(&painter::flags_for(cfg, kind, &spec, broken));
    if !spec.is_null() && server.is_ok() {
        r["request"] = painter::request_for(cfg, kind, &ask, SEED, broken, &|f| std::fs::read(f).unwrap_or_default());
    }
    r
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

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn painter_programs_and_requests_match_node() {
    let cases: Value = serde_json::from_str(&std::fs::read_to_string(Path::new(HERE).join("tests/painter/cases.json")).unwrap()).unwrap();
    let app = bob::app("src/painter.js");
    let record = std::env::var("LIGHTSMITH_RECORD").as_deref() == Ok("1");
    assert!(!record || app.is_some(), "LIGHTSMITH_RECORD=1 needs a Bob checkout (BOB_APP)");
    let t = Temp(std::env::temp_dir().join(format!("ls-painter-args-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&t.0);
    std::fs::create_dir_all(&t.0).unwrap();
    let root = t.0.to_string_lossy().into_owned();
    for f in cases["files"].as_array().unwrap() {
        let name = f.as_str().unwrap();
        let p = t.0.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, name).unwrap();
    }
    let mut all = sub(&cases, &root);
    all["root"] = json!(root);
    let golden_dir = Path::new(HERE).join("tests/golden");
    let golden_file = golden_dir.join("painter-args.json");
    let against = bob::against(app.as_deref(), &golden_dir);
    eprintln!("painter args: {against}");
    let node: Value = match &app {
        Some(app) => {
            let input = t.0.join("cases.json");
            std::fs::write(&input, serde_json::to_string_pretty(&all).unwrap()).unwrap();
            let out = t.0.join("out.json");
            let path = node_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            let exe = if cfg!(windows) { "node.exe" } else { "node" };
            let st = Command::new(Path::new(&path).join(exe))
                .arg(Path::new(HERE).join("tests/painter/node-painter.mjs"))
                .arg(app)
                .arg(&input)
                .arg(&out)
                .env_clear()
                .env("PATH", &path)
                .status()
                .expect("node on the PATH (Node 20 or newer)");
            assert!(st.success(), "node-painter.mjs failed");
            let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
            scrub(&mut v, &root);
            if record {
                bob::record(&golden_dir, app);
                std::fs::write(&golden_file, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
            }
            v
        }
        None => match std::fs::read_to_string(&golden_file) {
            Ok(t) => serde_json::from_str(&t).unwrap(),
            Err(_) => {
                eprintln!("painter args: nothing recorded yet and no Bob checkout");
                return;
            }
        },
    };
    let port = all["port"].as_u64().unwrap() as u16;
    let mut failures = vec![];
    let mut compared = 0;
    let mut check = |kind: &str, name: &str, want: &Value, mut got: Value| {
        scrub(&mut got, &root);
        compared += 1;
        if let Some(d) = diff(want, &got, "") {
            failures.push(format!("{kind} {name}: {d}"));
        }
    };
    for c in all["paint"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        check("paint", name, &node["paint"][name], rust_paint(&merged(&all["base"], c), c, port));
    }
    for (i, f) in all["flags"].as_array().unwrap().iter().enumerate() {
        let spec = f.get("spec").cloned().unwrap_or(json!({}));
        let got = painter::paint_flags(&f["cfg"], f["kind"].as_str().unwrap(), &spec, f["gb"].as_f64().unwrap(), f["files"].as_f64().unwrap(), f["broken"] == true);
        check("paintFlags", &i.to_string(), &node["flags"][i], flags_json(&got));
    }
    let avail: Vec<Value> = all["available"].as_array().unwrap().iter().map(|a| json!(painter::painting_available(&a["cfg"], a["kind"].as_str().unwrap()))).collect();
    check("paintingAvailable", "all", &node["available"], json!(avail));
    let frames: Vec<Value> = all["frames"].as_array().unwrap().iter().map(|f| lightsmith_brain::js::num(painter::frames_for(&f["spec"], f["seconds"].as_f64()))).collect();
    check("framesFor", "all", &node["frames"], json!(frames));
    let outs: Vec<Value> = all["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| match painter::check_output(&hex(o["hex"].as_str().unwrap()), o["kind"].as_str().unwrap()) {
            Ok(()) => json!({ "ok": true }),
            Err(why) => json!({ "ok": false, "why": why }),
        })
        .collect();
    check("checkOutput", "all", &node["outputs"], json!(outs));
    eprintln!("painter args: {compared} cases compared");
    assert!(failures.is_empty(), "Rust differs from Node ({against}):\n  {}", failures.join("\n  "));
}

#[test]
fn the_saved_start_line_quotes_spaces() {
    assert_eq!(painter::args_line("/sd/sd-server", &["-m".into(), "/my models/a.gguf".into()]), "/sd/sd-server -m \"/my models/a.gguf\"\n");
}
