// Release staging (the "Release staging" step of the Lab's protocol: "Gets files, card and checksums ready to
// upload"). Group "lab". Uploading itself stays with whoever publishes (the Models project, or the Publish step).
//
// For the models picked, it lays out one release folder the way the owner asked (8 Dec 2026):
//   <Lab models>/stage/<release>/README.md          the Hugging Face model card (its header builds the family tree)
//   <Lab models>/stage/<release>/<QUANT>/...         one folder per version, so a download of that folder carries
//                                                    its own README.md beside the model file(s)
//   <Lab models>/stage/<release>/SHA256SUMS          every file's checksum
// Each model file is written again, not moved: the original stays as it was. The copy carries its pedigree inside
// (general.repo_url, general.quantized_by, general.base_model.* when the file had none, lightsmith.lab.made_from),
// so a file that travels alone (LM Studio and Ollama fetch only the .gguf) still says where it came from.
//
// One file per version whenever it fits under SPLIT_OVER (Hugging Face recommends files under 200 GB). A bigger one
// is written as llama.cpp's standard split parts (<name>-00001-of-0000N.gguf, keys split.no, split.count,
// split.tensors.count), cut on clear lines: part 1 holds only the word table, the middle parts whole layers, the last
// the output layer. Every engine that reads split GGUFs loads them as one model; the version README says what each
// part holds and where it runs.
//
// The cards are built from facts only: the file's own keys, its tensor types, lab_provenance.rs (file facts and the
// saved Hugging Face ancestry), brain/data/engine-support.json (which engines define which types), and the Lab's
// own ladder measurements of that exact file. Anything not known reads as unknown or "not measured".

use crate::js::{self, get, truthy};
use crate::lab::{lab_dir, lab_models_dir};
use crate::lab_gguf::{brain_facts, read_gguf, Gguf, Tensor};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Files above this are split into parts (Hugging Face recommends files under 200 GB; its hard limit is 500 GB).
pub const SPLIT_OVER: u64 = 200_000_000_000;

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// brain/data/engine-support.json.
pub fn support_table() -> &'static Value {
    static T: std::sync::OnceLock<Value> = std::sync::OnceLock::new();
    T.get_or_init(|| serde_json::from_str(include_str!("../data/engine-support.json")).expect("engine-support.json is valid"))
}

/// A folder or file name from free text: letters, digits, "-", "_" and "."; spaces become "-".
pub fn slug(t: &str) -> String {
    let s: String = t.trim().chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect();
    let s = s.trim_matches(|c| c == '-' || c == '.').chars().take(80).collect::<String>();
    s
}

fn tensor_bytes(t: &Tensor) -> u64 {
    let b = if t.bytes.is_finite() && t.bytes > 0.0 { t.bytes } else { t.room };
    if b.is_finite() && b > 0.0 {
        b as u64
    } else {
        0
    }
}

fn layer_of(name: &str) -> Option<u64> {
    name.strip_prefix("blk.")?.split('.').next()?.parse().ok()
}

/// One file of a version: which tensors, what they are, and where an engine runs them.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub tensors: Vec<usize>,
    pub holds: String,
    pub runs: String,
}

const RUNS_ALL: &str = "Graphics card as far as it fits; llama.cpp-based engines keep the input word table in system memory.";
const RUNS_WORDS: &str = "System memory: llama.cpp-based engines keep the input word table off the graphics card.";
const RUNS_LAYERS: &str = "Graphics card as far as it fits, the rest in system memory.";
const RUNS_OUTPUT: &str = "Graphics card when every layer fits there, else system memory.";

