// Command-line parity: the llama-server program, arguments and environment keys lightsmith-brain builds must equal
// what Bob's own src/llamacpp.js builds for the same brain, settings and computer.
//
// tests/engine/cases.json lists the cases. Both sides get one fixture folder: GGUF headers stretched to real sizes
// (sparse files, nothing loaded), the engine's marker files, Bob's home folders. With a Bob checkout (BOB_APP
// only), tests/engine/node-args.mjs runs Bob's real startEngineNow with spawn recorded and Bob's fake
// llama-server started instead; without one, the answers recorded last time (tests/golden/engine-args.json) stand in.
//   Record: BOB_APP=<bob>/app LIGHTSMITH_RECORD=1 cargo test --release -p lightsmith-brain --test engine_args
// The fixture folder is written as <ROOT>, the port as <PORT> and Bob's chat templates folder as <TEMPLATES>.

#[path = "support/bob.rs"]
mod bob;

use lightsmith_brain::engine::args::{build_args, pick_exe, start_env, Facts, Memory, Profile};
use lightsmith_brain::engine::extras::{Caps, Env};
use lightsmith_brain::engine::gguf::write_fixture;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

const HERE: &str = env!("CARGO_MANIFEST_DIR");
const TEMPLATES: &[&str] = &["gemma4-small.jinja", "gemma4.jinja", "gpt-oss.jinja", "qwen2.5.jinja", "qwen3-coder.jinja", "qwen3.5.jinja", "qwen3.jinja"];

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn bob_app() -> Option<PathBuf> {
    bob::app("src/llamacpp.js")
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn sub(v: &Value, root: &str, port: u16) -> Value {
    match v {
        Value::String(s) if s == "<PORT>" => json!(port),
        Value::String(s) => json!(s.replace("<ROOT>", root)),
        Value::Array(a) => Value::Array(a.iter().map(|x| sub(x, root, port)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), sub(x, root, port))).collect()),
        x => x.clone(),
    }
}

fn lay_out(cases: &Value, root: &Path) {
    for (rel, f) in cases["files"].as_object().unwrap() {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        if let Some(t) = f["text"].as_str() {
            std::fs::write(&p, t).unwrap();
            continue;
        }
        let kv: Vec<(String, Value)> = f["kv"].as_object().unwrap().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        let tensors: Vec<String> = f["tensors"].as_array().map(|a| a.iter().map(|t| t.as_str().unwrap().to_string()).collect()).unwrap_or_default();
        write_fixture(&p, &kv, &tensors, f["size"].as_u64().unwrap()).unwrap();
    }
}

/// The cases with every placeholder filled in, as both sides get them.
fn resolved(cases: &Value, root: &str, port: u16) -> Value {
    let base = &cases["base"];
    let starts: Vec<Value> = cases["starts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let mut cfg = base.clone();
            if let Some(o) = c["cfg"].as_object() {
                for (k, v) in o {
                    if k == "llamacpp" {
                        for (lk, lv) in v.as_object().unwrap() {
                            cfg["llamacpp"][lk] = lv.clone();
                        }
                    } else {
                        cfg[k] = v.clone();
                    }
                }
            }
            let mut facts = cases["facts"].clone();
            if let Some(o) = c["facts"].as_object() {
                for (k, v) in o {
                    facts[k] = v.clone();
                }
            }
            json!({ "name": c["name"], "model": c["model"], "ctx": c["ctx"], "cpu": c["cpu"] == true, "cfg": sub(&cfg, root, port), "facts": facts, "unlikeBob": c["unlikeBob"] })
        })
        .collect();
    json!({ "starts": starts, "exes": sub(&cases["exes"], root, port) })
}

fn scrub(v: &mut Value, root: &str, templates: &str, port: u16) {
    match v {
        Value::String(s) => {
            if !templates.is_empty() && s.contains(templates) {
                *s = s.replace(templates, "<TEMPLATES>");
            }
            if s.contains(root) {
                *s = s.replace(root, "<ROOT>");
            }
            // Bob's recording was made on Linux; on Windows the same path is joined with \, as Node there would join
            // it, so inside a masked path \ and / count as the same.
            if s.contains("<ROOT>") || s.contains("<TEMPLATES>") {
                *s = s.replace('\\', "/");
            }
            if *s == port.to_string() {
                *s = "<PORT>".into();
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| scrub(x, root, templates, port)),
        Value::Object(o) => o.values_mut().for_each(|x| scrub(x, root, templates, port)),
        _ => {}
    }
}

fn node_dir() -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::split_paths(&path).find(|d| d.join("node").is_file() || d.join("node.exe").is_file())
}

