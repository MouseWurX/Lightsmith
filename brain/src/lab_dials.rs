// Quality dials (Lightsmith only, group "lab-dials", off by default): see where a model loses quality, part by part.
//
// The Models project's spec: Bob app/model-lab/specs/quality-dials/ (README.md, setting.schema.json,
// example-pieces.json, LAMPLIGHT.md; Bob PR 477) and the quick check (specs/quick-check.md, quick-check.json,
// quick-check/JOBS-FORMAT.md; Bob PR 472). Every part (one weight matrix) is coded once at each width and kept as a
// piece; any setting of the dials is a choice of pieces, put together into one GGUF by copying, then scored with the
// quick drift (wikitext-2 test, first 4 chunks at -c 2048, against the parent's saved odds). Sweeps lower or raise
// one cell at a time and draw the quality map. This file has the formats (the setting and its hash, the cache, the
// manifest, the pieces), resolving a setting to pieces, assembling, and the read routes; the jobs are in
// lab_dials_run.rs.
//
// Built (the spec's build step 1, plus switches): stock pieces from whole-model llama-quantize runs, per-part and
// group dials, assemble, quick drift with the bar file and its verdict, the 12 quick jobs on a button, lower-one and
// raise-one maps, cut experts through Brain Engine's live mask (0001), heal and lookup switches, Save as file, named
// runs. Waiting: WickBook and trellis pieces (the dials-cache program from Models), per-expert bits (Lamplight A2,
// A3), merged experts, word-pair table tiers (A5), the predicted map (the WickBook ladder), load-time expert skip
// (A4, used when the engine names LAMPLIGHT_EXPERT_SKIP in its --help).
//
// The cache, as the spec lays it out: <lab>/dials/<parent sha256, first 16>/ with manifest.json, pieces.json,
// pieces/stock/<TYPE>/<part>.bin, ref/quick.kld, ref/bar/<TYPE>.json, runs/<setting hash>.json,
// sweeps/<id>.json. <lab>/dials/parents.json remembers each parent file's sha256 by path, size and time, so a big
// file is read through once.

use crate::js::{self, get};
use crate::lab::lab_dir;
use crate::lab_cut::Signal;
use crate::lab_gguf::{read_gguf, Gguf, Tensor};
use crate::lab_jobs::{body, write_json};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// The stock widths the Lab makes pieces of (the spec's "common" set), with bits a weight for the list.
pub const STOCK: [(&str, f64); 6] = [("Q8_0", 8.5), ("Q6_K", 6.56), ("Q4_K", 4.5), ("Q3_K", 3.44), ("Q2_K", 2.63), ("IQ2_XXS", 2.06)];

/// The trellis widths the spec names, shown waiting until their pieces exist.
pub const TRELLIS: [&str; 3] = ["TRL2", "TRL3", "TRL4"];

/// The engine key for load-time expert skip (Lamplight ask A4). The Lab uses it when the engine's --help names it.
pub const EXPERT_SKIP: &str = "LAMPLIGHT_EXPERT_SKIP";

/// The engine keys for the word-pair table's row mask (Lamplight A11, PR 83 patch 0305): a ranked row list, and the
/// share of it kept (busiest first). Used when the engine's --help names LLAMA_TABLE_KEEP and LLAMA_TABLE_COUNT.
pub const TABLE_KEEP: &str = "LLAMA_TABLE_KEEP";
pub const TABLE_KEEP_TOP: &str = "LLAMA_TABLE_KEEP_TOP";
/// Expert groups (Lamplight A3, PR 84 patch 0307) and row tiers (A5, 0310): the keys that turn them on.
pub const EXPERT_GROUPS: &str = "LAMPLIGHT_EXPERT_GROUPS";
pub const ROW_TIERS: &str = "LAMPLIGHT_ROW_TIERS";
/// Per-row read counts of the word-pair table, written at a clean exit (Lamplight A11b): the ranking's source.
pub const TABLE_COUNT: &str = "LLAMA_TABLE_COUNT";

/// What the engine can do for the dials, read from llama-server --help.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Eng {
    /// Load-time expert skip (A4).
    pub skip: bool,
    /// The word-pair table's row mask (A11) and its row counts (A11b), both needed.
    pub tables: bool,
    /// Expert groups, up to 8 types a layer (A3).
    pub groups: bool,
    /// Row tiers for the token and word-pair tables (A5).
    pub tiers: bool,
}

impl Eng {
    pub fn of(help: Option<&str>) -> Eng {
        let has = |k: &str| help.is_some_and(|h| h.contains(k));
        Eng { skip: has(EXPERT_SKIP), tables: has(TABLE_KEEP) && has(TABLE_COUNT), groups: has(EXPERT_GROUPS), tiers: has(ROW_TIERS) }
    }
    pub fn here(b: &Brain) -> Eng {
        Eng::of(engine_help(b).as_deref())
    }
}

/// The share of the word-pair table's rows a setting keeps (tables.keep_top, 1 to 99), or None for every row.
pub fn keep_top(s: &Value) -> Option<u32> {
    js::at(s, &["tables", "keep_top"]).and_then(Value::as_f64).filter(|p| *p >= 1.0 && *p < 100.0).map(|p| p.round() as u32)
}

/// The Lamplight asks the dials wait on: (ask, what the screen gets from it).
pub const ASKS: [(&str, &str); 6] = [
    ("A1", "A file mixing stock, trellis and WickBook parts, checked against its F32 twin"),
    ("A2", "WickBook experts: bits per expert for WickBook"),
    ("A3", "Expert groups (up to 8 types): bits per expert for stock and trellis"),
    ("A4", "Load-time expert skip: cut experts save memory and count in the drift"),
    ("A5", "Row tiers for the word-pair and token tables"),
    ("A11", "Word-pair table row mask, ranked by the engine's own row counts (A11b): drop the rows seldom read"),
];

// ---------------------------------------------------------------- ggml type names