/// How a model's tensors go into files: one part when the whole file is at most `limit` bytes, else the word table
/// alone, then whole layers packed up to `limit`, then the output layer and the other small pieces.
pub fn plan_parts(g: &Gguf, limit: u64) -> Vec<Part> {
    let total: u64 = g.tensors.iter().map(tensor_bytes).sum::<u64>() + g.data_start.max(0.0) as u64;
    if total <= limit {
        return vec![Part { tensors: (0..g.tensors.len()).collect(), holds: "The whole model".into(), runs: RUNS_ALL.into() }];
    }
    let words: Vec<usize> = (0..g.tensors.len()).filter(|i| g.tensors[*i].name.starts_with("token_embd")).collect();
    let mut layers: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    let mut rest = vec![];
    for (i, t) in g.tensors.iter().enumerate() {
        if words.contains(&i) {
            continue;
        }
        match layer_of(&t.name) {
            Some(n) => layers.entry(n).or_default().push(i),
            None => rest.push(i),
        }
    }
    let mut parts = vec![];
    if !words.is_empty() {
        parts.push(Part { tensors: words, holds: "Word table (token embeddings)".into(), runs: RUNS_WORDS.into() });
    }
    let mut cur: Vec<usize> = vec![];
    let (mut first, mut last, mut size) = (0u64, 0u64, 0u64);
    let close = |parts: &mut Vec<Part>, cur: &mut Vec<usize>, first: u64, last: u64| {
        if !cur.is_empty() {
            let holds = if first == last { format!("Layer {first}") } else { format!("Layers {first} to {last}") };
            parts.push(Part { tensors: std::mem::take(cur), holds, runs: RUNS_LAYERS.into() });
        }
    };
    for (n, idx) in layers {
        let b: u64 = idx.iter().map(|i| tensor_bytes(&g.tensors[*i])).sum();
        if !cur.is_empty() && size + b > limit {
            close(&mut parts, &mut cur, first, last);
            size = 0;
        }
        if cur.is_empty() {
            first = n;
        }
        cur.extend(idx);
        last = n;
        size += b;
    }
    close(&mut parts, &mut cur, first, last);
    if !rest.is_empty() {
        let has_out = rest.iter().any(|i| g.tensors[*i].name == "output.weight");
        let holds = if has_out { "Output layer, final norm and other small pieces" } else { "Final norm and other small pieces (the output reuses the word table)" };
        parts.push(Part { tensors: rest, holds: holds.into(), runs: RUNS_OUTPUT.into() });
    }
    parts
}

/// The file name of part `i` of `n` (llama.cpp's split naming), or `<stem>.gguf` for a single part.
pub fn part_name(stem: &str, i: usize, n: usize) -> String {
    if n <= 1 {
        format!("{stem}.gguf")
    } else {
        format!("{stem}-{:05}-of-{:05}.gguf", i + 1, n)
    }
}

const T_U16: u32 = 2;
const T_U32: u32 = 4;
const T_I32: u32 = 5;
const T_STRING: u32 = 8;

fn kv_bytes(key: &str, value: &Value, kind: u32) -> Vec<u8> {
    let mut b = (key.len() as u64).to_le_bytes().to_vec();
    b.extend(key.as_bytes());
    b.extend(kind.to_le_bytes());
    let n = value.as_f64().unwrap_or(0.0);
    match kind {
        T_U16 => b.extend((n as u16).to_le_bytes()),
        T_U32 => b.extend((n as u32).to_le_bytes()),
        T_I32 => b.extend((n as i32).to_le_bytes()),
        _ => {
            let t = value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string());
            b.extend((t.len() as u64).to_le_bytes());
            b.extend(t.as_bytes());
        }
    }
    b
}

fn align(x: u64, a: u64) -> u64 {
    if a == 0 {
        x
    } else {
        x.div_ceil(a) * a
    }
}

/// One file written: its name, size and SHA-256.
#[derive(Debug, Clone)]
pub struct Written {
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
}

