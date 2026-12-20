// MTP on the engine's command line (engine/args.rs, extras::mtp_note). A model with its own MTP head uses it for every
// reply, the Conductor driving or not, and whenever anything keeps it off the load carries a note that says why.
// Dec 6 2026: Bob's launcher (ported as-is) left MTP out whenever the Conductor ran, which is the default, so Qwen 4
// never used its head and nothing said so. These tests keep that from coming back. Every model file is a small GGUF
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
        version: None,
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
/// The note saying why MTP is off (not the one saying Qwen 4's head guesses fewer words).
fn mtp_note(b: &Built) -> Option<&String> {
    b.notes.iter().find(|n| n.contains("MTP") && !n.contains("guesses 1 word"))
}
fn head_note(b: &Built) -> Option<&String> {
    b.notes.iter().find(|n| n.contains("guesses 1 word"))
}

#[test]
fn an_mtp_head_runs_while_the_conductor_drives() {
    let t = temp("cond");
    let g = qwen35(&t.0);
    for mode in [json!("conductor"), Value::Null] {
        for guppi in [false, true] {
            let b = start(&t.0, &g, json!({ "engineTuning": { "mode": mode }, "guppiDials": guppi }), false);
            assert!(mtp_on(&b), "mode {mode}, GUPPI {guppi}: {:?}", b.args);
            assert!(mtp_note(&b).is_none(), "{:?}", b.notes);
        }
    }
    let b = start(&t.0, &g, json!({ "engineTuning": { "mode": "conductor" } }), false);
    assert!(b.cond.chat > 0, "the Conductor planned this load: {:?}", b.args);
}

/// Dec 6 2026: Lamplight 12614 and 12617 crash setting up Qwen 4's head, so it stays off, with a note, Lab pick or not.
#[test]
fn qwen4_mtp_waits_for_a_fixed_engine_and_says_so() {
    let t = temp("q4");
    let g = qwen4(&t.0, true);
    for extra in [json!({}), json!({ "llamacpp": { "turbo": { "q": { "on": true, "mtp": true } } } })] {
        let b = start(&t.0, &g, extra.clone(), false);
        assert!(!mtp_on(&b), "{extra}: {:?}", b.args);
        assert!(mtp_note(&b).is_some_and(|n| n.contains("crashes when it sets up Qwen 4's MTP head")), "{extra}: {:?}", b.notes);
    }
}

#[test]
fn every_reason_mtp_is_off_is_said() {
    let t = temp("why");
    let g = qwen35(&t.0);
    let off = start(&t.0, &g, json!({ "turboEveryday": false }), false);
    assert!(!mtp_on(&off));
    assert!(mtp_note(&off).is_some_and(|n| n.contains("\"MTP for everyday models\" is off")), "{:?}", off.notes);
    let cpu = start(&t.0, &g, json!({}), true);
    assert!(!mtp_on(&cpu));
    assert!(mtp_note(&cpu).is_some_and(|n| n.contains("runs on the CPU")), "{:?}", cpu.notes);
    let hand = start(&t.0, &g, json!({ "llamacpp": { "modelArgs": { "q": ["--spec-type", "ngram-mod"] } } }), false);
    if !mtp_on(&hand) {
        assert!(mtp_note(&hand).is_some(), "{:?} {:?}", hand.args, hand.notes);
    }
}

#[test]
fn a_file_whose_mtp_layers_were_cut_says_so() {
    let t = temp("cut");
    let g = qwen4(&t.0, false);
    let b = start(&t.0, &g, json!({}), false);
    assert!(!mtp_on(&b));
    assert!(mtp_note(&b).is_some_and(|n| n.contains("removed when it was converted")), "{:?}", b.notes);
}