const TYPES: [(u32, &str); 30] = [
    (0, "F32"), (1, "F16"), (2, "Q4_0"), (3, "Q4_1"), (6, "Q5_0"), (7, "Q5_1"), (8, "Q8_0"), (9, "Q8_1"), (10, "Q2_K"), (11, "Q3_K"),
    (12, "Q4_K"), (13, "Q5_K"), (14, "Q6_K"), (15, "Q8_K"), (16, "IQ2_XXS"), (17, "IQ2_XS"), (18, "IQ3_XXS"), (19, "IQ1_S"), (20, "IQ4_NL"),
    (21, "IQ3_S"), (22, "IQ2_S"), (23, "IQ4_XS"), (24, "I8"), (25, "I16"), (26, "I32"), (27, "I64"), (28, "F64"), (29, "IQ1_M"), (30, "BF16"), (39, "MXFP4"),
];

pub fn type_name(kind: u32) -> String {
    TYPES.iter().find(|t| t.0 == kind).map(|t| t.1.to_string()).unwrap_or_else(|| format!("type {kind}"))
}

// ---------------------------------------------------------------- parts (the manifest)

/// One coded part: a weight matrix of the parent.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// As the spec names parts: the tensor name without ".weight" (blk.12.ffn_down, token_embd).
    pub name: String,
    pub tensor: String,
    /// blk.N.<kind> gives the kind (attn_q, ffn_down, ffn_down_exps); the tables are token, output, wordpair.
    pub kind: String,
    pub layer: Option<u32>,
    pub shape: Vec<u64>,
    /// Experts in it (a stacked expert tensor), else 0.
    pub experts: u64,
}

/// The part a tensor is, or None for what is copied from the parent as it is (norms, biases, routers).
pub fn part_of(t: &Tensor) -> Option<Part> {
    if t.dims.len() < 2 || !t.name.ends_with(".weight") {
        return None;
    }
    let name = t.name.trim_end_matches(".weight").to_string();
    let (kind, layer) = match name.as_str() {
        "token_embd" => ("token".to_string(), None),
        "output" => ("output".to_string(), None),
        n if n.starts_with("per_layer_token_embd") => ("wordpair".to_string(), None),
        n => {
            let rest = n.strip_prefix("blk.")?;
            let (l, k) = rest.split_once('.')?;
            if k.starts_with("ffn_gate_inp") || k.starts_with("exp_probs") {
                return None;
            }
            (k.to_string(), Some(l.parse::<u32>().ok()?))
        }
    };
    let experts = if kind.ends_with("_exps") { t.dims.get(2).copied().unwrap_or(0) } else { 0 };
    Some(Part { name, tensor: t.name.clone(), kind, layer, shape: t.dims.clone(), experts })
}

pub fn parts(g: &Gguf) -> Vec<Part> {
    g.tensors.iter().filter_map(part_of).collect()
}

/// The groups a part is in: attn, linattn, ffn, experts, layer:N, kind:<kind>.
pub fn groups_of(p: &Part) -> Vec<String> {
    let mut out = vec![];
    let k = p.kind.as_str();
    if k.starts_with("attn_") {
        out.push("attn".into());
    } else if k.starts_with("ssm_") || k.starts_with("linattn") {
        out.push("linattn".into());
    } else if k.ends_with("_exps") {
        out.push("experts".into());
    } else if k.starts_with("ffn_") {
        out.push("ffn".into());
    }
    if let Some(l) = p.layer {
        out.push(format!("layer:{l}"));
    }
    out.push(format!("kind:{k}"));
    out
}

// ---------------------------------------------------------------- the setting (setting.schema.json)

/// A pick: { method, type } or { method: "wickbook", bits }.
pub fn pick_ok(p: &Value) -> Result<(), String> {
    let m = js::string_or_empty(get(p, "method"));
    match m.as_str() {
        "full" => Ok(()),
        "stock" | "trellis" | "wickbook" if !js::string_or_empty(get(p, "type")).is_empty() => Ok(()),
        "wickbook" if get(p, "bits").and_then(Value::as_f64).is_some_and(|b| (1.5..=6.0).contains(&b)) => Ok(()),
        "" => Err("A pick has no method.".into()),
        "stock" | "trellis" | "wickbook" => Err(format!("A {m} pick needs a type.")),
        _ => Err(format!("A pick's method is {m}; it must be stock, trellis, wickbook or full.")),
    }
}

/// Short words for a pick ("Q4_K", "TRL3", "WickBook d4b8", "WickBook 2 bits", "Full").
pub fn pick_words(p: &Value) -> String {
    let t = js::string_or_empty(get(p, "type"));
    match js::string_or_empty(get(p, "method")).as_str() {
        "full" => "Full".into(),
        "wickbook" if t.is_empty() => format!("WickBook {} bits", js::num_text(get(p, "bits").and_then(Value::as_f64).unwrap_or(0.0))),
        "wickbook" => format!("WickBook {t}"),
        _ => t,
    }
}

/// JSON with its keys sorted at every level and no spaces.
pub fn canonical(v: &Value) -> String {
    match v {
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            let inner: Vec<String> = keys.iter().map(|k| format!("{}:{}", Value::String((*k).clone()), canonical(&m[*k]))).collect();
            format!("{{{}}}", inner.join(","))
        }
        Value::Array(a) => format!("[{}]", a.iter().map(canonical).collect::<Vec<_>>().join(",")),
        o => o.to_string(),
    }
}

/// The setting's hash: sha256 of the canonical JSON without name and note, first 16 hex.
pub fn setting_hash(s: &Value) -> String {
    let mut c = s.clone();
    if let Some(o) = c.as_object_mut() {
        o.remove("name");
        o.remove("note");
    }
    crate::hash::sha256_hex(canonical(&c).as_bytes())[..16].to_string()
}

pub fn default_base() -> Value {
    json!({ "method": "stock", "type": "Q8_0" })
}

/// The setting cleaned to the schema's shape (unknown keys dropped, version 1, the parent filled in).
pub fn clean_setting(v: Option<&Value>, parent: &str) -> Value {
    let v = v.cloned().unwrap_or(json!({}));
    let mut o = Map::new();
    o.insert("version".into(), json!(1));
    for k in ["name", "note"] {
        if let Some(t) = get(&v, k).and_then(Value::as_str).filter(|t| !t.is_empty()) {
            o.insert(k.into(), json!(t));
        }
    }
    o.insert("parent".into(), json!(parent));
    o.insert("base".into(), get(&v, "base").cloned().filter(|p| pick_ok(p).is_ok()).unwrap_or_else(default_base));
    if let Some(a) = get(&v, "groups").and_then(Value::as_array).filter(|a| !a.is_empty()) {
        o.insert("groups".into(), json!(a));
    }
    for k in ["parts", "experts", "tables"] {
        if let Some(m) = get(&v, k).and_then(Value::as_object).filter(|m| !m.is_empty()) {
            o.insert(k.into(), Value::Object(m.clone()));
        }
    }
    for k in ["heal", "lookup"] {
        if get(&v, k) == Some(&json!(true)) {
            o.insert(k.into(), json!(true));
        }
    }
    Value::Object(o)
}

