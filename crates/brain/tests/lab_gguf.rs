// Parity for the Lab's GGUF reader (src/lab_gguf.rs): every setting, every tensor and the facts the Lab shows must
// equal what Bob's own lab-gguf.js and lab-measure.js give for the same files.
//
// The fixtures are written here: GGUF headers of brains shaped like real ones (dense, made of experts, with their own
// guesser, a picture and sound reader), every value type, and files that aren't brains or end too soon. Big brains
// are stretched to their real size without writing it (engine::gguf::stretch), so they take no disk space. With a
// Bob checkout (BOB_APP only), tests/lab/node-gguf.mjs reads them with Bob's code; without one, the answers recorded
// last time (tests/golden/lab-gguf.json) stand in.
//   Record: BOB_APP=<bob>/app LIGHTSMITH_RECORD=1 cargo test --release -p lightsmith-brain --test lab_gguf
// The fixture folder is written as <ROOT>.

#[path = "support/bob.rs"]
mod bob;

use lightsmith_brain::lab_gguf::{self, ty, write_fixture, TensorSpec, W};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

const HERE: &str = env!("CARGO_MANIFEST_DIR");

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn k(s: &str, w: W) -> (String, W) {
    (s.to_string(), w)
}
fn s(x: &str) -> W {
    W::Str(x.to_string())
}
fn t(name: &str, dims: &[u64], kind: u32, offset: u64) -> TensorSpec {
    TensorSpec { name: name.into(), dims: dims.to_vec(), kind, offset }
}

/// A brain's layers of tensors, laid out one after another from offset 0 (their real sizes, as the type gives them).
fn layers(n: u64, per_layer: &[(&str, Vec<u64>, u32)], head: &[(&str, Vec<u64>, u32)], tail: &[(&str, Vec<u64>, u32)]) -> Vec<TensorSpec> {
    let mut out = vec![];
    let mut off = 0u64;
    let mut add = |name: String, dims: &Vec<u64>, kind: u32| {
        out.push(t(&name, dims, kind, off));
        let b = lab_gguf::tensor_bytes(kind, dims).unwrap_or(4096.0) as u64;
        off += b.div_ceil(32) * 32;
    };
    for (name, dims, kind) in head {
        add(name.to_string(), dims, *kind);
    }
    for i in 0..n {
        for (name, dims, kind) in per_layer {
            add(format!("blk.{i}.{name}"), dims, *kind);
        }
    }
    for (name, dims, kind) in tail {
        add(name.to_string(), dims, *kind);
    }
    out
}