/// The guard: across the settings that touch speed, a model with an MTP head either runs it or says why not.
#[test]
fn mtp_is_never_dropped_without_a_word() {
    let t = temp("grid");
    for g in [qwen35(&t.0), qwen4(&t.0, true)] {
    for mode in ["conductor", "bob", "hand"] {
        for guppi in [false, true] {
            for turbo in [false, true] {
                for everyday in [Value::Null, json!(false)] {
                    for step in [Value::Null, json!(1024)] {
                        for cpu in [false, true] {
                            let b = start(&t.0, &g, json!({ "engineTuning": { "mode": mode }, "guppiDials": guppi, "turbo": turbo, "turboEveryday": everyday, "llamacpp": { "ubatch": step } }), cpu);
                            assert!(mtp_on(&b) || mtp_note(&b).is_some(), "mode {mode}, GUPPI {guppi}, turbo {turbo}, everyday {everyday}, step {step}, cpu {cpu}: {:?}", b.args);
                            // The catch-all reason means a launcher rule drops MTP that no note names: name it.
                            assert!(!mtp_note(&b).is_some_and(|n| n.contains("no note yet")), "mode {mode}, GUPPI {guppi}, turbo {turbo}, everyday {everyday}, step {step}, cpu {cpu}: {:?}", b.args);
                        }
                    }
                }
            }
        }
    }
    }
}

/// Writes the marker Lamplight's install leaves beside the engine (its release name).
fn lamplight(root: &Path, version: &str) {
    std::fs::write(root.join("home/brain-engine/bob-brainengine.json"), format!("{{\"version\":\"{version}\",\"base\":\"b12359\"}}")).unwrap();
}

/// Dec 7 2026: Lamplight up to 48 crashes setting up Qwen 4's MTP head, so it is never asked of those, whether the
/// Conductor runs or not, and whether the Lab picked MTP for it or not. Lamplight 49 carries the fix.
#[test]
fn qwen4_asks_for_its_mtp_head_only_from_lamplight_49() {
    let t = temp("q4-49");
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
    for mode in ["bob", "conductor"] {
        let b = start(&t.0, &g, json!({ "engineTuning": { "mode": mode } }), false);
        assert!(mtp_on(&b), "{mode}: {:?}", b.args);
        assert!(mtp_note(&b).is_none(), "{:?}", b.notes);
    }
    let lab = start(&t.0, &g, json!({ "llamacpp": { "turbo": { "q": { "on": true, "mtp": true } } } }), false);
    assert!(mtp_on(&lab), "{:?}", lab.args);
    // Another model with an MTP head gets it on any Lamplight, where the launcher gives it (the Conductor off).
    lamplight(&t.0, "brain-engine-46b12359");
    let o = qwen35(&t.0);
    let b = start(&t.0, &o, json!({ "engineTuning": { "mode": "bob" } }), false);
    assert!(mtp_on(&b), "{:?}", b.args);
}

/// Dec 8 2026 (owner's decision): Qwen 4 35B-A3B runs its MTP head with the Conductor, with GUPPI's dials on, and
/// with neither. It guesses 3 words with Qwen's new head (extras unit tests: the real fingerprints) and 1 with any
/// other, and says so: these test files carry an all-zero head, so they guess 1 and get the note.
#[test]
fn qwen4_mtp_runs_guppi_or_not_and_an_unrecognised_head_guesses_one_with_a_note() {
    let t = temp("q4-three");
    lamplight(&t.0, "lamplight-50b12359");
    let g = qwen4(&t.0, true);
    for extra in [
        json!({}),
        json!({ "engineTuning": { "mode": "bob" } }),
        json!({ "engineTuning": { "mode": "conductor" } }),
        json!({ "engineTuning": { "mode": "conductor" }, "guppiDials": true }),
        json!({ "engineTuning": { "mode": "conductor" }, "guppiDials": true, "llamacpp": { "ubatch": 1024 } }),
    ] {
        let b = start(&t.0, &g, extra.clone(), false);
        assert!(mtp_on(&b), "{extra}: {:?}", b.args);
        let n = b.args.windows(2).find(|w| w[0] == "--spec-draft-n-max" || w[0] == "--draft-max").map(|w| w[1].clone());
        assert_eq!(n.as_deref(), Some("1"), "{extra}: {:?}", b.args);
        assert!(mtp_note(&b).is_none(), "{extra}: {:?}", b.notes);
        assert!(head_note(&b).is_some_and(|n| n.contains("not one Lightsmith recognises")), "{extra}: {:?}", b.notes);
    }
    // A model without Qwen 4's head gets no head note.
    let o = qwen35(&t.0);
    let b = start(&t.0, &o, json!({ "engineTuning": { "mode": "conductor" } }), false);
    assert!(mtp_on(&b) && head_note(&b).is_none(), "{:?} {:?}", b.args, b.notes);
}