/// Writes `src` again into `dir` as the parts planned, with the settings in `set` changed or added (strings, or
/// whole numbers as u32) in the first part. Nothing half-written is left when it fails.
pub fn write_parts(src: &Path, g: &Gguf, dir: &Path, stem: &str, parts: &[Part], set: &[(String, Value)], on_bytes: &mut dyn FnMut(u64)) -> Result<Vec<Written>, String> {
    let io = |e: std::io::Error| e.to_string();
    let mut sf = File::open(src).map_err(io)?;
    let alignment = if g.alignment.is_finite() && g.alignment >= 1.0 { g.alignment as u64 } else { 32 };
    let n = parts.len();
    let mut out = vec![];
    let mut made: Vec<PathBuf> = vec![];
    let res = (|| -> Result<(), String> {
        for (pi, p) in parts.iter().enumerate() {
            let mut kvs: Vec<Vec<u8>> = vec![];
            if pi == 0 {
                for kv in &g.kvs {
                    if let Some((k, v)) = set.iter().find(|(k, _)| *k == kv.key) {
                        if kv.kind == T_STRING || kv.kind == T_U32 || kv.kind == T_U16 || kv.kind == T_I32 {
                            kvs.push(kv_bytes(k, v, kv.kind));
                            continue;
                        }
                    }
                    let mut b = vec![0u8; (kv.end - kv.start) as usize];
                    sf.seek(SeekFrom::Start(kv.start)).map_err(io)?;
                    sf.read_exact(&mut b).map_err(io)?;
                    kvs.push(b);
                }
                for (k, v) in set {
                    if !g.kvs.iter().any(|kv| kv.key == *k) {
                        kvs.push(kv_bytes(k, v, if v.is_number() { T_U32 } else { T_STRING }));
                    }
                }
            } else if g.meta.contains_key("general.alignment") {
                kvs.push(kv_bytes("general.alignment", &json!(alignment), T_U32));
            }
            if n > 1 {
                kvs.push(kv_bytes("split.no", &json!(pi), T_U16));
                kvs.push(kv_bytes("split.count", &json!(n), T_U16));
                kvs.push(kv_bytes("split.tensors.count", &json!(g.tensors.len()), T_I32));
            }
            let mut head = b"GGUF".to_vec();
            head.extend(g.version.max(3).to_le_bytes());
            head.extend((p.tensors.len() as u64).to_le_bytes());
            head.extend((kvs.len() as u64).to_le_bytes());
            for k in &kvs {
                head.extend(k);
            }
            let mut off = 0u64;
            for i in &p.tensors {
                let t = &g.tensors[*i];
                head.extend((t.name.len() as u64).to_le_bytes());
                head.extend(t.name.as_bytes());
                head.extend((t.dims.len() as u32).to_le_bytes());
                for d in &t.dims {
                    head.extend(d.to_le_bytes());
                }
                head.extend(t.kind.to_le_bytes());
                head.extend(off.to_le_bytes());
                off = align(off + tensor_bytes(t), alignment);
            }
            let pad = align(head.len() as u64, alignment) as usize - head.len();
            head.extend(std::iter::repeat_n(0u8, pad));
            let name = part_name(stem, pi, n);
            let path = dir.join(&name);
            made.push(path.clone());
            let mut f = File::create(&path).map_err(io)?;
            let mut h = crate::hash::Sha256::default();
            let put = |f: &mut File, b: &[u8], h: &mut crate::hash::Sha256| -> Result<(), String> {
                f.write_all(b).map_err(io)?;
                h.update(b);
                Ok(())
            };
            put(&mut f, &head, &mut h)?;
            let mut written = head.len() as u64;
            let mut buf = vec![0u8; 16 << 20];
            for (k, i) in p.tensors.iter().enumerate() {
                let t = &g.tensors[*i];
                let len = tensor_bytes(t);
                let mut at = g.data_start as u64 + t.offset;
                let mut left = len;
                while left > 0 {
                    let take = left.min(buf.len() as u64) as usize;
                    sf.seek(SeekFrom::Start(at)).map_err(io)?;
                    sf.read_exact(&mut buf[..take]).map_err(|_| "The model file ended early while copying.".to_string())?;
                    put(&mut f, &buf[..take], &mut h)?;
                    on_bytes(take as u64);
                    at += take as u64;
                    left -= take as u64;
                }
                written += len;
                if k + 1 < p.tensors.len() {
                    let pad = align(len, alignment) - len;
                    put(&mut f, &vec![0u8; pad as usize], &mut h)?;
                    written += pad;
                }
            }
            f.sync_all().map_err(io)?;
            out.push(Written { file: name, bytes: written, sha256: h.hex() });
        }
        Ok(())
    })();
    if let Err(e) = res {
        for p in made {
            let _ = std::fs::remove_file(p);
        }
        return Err(e);
    }
    Ok(out)
}

/// The tensor types in a file with how many tensors use each, most used first.
pub fn tensor_types(g: &Gguf) -> Vec<(String, usize)> {
    let mut m: BTreeMap<String, usize> = BTreeMap::new();
    for t in &g.tensors {
        *m.entry(crate::lab_dials::type_name(t.kind)).or_default() += 1;
    }
    let mut v: Vec<(String, usize)> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v
}