/// The cut experts of a setting, per layer.
pub fn cuts(s: &Value) -> BTreeMap<u32, Vec<u32>> {
    let mut out: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for c in js::at(s, &["experts", "cut"]).and_then(Value::as_array).into_iter().flatten() {
        let (Some(l), Some(e)) = (get(c, "layer").and_then(Value::as_u64), get(c, "expert").and_then(Value::as_u64)) else { continue };
        let row = out.entry(l as u32).or_default();
        if !row.contains(&(e as u32)) {
            row.push(e as u32);
        }
    }
    out
}

/// Brain Engine's /expert-mask keep list (and the A4 keep file): every expert not cut, per layer.
pub fn keep_list(cut: &BTreeMap<u32, Vec<u32>>, experts: u64, layers: u32) -> Value {
    Value::Array((0..layers).map(|l| Value::Array((0..experts as u32).filter(|e| !cut.get(&l).is_some_and(|c| c.contains(e))).map(|e| json!(e)).collect())).collect())
}

/// The word-pair table's rows ranked busiest first from LLAMA_TABLE_COUNT's file (one little-endian u32 read count
/// a row), as LLAMA_TABLE_KEEP's .u32 list: rows read at least once by count (ties by row), then the unread rows in
/// order, so LLAMA_TABLE_KEEP_TOP's share is a share of the whole table.
pub fn table_rank(counts: &[u8]) -> Vec<u8> {
    let c: Vec<u32> = counts.chunks_exact(4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]])).collect();
    let mut read: Vec<u32> = (0..c.len() as u32).filter(|i| c[*i as usize] > 0).collect();
    read.sort_by(|a, b| c[*b as usize].cmp(&c[*a as usize]).then(a.cmp(b)));
    let unread = (0..c.len() as u32).filter(|i| c[*i as usize] == 0);
    read.into_iter().chain(unread).flat_map(|i| i.to_le_bytes()).collect()
}

/// The setting with only the base (what the bar and base drifts are measured on).
pub fn only_base(s: &Value) -> Value {
    json!({ "version": 1, "parent": get(s, "parent").cloned().unwrap_or(json!("")), "base": get(s, "base").cloned().unwrap_or_else(default_base) })
}

// ---------------------------------------------------------------- the cache

/// The cache of one parent: its folder and its index of pieces.
pub struct Cache {
    pub dir: PathBuf,
    /// pieces.json's list.
    pub pieces: Vec<Value>,
}

impl Cache {
    pub fn open(cfg: &Value, sha: &str) -> Cache {
        let dir = lab_dir(cfg).join("dials").join(&sha[..16.min(sha.len())]);
        let pieces = js::read_json_strict(&dir.join("pieces.json")).and_then(|v| v.get("pieces").and_then(Value::as_array).cloned()).unwrap_or_default();
        Cache { dir, pieces }
    }
    /// The piece of `part` for a stock, trellis or WickBook pick.
    pub fn piece(&self, part: &str, pick: &Value) -> Option<&Value> {
        let m = js::string_or_empty(get(pick, "method"));
        let t = js::string_or_empty(get(pick, "type"));
        self.pieces.iter().find(|p| get(p, "part") == Some(&json!(part)) && get(p, "method") == Some(&json!(m)) && get(p, "type") == Some(&json!(t)) && get(p, "expert").is_none())
    }
    /// How many parts have a stock piece of this type.
    pub fn have(&self, parts: &[Part], ty: &str) -> usize {
        let pick = json!({ "method": "stock", "type": ty });
        parts.iter().filter(|p| self.piece(&p.name, &pick).is_some()).count()
    }
    /// The stock types every part has a piece of, with their parts' bytes.
    pub fn whole_types(&self, parts: &[Part]) -> Vec<(String, u64)> {
        STOCK
            .iter()
            .filter(|x| !parts.is_empty() && self.have(parts, x.0) == parts.len())
            .map(|x| {
                let pick = json!({ "method": "stock", "type": x.0 });
                (x.0.to_string(), parts.iter().filter_map(|p| self.piece(&p.name, &pick)).filter_map(|x| get(x, "bytes").and_then(Value::as_u64)).sum())
            })
            .collect()
    }
    pub fn save_pieces(&self, parent: &str) -> std::io::Result<()> {
        write_json(&self.dir.join("pieces.json"), &json!({ "version": 1, "parent": parent, "pieces": self.pieces }))
    }
    fn list(&self, sub: &str) -> Vec<Value> {
        let mut v: Vec<Value> = std::fs::read_dir(self.dir.join(sub)).into_iter().flatten().flatten().filter_map(|e| js::read_json_strict(&e.path())).collect();
        v.sort_by(|a, b| js::number(get(a, "at")).partial_cmp(&js::number(get(b, "at"))).unwrap_or(std::cmp::Ordering::Equal));
        v
    }
    pub fn runs(&self) -> Vec<Value> {
        self.list("runs")
    }
    pub fn run(&self, hash: &str) -> Option<Value> {
        js::read_json_strict(&self.run_file(hash))
    }
    pub fn run_file(&self, hash: &str) -> PathBuf {
        self.dir.join("runs").join(format!("{hash}.json"))
    }
    pub fn sweeps(&self) -> Vec<Value> {
        self.list("sweeps")
    }
    pub fn bar_file(&self, ty: &str) -> PathBuf {
        self.dir.join("ref").join("bar").join(format!("{ty}.json"))
    }
    pub fn quick_odds(&self) -> PathBuf {
        self.dir.join("ref").join("quick.kld")
    }
}