/// The fixtures: (name, file, reader file or "", settings, tensors, size), and raw files written as given.
fn lay_out(root: &Path) -> Vec<Value> {
    let mut list = vec![];
    let mut brain = |name: &str, kv: Vec<(String, W)>, tensors: Vec<TensorSpec>, size: u64, mmproj: &str| {
        let f = root.join(format!("{name}.gguf"));
        write_fixture(&f, &kv, &tensors, size).unwrap();
        let mm = if mmproj.is_empty() { Value::Null } else { json!(root.join(format!("{mmproj}.gguf")).to_string_lossy()) };
        list.push(json!({ "name": name, "gguf": f.to_string_lossy(), "mmproj": mm }));
    };
    // Readers first, so the brains that name them find them.
    brain(
        "reader-both",
        vec![k("general.architecture", s("clip")), k("clip.has_vision_encoder", W::Bool(true)), k("clip.has_audio_encoder", W::Bool(true)), k("general.file_type", W::U32(1))],
        vec![t("v.patch_embd.weight", &[14, 14, 3, 1152], 1, 0), t("a.conv1d.1.weight", &[3, 128, 1280], 1, 1 << 20), t("mm.a.mlp.0.weight", &[1280, 5120], 1, 4 << 20)],
        880_000_000,
        "",
    );
    brain("reader-guess", vec![k("general.architecture", s("clip"))], vec![t("v.blk.0.attn_q.weight", &[1152, 1152], 1, 0), t("mm.0.weight", &[1152, 4096], 1, 8 << 20)], 850_000_000, "");
    brain("reader-says-no", vec![k("clip.has_vision_encoder", W::Bool(false)), k("clip.has_audio_encoder", W::U8(1))], vec![t("v.x", &[32], 0, 0), t("a.y", &[32], 0, 128)], 4096, "");
    // A dense brain, its word table also its output (no output.weight), a Q4_K_M running file of real size.
    let dense = layers(
        36,
        &[("attn_q.weight", vec![2560, 4096], 12), ("attn_k.weight", vec![2560, 1024], 12), ("attn_v.weight", vec![2560, 1024], 14), ("attn_output.weight", vec![4096, 2560], 12), ("ffn_up.weight", vec![2560, 9728], 12), ("ffn_gate.weight", vec![2560, 9728], 12), ("ffn_down.weight", vec![9728, 2560], 14), ("attn_norm.weight", vec![2560], 0)],
        &[("token_embd.weight", vec![2560, 151936], 12)],
        &[("output_norm.weight", vec![2560], 0)],
    );
    let base = |arch: &str, name: &str, ft: u32, blocks: u32| {
        vec![
            k("general.architecture", s(arch)),
            k("general.type", s("model")),
            k("general.name", s(name)),
            k("general.file_type", W::U32(ft)),
            k("general.quantization_version", W::U32(2)),
            k(&format!("{arch}.context_length"), W::U32(262144)),
            k(&format!("{arch}.block_count"), W::U32(blocks)),
            k(&format!("{arch}.rope.freq_base"), W::F32(1_000_000.0)),
            k(&format!("{arch}.attention.layer_norm_rms_epsilon"), W::F32(1e-6)),
            k("tokenizer.ggml.model", s("gpt2")),
            k("tokenizer.ggml.tokens", W::Arr(ty::STRING, ["<|endoftext|>", "<|im_start|>", "<|im_end|>", "hello"].iter().map(|x| s(x)).collect())),
            k("tokenizer.ggml.token_type", W::Arr(ty::I32, vec![W::I32(3), W::I32(3), W::I32(3), W::I32(1)])),
            k("tokenizer.ggml.merges", W::Arr(ty::STRING, vec![s("h e"), s("l l")])),
            k("tokenizer.chat_template", s("{% for m in messages %}{{ m.content }}{% endfor %}")),
        ]
    };
    brain("dense", base("qwen3", "Qwen3 4B Instruct 2507", 15, 36), dense.clone(), 2_497_281_120, "reader-both");
    // A brain of experts with its own guesser, an output of its own, a router bias and grouped experts left out.
    let mut moe_kv = base("qwen35moe", "Qwen3.6-35B-A3B", 12, 41);
    moe_kv.extend([
        k("qwen35moe.expert_count", W::U32(256)),
        k("qwen35moe.expert_used_count", W::U32(8)),
        k("qwen35moe.nextn_predict_layers", W::U32(1)),
        k("general.alignment", W::U32(64)),
        k("qwen35moe.attention.head_count_kv", W::Arr(ty::U32, (0..41).map(|i| W::U32(if i % 4 == 3 { 2 } else { 0 })).collect())),
    ]);
    let moe = layers(
        41,
        &[("attn_q.weight", vec![2048, 4096], 12), ("ffn_gate_inp.weight", vec![2048, 256], 0), ("ffn_gate_exps.weight", vec![2048, 512, 256], 11), ("ffn_up_exps.weight", vec![2048, 512, 256], 11), ("ffn_down_exps.weight", vec![512, 2048, 256], 14), ("exp_probs_b.bias", vec![256], 0)],
        &[("token_embd.weight", vec![2048, 248320], 14)],
        &[("blk.40.nextn.eh_proj.weight", vec![4096, 2048], 12), ("output.weight", vec![2048, 248320], 14)],
    );
    brain("moe", moe_kv, moe, 16_845_511_648, "reader-guess");
    // gpt-oss: MXFP4 experts (type 39), biases per expert, a file type Bob has no name for.
    let mut oss_kv = base("gpt-oss", "Gpt Oss 20b", 38, 24);
    oss_kv.extend([k("gpt-oss.expert_count", W::U32(32)), k("gpt-oss.expert_used_count", W::U32(4)), k("gpt-oss.expert_group_count", W::U32(1))]);
    let oss = layers(
        24,
        &[("ffn_gate_inp.weight", vec![2880, 32], 0), ("ffn_gate_inp.bias", vec![32], 0), ("ffn_gate_exps.weight", vec![2880, 2880, 32], 39), ("ffn_gate_exps.bias", vec![2880, 32], 0), ("ffn_up_exps.weight", vec![2880, 2880, 32], 39), ("ffn_down_exps.weight", vec![2880, 2880, 32], 39), ("attn_sinks.weight", vec![64], 0)],
        &[("token_embd.weight", vec![2880, 201088], 8)],
        &[("output.weight", vec![2880, 201088], 8)],
    );
    brain("oss", oss_kv, oss, 12_109_566_560, "");
    // A full-size brain (BF16), and an F16 one whose file type is written as text.
    brain("bf16", base("llama", "Tiny Full", 32, 2), layers(2, &[("ffn_up.weight", vec![64, 128], 30)], &[("token_embd.weight", vec![64, 1000], 30)], &[]), 1_200_000, "");
    let mut f16 = base("llama", "Text Type", 1, 2);
    f16[3] = k("general.file_type", s("1"));
    brain("f16-text", f16, layers(1, &[("x.weight", vec![32, 32], 1)], &[], &[]), 1 << 16, "reader-says-no");
    // Every value type, a repeated key, odd tensors (a type Bob doesn't know, a first size that isn't whole blocks,
    // no sizes at all), an alignment written as text and an architecture that isn't text.
    let all_kv = vec![
        k("general.architecture", W::U32(7)),
        k("7.block_count", W::U64(3)),
        k("7.expert_count", s("4")),
        k("7.expert_used_count", W::Bool(true)),
        k("general.alignment", s("16")),
        k("u8", W::U8(250)),
        k("i8", W::I8(-100)),
        k("u16", W::U16(65000)),
        k("i16", W::I16(-30000)),
        k("u32", W::U32(4_000_000_000)),
        k("i32", W::I32(-2_000_000_000)),
        k("f32", W::F32(0.1)),
        k("f32-nan", W::F32(f32::NAN)),
        k("bool-no", W::Bool(false)),
        k("u64", W::U64(1 << 50)),
        k("i64", W::I64(-(1 << 40))),
        k("f64", W::F64(-1.5e-7)),
        k("empty", s("")),
        k("utf8", s("Grüße, 世界")),
        k("arr-empty", W::Arr(ty::F64, vec![])),
        k("arr-bool", W::Arr(ty::BOOL, vec![W::Bool(true), W::Bool(false)])),
        k("arr-arr", W::Arr(ty::ARRAY, vec![W::Arr(ty::STRING, vec![s("a")]), W::Arr(ty::U16, vec![W::U16(1), W::U16(2)])])),
        k("u8", W::U8(1)),
        k("general.file_type", W::F32(1.5)),
    ];
    brain("all-types", all_kv, vec![t("blk.1.ffn_up_exps.weight", &[64, 2, 4], 30, 64), t("unknown", &[10], 77, 0), t("ragged", &[33, 2], 2, 512), t("none", &[], 0, 1024), t("blk.007.ffn_gate_inp.weight", &[64, 4], 0, 2048)], 100_000, "");
    brain("no-name", vec![], vec![], 24, "missing-reader");
    // Files that aren't brains, or end too soon.
    let raw = |name: &str, b: &[u8]| {
        std::fs::write(root.join(format!("{name}.gguf")), b).unwrap();
        json!({ "name": name, "gguf": root.join(format!("{name}.gguf")).to_string_lossy(), "mmproj": null })
    };
    list.push(raw("empty", b""));
    list.push(raw("text", b"not a brain at all"));
    let mut v1 = b"GGUF".to_vec();
    v1.extend(1u32.to_le_bytes());
    v1.extend([0u8; 16]);
    list.push(raw("v1", &v1));
    let full = lab_gguf::header_bytes(&[k("general.name", s("cut short"))], &[t("a", &[32], 0, 0)]);
    list.push(raw("cut", &full[..full.len() - 3]));
    let mut long = b"GGUF".to_vec();
    long.extend(3u32.to_le_bytes());
    long.extend(0u64.to_le_bytes());
    long.extend(1u64.to_le_bytes());
    long.extend(((1u64 << 24) + 1).to_le_bytes());
    list.push(raw("long-name", &long));
    let mut odd = b"GGUF".to_vec();
    odd.extend(3u32.to_le_bytes());
    odd.extend(0u64.to_le_bytes());
    odd.extend(1u64.to_le_bytes());
    odd.extend(1u64.to_le_bytes());
    odd.extend(b"k");
    odd.extend(13u32.to_le_bytes());
    odd.extend([0u8; 8]);
    list.push(raw("odd-type", &odd));
    let mut odd_arr = b"GGUF".to_vec();
    odd_arr.extend(3u32.to_le_bytes());
    odd_arr.extend(0u64.to_le_bytes());
    odd_arr.extend(1u64.to_le_bytes());
    odd_arr.extend(1u64.to_le_bytes());
    odd_arr.extend(b"k");
    odd_arr.extend(9u32.to_le_bytes());
    odd_arr.extend(20u32.to_le_bytes());
    odd_arr.extend(2u64.to_le_bytes());
    odd_arr.extend([0u8; 8]);
    list.push(raw("odd-array", &odd_arr));
    let mut past = b"GGUF".to_vec();
    past.extend(3u32.to_le_bytes());
    past.extend(0u64.to_le_bytes());
    past.extend(2u64.to_le_bytes());
    past.extend(1u64.to_le_bytes());
    past.extend(b"k");
    past.extend(9u32.to_le_bytes());
    past.extend(4u32.to_le_bytes());
    past.extend(1000u64.to_le_bytes());
    list.push(raw("array-past-end", &past));
    list.push(json!({ "name": "gone", "gguf": root.join("gone.gguf").to_string_lossy(), "mmproj": null }));
    list
}