fn meta_text(g: &Gguf, k: &str) -> String {
    match g.meta.get(k) {
        Some(Value::String(x)) => x.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn quantized(file_type: &str) -> bool {
    !file_type.is_empty() && !["F32", "F16", "BF16"].contains(&file_type)
}

/// The settings written into a staged file: where it lives, who quantized it, its base model when the file names
/// none, and what the Lab made it from.
pub fn stamp(g: &Gguf, facts: &Value, repo: &str, by: &str, made_from: &str, made_in_lab: bool) -> Vec<(String, Value)> {
    let mut set = vec![];
    if !repo.is_empty() {
        set.push(("general.repo_url".to_string(), json!(format!("https://huggingface.co/{repo}"))));
    }
    let ft = s(facts, "fileType");
    if !by.is_empty() && quantized(ft) && (made_in_lab || meta_text(g, "general.quantized_by").is_empty()) {
        set.push(("general.quantized_by".to_string(), json!(by)));
    }
    if !g.meta.contains_key("general.base_model.count") {
        let base = crate::lab_provenance::repo_guess(&crate::lab_provenance::from_gguf_meta(&g.meta));
        if !base.is_empty() {
            set.push(("general.base_model.count".to_string(), json!(1)));
            set.push(("general.base_model.0.name".to_string(), json!(base)));
            set.push(("general.base_model.0.repo_url".to_string(), json!(format!("https://huggingface.co/{base}"))));
        }
    }
    if !made_from.is_empty() {
        set.push(("lightsmith.lab.made_from".to_string(), json!(made_from)));
    }
    set
}

/// What one version's card needs: the model's facts, its files, and what the Lab knows about it.
pub struct Version<'a> {
    pub release: &'a str,
    pub folder: &'a str,
    pub g: &'a Gguf,
    pub facts: &'a Map<String, Value>,
    pub parts: &'a [Part],
    pub files: &'a [Written],
    /// lab_provenance's facts for the source file (`file`, `hub`), or null.
    pub provenance: &'a Value,
    pub by: &'a str,
    pub made_from: &'a str,
    pub settings: &'a str,
    /// The Lab's ladder rung for this exact file ({type, sizeGB, score, tps, ppl, kld, sameTop}), or null.
    pub measured: &'a Value,
    pub card_gb: f64,
}

fn gb(b: u64) -> String {
    format!("{:.1} GB", b as f64 / 1e9)
}

fn or_unknown(t: &str) -> String {
    if t.trim().is_empty() {
        "Unknown".into()
    } else {
        t.trim().to_string()
    }
}

fn relation_words(r: &str) -> &'static str {
    match r {
        "finetune" => "fine-tune of",
        "quantized" => "quantization of",
        "merge" => "merge of",
        "adapter" => "adapter on",
        _ => "made from (how not stated)",
    }
}

/// Engine rows for a file with these tensor types: (engine and build, runs it, basis).
pub fn engine_rows(types: &[String]) -> Vec<(String, String, String)> {
    let t = support_table();
    let known: Vec<String> = types.iter().filter(|x| !x.starts_with("type ")).cloned().collect();
    let odd: Vec<&String> = types.iter().filter(|x| x.starts_with("type ")).collect();
    t["engines"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| {
            let name = if s(e, "build").is_empty() { s(e, "name").to_string() } else { format!("{} {}", s(e, "name"), s(e, "build")) };
            let mut status = s(e, "status").to_string();
            let mut basis = s(e, "basis").to_string();
            for ty in &known {
                if let Some(x) = t["types"]["entries"].get(ty.as_str()).and_then(|x| x["engines"].get(s(e, "id"))) {
                    status = s(x, "status").to_string();
                    basis = format!("{ty}: {}", s(x, "basis"));
                }
            }
            if !odd.is_empty() && status == "shipped" {
                status = "unknown".into();
                basis = format!("This file holds tensor types Lightsmith can't name ({}).", odd.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(", "));
            }
            let runs = match status.as_str() {
                "shipped" => "Defines every type in this file (the build Lightsmith ships)".to_string(),
                "claimed" => "Supports these types, by its own account".to_string(),
                _ => "Unproven in our lab, as we have yet to test".to_string(),
            };
            (name, runs, basis)
        })
        .collect()
}