/// The parent's sha256 when this file (same size and time) was fingerprinted before.
pub fn known_sha(cfg: &Value, file: &Path) -> Option<String> {
    let m = std::fs::metadata(file).ok()?;
    let at = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as f64;
    let v = js::read_json_strict(&lab_dir(cfg).join("dials").join("parents.json"))?;
    let e = v.get(js::ps(file))?;
    (js::number(get(e, "size")) == m.len() as f64 && js::number(get(e, "at")) == at).then(|| js::string_or_empty(get(e, "sha256"))).filter(|s| s.len() == 64)
}

pub fn remember_sha(cfg: &Value, file: &Path, sha: &str) -> std::io::Result<()> {
    let m = std::fs::metadata(file)?;
    let at = m.modified()?.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0);
    let f = lab_dir(cfg).join("dials").join("parents.json");
    let mut v = js::read_json_strict(&f).filter(Value::is_object).unwrap_or(json!({}));
    v[js::ps(file)] = json!({ "size": m.len(), "at": js::num(at), "sha256": sha });
    write_json(&f, &v)
}

pub fn manifest(g: &Gguf, sha: &str, file: &Path) -> Value {
    json!({
        "version": 1, "parent": sha, "file": js::ps(file), "architecture": g.meta.get("general.architecture").cloned().unwrap_or(Value::Null),
        "parts": parts(g).iter().map(|p| json!({ "name": p.name, "shape": p.shape, "kind": p.kind, "layer": p.layer, "experts": p.experts })).collect::<Vec<_>>(),
    })
}

// ---------------------------------------------------------------- the model and resolving a setting

/// A model the dials work on.
#[derive(Clone)]
pub struct Model {
    pub brain: Value,
    pub source: PathBuf,
    pub source_type: String,
    pub g: Gguf,
    pub facts: Map<String, Value>,
    pub parts: Vec<Part>,
    /// The parent's sha256, once fingerprinted.
    pub sha: Option<String>,
}

impl Model {
    pub fn cache(&self, cfg: &Value) -> Option<Cache> {
        self.sha.as_ref().map(|s| Cache::open(cfg, s))
    }
    pub fn layers(&self) -> u32 {
        js::number(self.facts.get("layers")).max(0.0) as u32
    }
    pub fn experts(&self) -> u64 {
        js::number(self.facts.get("experts")).max(0.0) as u64
    }
    pub fn name(&self) -> String {
        js::string_or_empty(get(&self.brain, "name"))
    }
}

pub fn model(b: &Brain, id: Option<&Value>) -> Result<Model, String> {
    let cfg = b.cfg();
    let brain = crate::lab_plans::brain_by_id(&cfg, &b.machine, id.filter(|v| v.is_string())).ok_or("Choose a model.")?;
    let source = PathBuf::from(js::string_or_empty(get(&brain, "gguf")));
    let g = read_gguf(&source)?;
    let facts = crate::lab_gguf::brain_facts(&g);
    let source_type = js::string_or_empty(facts.get("fileType")).to_uppercase();
    if facts.get("fullSize") != Some(&json!(true)) {
        return Err(format!("The dials start from the full-size file (BF16, F16 or F32), the parent every piece is coded from; this one is {}.", if source_type.is_empty() { "of an unknown type".into() } else { source_type }));
    }
    let sha = known_sha(&cfg, &source);
    let parts = parts(&g);
    Ok(Model { brain, source, source_type, g, facts, parts, sha })
}

/// Where one tensor's bytes come from.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub file: PathBuf,
    /// Where its bytes start in that file.
    pub start: u64,
    pub bytes: u64,
    pub kind: u32,
}

/// A setting worked out against the model and its cache.
#[derive(Clone, Debug)]
pub struct Plan {
    /// Per tensor of the parent, in order.
    pub sources: Vec<Source>,
    /// The pick each part resolved to, by part name.
    pub picks: BTreeMap<String, Value>,
    /// The coded parts' bytes and the whole file's tensor bytes (cut experts left out when the engine skips them).
    pub part_bytes: u64,
    pub bytes: u64,
    pub weights: f64,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub cut: BTreeMap<u32, Vec<u32>>,
    /// Pick words that have no piece yet.
    pub missing: Vec<String>,
}

impl Plan {
    pub fn bits_per_weight(&self) -> f64 {
        if self.weights > 0.0 { js::round(self.bytes as f64 * 8.0 / self.weights * 100.0) / 100.0 } else { 0.0 }
    }
}

fn parent_source(m: &Model, t: &Tensor) -> Source {
    let bytes = crate::lab_gguf::tensor_bytes(t.kind, &t.dims).unwrap_or(t.room) as u64;
    Source { file: m.source.clone(), start: m.g.data_start as u64 + t.offset, bytes, kind: t.kind }
}