fn try_it<T>(r: Result<T, String>, f: impl Fn(T) -> Value) -> Value {
    match r {
        Ok(v) => json!({ "ok": f(v) }),
        Err(e) => json!({ "error": e }),
    }
}

fn rust_side(files: &[Value]) -> Value {
    let mut out = Map::new();
    for x in files {
        let name = x["name"].as_str().unwrap();
        let gguf = x["gguf"].as_str().unwrap();
        let mmproj = x["mmproj"].as_str();
        let mut r = Map::new();
        let read = lab_gguf::read_gguf(Path::new(gguf));
        if let Ok(g) = &read {
            r.insert("facts".into(), json!({ "ok": Value::Object(lab_gguf::brain_facts(g)) }));
            r.insert("reader".into(), json!({ "ok": lab_gguf::reader_facts(g) }));
        }
        r.insert("read".into(), try_it(read, |g| g.to_json()));
        let ins = lab_gguf::inspect(gguf, mmproj);
        if let Ok(f) = &ins {
            let cuts: Vec<Value> = match f {
                Some(f) => lab_gguf::cut_sizes(f)
                    .into_iter()
                    .map(|mut c| {
                        let gb = c["gb"].as_f64().unwrap();
                        c["fit"] = json!([0.0, 8.0, 24.0].iter().map(|card| lab_gguf::fit_words(gb, *card)).collect::<Vec<_>>());
                        c
                    })
                    .collect(),
                None => vec![],
            };
            if f.is_some() {
                r.insert("cuts".into(), json!(cuts));
            }
        }
        r.insert("inspect".into(), try_it(ins, |f| f.map(Value::Object).unwrap_or(Value::Null)));
        out.insert(name.into(), Value::Object(r));
    }
    Value::Object(out)
}

