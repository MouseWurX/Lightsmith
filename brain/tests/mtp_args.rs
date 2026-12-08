// Qwen 4's MTP head and Lamplight (engine/args.rs, extras::mtp_engine_ready). Every model file is a small GGUF
// header in a temp folder removed when the test ends; nothing on the computer is read and no program is started.

use lightsmith_brain::engine::args::{build_args, exe_path, Built, Facts, Memory};
use lightsmith_brain::engine::extras::Caps;
use lightsmith_brain::engine::gguf::write_fixture;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp(tag: &str) -> Temp {
    let d = std::env::temp_dir().join(format!("ls-mtp-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("home/brain-engine")).unwrap();
    std::fs::create_dir_all(d.join("templates")).unwrap();
    std::fs::write(d.join("home/brain-engine/llama-server"), "").unwrap();
    Temp(d)
}

/// A model header whose MTP layer is listed, and whose tensors are there when `head`.
fn with_mtp(root: &Path, a: &str, head: bool) -> PathBuf {
    let p = root.join(format!("brains/{a}-{}.gguf", if head { "head" } else { "cut" }));
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let kv = vec![
        ("general.architecture".to_string(), json!(a)),
        ("general.name".to_string(), json!(format!("{a} 35B A3B"))),
        (format!("{a}.context_length"), json!(1048576)),
        (format!("{a}.block_count"), json!(12)),
        (format!("{a}.attention.head_count_kv"), json!(8)),
        (format!("{a}.attention.key_length"), json!(128)),
        (format!("{a}.attention.value_length"), json!(128)),
        (format!("{a}.expert_count"), json!(128)),
        (format!("{a}.nextn_predict_layers"), json!(1)),
        ("tokenizer.chat_template".to_string(), json!("{%- for message in messages %}{{- message.content }}{%- endfor %}")),
    ];
    let tensors: Vec<String> = if head { vec!["blk.12.nextn.eh_proj.weight".into()] } else { vec![] };
    write_fixture(&p, &kv, &tensors, 1 << 20).unwrap();
    p
}

fn start(root: &Path, gguf: &Path, extra: Value, cpu: bool) -> Built {
    let r = root.to_string_lossy();
    let mut cfg = json!({
        "agentDir": format!("{r}/home"), "innDir": format!("{r}/home/inn"), "dataDir": format!("{r}/home/inn/bob"),
        "engine": "llamacpp", "gpuVramGB": 16, "models": { "bob": "q" },
        "llamacpp": { "exe": format!("{r}/home/brain-engine/llama-server"), "port": 18080, "models": { "q": gguf.to_string_lossy() } }
    });
    for (k, v) in extra.as_object().unwrap() {
        if k == "llamacpp" {
            for (k2, v2) in v.as_object().unwrap() {
                cfg["llamacpp"][k2] = v2.clone();
            }
        } else {
            cfg[k] = v.clone();
        }
    }
    let facts = Facts {
        free_ram: 24e9,
        container_free: f64::INFINITY,
        total_ram: 34359738368.0,
        cpus: 8,
        cpu_model: "Test CPU".into(),
        arm: false,
        platform: "linux".into(),
        caps: Caps::default(),
        help: None,
        container_limit: None,
        on_battery: false,
        template_dir: root.join("templates"),
    };
    let exe = exe_path(&cfg, "linux");
    build_args(&cfg, "q", None, cpu, None, 18080, &exe, &facts, &Memory::default()).unwrap()
}

/// Qwen 4 (its lookup-table architecture), whose MTP head waits for a Lamplight fix.
fn qwen4(root: &Path, head: bool) -> PathBuf {
    with_mtp(root, "qwen4exp", head)
}
/// A Qwen 3.5-style MoE whose MTP head the engine runs.
fn qwen35(root: &Path) -> PathBuf {
    with_mtp(root, "qwen35moe", true)
}

fn mtp_on(b: &Built) -> bool {
    b.args.windows(2).any(|w| w[0] == "--spec-type" && w[1].split(',').any(|t| t == "draft-mtp"))
}

/// Writes the marker Lamplight's install leaves beside the engine (its release name).
fn lamplight(root: &Path, version: &str) {
    std::fs::write(root.join("home/brain-engine/bob-brainengine.json"), format!("{{\"version\":\"{version}\",\"base\":\"b12359\"}}")).unwrap();
}

/// Dec 7 2026: Lamplight up to 48 crashes setting up Qwen 4's MTP head, so it is never asked of those, whether the
/// Conductor runs or not, and whether the Lab picked MTP for it or not. Lamplight 49 carries the fix.
#[test]
fn qwen4_asks_for_its_mtp_head_only_from_lamplight_49() {
    let t = temp("q4");
    let g = qwen4(&t.0, true);
    for version in ["", "brain-engine-46b12359", "lamplight-48b12359"] {
        if version.is_empty() {
            let _ = std::fs::remove_file(t.0.join("home/brain-engine/bob-brainengine.json"));
        } else {
            lamplight(&t.0, version);
        }
        for extra in [
            json!({ "engineTuning": { "mode": "conductor" } }),
            json!({ "engineTuning": { "mode": "bob" } }),
            json!({ "engineTuning": { "mode": "hand" } }),
            json!({ "llamacpp": { "ubatch": 1024 } }),
            json!({ "llamacpp": { "turbo": { "q": { "on": true, "mtp": true } } } }),
        ] {
            let b = start(&t.0, &g, extra.clone(), false);
            assert!(!mtp_on(&b), "{version} {extra}: {:?}", b.args);
        }
    }
    lamplight(&t.0, "lamplight-49b12359");
    let b = start(&t.0, &g, json!({ "engineTuning": { "mode": "bob" } }), false);
    assert!(mtp_on(&b), "{:?}", b.args);
    let lab = start(&t.0, &g, json!({ "llamacpp": { "turbo": { "q": { "on": true, "mtp": true } } } }), false);
    assert!(mtp_on(&lab), "{:?}", lab.args);
    // Another model with an MTP head gets it on any Lamplight, where the launcher gives it (the Conductor off).
    lamplight(&t.0, "brain-engine-46b12359");
    let o = qwen35(&t.0);
    let b = start(&t.0, &o, json!({ "engineTuning": { "mode": "bob" } }), false);
    assert!(mtp_on(&b), "{:?}", b.args);
}

/// Dec 8 2026: Lamplight 0316 retired LLAMA_CKPT_LEAN, LLAMA_SPEC_WIDTH(_MAX), LLAMA_MTP_FUSE and LLAMA_MTP_CHAIN, and
/// LLAMA_MOE_LOOKAHEAD_DEPTH stays unset. The launcher sets none of them, the old guess dial included.
#[test]
fn retired_engine_keys_are_never_set() {
    let t = temp("retired");
    lamplight(&t.0, "lamplight-50b12359");
    let g = qwen35(&t.0);
    for mode in ["bob", "conductor", "hand"] {
        for extra in [
            json!({ "engineTuning": { "mode": mode } }),
            json!({ "engineTuning": { "mode": mode, "guessDial": true } }),
            json!({ "engineTuning": { "mode": mode, "guessDial": true }, "llamacpp": { "turbo": { "q": { "on": true, "mtp": true } } } }),
        ] {
            let b = start(&t.0, &g, extra.clone(), false);
            for k in lightsmith_brain::engine::extras::RETIRED_ENGINE_KEYS.iter().chain(["LLAMA_MOE_LOOKAHEAD_DEPTH"].iter()) {
                assert!(!b.tune_env.contains_key(*k), "{extra}: {k} set");
            }
        }
    }
}