/// Resolves every part to one piece: the base, then groups (later ones win), then the tables, then parts.
pub fn plan(cfg: &Value, m: &Model, s: &Value, eng: Eng) -> Plan {
    let skip = eng.skip;
    let mut p = Plan { sources: vec![], picks: BTreeMap::new(), part_bytes: 0, bytes: 0, weights: 0.0, problems: vec![], notes: vec![], cut: cuts(s), missing: vec![] };
    let cache = m.cache(cfg);
    if cache.is_none() {
        p.problems.push("Fill the pieces first: the first fill reads the model once to fingerprint it.".into());
    }
    let base = get(s, "base").cloned().unwrap_or_else(default_base);
    if let Err(e) = pick_ok(&base) {
        p.problems.push(format!("The base: {e}"));
    }
    let groups: Vec<(String, Value)> = get(s, "groups").and_then(Value::as_array).into_iter().flatten().map(|g| (js::string_or_empty(get(g, "group")), get(g, "pick").cloned().unwrap_or(Value::Null))).collect();
    for (g, pk) in &groups {
        if let Err(e) = pick_ok(pk) {
            p.problems.push(format!("Group {g}: {e}"));
        }
    }
    let part_picks = get(s, "parts").and_then(Value::as_object).cloned().unwrap_or_default();
    for (name, pk) in &part_picks {
        if !m.parts.iter().any(|x| &x.name == name) {
            p.problems.push(format!("{name} isn't a part of this model."));
        } else if let Err(e) = pick_ok(pk) {
            p.problems.push(format!("{name}: {e}"));
        }
    }
    let tables = get(s, "tables").cloned().unwrap_or(Value::Null);
    if js::at(&tables, &["wordpair"]).and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
        p.problems.push("Word-pair table tiers need Lamplight's row tiers (ask A5). Until then, set the table like any other part.".into());
    }
    if keep_top(s).is_some() && !m.parts.iter().any(|x| x.kind == "wordpair") {
        p.problems.push("This model has no word-pair table.".into());
    } else if keep_top(s).is_some() && !eng.tables {
        p.problems.push("Dropping word-pair table rows needs a Lamplight whose llama-server --help names LLAMA_TABLE_KEEP and LLAMA_TABLE_COUNT (asks A11, A11b; Lamplight PR 83). Until a release has them, keep every row.".into());
    }
    let experts = get(s, "experts").cloned().unwrap_or(Value::Null);
    if js::at(&experts, &["bits"]).and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
        p.problems.push("Bits per expert need Lamplight's expert groups or WickBook experts (asks A2, A3).".into());
    }
    if js::at(&experts, &["merge"]).and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
        p.problems.push("Merged experts are coded by the dials-cache program from the Models project, which isn't in the Lab yet.".into());
    }
    if !p.cut.is_empty() {
        let used = js::number(m.facts.get("used")).max(1.0) as usize;
        for (l, c) in &p.cut {
            if (m.experts() as usize).saturating_sub(c.len()) < used {
                p.problems.push(format!("Layer {l} would keep fewer experts than the {used} each word uses."));
            }
            if c.iter().any(|e| *e as u64 >= m.experts()) || *l >= m.layers() {
                p.problems.push(format!("Layer {l} cuts an expert this model doesn't have."));
            }
        }
        p.notes.push(if skip {
            "Cut experts are skipped at load (LAMPLIGHT_EXPERT_SKIP), so the drift and the size count the cut.".into()
        } else {
            "Cut experts reach the jobs through Brain Engine's live mask. The drift is measured without the cut until Lamplight's load-time skip (ask A4), and the size still holds their bytes.".into()
        });
    }
    if get(s, "heal") == Some(&json!(true)) {
        p.problems.push("No healed copy of this setting exists yet. Heal applies to trellis and WickBook parts and waits on their pieces and the Models heal recipe.".into());
    }
    for t in &m.g.tensors {
        let n: f64 = t.dims.iter().map(|d| *d as f64).product();
        p.weights += n;
        let Some(part) = part_of(t) else {
            let src = parent_source(m, t);
            p.bytes += src.bytes;
            p.sources.push(src);
            continue;
        };
        let groups_in = groups_of(&part);
        let mut pick = base.clone();
        for (g, pk) in &groups {
            if groups_in.contains(g) {
                pick = pk.clone();
            }
        }
        let table = match part.kind.as_str() {
            "token" => get(&tables, "token"),
            "output" => get(&tables, "output"),
            _ => None,
        };
        if let Some(tp) = table.filter(|x| pick_ok(x).is_ok()) {
            pick = tp.clone();
        }
        if let Some(pk) = part_picks.get(&part.name) {
            pick = pk.clone();
        }
        let src = if get(&pick, "method") == Some(&json!("full")) {
            Some(parent_source(m, t))
        } else {
            cache.as_ref().and_then(|c| c.piece(&part.name, &pick).map(|x| (c, x))).map(|(c, x)| Source {
                file: c.dir.join(js::string_or_empty(get(x, "path"))),
                start: 0,
                bytes: get(x, "bytes").and_then(Value::as_u64).unwrap_or(0),
                kind: get(x, "ggml_id").and_then(Value::as_u64).unwrap_or(0) as u32,
            })
        };
        let src = match src {
            Some(x) => x,
            None => {
                let w = pick_words(&pick);
                if !p.missing.contains(&w) {
                    p.missing.push(w);
                }
                parent_source(m, t)
            }
        };
        let mut bytes = src.bytes;
        if skip && part.experts > 0 {
            let gone = part.layer.and_then(|l| p.cut.get(&l)).map(Vec::len).unwrap_or(0) as u64;
            bytes = bytes / part.experts * (part.experts - gone.min(part.experts));
        }
        p.part_bytes += bytes;
        p.bytes += bytes;
        p.picks.insert(part.name.clone(), pick);
        p.sources.push(src);
    }
    if !p.missing.is_empty() && cache.is_some() {
        p.problems.push(format!("Fill these pieces first: {}.", p.missing.join(", ")));
    }
    p
}

// ---------------------------------------------------------------- assembling a file from the pieces

fn put_str(b: &mut Vec<u8>, s: &str) {
    b.extend((s.len() as u64).to_le_bytes());
    b.extend(s.as_bytes());
}

