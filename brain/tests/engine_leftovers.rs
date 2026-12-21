// The engine leftovers of slice 12 (engine/hot.rs, engine/step_fit.rs, the second server's place): what the command
// line and environment get from Hot experts on the card and from GUPPI fitting his working memory to the card. Every
// model file is a small GGUF header in a temp folder removed when the test ends; nothing on the computer is read and
// no program is started.

use lightsmith_brain::engine::args::{build_args, exe_path, start_env, Built, Facts, Memory};
use lightsmith_brain::engine::extras::{Caps, Env};
use lightsmith_brain::engine::gguf::write_fixture;
use lightsmith_brain::engine::server::{beside_place, parse_card};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(tag: &str) -> Temp {
    let d = std::env::temp_dir().join(format!("ls-left-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("home/brain-engine")).unwrap();
    std::fs::create_dir_all(d.join("home/inn/bob")).unwrap();
    std::fs::create_dir_all(d.join("templates")).unwrap();
    std::fs::write(d.join("home/brain-engine/llama-server"), "").unwrap();
    Temp(d)
}

/// A 35B model made of experts, `gb` gigabytes on disk (sparse).
fn experts(root: &Path, gb: u64) -> PathBuf {
    let p = root.join("brains/moe.gguf");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let a = "qwen35moe";
    let kv = vec![
        ("general.architecture".to_string(), json!(a)),
        ("general.name".to_string(), json!("Moe 35B A3B")),
        (format!("{a}.context_length"), json!(262144)),
        (format!("{a}.block_count"), json!(40)),
        (format!("{a}.attention.head_count_kv"), json!(2)),
        (format!("{a}.attention.key_length"), json!(256)),
        (format!("{a}.attention.value_length"), json!(256)),
        (format!("{a}.expert_count"), json!(256)),
        ("tokenizer.chat_template".to_string(), json!("{%- for message in messages %}{{- message.content }}{%- endfor %}")),
    ];
    write_fixture(&p, &kv, &[], gb << 30).unwrap();
    p
}

fn cfg_for(root: &Path, gguf: &Path, extra: Value) -> Value {
    let r = root.to_string_lossy();
    let mut cfg = json!({
        "agentDir": format!("{r}/home"), "innDir": format!("{r}/home/inn"), "dataDir": format!("{r}/home/inn/bob"),
        "engine": "llamacpp", "gpuVramGB": 16, "models": { "bob": "q" },
        "llamacpp": { "exe": format!("{r}/home/brain-engine/llama-server"), "port": 18080, "models": { "q": gguf.to_string_lossy() } }
    });
    for (k, v) in extra.as_object().unwrap() {
        cfg[k] = v.clone();
    }
    cfg
}

fn facts(root: &Path) -> Facts {
    Facts {
        free_ram: 24e9,
        container_free: f64::INFINITY,
        total_ram: 34359738368.0,
        cpus: 8,
        cpu_model: "Test CPU".into(),
        arm: false,
        platform: "linux".into(),
        caps: Caps::default(),
        help: None,
        version: Some("version: 12400 (abc)".into()),
        container_limit: None,
        on_battery: false,
        template_dir: root.join("templates"),
    }
}

fn build(cfg: &Value, root: &Path, mem: &Memory) -> Built {
    build_args(cfg, "q", None, false, None, 18080, &exe_path(cfg, "linux"), &facts(root), mem).unwrap()
}

fn after(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
}

#[test]
fn hot_experts_put_the_cache_on_the_command_line_and_the_profile_in_the_environment() {
    let t = temp("hot");
    let gguf = experts(&t.0, 22);
    let off = build(&cfg_for(&t.0, &gguf, json!({})), &t.0, &Memory::default());
    assert!(!off.args.contains(&"--moe-cache-mib".to_string()), "{:?}", off.args);
    let cfg = cfg_for(&t.0, &gguf, json!({ "hotExperts": true, "hotExpertsGB": 3 }));
    let b = build(&cfg, &t.0, &Memory::default());
    if !b.args.iter().any(|a| ["--fit", "--n-cpu-moe", "-ncmoe", "--cpu-moe", "-ot", "--override-tensor"].contains(&a.as_str())) {
        panic!("the experts should be partly in RAM: {:?}", b.args);
    }
    assert_eq!(after(&b.args, "--moe-cache-mib").as_deref(), Some("3072"), "{:?}", b.args);
    assert_eq!(after(&b.args, "--moe-cache-cpu-share").as_deref(), Some("1"));
    assert!(b.notes.iter().any(|n| n == "q: hot experts on the card, 3072 MB, no profile yet (Calibrate makes one), so it fills as words come"), "{:?}", b.notes);
    assert!(b.hot_env.is_empty());
    // A profile made on this very file: its ranking goes to the engine.
    let dir = t.0.join("home/inn/bob/hot-experts");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("q-chat.ranking"), "bob-moe-ranking 2 0123456789abcdef x\n").unwrap();
    let id = lightsmith_brain::engine::hot::brain_id(&gguf);
    std::fs::write(dir.join("q-chat.json"), json!({ "stamp": { "kind": "chat", "fingerprint": "0123456789abcdef", "brain": id } }).to_string()).unwrap();
    let b = build(&cfg, &t.0, &Memory::default());
    // Compare as paths: on Windows the separators differ between the two spellings.
    let same = |a: &str, b: &std::path::Path| a.replace('\\', "/") == b.to_string_lossy().replace('\\', "/");
    assert!(same(&b.hot_env["LLAMA_MOE_CACHE_RANKING"], &dir.join("q-chat.ranking")), "{:?}", b.hot_env);
    let env = start_env(&cfg, "q", None, &b, None, &Env::new(), &exe_path(&cfg, "linux"), &facts(&t.0));
    assert_eq!(env.get("LLAMA_MOE_CACHE_RANKING"), b.hot_env.get("LLAMA_MOE_CACHE_RANKING"));
    // On the processor there is no cache.
    let cpu = build_args(&cfg, "q", None, true, None, 18080, &exe_path(&cfg, "linux"), &facts(&t.0), &Memory::default()).unwrap();
    assert!(!cpu.args.contains(&"--moe-cache-mib".to_string()));
}

#[test]
fn a_remembered_step_opens_the_brain_at_it_and_an_unknown_one_asks_for_the_engines_sizes() {
    let t = temp("step");
    let gguf = experts(&t.0, 4);
    let cfg = cfg_for(&t.0, &gguf, json!({ "smallStepFit": true }));
    let first = build(&cfg, &t.0, &Memory::default());
    assert!(first.step_fit_can);
    assert_eq!(after(&first.args, "-lv").as_deref(), Some("4"), "{:?}", first.args);
    let be = lightsmith_brain::engine::args::be_no(&exe_path(&cfg, "linux"));
    let mut steps = BTreeMap::new();
    steps.insert("q|32768".to_string(), json!({ "ub": 128, "ctx": 32768, "be": be }));
    let mem = Memory { step_fit: steps, ..Memory::default() };
    let b = build(&cfg, &t.0, &mem);
    assert_eq!(after(&b.args, "-ub").as_deref(), Some("128"), "{:?}", b.args);
    assert!(b.notes.iter().any(|n| n.starts_with("q: reading step 128, because")), "{:?}", b.notes);
    // A step set by hand wins, and GUPPI leaves it alone.
    let hand = cfg_for(&t.0, &gguf, json!({ "smallStepFit": true, "llamacpp": { "exe": cfg["llamacpp"]["exe"], "port": 18080, "models": cfg["llamacpp"]["models"], "args": ["-ub", "1024"] } }));
    let b = build(&hand, &t.0, &mem);
    assert!(!b.step_fit_can);
    assert_eq!(after(&b.args, "-ub").as_deref(), Some("1024"), "{:?}", b.args);
    // Off: nothing changes.
    let off = build(&cfg_for(&t.0, &gguf, json!({})), &t.0, &mem);
    assert!(!off.step_fit_can && after(&off.args, "-ub").is_none() && after(&off.args, "-lv").is_none(), "{:?}", off.args);
}

#[test]
fn the_second_brain_goes_on_the_card_only_with_room_to_spare() {
    let t = temp("beside");
    let gguf = experts(&t.0, 2);
    let cfg = cfg_for(&t.0, &gguf, json!({}));
    assert_eq!(parse_card("37, 9120\n"), Some((37.0, 9120.0)));
    assert_eq!(parse_card("[N/A], 9120"), None);
    let (place, line) = beside_place(&cfg, "q", Some(8192), Some((10.0, 9000.0)));
    assert_eq!(place, "whole");
    assert_eq!(line, "second brain q: on the graphics card, chat memory 8192 (card free 9000 MB, needs 4371 MB)");
    assert_eq!(beside_place(&cfg, "q", Some(8192), Some((90.0, 9000.0))).0, "none", "card busy");
    assert_eq!(beside_place(&cfg, "q", Some(8192), Some((10.0, 3000.0))).0, "none", "no room");
    assert_eq!(beside_place(&cfg, "q", Some(8192), None).1, "second brain q: on the processor, chat memory 8192 (no card reading)");
    let gaming = cfg_for(&t.0, &gguf, json!({ "session": "light" }));
    assert_eq!(beside_place(&gaming, "q", None, Some((0.0, 99999.0))).1, "second brain q: on the processor, chat memory 32768 (Gaming session)");
}
