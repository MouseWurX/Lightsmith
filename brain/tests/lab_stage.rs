// Release staging (lab_stage.rs) on a made-up Lab in a temp home: a tiny GGUF with real tensor bytes, staged once
// as one file and once split into llama.cpp's standard parts (a small split size stands in for 200 GB). Checks the
// folder layout, the pedigree written inside the file, that every tensor's bytes survive, the split keys, and the
// cards. Nothing outside the temp home is read or written, and it is removed when the test ends.

use lightsmith_brain::lab_gguf::{header_bytes, read_gguf, TensorSpec, W};
use lightsmith_brain::{find, Brain, Call, Home, Machine, Reply, ROUTES};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

struct Home_ {
    root: PathBuf,
    brain: Brain,
}

impl Drop for Home_ {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn home(tag: &str, model: &Path) -> Home_ {
    let root = std::env::temp_dir().join(format!("ls-stage-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("home").join("inn").join("bob")).unwrap();
    let cfg = json!({ "ownModels": [{ "id": "own-coder", "name": "Coder 4B", "gguf": model.to_string_lossy() }], "bobModelsDir": root.join("models").to_string_lossy() });
    std::fs::write(root.join("config.json"), cfg.to_string()).unwrap();
    std::fs::write(root.join("home").join("inn").join("bob").join("settings.json"), "{}").unwrap();
    let h = Home::from_env(&|k| match k {
        "BOB_CONFIG" => Some(root.join("config.json").to_string_lossy().into()),
        "BOB_AGENT_DIR" => Some(root.join("home").to_string_lossy().into()),
        _ => None,
    })
    .unwrap();
    Home_ { root, brain: Brain::with_machine(h, Machine::test()) }
}

fn call(b: &Brain, method: &str, path: &str, body: Option<Value>) -> Reply {
    let groups: Vec<String> = ROUTES.iter().map(|r| r.group.to_string()).collect();
    let r = find(&groups, method, path).expect("a route");
    let mut c = Call::get(path);
    c.method = method.into();
    c.body = body;
    c.local = true;
    (r.handle)(b, &c)
}

fn s(k: &str, v: &str) -> (String, W) {
    (k.to_string(), W::Str(v.to_string()))
}

/// A small F32 model: word table, two layers, final norm and output, each tensor filled with its own byte.
fn model(p: &Path) -> Vec<(String, Vec<u8>)> {
    let shapes: Vec<(&str, Vec<u64>)> = vec![("token_embd.weight", vec![8, 16]), ("blk.0.attn_q.weight", vec![8, 8]), ("blk.1.attn_q.weight", vec![8, 8]), ("output_norm.weight", vec![8]), ("output.weight", vec![8, 16])];
    let mut specs = vec![];
    let mut data = vec![];
    let mut off = 0u64;
    for (i, (n, d)) in shapes.iter().enumerate() {
        let bytes = d.iter().product::<u64>() * 4;
        specs.push(TensorSpec { name: n.to_string(), dims: d.clone(), kind: 0, offset: off });
        data.push((n.to_string(), vec![i as u8 + 1; bytes as usize]));
        off = (off + bytes).div_ceil(32) * 32;
    }
    let kv = vec![
        s("general.architecture", "qwen3"),
        s("general.name", "Coder 4B"),
        s("general.license", "apache-2.0"),
        ("general.file_type".to_string(), W::U32(0)),
        s("general.source.huggingface.repository", "FineTuner/Coder-4B"),
        ("qwen3.context_length".to_string(), W::U32(40960)),
        s("tokenizer.chat_template", "{{ messages[0]['content'] }}"),
    ];
    let mut b = header_bytes(&kv, &specs);
    b.resize(b.len().div_ceil(32) * 32, 0);
    let start = b.len();
    for ((_, bytes), spec) in data.iter().zip(&specs) {
        b.resize(start + spec.offset as usize, 0);
        b.extend(bytes);
    }
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, b).unwrap();
    data
}

/// The bytes of tensor `name` in a GGUF file.
fn tensor(p: &Path, name: &str) -> Option<Vec<u8>> {
    let g = read_gguf(p).unwrap();
    let t = g.tensors.iter().find(|t| t.name == name)?;
    let all = std::fs::read(p).unwrap();
    let at = g.data_start as usize + t.offset as usize;
    Some(all[at..at + t.bytes as usize].to_vec())
}

fn wait_done(b: &Brain, folder: &str) -> Value {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let v = call(b, "GET", "/api/lab/stage", None).body;
        if let Some(r) = v["releases"].as_array().unwrap().iter().find(|r| r["folder"] == folder) {
            if r["state"] != "running" {
                return r.clone();
            }
        }
        assert!(Instant::now() < end, "staging didn't finish");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn one_file_per_version_with_its_card_and_pedigree_inside() {
    let root = std::env::temp_dir().join(format!("ls-stage-model-a-{}", std::process::id()));
    let src = root.join("coder-4b-f32.gguf");
    let data = model(&src);
    let h = home("one", &src);
    let rep = call(&h.brain, "POST", "/api/lab/stage", Some(json!({ "brains": ["own-coder"], "name": "Coder 4B GGUF", "repo": "Someone/Coder-4B-GGUF", "by": "Someone", "settings": "temperature 0.6\n- top_p 0.95" })));
    assert_eq!(rep.status, 200, "{}", rep.body);
    let r = wait_done(&h.brain, "Coder-4B-GGUF");
    assert_eq!(r["state"], "done", "{r}");
    let out = h.root.join("models").join("lab").join("stage").join("Coder-4B-GGUF");
    let staged = out.join("F32").join("coder-4b-f32.gguf");
    assert!(staged.is_file() && out.join("F32").join("README.md").is_file() && out.join("README.md").is_file() && out.join("SHA256SUMS").is_file());
    assert!(src.is_file(), "the original stays where it was");

    let g = read_gguf(&staged).unwrap();
    assert_eq!(g.meta["general.repo_url"], "https://huggingface.co/Someone/Coder-4B-GGUF");
    assert_eq!(g.meta["general.base_model.0.repo_url"], "https://huggingface.co/FineTuner/Coder-4B");
    assert_eq!(g.meta["general.name"], "Coder 4B", "keys it had stay as they were");
    assert!(!g.meta.contains_key("general.quantized_by"), "an F32 file isn't a quantization");
    for (name, bytes) in &data {
        assert_eq!(tensor(&staged, name).as_ref(), Some(bytes), "{name} survives the copy");
    }

    let sums = std::fs::read_to_string(out.join("SHA256SUMS")).unwrap();
    let sha = lightsmith_brain::hash::sha256_file(&staged).unwrap();
    assert_eq!(sums.trim(), format!("{sha}  F32/coder-4b-f32.gguf"));

    let card = std::fs::read_to_string(out.join("F32").join("README.md")).unwrap();
    for want in ["## Files", "## Pedigree", "Converted from: FineTuner/Coder-4B", "Licence: apache-2.0", "## How it was quantized", "F32 (5 tensors)", "## Recommended settings", "Trained context: 40960", "- temperature 0.6", "- top_p 0.95", "--jinja -c 32768", "## What it needs to run", "## Engines", "Unproven in our lab, as we have yet to test", "## Benchmarks", "Not measured on our hardware yet."] {
        assert!(card.contains(want), "card lacks {want:?}:\n{card}");
    }
    assert!(!card.contains(&*h.root.to_string_lossy()), "no local paths in a card");
    let top = std::fs::read_to_string(out.join("README.md")).unwrap();
    assert!(top.starts_with("---\nlicense: apache-2.0\nbase_model:\n- FineTuner/Coder-4B\n"), "{top}");
    assert!(!top.contains("base_model_relation"), "a full-size copy isn't called a quantization");
    assert!(top.contains("[F32](F32/README.md)"));

    let again = call(&h.brain, "POST", "/api/lab/stage", Some(json!({ "brains": ["own-coder"], "name": "Coder 4B GGUF" })));
    assert_eq!(again.status, 400, "a staged release is never written over");
    assert_eq!(call(&h.brain, "POST", "/api/lab/stage", Some(json!({ "brains": [], "name": "x" }))).status, 400);
    assert_eq!(call(&h.brain, "POST", "/api/lab/stage", Some(json!({ "brains": ["own-coder"], "name": "y", "repo": "not a repo" }))).status, 400);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_big_version_splits_on_clear_lines_into_standard_parts() {
    let root = std::env::temp_dir().join(format!("ls-stage-model-b-{}", std::process::id()));
    let src = root.join("coder.gguf");
    let data = model(&src);
    let h = home("split", &src);
    let rep = call(&h.brain, "POST", "/api/lab/stage", Some(json!({ "brains": ["own-coder"], "name": "Split", "splitOver": 600 })));
    assert_eq!(rep.status, 200, "{}", rep.body);
    let r = wait_done(&h.brain, "Split");
    assert_eq!(r["state"], "done", "{r}");
    let files: Vec<&str> = r["versions"][0]["files"].as_array().unwrap().iter().map(|f| f["file"].as_str().unwrap()).collect();
    assert_eq!(files, ["coder-00001-of-00003.gguf", "coder-00002-of-00003.gguf", "coder-00003-of-00003.gguf"]);
    let holds: Vec<&str> = r["versions"][0]["files"].as_array().unwrap().iter().map(|f| f["holds"].as_str().unwrap()).collect();
    assert_eq!(holds, ["Word table (token embeddings)", "Layers 0 to 1", "Output layer, final norm and other small pieces"]);

    let dir = h.root.join("models").join("lab").join("stage").join("Split").join("F32");
    let p1 = read_gguf(&dir.join(files[0])).unwrap();
    assert_eq!(p1.tensors.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["token_embd.weight"]);
    assert_eq!((p1.meta["split.no"].clone(), p1.meta["split.count"].clone(), p1.meta["split.tensors.count"].clone()), (json!(0), json!(3), json!(5)));
    assert_eq!(p1.meta["general.architecture"], "qwen3", "the first part carries every setting");
    let p2 = read_gguf(&dir.join(files[1])).unwrap();
    assert_eq!(p2.meta["split.no"], json!(1));
    assert!(!p2.meta.contains_key("general.architecture"), "later parts carry only the split keys");
    for (name, bytes) in &data {
        let got = files.iter().find_map(|f| tensor(&dir.join(f), name));
        assert_eq!(got.as_ref(), Some(bytes), "{name} is in exactly one part, whole");
    }
    let card = std::fs::read_to_string(dir.join("README.md")).unwrap();
    assert!(card.contains("standard split parts: point an engine at `coder-00001-of-00003.gguf`"));
    assert!(card.contains("System memory: llama.cpp-based engines keep the input word table off the graphics card."));
    let _ = std::fs::remove_dir_all(&root);
}