/// The README.md of one version folder.
pub fn version_readme(v: &Version) -> String {
    let f = v.facts;
    let ft = s(&Value::Object(f.clone()), "fileType").to_string();
    let arch = f.get("arch").and_then(Value::as_str).unwrap_or("");
    let params = f.get("paramsB").and_then(Value::as_f64).unwrap_or(0.0);
    let name = { let n = meta_text(v.g, "general.name"); if n.is_empty() { v.release.to_string() } else { n } };
    let types = tensor_types(v.g);
    let type_names: Vec<String> = types.iter().map(|t| t.0.clone()).collect();
    let total: u64 = v.files.iter().map(|w| w.bytes).sum();
    let mut o = String::new();
    o.push_str(&format!("# {}: {}\n\n", v.release, v.folder));
    o.push_str(&format!(
        "This folder holds the {} version of {name}{}{}. Everything in it belongs to this version: download the whole folder.\n\n",
        if ft.is_empty() { "mixed-type".to_string() } else { ft.clone() },
        if params > 0.0 { format!(", {params} B parameters") } else { String::new() },
        if arch.is_empty() { String::new() } else { format!(", architecture {arch}") }
    ));

    o.push_str("## Files\n\n| File | Holds | Runs from | Size | SHA-256 |\n|---|---|---|---|---|\n");
    for (p, w) in v.parts.iter().zip(v.files) {
        o.push_str(&format!("| {} | {} | {} | {} | `{}` |\n", w.file, p.holds, p.runs, gb(w.bytes), w.sha256));
    }
    if v.files.len() > 1 {
        o.push_str(&format!("\nThese are llama.cpp's standard split parts: point an engine at `{}` and it loads the rest as one model. Keep all parts in the same folder.\n", v.files[0].file));
    }
    o.push('\n');

    o.push_str("## Pedigree\n\n");
    let pf = &v.provenance["file"];
    let who = [s(pf, "author"), s(pf, "organization")].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(", ");
    o.push_str(&format!("- Made by: {}\n", or_unknown(&who)));
    let quant_by = { let q = meta_text(v.g, "general.quantized_by"); if v.by.is_empty() || !quantized(&ft) { q } else { v.by.to_string() } };
    o.push_str(&format!("- Quantized by: {}\n", or_unknown(&quant_by)));
    let lic = { let l = meta_text(v.g, "general.license"); if l.is_empty() { s(pf, "license").to_string() } else { l } };
    o.push_str(&format!("- Licence: {}\n", or_unknown(&lic)));
    let src = if s(pf, "sourceRepo").is_empty() { s(pf, "sourceUrl") } else { s(pf, "sourceRepo") };
    o.push_str(&format!("- Converted from: {}\n", or_unknown(src)));
    let bases: Vec<String> = pf["bases"].as_array().into_iter().flatten().map(|b| if s(b, "repo").is_empty() { s(b, "name").to_string() } else { s(b, "repo").to_string() }).filter(|x| !x.is_empty()).collect();
    o.push_str(&format!("- Base models: {}\n", if bases.is_empty() { "None listed in the file".to_string() } else { bases.join(", ") }));
    if !v.made_from.is_empty() {
        o.push_str(&format!("- Made in our Lab: {}\n", v.made_from));
    }
    let chain = v.provenance["hub"]["chain"].as_array().cloned().unwrap_or_default();
    if !chain.is_empty() {
        o.push_str(&format!("\nAncestry on Hugging Face, nearest first (looked up {}):\n\n", js::slice(s(&v.provenance["hub"], "at"), 10)));
        for c in &chain {
            if !s(c, "error").is_empty() {
                o.push_str(&format!("- {}: {}\n", s(c, "repo"), s(c, "error")));
                continue;
            }
            let bs: Vec<String> = c["bases"].as_array().into_iter().flatten().map(|b| format!("{} {}", relation_words(s(b, "relation")), s(b, "repo"))).collect();
            let what = if bs.is_empty() { "no base model listed".to_string() } else { bs.join(", ") };
            let lic = if s(c, "license").is_empty() { "unknown" } else { s(c, "license") };
            o.push_str(&format!("- {}: {what}; by {}; licence {lic}{}\n", s(c, "repo"), or_unknown(s(c, "author")), if s(c, "commit").is_empty() { String::new() } else { format!("; commit {}", js::slice(s(c, "commit"), 10)) }));
        }
    }
    o.push_str("\nLinks nobody recorded read Unknown. The same pedigree is written inside the model file.\n\n");

    o.push_str("## How it was quantized\n\n");
    o.push_str(&format!("- File type: {}\n", or_unknown(&ft)));
    o.push_str(&format!("- Tensor types in this file: {}\n", types.iter().map(|(t, n)| format!("{t} ({n} tensors)")).collect::<Vec<_>>().join(", ")));
    let im = meta_text(v.g, "quantize.imatrix.dataset");
    let im_file = meta_text(v.g, "quantize.imatrix.file");
    o.push_str(&format!(
        "- Importance matrix: {}\n\n",
        if im.is_empty() && im_file.is_empty() { "none recorded in the file".to_string() } else { format!("yes{}", if im.is_empty() { String::new() } else { format!(", from {im}") }) }
    ));

    o.push_str("## Recommended settings\n\n");
    let ctx = meta_text(v.g, &format!("{arch}.context_length"));
    if !ctx.is_empty() {
        o.push_str(&format!("- Trained context: {ctx} tokens. A smaller context uses less memory.\n"));
    }
    let tpl = !meta_text(v.g, "tokenizer.chat_template").is_empty();
    o.push_str(&format!("- Chat template: {}\n", if tpl { "built into the file (use your engine's Jinja option)" } else { "none in the file" }));
    for l in v.settings.lines().map(str::trim).filter(|l| !l.is_empty()) {
        o.push_str(&format!("- {}\n", l.trim_start_matches(['-', '*']).trim()));
    }
    o.push_str(&format!(
        "\nExample with llama.cpp:\n\n```\nllama-server -m {}{} -c {}\n```\n\n",
        v.files.first().map(|w| w.file.as_str()).unwrap_or(""),
        if tpl { " --jinja" } else { "" },
        ctx.parse::<u64>().map(|c| c.min(32768)).unwrap_or(8192)
    ));

    o.push_str("## What it needs to run\n\n");
    o.push_str(&format!("- Memory: {} of model weights, plus the context cache. To run fully on a graphics card it needs more than {} of graphics memory.\n", gb(total), gb(total)));
    let needs: Vec<String> = type_names.iter().filter_map(|t| support_table()["types"]["entries"].get(t.as_str()).map(|x| format!("{t}: {}", s(x, "needs")))).collect();
    if needs.is_empty() {
        o.push_str("- Engine: any llama.cpp-based engine whose build defines the types above. No engine or kernel changes beyond that are known to be needed.\n");
    } else {
        for n in needs {
            o.push_str(&format!("- {n}\n"));
        }
    }
    o.push_str(&format!("- Kernels: {}\n\n", s(support_table(), "kernels")));

    o.push_str("## Engines\n\n| Engine | Runs this version | Basis |\n|---|---|---|\n");
    for (e, runs, basis) in engine_rows(&type_names) {
        o.push_str(&format!("| {e} | {runs} | {basis} |\n"));
    }
    o.push('\n');

    o.push_str("## Benchmarks\n\n");
    let m = v.measured;
    if m.is_object() {
        let n = |k: &str| m.get(k).and_then(Value::as_f64).map(|x| format!("{x}")).unwrap_or_else(|| "not measured".into());
        o.push_str(&format!("Measured in our Lab on this exact file, on a {} GB graphics card:\n\n", v.card_gb));
        o.push_str("| Speed (tokens/s) | Lab test score | Surprise (perplexity) | KLD from full size | Same top word |\n|---|---|---|---|---|\n");
        o.push_str(&format!("| {} | {} | {} | {} | {} |\n\n", n("tps"), n("score"), n("ppl"), n("kld"), n("sameTop")));
    } else {
        o.push_str("Not measured on our hardware yet.\n\n");
    }
    let up = chain.last().map(|c| s(c, "repo").to_string()).filter(|r| !r.is_empty()).or_else(|| (!src.is_empty()).then(|| src.to_string()));
    if let Some(r) = up {
        o.push_str(&format!("The original makers' posted results, where they posted any: https://huggingface.co/{r}\n"));
    }
    o
}