fn rust_side(c: &Value, templates: &Path, parent: &Env) -> Value {
    let cfg = &c["cfg"];
    let f = &c["facts"];
    let kv = &f["kv"];
    let b = |k: &str| kv[k] == true;
    let facts = Facts {
        free_ram: f["freeRam"].as_f64().unwrap(),
        container_free: f64::INFINITY,
        total_ram: f["totalRam"].as_f64().unwrap(),
        cpus: f["cpus"].as_u64().unwrap_or(8) as usize,
        cpu_model: f["cpuModel"].as_str().unwrap_or("Test CPU").into(),
        arm: false,
        platform: "linux".into(),
        caps: Caps { q3: b("has"), q2: b("q2"), tiers: b("tiers"), sink: b("sink") },
        help: None,
        version: None,
        container_limit: None,
        on_battery: false,
        template_dir: templates.to_path_buf(),
    };
    let p = &f["guppiProfile"];
    let n = |k: &str| p[k].as_f64().unwrap_or(0.0);
    let mem = Memory {
        recent_prompts: f["recentPrompts"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default(),
        profile: p.is_object().then(|| Profile { fit_target_mib: n("fitTargetMiB"), ub_cap: n("ubCap"), cpu_moe: p["cpuMoe"].as_i64(), wddm_budget: p["wddmBudget"] == true, keep_bob: p["keepBob"] == true, cap: n("cap"), fill_spare_mib: n("fillSpareMiB") }),
        ..Default::default()
    };
    let exe = lightsmith_brain::engine::args::exe_path(cfg, "linux");
    let port = cfg["llamacpp"]["port"].as_u64().unwrap() as u16;
    let model = c["model"].as_str().unwrap();
    let ctx = c["ctx"].as_u64();
    let cpu = c["cpu"] == true;
    match build_args(cfg, model, ctx, cpu, None, port, &exe, &facts, &mem) {
        Ok(built) => {
            let env = start_env(cfg, model, ctx, &built, None, parent, &exe, &facts);
            json!({ "exe": exe.to_string_lossy(), "args": built.args, "env": env })
        }
        Err(e) => json!({ "error": e }),
    }
}

/// Objects compared as maps, with the first difference named.
fn diff(a: &Value, b: &Value, at: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => x.keys().chain(y.keys()).find_map(|k| match (x.get(k), y.get(k)) {
            (Some(l), Some(r)) => diff(l, r, &format!("{at}/{k}")),
            (l, r) => Some(format!("{at}/{k}: node {l:?}, rust {r:?}")),
        }),
        _ if a == b => None,
        (Value::Array(x), Value::Array(y)) => {
            let i = x.iter().zip(y).position(|(l, r)| l != r).unwrap_or(x.len().min(y.len()));
            Some(format!("{at}: differ from item {i}\n      node {}\n      rust {}", Value::Array(x[i.min(x.len())..].to_vec()), Value::Array(y[i.min(y.len())..].to_vec())))
        }
        _ => Some(format!("{at}: node {a}, rust {b}")),
    }
}

/// Where Lightsmith leaves Bob on purpose, a start case says so in `unlikeBob`: `why`, the `args` Lightsmith adds after
/// Bob's, and the `env` keys it sets. Bob's answer plus those is what Rust must build. Each one is in docs/decisions.md.
fn unlike_bob(bob: &Value, case: &Value, root: &str, templates: &str, port: u16) -> Value {
    let u = &case["unlikeBob"];
    if u.is_null() {
        return bob.clone();
    }
    assert!(u["why"].as_str().is_some_and(|w| !w.is_empty()), "{}: unlikeBob needs a why", case["name"]);
    let mut u = u.clone();
    scrub(&mut u, root, templates, port);
    let mut out = bob.clone();
    if let Some(a) = u["args"].as_array() {
        out["args"].as_array_mut().unwrap().extend(a.iter().cloned());
    }
    if let Some(e) = u["env"].as_object() {
        let env = out["env"].as_object_mut().unwrap();
        for (k, v) in e {
            env.insert(k.clone(), v.clone());
        }
    }
    out
}

