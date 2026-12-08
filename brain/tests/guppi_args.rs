// GUPPI's dials on the engine's command line (engine/guppi.rs, engine/args.rs): a batch size or context size set by
// hand pins that one dial instead of switching GUPPI off, he picks a context size when none is set, Qwen 4 stretches
// with YaRN past its native length, and with the switch off the command line is the one Bob builds. Every brain file
// is a small GGUF header in a temp folder removed when the test ends; nothing on the computer is read and no program
// is started.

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
    let d = std::env::temp_dir().join(format!("ls-guppi-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("home/brain-engine")).unwrap();
    std::fs::create_dir_all(d.join("templates")).unwrap();
    std::fs::write(d.join("home/brain-engine/llama-server"), "").unwrap();
    Temp(d)
}

/// A Qwen 4 header made for 1M tokens, 12 attention layers of 8 KV heads of 128.
fn qwen4(root: &Path) -> PathBuf {
    let p = root.join("brains/qwen4.gguf");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let kv = vec![
        ("general.architecture".to_string(), json!("qwen3")),
        ("general.name".to_string(), json!("Qwen4 35B A3B")),
        ("qwen3.context_length".to_string(), json!(1048576)),
        ("qwen3.block_count".to_string(), json!(12)),
        ("qwen3.attention.head_count_kv".to_string(), json!(8)),
        ("qwen3.attention.key_length".to_string(), json!(128)),
        ("qwen3.attention.value_length".to_string(), json!(128)),
        ("tokenizer.chat_template".to_string(), json!("{%- for message in messages %}{{- message.content }}{%- endfor %}")),
    ];
    write_fixture(&p, &kv, &[], 1 << 20).unwrap();
    p
}

fn start(root: &Path, gguf: &Path, extra: Value) -> Built {
    let r = root.to_string_lossy();
    let mut cfg = json!({
        "agentDir": format!("{r}/home"), "innDir": format!("{r}/home/inn"), "dataDir": format!("{r}/home/inn/bob"),
        "engine": "llamacpp", "gpuVramGB": 16, "models": { "bob": "q" }, "engineTuning": { "mode": "conductor" },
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
    build_args(&cfg, "q", None, false, None, 18080, &exe, &facts, &Memory::default()).unwrap()
}

fn after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).map(String::as_str)
}
/// The Conductor planned this load (its chat step is set only when it runs).
fn conductor(b: &Built) -> bool {
    b.cond.chat > 0
}

#[test]
fn a_batch_size_set_by_hand_pins_that_dial_and_guppi_says_so() {
    let t = temp("step");
    let g = qwen4(&t.0);
    // Off: Bob's way, the hand step switches the conductor off and nothing is said.
    let off = start(&t.0, &g, json!({ "llamacpp": { "ubatch": 1024, "ctx": 32768 } }));
    assert!(!conductor(&off));
    assert!(off.notes.is_empty());
    // On: the conductor runs, the step stays 1024 and is never raised for reading, and a note says so.
    let on = start(&t.0, &g, json!({ "guppiDials": true, "llamacpp": { "ubatch": 1024, "ctx": 32768 } }));
    assert!(conductor(&on), "{:?}", on.args);
    assert_eq!(after(&on.args, "-ub"), Some("1024"));
    assert_eq!((on.cond.chat, on.cond.max, on.cond.load), (1024, 1024, 1024));
    assert!(on.notes.iter().any(|n| n.contains("Batch size is set by hand to 1024")), "{:?}", on.notes);
    assert!(on.notes.iter().any(|n| n.contains("Context size is set by hand to 32K")), "{:?}", on.notes);
}

#[test]
fn guppi_picks_the_context_size_and_qwen4_stretches_with_yarn() {
    let t = temp("ctx");
    let g = qwen4(&t.0);
    // 12 layers x 8 heads x 256 numbers = 24K numbers a token; 8-bit: ~26 KB a token. 32 GiB RAM and a 16 GiB card
    // leave 42 GiB of room, a quarter of it holds 256K (6.5 GB) but not 512K.
    let on = start(&t.0, &g, json!({ "guppiDials": true }));
    assert_eq!(after(&on.args, "-c"), Some("262144"));
    assert_eq!(on.ctx, 262144);
    assert!(on.notes.iter().any(|n| n.contains("GUPPI set the context size to 256K")), "{:?}", on.notes);
    assert!(after(&on.args, "--rope-scaling").is_none());
    // A size past 1M picked by hand with Long memory on: YaRN from the native 1M.
    let long = start(&t.0, &g, json!({ "guppiDials": true, "brainCtxStretch": true, "brainCtxOn": true, "brainCtx": { "q": 4194304 } }));
    assert_eq!(after(&long.args, "-c"), Some("4194304"));
    assert_eq!(after(&long.args, "--rope-scaling"), Some("yarn"));
    assert_eq!(after(&long.args, "--rope-scale"), Some("4"));
    assert_eq!(after(&long.args, "--yarn-orig-ctx"), Some("1048576"));
    // Off: Bob's default size.
    let off = start(&t.0, &g, json!({}));
    assert_eq!(after(&off.args, "-c"), Some("32768"));
}

#[test]
fn turbo_keeps_a_kv_cache_picked_by_hand_only_with_the_dials_on() {
    let t = temp("turbo");
    let g = qwen4(&t.0);
    let pick = json!({ "turbo": true, "turboMem": "small", "brainMemType": { "q": "sharp" }, "llamacpp": { "ctx": 32768 } });
    let off = start(&t.0, &g, pick.clone());
    assert_eq!(after(&off.args, "-ctk"), Some("q4_0"));
    let mut on_cfg = pick.clone();
    on_cfg["guppiDials"] = json!(true);
    let on = start(&t.0, &g, on_cfg);
    assert_eq!(after(&on.args, "-ctk"), Some("f16"));
    assert!(on.notes.iter().any(|n| n.contains("Fast mode is on, but you picked the 16-bit KV cache")), "{:?}", on.notes);
}