/// The top README.md: the Hugging Face model card, with the header that builds the family tree.
pub fn top_readme(release: &str, versions: &[(String, String, u64)], base: &str, relation: &str, license: &str, by: &str) -> String {
    let mut o = String::from("---\n");
    if !license.is_empty() {
        o.push_str(&format!("license: {license}\n"));
    }
    if !base.is_empty() {
        o.push_str(&format!("base_model:\n- {base}\n"));
        if !relation.is_empty() {
            o.push_str(&format!("base_model_relation: {relation}\n"));
        }
    }
    o.push_str("tags:\n- gguf\n---\n\n");
    o.push_str(&format!("# {release}\n\n"));
    if !base.is_empty() {
        o.push_str(&format!("{} https://huggingface.co/{base}{}.\n\n", if relation == "quantized" { "GGUF quantizations of" } else { "GGUF files of" }, if by.is_empty() { String::new() } else { format!(", prepared by {by}") }));
    }
    o.push_str("Each version has its own folder. Download the whole folder: it holds the model file (or its parts) and a README with that version's pedigree, how it was quantized, recommended settings, what it needs to run, which engines run it, and benchmarks.\n\n");
    o.push_str("| Version | Files | Size |\n|---|---|---|\n");
    for (folder, files, bytes) in versions {
        o.push_str(&format!("| [{folder}]({folder}/README.md) | {files} | {} |\n", gb(*bytes)));
    }
    o.push_str("\nChecksums for every file are in SHA256SUMS.\n");
    o
}

// ---------------------------------------------------------------- the job

fn stage_state_dir(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("stage")
}

fn save(file: &Path, v: &Value) {
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(file, crate::saving::spaced(v, 1));
}

/// The ladder rung that measured this exact file, if any (<lab>/playground/*/ladder.json "files").
fn measured(cfg: &Value, path: &Path) -> Value {
    let want = js::ps(path);
    let root = lab_dir(cfg).join("playground");
    for e in std::fs::read_dir(&root).into_iter().flatten().flatten() {
        let Some(l) = js::read_json(&e.path().join("ladder.json")) else { continue };
        let Some(files) = l.get("files").and_then(Value::as_object) else { continue };
        for (ty, p) in files {
            if p.as_str() == Some(want.as_str()) {
                if let Some(r) = l["rungs"].as_array().into_iter().flatten().find(|r| s(r, "type") == ty) {
                    return r.clone();
                }
            }
        }
    }
    Value::Null
}

/// One model to stage: the Lab's brain record (`gguf`, `name`, `madeInLab`, ...) and what it was made from.
struct Pick {
    brain: Value,
    made_from: String,
}

