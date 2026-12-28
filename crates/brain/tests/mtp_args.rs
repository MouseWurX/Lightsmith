// Qwen 4's MTP head and Lamplight (engine/args.rs, extras::mtp_engine_ready). Every model file is a small GGUF
// header in a temp folder removed when the test ends; nothing on the computer is read and no program is started.

use lightsmith_brain::engine::args::{build_args, exe_path, start_env, Built, Facts, Memory};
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
        version: None,
        container_limit: None,
        on_battery: false,
        template_dir: root.join("templates"),
    }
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
    let facts = facts(root);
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

/// Dec 27 2026: Lamplight 59 guesses repeats beside Qwen 4's MTP head, and the low-acceptance gate would pause that
/// guesser. A gate set by hand stays, and other models keep theirs.
#[test]
fn qwen4_has_no_guess_gate_from_lamplight_59() {
    let t = temp("gate");
    let g = qwen4(&t.0, true);
    let gate = |b: &Built| b.tune_env.get("LLAMA_SPEC_GATE").cloned();
    let plain = json!({ "engineTuning": { "mode": "bob" } });
    lamplight(&t.0, "lamplight-58b12359");
    assert_eq!(gate(&start(&t.0, &g, plain.clone(), false)).as_deref(), Some("0.3"));
    lamplight(&t.0, "lamplight-59b12359");
    let b = start(&t.0, &g, plain.clone(), false);
    assert!(mtp_on(&b) && gate(&b).is_none(), "{:?} {:?}", b.args, b.tune_env);
    assert_eq!(gate(&start(&t.0, &qwen35(&t.0), plain, false)).as_deref(), Some("0.3"));
}

/// Dec 28 2026: from Lamplight 60 a passed setting switches the engine's own pick off, so nothing the launcher chose
/// itself is on the command line or in the keys. 59 still gets all of it.
#[test]
fn from_lamplight_60_only_picked_settings_are_passed() {
    let t = temp("plans");
    let g = qwen4(&t.0, true);
    const TUNING: &[&str] = &[
        "-c", "-fa", "-ctk", "-ctv", "--fit", "--fit-target", "-ngl", "-b", "-ub", "--n-cpu-moe", "--moe-cache-mib", "--cache-reuse", "--cache-ram", "--spec-type", "--spec-draft-n-max", "-lv", "--load-mode", "--no-mmap",
    ];
    let on = |b: &Built| TUNING.iter().copied().filter(|f| b.args.iter().any(|a| a == f)).collect::<Vec<_>>();
    let starting = json!({ "llamacpp": { "ctx": 32768, "args": ["-fa", "on", "-ctk", "q8_0", "-ctv", "q8_0"] } });
    lamplight(&t.0, "lamplight-59b12359");
    let old = on(&start(&t.0, &g, starting.clone(), false));
    for f in ["-c", "-ctk", "--fit", "--cache-reuse", "--cache-ram", "--spec-type", "--spec-draft-n-max"] {
        assert!(old.contains(&f), "59 lost {f}: {old:?}");
    }
    lamplight(&t.0, "lamplight-60b12359");
    for extra in [starting.clone(), json!({}), json!({ "smallStepFit": true, "readingSpeed": "auto", "hotExperts": true }), json!({ "engineTuning": { "mode": "conductor" } })] {
        let b = start(&t.0, &g, extra.clone(), false);
        assert!(on(&b).is_empty(), "{extra}: {:?}", b.args);
        assert!(b.tune_env.is_empty() && b.engine_plans, "{extra}: {:?}", b.tune_env);
        // The keys the engine starts with: only the one that says passed flags are a person's.
        let mut keys = start_env(&extra, "q", None, &b, None, &Default::default(), &t.0.join("home/brain-engine/llama-server"), &facts(&t.0));
        keys.remove("LD_LIBRARY_PATH");
        assert_eq!(keys, [("LLAMA_GUPPI_HAND".to_string(), "1".to_string())].into(), "{extra}");
        for f in ["-m", "--jinja", "-np", "--slot-save-path"] {
            assert!(b.args.iter().any(|a| a == f), "{f}: {:?}", b.args);
        }
    }
    // On the processor the launcher still plans.
    assert!(on(&start(&t.0, &g, starting, true)).contains(&"-c"));
    // On built-in graphics too, and the key keeps its flags whole. 59 doesn't get the key.
    let shared = json!({ "sharedGraphics": true });
    let hand = |b: &Built| start_env(&shared, "q", None, b, None, &Default::default(), &t.0.join("home/brain-engine/llama-server"), &facts(&t.0)).contains_key("LLAMA_GUPPI_HAND");
    let b = start(&t.0, &g, shared.clone(), false);
    assert!(on(&b).contains(&"-c") && on(&b).contains(&"-ngl") && !b.engine_plans && hand(&b), "{:?}", b.args);
    lamplight(&t.0, "lamplight-59b12359");
    assert!(!hand(&start(&t.0, &g, shared.clone(), false)));
}

/// What a person picked is still passed to Lamplight 60, alone.
#[test]
fn picked_settings_reach_lamplight_60() {
    let t = temp("picked");
    let g = qwen4(&t.0, true);
    lamplight(&t.0, "lamplight-60b12359");
    let has = |extra: Value, want: &[&str]| {
        let b = start(&t.0, &g, extra, false);
        assert!(b.args.windows(want.len()).any(|w| w == want), "{want:?}: {:?}", b.args);
        b
    };
    let b = has(json!({ "sessionCtx": { "normal": 131072 }, "llamacpp": { "ctx": 131072 } }), &["-c", "131072"]);
    assert!(!b.args.contains(&"-ctk".to_string()));
    has(json!({ "brainMemType": { "q": "small" } }), &["-ctk", "q4_0"]);
    has(json!({ "readingSpeed": "faster" }), &["-ub", "2048"]);
    has(json!({ "llamacpp": { "args": ["--cache-ram", "1024"] } }), &["--cache-ram", "1024"]);
    has(json!({ "llamacpp": { "nCpuMoe": { "q": 6 } } }), &["--n-cpu-moe", "6"]);
    has(json!({ "llamacpp": { "gpuLayers": 9 } }), &["-ngl", "9"]);
    has(json!({ "turboEveryday": false }), &["--spec-type", "none"]);
    // The copy guesser is added to the model's own head, not put in its place.
    has(json!({ "copyGuess": true }), &["--spec-type", "draft-mtp,ngram-mod"]);
    let b = has(json!({ "engineTuning": { "mode": "hand", "brains": { "q": { "cacheMB": 2048, "registerRam": 1 } } } }), &["--moe-cache-mib", "2048"]);
    assert_eq!(b.tune_env.get("LLAMA_MOE_REGISTER_RAM").map(String::as_str), Some("1"));
}