#[test]
fn the_command_line_is_the_one_node_builds() {
    let cases: Value = serde_json::from_str(&std::fs::read_to_string(Path::new(HERE).join("tests/engine/cases.json")).unwrap()).unwrap();
    let app = bob_app();
    let record = std::env::var("LIGHTSMITH_RECORD").as_deref() == Ok("1");
    assert!(!record || app.is_some(), "LIGHTSMITH_RECORD=1 needs a Bob checkout (BOB_APP)");
    let t = Temp(std::env::temp_dir().join(format!("ls-engine-args-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&t.0);
    std::fs::create_dir_all(&t.0).unwrap();
    let root = t.0.to_string_lossy().into_owned();
    lay_out(&cases, &t.0);
    let port = free_port();
    let all = resolved(&cases, &root, port);
    // Bob's chat templates: his own folder with a checkout, else the same names in a folder of ours.
    let templates = match &app {
        Some(a) => a.join("src/templates"),
        None => {
            let d = t.0.join("templates");
            std::fs::create_dir_all(&d).unwrap();
            for n in TEMPLATES {
                std::fs::write(d.join(n), "").unwrap();
            }
            d
        }
    };
    let tstr = templates.to_string_lossy().into_owned();
    let golden_file = Path::new(HERE).join("tests/golden/engine-args.json");
    let golden_dir = Path::new(HERE).join("tests/golden");
    let against = bob::against(app.as_deref(), &golden_dir);
    eprintln!("engine args: {against}");
    if record {
        bob::record(&golden_dir, app.as_deref().unwrap());
    }
    // The environment both sides start from: only the PATH that finds node.
    let path = node_dir().map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
    let parent: Env = BTreeMap::from([("PATH".to_string(), path.clone())]);
    let node: Value = match &app {
        Some(app) => {
            let input = t.0.join("cases.json");
            std::fs::write(&input, serde_json::to_string_pretty(&all).unwrap()).unwrap();
            let out = t.0.join("out.json");
            let st = Command::new(Path::new(&path).join("node"))
                .arg(Path::new(HERE).join("tests/engine/node-args.mjs"))
                .arg(app)
                .arg(&input)
                .arg(&out)
                .env_clear()
                .envs(lightsmith_brain::engine::server::system_keys(&|k| std::env::var(k).ok()))
                .env("PATH", &path)
                .status()
                .expect("node on the PATH (Node 20 or newer)");
            assert!(st.success(), "node-args.mjs failed");
            let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
            scrub(&mut v, &root, &tstr, port);
            if record {
                std::fs::write(&golden_file, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
            }
            v
        }
        None => match std::fs::read_to_string(&golden_file) {
            Ok(t) => serde_json::from_str(&t).unwrap(),
            Err(_) => {
                eprintln!("engine args: nothing recorded yet and no Bob checkout");
                return;
            }
        },
    };
    let mut failures = vec![];
    let mut compared = 0;
    for c in all["starts"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let Some(want) = node["starts"].get(name) else {
            failures.push(format!("{name}: no Node answer recorded (record again)"));
            continue;
        };
        let mut got = rust_side(c, &templates, &parent);
        scrub(&mut got, &root, &tstr, port);
        compared += 1;
        let want = &unlike_bob(want, c, &root, &tstr, port);
        if let Some(d) = diff(want, &got, "") {
            failures.push(format!("{name}: {d}"));
        }
    }
    for c in all["exes"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let have: Vec<PathBuf> = c["exists"].as_array().map(|a| a.iter().map(|p| PathBuf::from(p.as_str().unwrap())).collect()).unwrap_or_default();
        let be = c["brainEngine"].as_bool();
        let mut got = json!(pick_exe(c["configured"].as_str().unwrap_or(""), Path::new(c["agentDir"].as_str().unwrap()), be, c["platform"].as_str().unwrap_or("linux"), &|p: &Path| have.iter().any(|h| h == p), &|_| None).to_string_lossy());
        scrub(&mut got, &root, &tstr, port);
        compared += 1;
        if node["exes"][name] != got {
            failures.push(format!("exe {name}: node {}, rust {got}", node["exes"][name]));
        }
    }
    eprintln!("engine args: {compared} starts and programs compared");
    assert!(failures.is_empty(), "Rust differs from Node ({against}):\n  {}", failures.join("\n  "));
}