fn run(b: &Brain, picks: Vec<Pick>, release: String, repo: String, by: String, settings: String, out: PathBuf, state_file: PathBuf, limit: u64) -> Result<Value, String> {
    let cfg = b.cfg();
    let card_gb = crate::painter::card_gb(&cfg);
    let total: u64 = picks.iter().map(|p| std::fs::metadata(s(&p.brain, "gguf")).map(|m| m.len()).unwrap_or(0)).sum();
    let mut done = 0u64;
    let mut versions = vec![];
    let mut sums = String::new();
    let (mut base, mut license, mut all_quant) = (String::new(), String::new(), true);
    let mut used: Vec<String> = vec![];
    for p in &picks {
        let src = PathBuf::from(s(&p.brain, "gguf"));
        let g = read_gguf(&src)?;
        let facts = brain_facts(&g);
        let ft = facts.get("fileType").and_then(Value::as_str).unwrap_or("").to_string();
        all_quant &= quantized(&ft);
        let mut folder = if ft.is_empty() { slug(s(&p.brain, "name")) } else { ft.clone() };
        let stem0 = folder.clone();
        let mut k = 2;
        while used.contains(&folder) {
            folder = format!("{stem0}-{k}");
            k += 1;
        }
        used.push(folder.clone());
        let dir = out.join(&folder);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let name_file = src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let prov = {
            let ff = crate::lab_provenance::from_gguf_meta(&g.meta);
            let hub = js::read_json(&lab_dir(&cfg).join("provenance").join(format!("{}.hub.json", crate::lab_provenance::slot_of(&name_file)))).unwrap_or(Value::Null);
            json!({ "file": ff, "hub": hub })
        };
        if base.is_empty() {
            base = crate::lab_provenance::repo_guess(&prov["file"]);
        }
        if license.is_empty() {
            license = meta_text(&g, "general.license");
        }
        let set = stamp(&g, &Value::Object(facts.clone()), &repo, &by, &p.made_from, truthy(get(&p.brain, "madeInLab")));
        let parts = plan_parts(&g, limit);
        let stem = { let st = src.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| folder.clone()); slug(&st) };
        let files = write_parts(&src, &g, &dir, &stem, &parts, &set, &mut |n| {
            done += n;
            if total > 0 {
                save(&state_file, &json!({ "state": "running", "release": release, "progress": (done as f64 * 100.0 / total as f64).round() }));
            }
        })?;
        let m = measured(&cfg, &src);
        let readme = version_readme(&Version {
            release: &release, folder: &folder, g: &g, facts: &facts, parts: &parts, files: &files, provenance: &prov, by: &by, made_from: &p.made_from, settings: &settings, measured: &m, card_gb,
        });
        std::fs::write(dir.join("README.md"), &readme).map_err(|e| e.to_string())?;
        for w in &files {
            sums.push_str(&format!("{}  {folder}/{}\n", w.sha256, w.file));
        }
        let bytes = files.iter().map(|w| w.bytes).sum();
        versions.push((folder, files, bytes, parts));
    }
    let rows: Vec<(String, String, u64)> = versions.iter().map(|(f, w, b, _)| (f.clone(), w.iter().map(|x| x.file.clone()).collect::<Vec<_>>().join(", "), *b)).collect();
    let top = top_readme(&release, &rows, &base, if all_quant && !base.is_empty() { "quantized" } else { "" }, &license, &by);
    std::fs::write(out.join("README.md"), &top).map_err(|e| e.to_string())?;
    std::fs::write(out.join("SHA256SUMS"), &sums).map_err(|e| e.to_string())?;
    let vs: Vec<Value> = versions
        .iter()
        .map(|(f, w, b, parts)| {
            json!({ "folder": f, "bytes": b, "files": w.iter().zip(parts.iter()).map(|(x, p)| json!({ "file": x.file, "bytes": x.bytes, "sha256": x.sha256, "holds": p.holds, "runs": p.runs })).collect::<Vec<_>>() })
        })
        .collect();
    Ok(json!({ "versions": vs }))
}

/// GET /api/lab/stage: every staged release, newest first, with its versions and cards.
pub fn get_stage(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let mut list: Vec<Value> = std::fs::read_dir(stage_state_dir(&cfg)).into_iter().flatten().flatten().filter_map(|e| js::read_json(&e.path())).filter(Value::is_object).collect();
    list.sort_by(|a, b| s(b, "at").cmp(s(a, "at")));
    Reply::ok(json!({ "releases": list }))
}