/// Writes the assembled GGUF: the parent's keys (its file type left out, the setting's hash written as
/// lightsmith.dials) and every tensor copied from its source. With `with_setting`, writes <out>.dials.json beside it
/// (Save as file). Stop leaves no half file.
pub fn assemble(m: &Model, p: &Plan, setting: &Value, out: &Path, with_setting: bool, stop: &Signal) -> Result<(), String> {
    let src = &m.g;
    let mut f = std::fs::File::open(&m.source).map_err(|e| e.to_string())?;
    let mut head = Vec::with_capacity(1 << 20);
    head.extend(b"GGUF");
    head.extend(3u32.to_le_bytes());
    head.extend((src.tensors.len() as u64).to_le_bytes());
    let kvs: Vec<_> = src.kvs.iter().filter(|k| k.key != "general.file_type" && k.key != "lightsmith.dials").collect();
    head.extend((kvs.len() as u64 + 1).to_le_bytes());
    for k in kvs {
        let mut raw = vec![0u8; (k.end - k.start) as usize];
        f.seek(SeekFrom::Start(k.start)).and_then(|_| f.read_exact(&mut raw)).map_err(|e| e.to_string())?;
        head.extend(raw);
    }
    put_str(&mut head, "lightsmith.dials");
    head.extend(crate::lab_gguf::ty::STRING.to_le_bytes());
    put_str(&mut head, &setting_hash(setting));
    let align = (src.alignment as u64).max(1);
    let mut off = 0u64;
    let mut places = vec![];
    for (t, s) in src.tensors.iter().zip(&p.sources) {
        put_str(&mut head, &t.name);
        head.extend((t.dims.len() as u32).to_le_bytes());
        for d in &t.dims {
            head.extend(d.to_le_bytes());
        }
        head.extend(s.kind.to_le_bytes());
        head.extend(off.to_le_bytes());
        places.push(off);
        off = (off + s.bytes).div_ceil(align) * align;
    }
    head.resize((head.len() as u64).div_ceil(align) as usize * align as usize, 0);
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let part = out.with_extension("gguf.part");
    let res = (|| -> Result<(), String> {
        let mut w = std::io::BufWriter::with_capacity(8 << 20, std::fs::File::create(&part).map_err(|e| e.to_string())?);
        w.write_all(&head).map_err(|e| e.to_string())?;
        let mut at = 0u64;
        let mut buf = vec![0u8; 8 << 20];
        for (s, place) in p.sources.iter().zip(&places) {
            if stop.aborted() {
                return Err(crate::lab_cut::STOPPED.into());
            }
            if *place > at {
                w.write_all(&vec![0u8; (*place - at) as usize]).map_err(|e| e.to_string())?;
                at = *place;
            }
            let mut r = std::fs::File::open(&s.file).map_err(|e| format!("{}: {e}", js::ps(&s.file)))?;
            r.seek(SeekFrom::Start(s.start)).map_err(|e| e.to_string())?;
            let mut left = s.bytes;
            while left > 0 {
                let n = left.min(buf.len() as u64) as usize;
                r.read_exact(&mut buf[..n]).map_err(|e| format!("{}: {e}", js::ps(&s.file)))?;
                w.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                left -= n as u64;
            }
            at += s.bytes;
        }
        w.flush().map_err(|e| e.to_string())?;
        Ok(())
    })();
    match res {
        Ok(()) => {
            std::fs::rename(&part, out).map_err(|e| e.to_string())?;
            if with_setting {
                write_json(&PathBuf::from(format!("{}.dials.json", js::ps(out))), &json!({ "hash": setting_hash(setting), "setting": setting })).map_err(|e| e.to_string())?;
            }
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

/// Cuts every part's tensor out of a whole-model file (one llama-quantize run) into pieces/stock/<TYPE>/<part>.bin
/// and adds them to the index. Answers how many pieces were added.
pub fn cut_pieces(cache: &mut Cache, whole: &Path, ty: &str, stop: &Signal) -> Result<usize, String> {
    let g = read_gguf(whole)?;
    let mut f = std::fs::File::open(whole).map_err(|e| e.to_string())?;
    let mut n = 0;
    for t in &g.tensors {
        if stop.aborted() {
            return Err(crate::lab_cut::STOPPED.into());
        }
        let Some(part) = part_of(t) else { continue };
        let rel = format!("pieces/stock/{ty}/{}.bin", part.name);
        let bytes = crate::lab_gguf::tensor_bytes(t.kind, &t.dims).unwrap_or(t.room) as u64;
        let mut data = vec![0u8; bytes as usize];
        f.seek(SeekFrom::Start(g.data_start as u64 + t.offset)).and_then(|_| f.read_exact(&mut data)).map_err(|e| e.to_string())?;
        let file = cache.dir.join(&rel);
        if let Some(d) = file.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(&file, &data).map_err(|e| e.to_string())?;
        cache.pieces.retain(|x| !(get(x, "part") == Some(&json!(part.name)) && get(x, "method") == Some(&json!("stock")) && get(x, "type") == Some(&json!(ty))));
        cache.pieces.push(json!({ "part": part.name, "method": "stock", "type": ty, "path": rel, "ggml_type": type_name(t.kind), "ggml_id": t.kind, "shape": t.dims, "bytes": bytes, "sha256": crate::hash::sha256_hex(&data) }));
        n += 1;
    }
    Ok(n)
}

// ---------------------------------------------------------------- the engine

/// Whether the engine's --help names the load-time expert skip key.
pub fn engine_skips(help: Option<&str>) -> bool {
    help.is_some_and(|h| h.contains(EXPERT_SKIP))
}

pub fn engine_help(b: &Brain) -> Option<String> {
    let t = crate::lab_view::tool(&b.cfg(), &b.machine, "llama-server");
    if !t.found {
        return None;
    }
    crate::engine::help_text(&t.path)
}

// ---------------------------------------------------------------- the bar file

/// The bar file for a size (quick-check.md): the stock type with every piece made whose parts are nearest in size
/// at or above the candidate's, else the biggest, with its quick result when it was measured.
pub fn bar_for(c: &Cache, parts: &[Part], part_bytes: u64) -> Value {
    let mut types = c.whole_types(parts);
    types.sort_by_key(|x| x.1);
    let pick = types.iter().find(|x| x.1 >= part_bytes).or(types.last());
    match pick {
        Some((t, sum)) => json!({ "type": t, "partBytes": sum, "result": js::read_json_strict(&c.bar_file(t)).unwrap_or(Value::Null) }),
        None => Value::Null,
    }
}

// ---------------------------------------------------------------- the routes

fn spec_state(cfg: &Value, id: &str) -> Value {
    match crate::lab_spec::spec(cfg, id) {
        Ok(s) => json!({ "ready": s.ready, "waiting": if s.ready { Value::Null } else { json!(s.waiting) } }),
        Err(e) => json!({ "ready": false, "waiting": e }),
    }
}

pub fn plan_view(p: &Plan) -> Value {
    json!({
        "bytes": p.bytes, "partBytes": p.part_bytes, "sizeGB": js::num(js::round(p.bytes as f64 / GB * 100.0) / 100.0), "bitsPerWeight": js::num(p.bits_per_weight()),
        "problems": p.problems, "notes": p.notes, "missing": p.missing,
        "picks": p.picks.iter().map(|(k, v)| (k.clone(), json!(pick_words(v)))).collect::<Map<String, Value>>(),
    })
}

/// What the quick jobs can run: the listed ids found in the held-out file as one-prompt jobs with a check. The 12
/// are tool jobs (JOBS-FORMAT.md), which wait for a tool-job runner; until then the quick check is drift only and
/// says "jobs not run".
pub fn quick_jobs_view(cfg: &Value) -> Value {
    let dir = lab_dir(cfg);
    let qc = crate::lab_quality::quick_check(&dir);
    let ids = crate::lab_quality::quick_ids(&qc);
    let (pack, missing) = crate::lab_quality::quick_pack(&dir, &ids);
    json!({ "ids": ids, "missing": missing, "runnable": pack["count"], "toolJobs": crate::lab_quality::quick_tool_jobs(&dir, &ids), "runner": false,
            "version": qc.get("version").cloned().unwrap_or(Value::Null) })
}

/// POST /api/lab/dials { model, setting }: the models to choose from, or one model's dials.
pub fn view(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let bd = body(c);
    let choices: Vec<Value> = crate::lab::lab_brains(&cfg, &b.machine)
        .into_iter()
        .filter_map(|x| {
            let f = crate::lab_view::inspect(&x).ok().flatten()?;
            (f.get("fullSize") == Some(&json!(true))).then(|| json!({ "id": x["id"], "name": x["name"], "fileType": f.get("fileType").cloned().unwrap_or(Value::Null), "sizeGB": f.get("sizeGB").cloned().unwrap_or(Value::Null) }))
        })
        .collect();
    if get(&bd, "model").is_none_or(|v| !v.is_string() || v == "") {
        return Reply::ok(json!({ "models": choices }));
    }
    let m = match model(b, get(&bd, "model")) {
        Ok(m) => m,
        Err(e) => return Reply::ok(json!({ "models": choices, "problem": e })),
    };
    let eng = Eng::here(b);
    let sha = m.sha.clone().unwrap_or_default();
    let setting = clean_setting(get(&bd, "setting"), &sha);
    let p = plan(&cfg, &m, &setting, eng);
    let cache = m.cache(&cfg);
    let hash = setting_hash(&setting);
    let pieces: Vec<Value> = STOCK
        .iter()
        .map(|(t, bits)| json!({ "method": "stock", "type": t, "bits": bits, "have": cache.as_ref().map(|c| c.have(&m.parts, t)).unwrap_or(0), "of": m.parts.len() }))
        .chain(TRELLIS.iter().map(|t| json!({ "method": "trellis", "type": t, "have": 0, "of": m.parts.len() })))
        .collect();
    let usage = crate::lab_usage::read_peek(&cfg, &m.brain).and_then(|v| v.get("total").cloned());
    let tools = |n: &str| crate::lab_view::tool(&cfg, &b.machine, n).found;
    Reply::ok(json!({
        "models": choices,
        "model": { "id": m.brain["id"], "name": m.brain["name"], "fileType": m.source_type, "sizeGB": m.facts.get("sizeGB").cloned().unwrap_or(Value::Null),
                   "experts": m.experts(), "used": m.facts.get("used").cloned().unwrap_or(json!(0)), "layers": m.layers(), "arch": m.facts.get("arch").cloned().unwrap_or(Value::Null),
                   "parent": if sha.is_empty() { Value::Null } else { json!(sha) } },
        "parts": m.parts.iter().map(|p| json!({ "name": p.name, "kind": p.kind, "layer": p.layer, "experts": p.experts })).collect::<Vec<_>>(),
        "pieces": pieces,
        "specs": { "cache": spec_state(&cfg, "dials-cache"), "heal": spec_state(&cfg, "heal") },
        "asks": ASKS.iter().map(|(id, what)| json!({ "id": id, "what": what, "here": match *id { "A3" => eng.groups, "A4" => eng.skip, "A5" => eng.tiers, "A11" => eng.tables, _ => false } })).collect::<Vec<_>>(),
        "usage": usage.unwrap_or(Value::Null),
        "tools": { "quantize": tools("llama-quantize"), "perplexity": tools("llama-perplexity"), "imatrix": tools("llama-imatrix"), "server": tools("llama-server") },
        "quickJobs": quick_jobs_view(&cfg),
        "setting": setting, "hash": hash,
        "plan": plan_view(&p),
        "run": cache.as_ref().and_then(|c| c.run(&hash)).unwrap_or(Value::Null),
        "runs": cache.as_ref().map(|c| c.runs()).unwrap_or_default(),
        "sweeps": cache.as_ref().map(|c| c.sweeps()).unwrap_or_default(),
        "bar": cache.as_ref().map(|c| bar_for(c, &m.parts, p.part_bytes)).unwrap_or(Value::Null),
        "busy": b.lab.busy(),
    }))
}

/// POST /api/lab/dials/estimate { model, setting }: size, bits a weight, problems, the bar file, and the saved run
/// of this setting if it was measured. From the headers and the index alone: fast enough for every dial move.
pub fn estimate(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let cfg = b.cfg();
    let m = match model(b, get(&bd, "model")) {
        Ok(m) => m,
        Err(e) => return Reply::err(400, &e),
    };
    let setting = clean_setting(get(&bd, "setting"), m.sha.as_deref().unwrap_or(""));
    let p = plan(&cfg, &m, &setting, Eng::here(b));
    let hash = setting_hash(&setting);
    let cache = m.cache(&cfg);
    let mut v = plan_view(&p);
    v["hash"] = json!(hash);
    v["run"] = cache.as_ref().and_then(|c| c.run(&hash)).unwrap_or(Value::Null);
    v["bar"] = cache.as_ref().map(|c| bar_for(c, &m.parts, p.part_bytes)).unwrap_or(Value::Null);
    Reply::ok(v)
}

/// POST /api/lab/dials/name { model, hash, name }: names a measured setting (or clears its name).
pub fn name(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let cfg = b.cfg();
    let m = match model(b, get(&bd, "model")) {
        Ok(m) => m,
        Err(e) => return Reply::err(400, &e),
    };
    let Some(cache) = m.cache(&cfg) else { return Reply::err(400, "Nothing has been measured for this model yet.") };
    let hash = js::string_or_empty(get(&bd, "hash"));
    if hash.len() != 16 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Reply::err(400, "That isn't a setting's hash.");
    }
    let Some(mut run) = cache.run(&hash) else { return Reply::err(400, "That setting hasn't been measured.") };
    let n = js::slice(js::trim(&js::string_or_empty(get(&bd, "name"))), 80);
    if n.is_empty() {
        if let Some(o) = run.as_object_mut() {
            o.remove("name");
        }
    } else {
        run["name"] = json!(n);
    }
    match write_json(&cache.run_file(&hash), &run) {
        Ok(()) => Reply::ok(run),
        Err(e) => Reply::err(500, &e.to_string()),
    }
}

/// POST /api/lab/dials/clear { model }: frees the disk: the pieces and the quick reference odds. The runs, the bar
/// results, the sweeps and the manifest stay.
pub fn clear(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return crate::lab_jobs::not_local();
    }
    if b.lab.job().is_some_and(|j| j.kind.starts_with("dials")) {
        return Reply::err(400, "A dials job is running. Stop it first.");
    }
    let bd = body(c);
    let cfg = b.cfg();
    let m = match model(b, get(&bd, "model")) {
        Ok(m) => m,
        Err(e) => return Reply::err(400, &e),
    };
    let Some(mut cache) = m.cache(&cfg) else { return Reply::ok(json!({ "cleared": true })) };
    let _ = std::fs::remove_dir_all(cache.dir.join("pieces"));
    let _ = std::fs::remove_dir_all(cache.dir.join("work"));
    let _ = std::fs::remove_file(cache.quick_odds());
    cache.pieces.clear();
    let _ = cache.save_pieces(m.sha.as_deref().unwrap_or(""));
    Reply::ok(json!({ "cleared": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(name: &str, dims: &[u64]) -> Tensor {
        Tensor { name: name.into(), dims: dims.to_vec(), kind: 1, offset: 0, room: 0.0, bytes: 0.0 }
    }

    #[test]
    fn parts_kinds_and_groups() {
        let p = part_of(&t("blk.3.attn_q.weight", &[8, 8])).unwrap();
        assert_eq!((p.name.as_str(), p.kind.as_str(), p.layer), ("blk.3.attn_q", "attn_q", Some(3)));
        assert_eq!(groups_of(&p), ["attn", "layer:3", "kind:attn_q"]);
        let e = part_of(&t("blk.3.ffn_up_exps.weight", &[8, 4, 16])).unwrap();
        assert_eq!((e.experts, groups_of(&e)[0].as_str()), (16, "experts"));
        assert_eq!(groups_of(&part_of(&t("blk.1.ffn_down_shexp.weight", &[8, 4])).unwrap())[0], "ffn");
        assert_eq!(groups_of(&part_of(&t("blk.1.ssm_out.weight", &[8, 4])).unwrap())[0], "linattn");
        assert!(part_of(&t("blk.3.ffn_gate_inp.weight", &[8, 4])).is_none());
        assert!(part_of(&t("blk.3.attn_norm.weight", &[8])).is_none());
        assert_eq!(part_of(&t("token_embd.weight", &[8, 16])).unwrap().kind, "token");
        assert_eq!(part_of(&t("per_layer_token_embd.weight", &[128, 1000])).unwrap().kind, "wordpair");
    }

    #[test]
    fn the_hash_ignores_key_order_name_and_note() {
        let a = json!({ "version": 1, "parent": "p", "base": { "method": "stock", "type": "Q8_0" }, "name": "mine", "lookup": true });
        let b = json!({ "lookup": true, "base": { "type": "Q8_0", "method": "stock" }, "parent": "p", "version": 1, "note": "x" });
        assert_eq!(setting_hash(&a), setting_hash(&b));
        assert_eq!(setting_hash(&a).len(), 16);
        assert_ne!(setting_hash(&a), setting_hash(&json!({ "version": 1, "parent": "p", "base": { "method": "stock", "type": "Q6_K" } })));
        assert_eq!(canonical(&json!({ "b": [1, { "d": 1, "c": "x" }], "a": null })), r#"{"a":null,"b":[1,{"c":"x","d":1}]}"#);
    }

    #[test]
    fn picks_and_cleaning() {
        assert!(pick_ok(&json!({ "method": "full" })).is_ok());
        assert!(pick_ok(&json!({ "method": "wickbook", "bits": 2.0 })).is_ok());
        assert!(pick_ok(&json!({ "method": "wickbook", "bits": 9 })).is_err());
        assert!(pick_ok(&json!({ "method": "stock" })).is_err());
        assert_eq!(pick_words(&json!({ "method": "trellis", "type": "TRL3" })), "TRL3");
        let s = clean_setting(Some(&json!({ "base": { "method": "nope" }, "groups": [], "parts": { "blk.0.attn_q": { "method": "stock", "type": "Q4_K" } }, "heal": false, "lookup": true, "junk": 1 })), "abc");
        assert_eq!(s, json!({ "version": 1, "parent": "abc", "base": { "method": "stock", "type": "Q8_0" }, "parts": { "blk.0.attn_q": { "method": "stock", "type": "Q4_K" } }, "lookup": true }));
        assert_eq!(only_base(&s), json!({ "version": 1, "parent": "abc", "base": { "method": "stock", "type": "Q8_0" } }));
        let c = cuts(&json!({ "experts": { "cut": [{ "layer": 1, "expert": 3 }, { "layer": 1, "expert": 3 }, { "layer": 0, "expert": 0 }] } }));
        assert_eq!(keep_list(&c, 4, 2), json!([[1, 2, 3], [0, 1, 2]]));
        assert!(engine_skips(Some("env LAMPLIGHT_EXPERT_SKIP=<keep.json>")) && !engine_skips(None));
        assert_eq!(Eng::of(Some("--table-keep FILE (env: LLAMA_TABLE_KEEP)")), Eng::default(), "the counts are needed too");
        assert_eq!(Eng::of(Some("LLAMA_TABLE_KEEP LLAMA_TABLE_COUNT")), Eng { tables: true, ..Eng::default() });
        assert_eq!(Eng::of(Some("LAMPLIGHT_EXPERT_GROUPS=1 LAMPLIGHT_EXPERT_SKIP=keep.json LAMPLIGHT_ROW_TIERS=1")), Eng { skip: true, groups: true, tiers: true, tables: false });
        assert_eq!((keep_top(&json!({ "tables": { "keep_top": 20 } })), keep_top(&json!({ "tables": { "keep_top": 100 } }))), (Some(20), None));
        let counts: Vec<u8> = [0u32, 7, 2, 0, 7].iter().flat_map(|x| x.to_le_bytes()).collect();
        let rank: Vec<u32> = table_rank(&counts).chunks_exact(4).map(|x| u32::from_le_bytes(x.try_into().unwrap())).collect();
        assert_eq!(rank, [1, 4, 2, 0, 3]);
    }
}