/// The fixture folder as <ROOT>, with either slash after it.
fn scrub(v: &mut Value, root: &str) {
    match v {
        Value::String(s) => {
            for sep in ["/", "\\"] {
                let r = format!("{root}{sep}");
                if s.contains(&r) {
                    *s = s.replace(&r, "<ROOT>/");
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| scrub(x, root)),
        Value::Object(o) => o.values_mut().for_each(|x| scrub(x, root)),
        _ => {}
    }
}

fn diff(a: &Value, b: &Value, at: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for k in x.keys().chain(y.keys()) {
                let p = format!("{at}/{k}");
                match (x.get(k), y.get(k)) {
                    (Some(l), Some(r)) => {
                        if let Some(d) = diff(l, r, &p) {
                            return Some(d);
                        }
                    }
                    (l, r) => return Some(format!("{p}: node {l:?}, rust {r:?}")),
                }
            }
            None
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => x.iter().zip(y).enumerate().find_map(|(i, (l, r))| diff(l, r, &format!("{at}/{i}"))),
        // Numbers compare by value: Node writes 0.5 and 1 alike, serde keeps whole and fractional apart.
        (Value::Number(x), Value::Number(y)) if x.as_f64() == y.as_f64() => None,
        _ if a == b => None,
        _ => Some(format!("{at}: node {a}, rust {b}")),
    }
}

fn node_dir() -> Option<PathBuf> {
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::split_paths(&path).find(|d| d.join("node").is_file() || d.join("node.exe").is_file())
}

#[test]
fn the_lab_reads_gguf_files_as_node_does() {
    let app = bob::app("src/lab-gguf.js");
    let record = std::env::var("LIGHTSMITH_RECORD").as_deref() == Ok("1");
    assert!(!record || app.is_some(), "LIGHTSMITH_RECORD=1 needs a Bob checkout (BOB_APP)");
    let t = Temp(std::env::temp_dir().join(format!("ls-lab-gguf-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&t.0);
    std::fs::create_dir_all(&t.0).unwrap();
    let root = t.0.canonicalize().unwrap();
    let files = lay_out(&root);
    let rs = root.to_string_lossy().into_owned();
    let golden_dir = Path::new(HERE).join("tests/golden");
    let golden_file = golden_dir.join("lab-gguf.json");
    let against = bob::against(app.as_deref(), &golden_dir);
    eprintln!("lab gguf: {against}");
    let node: Value = match &app {
        Some(app) => {
            let input = root.join("files.json");
            std::fs::write(&input, serde_json::to_string_pretty(&files).unwrap()).unwrap();
            let out = root.join("out.json");
            let dir = node_dir().expect("node on the PATH (Node 20 or newer)");
            let st = Command::new(dir.join(if cfg!(windows) { "node.exe" } else { "node" }))
                .arg(Path::new(HERE).join("tests/lab/node-gguf.mjs"))
                .arg(app)
                .arg(&input)
                .arg(&out)
                .env_clear()
                .env("PATH", &dir)
                .status()
                .expect("node runs");
            assert!(st.success(), "node-gguf.mjs failed");
            let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
            scrub(&mut v, &rs);
            if record {
                bob::record(&golden_dir, app);
                std::fs::write(&golden_file, serde_json::to_string_pretty(&v).unwrap() + "\n").unwrap();
            }
            v
        }
        None => serde_json::from_str(&std::fs::read_to_string(&golden_file).expect("tests/golden/lab-gguf.json (record with BOB_APP)")).unwrap(),
    };
    let mut got = rust_side(&files);
    scrub(&mut got, &rs);
    let mut failures = vec![];
    for x in &files {
        let name = x["name"].as_str().unwrap();
        match node.get(name) {
            None => failures.push(format!("{name}: no Node answer recorded (record again)")),
            Some(want) => {
                if let Some(d) = diff(want, &got[name], "") {
                    failures.push(format!("{name}: {d}"));
                }
            }
        }
    }
    eprintln!("lab gguf: {} files compared", files.len());
    assert!(failures.is_empty(), "Rust differs from Node ({against}):\n  {}", failures.join("\n  "));
}