/// POST /api/lab/stage {brains: [ids], name, repo?, by?, settings?}: starts staging a release.
pub fn post_stage(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return crate::lab_jobs::not_local();
    }
    let bd = c.body.clone().unwrap_or(json!({}));
    let cfg = b.cfg();
    let release = s(&bd, "name").trim().to_string();
    let folder = slug(&release);
    if folder.is_empty() {
        return Reply::err(400, "Give the release a name.");
    }
    let repo = { let r = s(&bd, "repo").trim(); if r.is_empty() { String::new() } else { crate::lab_provenance::hf_repo_of(r) } };
    if !s(&bd, "repo").trim().is_empty() && repo.is_empty() {
        return Reply::err(400, "That isn't a Hugging Face model repo. Type it as owner/name.");
    }
    let ids: Vec<Value> = bd["brains"].as_array().cloned().unwrap_or_default();
    let made = crate::catalog::made_brains(&cfg);
    let mut picks = vec![];
    for id in &ids {
        let Some(brain) = crate::lab_plans::brain_by_id(&cfg, &b.machine, Some(id)) else { return Reply::err(400, "One of the picked models isn't in the Lab any more.") };
        if s(&brain, "gguf").is_empty() {
            return Reply::err(400, "One of the picked models has no GGUF file.");
        }
        let made_from = made.iter().find(|m| m.get("id") == Some(id)).map(|m| s(m, "fromName").to_string()).filter(|x| !x.is_empty()).map(|f| format!("from {f}")).unwrap_or_default();
        picks.push(Pick { brain, made_from });
    }
    if picks.is_empty() {
        return Reply::err(400, "Pick at least one model.");
    }
    let out = lab_models_dir(&cfg).join("stage").join(&folder);
    if out.exists() {
        return Reply::err(400, "A staged release with that name is already there. Pick another name.");
    }
    let need: u64 = picks.iter().map(|p| std::fs::metadata(s(&p.brain, "gguf")).map(|m| m.len()).unwrap_or(0)).sum();
    if let Some(free) = crate::host::disk_free(out.parent().and_then(Path::parent).unwrap_or(&out)) {
        if free < need + need / 20 + (1 << 30) {
            return Reply::err(400, &format!("Not enough room: staging writes {} and the drive has {} free.", gb(need), gb(free)));
        }
    }
    if let Err(e) = std::fs::create_dir_all(&out) {
        return Reply::err(400, &e.to_string());
    }
    let state_file = stage_state_dir(&cfg).join(format!("{folder}.json"));
    let at = js::iso_time(js::now_ms());
    let head = json!({ "release": release, "folder": folder, "where": b.machine.path_text(&out), "at": at, "repo": repo });
    let mut st = head.clone();
    st["state"] = json!("running");
    st["progress"] = json!(0);
    save(&state_file, &st);
    let limit = bd.get("splitOver").and_then(Value::as_u64).filter(|x| *x > 0).unwrap_or(SPLIT_OVER);
    let by = s(&bd, "by").trim().to_string();
    let settings = js::slice(s(&bd, "settings"), 4000);
    let twin = b.twin();
    std::thread::spawn(move || {
        let r = run(&twin, picks, release.clone(), repo, by, settings, out.clone(), state_file.clone(), limit);
        let mut end = head.clone();
        match r {
            Ok(v) => {
                end["state"] = json!("done");
                end["versions"] = v["versions"].clone();
                end["readme"] = json!(std::fs::read_to_string(out.join("README.md")).unwrap_or_default());
                let mut cards = Map::new();
                for x in v["versions"].as_array().into_iter().flatten() {
                    cards.insert(s(x, "folder").to_string(), json!(std::fs::read_to_string(out.join(s(x, "folder")).join("README.md")).unwrap_or_default()));
                }
                end["cards"] = Value::Object(cards);
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&out);
                end["state"] = json!("failed");
                end["message"] = json!(e);
            }
        }
        save(&state_file, &end);
        twin.lab.broadcast(&twin, json!({ "type": "lab-stage", "state": end["state"] }));
    });
    Reply::ok(json!({ "started": true, "folder": st["folder"] }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(part_name("m-Q4_K_M", 0, 1), "m-Q4_K_M.gguf");
        assert_eq!(part_name("m", 1, 3), "m-00002-of-00003.gguf");
        assert_eq!(slug(" Coder 4B GGUF "), "Coder-4B-GGUF");
        assert_eq!(slug("../x"), "x");
    }

    #[test]
    fn every_engine_row_is_honest() {
        let rows = engine_rows(&["Q4_K".into(), "F32".into()]);
        assert!(rows.iter().any(|r| r.0.starts_with("llama.cpp") && r.1.starts_with("Defines every type")));
        assert!(rows.iter().any(|r| r.0 == "LM Studio" && r.1 == "Unproven in our lab, as we have yet to test"));
        let odd = engine_rows(&["type 77".into()]);
        assert!(odd.iter().all(|r| !r.1.starts_with("Defines")), "a type nobody named is never claimed");
    }
}
