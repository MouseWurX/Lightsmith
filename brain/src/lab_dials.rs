// Quality dials (Lightsmith only, group "lab-dials", off by default): flip every cut and squeeze choice for one
// model and see where quality drops.
//
// The trick (from the Models project): every part of the model is coded at every width once, as a ladder of whole
// files ("rungs": the stock types made with llama-quantize --pure, and WickBook and trellis widths from the Models
// programs through lab_spec.rs). Any setting of the dials is then assembled from those cached pieces, tensor by
// tensor, into one GGUF in seconds, and scored with the quick test (drift against the full model's saved odds, plus
// 12 held-out jobs). A sweep moves one part at a time and fills a loss-per-part heatmap. Every score is kept in a
// history.
//
// The dials: a width per part (attention, dense FFN with the shared expert, experts, word embeddings and output, the
// word-pair table), per layer from the heatmap; experts cut per layer (0 bits: the least-used experts from the usage
// map, masked); word-pair table row tiers kept or dropped; heal on or off (healed copies of the coded rungs); knowledge
// lookup on or off for the jobs.
//
// Some dials need engine features that Lamplight does not have yet (MouseWurX/lamplight). They are optional: the Lab
// looks for each feature's key in the engine's --help and greys the dial with the reason until it is there (ENGINE).
//
// Files: rungs and the last assembled file in <Lab models>/dials/<slug>/ (big); history.jsonl, heatmap.json,
// the reference odds and the log in <lab>/dials/<slug>/. "Free the disk" removes the rungs, the assembled file and
// the reference odds; the history and heatmap stay. The jobs are in
// lab_dials_run.rs.

use crate::js::{self, get};
use crate::lab::{lab_dir, lab_models_dir};
use crate::lab_cut::Signal;
use crate::lab_gguf::{read_gguf, Gguf, Tensor};
use crate::lab_jobs::{body, slug_of};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// The stock rungs: (id, llama-quantize type, bits a weight, for estimates before the rung is made).
pub const STOCK: [(&str, &str, f64); 6] = [("q8_0", "Q8_0", 8.5), ("q6_k", "Q6_K", 6.56), ("q5_k", "Q5_K", 5.5), ("q4_k", "Q4_K", 4.5), ("q3_k", "Q3_K", 3.44), ("q2_k", "Q2_K", 2.63)];

/// The coded rungs from the Models project: (spec id, rung id prefix, label, widths in bits).
pub const CODED: [(&str, &str, &str, &[u32]); 2] = [("wickbook", "wb", "WickBook", &[2, 3, 4]), ("trellis", "trl", "Trellis", &[2, 3, 4])];

/// The parts a dial moves: (id, label).
pub const KINDS: [(&str, &str); 5] = [("attn", "Attention"), ("ffn", "Dense FFN and shared expert"), ("exps", "Experts"), ("embed", "Word embeddings and output"), ("table", "Word-pair table")];

/// The word-pair table's row tiers by use, busiest first: (id, label, share of rows).
pub const TIERS: [(&str, &str, f64); 4] = [("busy", "Busiest 5% of rows", 0.05), ("warm", "Next 15%", 0.15), ("cool", "Next 30%", 0.30), ("rare", "Rarest 50%", 0.50)];

/// Engine features the dials can use when the engine has them: (id, what it unlocks, the key the Lab looks for in
/// the engine's --help, the ask on Lamplight's side). The keys are this Lab's proposal until Lamplight names them;
/// changing one here is all it takes.
pub const ENGINE: [(&str, &str, &str, &str); 2] = [
    ("expertSkip", "Cut experts in the drift check, and count them as 0 bytes", "LLAMA_EXPERT_KEEP", "Load-time expert skip: an environment key naming a keep list ({\"keep\": [[ids per layer]]}); experts not on it are never loaded or picked, in llama-server and llama-perplexity alike."),
    ("tableKeep", "Drop word-pair table row tiers", "LLAMA_TABLE_KEEP", "A live row mask for the word-pair table (between-projects A11): an environment key naming a keep list ({\"keep\": [row ids]}); other rows read as zeros."),
];

/// Which part a tensor belongs to, and its layer. None for tensors no dial moves (norms, biases, the router): they
/// always come from the base rung.
pub fn part_of(t: &Tensor) -> Option<(&'static str, Option<u32>)> {
    let n = t.name.as_str();
    if t.dims.len() < 2 {
        return None;
    }
    if n.starts_with("per_layer_token_embd") {
        return Some(("table", None));
    }
    if n == "token_embd.weight" || n == "output.weight" {
        return Some(("embed", None));
    }
    let rest = n.strip_prefix("blk.")?;
    let (layer, name) = rest.split_once('.')?;
    let layer: u32 = layer.parse().ok()?;
    if name.starts_with("ffn_gate_inp") || name.starts_with("exp_probs") {
        return None;
    }
    if name.starts_with("attn_") {
        return Some(("attn", Some(layer)));
    }
    if name.contains("_exps.") {
        return Some(("exps", Some(layer)));
    }
    if name.starts_with("ffn_") {
        return Some(("ffn", Some(layer)));
    }
    None
}

fn kind_label(k: &str) -> &'static str {
    KINDS.iter().find(|x| x.0 == k).map(|x| x.1).unwrap_or("Other")
}

/// One rung of the ladder.
#[derive(Clone, Debug, PartialEq)]
pub struct Rung {
    pub id: String,
    pub label: String,
    /// "source", "stock", "wickbook" or "trellis".
    pub method: String,
    pub bits: f64,
    pub file: PathBuf,
    pub here: bool,
    /// A healed copy is here (coded rungs only).
    pub healed: bool,
}

impl Rung {
    pub fn healed_file(&self) -> PathBuf {
        self.file.with_file_name(format!("{}-healed.gguf", self.id))
    }
}

/// The Lab's folders for one model's dials: (big files, notes).
pub fn dirs(cfg: &Value, slug: &str) -> (PathBuf, PathBuf) {
    (lab_models_dir(cfg).join("dials").join(slug), lab_dir(cfg).join("dials").join(slug))
}

/// Every rung this Lab knows for a model, the source first, highest width first.
pub fn rungs(source: &Path, source_type: &str, big: &Path) -> Vec<Rung> {
    let mut out = vec![Rung { id: "src".into(), label: format!("The model itself ({source_type})"), method: "source".into(), bits: if source_type == "F32" { 32.0 } else { 16.0 }, file: source.to_path_buf(), here: js::exists(source), healed: false }];
    for (id, ty, bits) in STOCK {
        let file = big.join("rungs").join(format!("{id}.gguf"));
        out.push(Rung { id: id.into(), label: ty.into(), method: "stock".into(), bits, here: js::exists(&file), file, healed: false });
    }
    for (spec, pre, label, widths) in CODED {
        for w in widths {
            let id = format!("{pre}{w}");
            let file = big.join("rungs").join(format!("{id}.gguf"));
            let r = Rung { id: id.clone(), label: format!("{label} {w}-bit"), method: spec.into(), bits: *w as f64, here: js::exists(&file), file, healed: false };
            let healed = js::exists(&r.healed_file());
            out.push(Rung { healed, ..r });
        }
    }
    out
}

/// The rung everything not set comes from: Q8_0 when it is made, else the model itself.
pub fn base_rung(rs: &[Rung]) -> &Rung {
    rs.iter().find(|r| r.id == "q8_0" && r.here).unwrap_or(&rs[0])
}

/// One setting of the dials.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Setting {
    /// Rung id by part: "<kind>" or "<kind>.<layer>" (the layer wins).
    pub parts: BTreeMap<String, String>,
    /// Experts cut (masked) in every layer, the least used first.
    pub cut: u32,
    /// Word-pair table tiers dropped.
    pub drop: Vec<String>,
    pub heal: bool,
    pub lookup: bool,
}

impl Setting {
    pub fn from_json(v: Option<&Value>) -> Setting {
        let v = v.cloned().unwrap_or(json!({}));
        let mut parts = BTreeMap::new();
        for (k, r) in v.get("parts").and_then(Value::as_object).into_iter().flatten() {
            let kind = k.split('.').next().unwrap_or("");
            let layer_ok = k.split('.').nth(1).is_none_or(|l| l.parse::<u32>().is_ok());
            if KINDS.iter().any(|x| x.0 == kind) && layer_ok && k.split('.').count() <= 2 {
                if let Some(r) = r.as_str().filter(|r| !r.is_empty()) {
                    parts.insert(k.clone(), r.to_string());
                }
            }
        }
        let drop: Vec<String> = v.get("drop").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).filter(|t| TIERS.iter().any(|x| x.0 == *t)).map(str::to_string).collect();
        Setting {
            parts,
            cut: v.get("cut").and_then(Value::as_f64).filter(|x| x.is_finite() && *x >= 0.0).map(|x| x.floor() as u32).unwrap_or(0),
            drop,
            heal: v.get("heal") == Some(&json!(true)),
            lookup: v.get("lookup") == Some(&json!(true)),
        }
    }
    pub fn to_json(&self) -> Value {
        json!({ "parts": self.parts, "cut": self.cut, "drop": self.drop, "heal": self.heal, "lookup": self.lookup })
    }
    /// The rung id a tensor's part is set to, or None for the base rung.
    pub fn rung_for(&self, part: Option<(&str, Option<u32>)>) -> Option<&str> {
        let (kind, layer) = part?;
        if let Some(l) = layer {
            if let Some(r) = self.parts.get(&format!("{kind}.{l}")) {
                return Some(r);
            }
        }
        self.parts.get(kind).map(String::as_str)
    }
}

/// A model the dials can work on, read once per call.
pub struct Model {
    pub brain: Value,
    pub slug: String,
    pub source: PathBuf,
    pub source_type: String,
    pub g: Gguf,
    pub facts: Map<String, Value>,
    pub rungs: Vec<Rung>,
    pub big: PathBuf,
    pub notes_dir: PathBuf,
}

/// Reads model `id` for the dials. Err says why it can't be used.
pub fn model(b: &Brain, id: Option<&Value>) -> Result<Model, String> {
    let cfg = b.cfg();
    let brain = crate::lab_plans::brain_by_id(&cfg, &b.machine, id.filter(|v| v.is_string())).ok_or("Choose a model.")?;
    let source = PathBuf::from(js::string_or_empty(get(&brain, "gguf")));
    let g = read_gguf(&source)?;
    let facts = crate::lab_gguf::brain_facts(&g);
    let source_type = js::string_or_empty(facts.get("fileType")).to_uppercase();
    if !(facts.get("fullSize") == Some(&json!(true)) || source_type == "Q8_0") {
        return Err(format!("The dials start from the full-size file (BF16, F16 or F32) or a Q8_0; this one is {}.", if source_type.is_empty() { "of an unknown type".into() } else { source_type }));
    }
    let slug = slug_of(get(&brain, "id"));
    let (big, notes_dir) = dirs(&cfg, &slug);
    let rungs = rungs(&source, &source_type, &big);
    Ok(Model { brain, slug, source, source_type, g, facts, rungs, big, notes_dir })
}

/// What each part holds in the source: (kind, layers, weights, bytes).
pub fn parts_of(g: &Gguf) -> Vec<(&'static str, Vec<u32>, f64, f64)> {
    let mut out: Vec<(&'static str, Vec<u32>, f64, f64)> = vec![];
    for t in &g.tensors {
        let Some((kind, layer)) = part_of(t) else { continue };
        let n: f64 = t.dims.iter().map(|d| *d as f64).product();
        let row = match out.iter_mut().find(|x| x.0 == kind) {
            Some(r) => r,
            None => {
                out.push((kind, vec![], 0.0, 0.0));
                out.last_mut().unwrap()
            }
        };
        if let Some(l) = layer {
            if !row.1.contains(&l) {
                row.1.push(l);
            }
        }
        row.2 += n;
        row.3 += t.bytes;
    }
    out.sort_by_key(|x| KINDS.iter().position(|k| k.0 == x.0));
    for r in &mut out {
        r.1.sort();
    }
    out
}

// ---------------------------------------------------------------- experts to cut, table rows to drop

/// The least-used `cut` experts of each layer, from the usage map's counts (<lab>/usage/<brain>/peek-counts.json,
/// "total"). Err when there are no counts.
pub fn experts_to_cut(cfg: &Value, brain: &Value, cut: u32) -> Result<BTreeMap<u32, Vec<u32>>, String> {
    let peek = crate::lab_usage::read_peek(cfg, brain).ok_or("Cutting experts needs the usage map's counts. Run the usage map (Interpretability, Expert usage) first.")?;
    let total = peek.get("total").and_then(Value::as_array).ok_or("The usage map's counts have no totals.")?;
    let mut out = BTreeMap::new();
    for (l, row) in total.iter().enumerate() {
        let Some(row) = row.as_array() else { continue };
        let mut order: Vec<(f64, u32)> = row.iter().enumerate().map(|(i, v)| (v.as_f64().unwrap_or(0.0), i as u32)).collect();
        order.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
        out.insert(l as u32, order.into_iter().take(cut as usize).map(|x| x.1).collect());
    }
    Ok(out)
}

/// The keep list for Brain Engine's /expert-mask and LLAMA_EXPERT_KEEP: every expert not cut, per layer.
pub fn keep_list(cut: &BTreeMap<u32, Vec<u32>>, experts: u32, layers: u32) -> Value {
    Value::Array((0..layers).map(|l| Value::Array((0..experts).filter(|e| !cut.get(&l).is_some_and(|c| c.contains(e))).map(|e| json!(e)).collect())).collect())
}

/// The word-pair table rows to keep when `drop` tiers are dropped, from a row-use count file (<lab>/dials/<slug>/
/// table-rows.json, { "uses": [count per row] }, from the Models project's row-use counts). Err when it isn't there.
pub fn table_keep(notes_dir: &Path, drop: &[String]) -> Result<Vec<u32>, String> {
    let f = notes_dir.join("table-rows.json");
    let v = js::read_json_strict(&f).ok_or_else(|| format!("Dropping table rows needs the row-use counts ({}). They come from the Models project.", js::ps(&f)))?;
    let uses: Vec<f64> = v.get("uses").and_then(Value::as_array).ok_or("The row-use file has no \"uses\" list.")?.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect();
    let mut order: Vec<usize> = (0..uses.len()).collect();
    order.sort_by(|a, b| uses[*b].partial_cmp(&uses[*a]).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(b)));
    let n = uses.len() as f64;
    let mut keep = vec![];
    let mut from = 0.0;
    for (id, _, share) in TIERS {
        let to = if id == "rare" { n } else { (from + share * n).round().min(n) };
        if !drop.iter().any(|d| d == id) {
            keep.extend(order[from as usize..to as usize].iter().map(|r| *r as u32));
        }
        from = to;
    }
    keep.sort();
    Ok(keep)
}

// ---------------------------------------------------------------- the engine's features

/// Which ENGINE features the engine's --help names.
pub fn engine_features(help: Option<&str>) -> Vec<(String, bool)> {
    ENGINE.iter().map(|(id, _, key, _)| (id.to_string(), help.is_some_and(|h| h.contains(key)))).collect()
}

pub fn has(features: &[(String, bool)], id: &str) -> bool {
    features.iter().any(|(f, on)| f == id && *on)
}

/// The engine's --help (llama-server in the Lab's engine folder), or None.
pub fn engine_help(b: &Brain) -> Option<String> {
    let t = crate::lab_view::tool(&b.cfg(), &b.machine, "llama-server");
    if !t.found {
        return None;
    }
    crate::engine::help_text(&t.path)
}

// ---------------------------------------------------------------- the plan of one setting

/// A setting, worked out against the model: what each tensor comes from, its size, and what stands in the way.
pub struct Assembly {
    /// Per tensor of the source, in order: the file it is copied from.
    pub from: Vec<PathBuf>,
    pub bytes: f64,
    pub weights: f64,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    /// Experts cut, per layer.
    pub cut: BTreeMap<u32, Vec<u32>>,
    /// How the cut is applied: "skip" (the engine skips them), "bias" (written into the router's bias), "jobs" (only
    /// the jobs see it, through Brain Engine's /expert-mask), or "" for no cut.
    pub cut_how: String,
    /// Word-pair table rows to keep, when tiers are dropped.
    pub table_keep: Option<Vec<u32>>,
}

/// Reads each rung's header once.
#[derive(Default)]
pub struct Headers(BTreeMap<PathBuf, Option<Gguf>>);

impl Headers {
    pub fn get(&mut self, f: &Path) -> Option<&Gguf> {
        self.0.entry(f.to_path_buf()).or_insert_with(|| read_gguf(f).ok()).as_ref()
    }
}

fn router_has_bias(g: &Gguf) -> bool {
    g.tensors.iter().any(|t| t.name.ends_with(".ffn_gate_inp.bias"))
}

/// Works out setting `s` for model `m`. Never fails: what's wrong is in `problems`.
pub fn plan(cfg: &Value, m: &Model, s: &Setting, features: &[(String, bool)], heads: &mut Headers) -> Assembly {
    let mut a = Assembly { from: vec![], bytes: 0.0, weights: 0.0, problems: vec![], notes: vec![], cut: BTreeMap::new(), cut_how: String::new(), table_keep: None };
    let base = base_rung(&m.rungs).clone();
    let mut missing: Vec<String> = vec![];
    let mut unhealed: Vec<String> = vec![];
    let mut healed_used = false;
    for (key, id) in &s.parts {
        if !m.rungs.iter().any(|r| &r.id == id) {
            a.problems.push(format!("{} is set to a width the Lab doesn't know ({id}).", key));
        }
    }
    let experts = js::number(m.facts.get("experts")).max(0.0) as u32;
    let used = js::number(m.facts.get("used")).max(0.0) as u32;
    if s.cut > 0 {
        if experts == 0 {
            a.problems.push("This model has no experts to cut.".into());
        } else if s.cut + used.max(1) > experts {
            a.problems.push(format!("Cutting {} of {experts} experts would leave fewer than the {used} each word uses.", s.cut));
        } else {
            match experts_to_cut(cfg, &m.brain, s.cut) {
                Ok(c) => a.cut = c,
                Err(e) => a.problems.push(e),
            }
            a.cut_how = if has(features, "expertSkip") {
                "skip".into()
            } else if router_has_bias(&m.g) {
                a.notes.push("The cut experts are masked in the router's bias. They are still in the file, so the size counts them.".into());
                "bias".into()
            } else {
                a.notes.push("This engine can't skip experts in the drift check yet (a Lamplight ask), and the model's router has no bias to mask. The jobs see the cut through Brain Engine; the drift does not.".into());
                "jobs".into()
            };
        }
    }
    if !s.drop.is_empty() {
        if !m.g.tensors.iter().any(|t| t.name.starts_with("per_layer_token_embd")) {
            a.problems.push("This model has no word-pair table.".into());
        } else if !has(features, "tableKeep") {
            a.problems.push("Dropping table rows needs the engine's row mask (Lamplight ask A11). Until it is in, keep every tier.".into());
        } else {
            match table_keep(&m.notes_dir, &s.drop) {
                Ok(k) => a.table_keep = Some(k),
                Err(e) => a.problems.push(e),
            }
        }
    }
    let skip = a.cut_how == "skip" && experts > 0;
    for t in &m.g.tensors {
        let part = part_of(t);
        let id = s.rung_for(part).unwrap_or(&base.id);
        let r = m.rungs.iter().find(|r| r.id == id).unwrap_or(&base);
        let n: f64 = t.dims.iter().map(|d| *d as f64).product();
        a.weights += n;
        let mut file = r.file.clone();
        if s.heal && r.method != "source" && r.method != "stock" {
            if r.healed {
                file = r.healed_file();
                healed_used = true;
            } else if !unhealed.contains(&r.label) {
                unhealed.push(r.label.clone());
            }
        }
        let mut bytes = if r.here {
            heads.get(&file).and_then(|g| g.tensors.iter().find(|x| x.name == t.name)).map(|x| x.bytes).unwrap_or(f64::NAN)
        } else {
            if !missing.contains(&r.label) {
                missing.push(r.label.clone());
            }
            if part.is_some() { n * r.bits / 8.0 } else { t.bytes }
        };
        if bytes.is_nan() {
            a.problems.push(format!("{} has no {} in it; make that rung again.", r.label, t.name));
            bytes = 0.0;
        }
        if skip && part.is_some_and(|p| p.0 == "exps") {
            let layer = part.and_then(|p| p.1).unwrap_or(0);
            let gone = a.cut.get(&layer).map(Vec::len).unwrap_or(0) as f64;
            bytes *= 1.0 - gone / experts as f64;
        }
        a.bytes += bytes;
        a.from.push(file);
    }
    if let Some(k) = &a.table_keep {
        let rows = m.g.tensors.iter().filter(|t| t.name.starts_with("per_layer_token_embd")).map(|t| t.dims.get(1).copied().unwrap_or(0)).max().unwrap_or(0) as f64;
        if rows > 0.0 {
            a.notes.push(format!("{} of the table's rows kept. The file still holds them all until the table is stored in bands (Lamplight ask A12).", (k.len() as f64 / rows * 100.0).round()));
        }
    }
    if !missing.is_empty() {
        a.problems.push(format!("Make these rungs first: {}.", missing.join(", ")));
    }
    if s.heal {
        if !unhealed.is_empty() {
            a.notes.push(format!("No healed copy yet of {}; the plain one is used.", unhealed.join(", ")));
        }
        if !healed_used {
            a.problems.push("Heal is on, but no part uses a healed WickBook or trellis rung. Heal those rungs on the ladder first, or switch Heal off.".into());
        }
    }
    a
}

pub fn bits_per_weight(a: &Assembly) -> f64 {
    if a.weights > 0.0 {
        js::round(a.bytes * 8.0 / a.weights * 100.0) / 100.0
    } else {
        0.0
    }
}

// ---------------------------------------------------------------- assembling a file from the rungs

const OFF_F32: f32 = -1e30;
const OFF_F16: u16 = 0xfbff;

fn put_str(b: &mut Vec<u8>, s: &str) {
    b.extend((s.len() as u64).to_le_bytes());
    b.extend(s.as_bytes());
}

/// Writes the assembled file: the source's header settings (its file type left out, the setting added as
/// lightsmith.dials), each tensor copied from the rung its part is set to, and the cut experts' router bias set to
/// "never" when the cut is written into the file. Stop leaves no half file.
pub fn assemble(m: &Model, a: &Assembly, setting: &Value, out: &Path, stop: &Signal) -> Result<(), String> {
    let src = &m.g;
    let mut heads = Headers::default();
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
    put_str(&mut head, &setting.to_string());
    let align = src.alignment as u64;
    // Each tensor's type and size from the file it comes from.
    let mut picked: Vec<Tensor> = vec![];
    for (t, file) in src.tensors.iter().zip(&a.from) {
        let g = heads.get(file).ok_or_else(|| format!("{} can't be read.", js::ps(file)))?;
        let x = g.tensors.iter().find(|x| x.name == t.name).ok_or_else(|| format!("{} has no {}.", js::ps(file), t.name))?;
        if x.dims != t.dims {
            return Err(format!("{} in {} has another shape than the model's; make that rung again.", t.name, js::ps(file)));
        }
        picked.push(x.clone());
    }
    let mut off = 0u64;
    let mut places = vec![];
    for t in &picked {
        put_str(&mut head, &t.name);
        head.extend((t.dims.len() as u32).to_le_bytes());
        for d in &t.dims {
            head.extend(d.to_le_bytes());
        }
        head.extend(t.kind.to_le_bytes());
        head.extend(off.to_le_bytes());
        places.push(off);
        let len = crate::lab_gguf::tensor_bytes(t.kind, &t.dims).unwrap_or(t.room) as u64;
        off = (off + len).div_ceil(align) * align;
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
        for ((t, file), place) in picked.iter().zip(&a.from).zip(&places) {
            if stop.aborted() {
                return Err(crate::lab_cut::STOPPED.into());
            }
            if *place > at {
                w.write_all(&vec![0u8; (*place - at) as usize]).map_err(|e| e.to_string())?;
                at = *place;
            }
            let g = heads.get(file).ok_or("A rung went missing.")?;
            let start = g.data_start as u64 + t.offset;
            let len = crate::lab_gguf::tensor_bytes(t.kind, &t.dims).unwrap_or(t.room) as u64;
            let mut r = std::fs::File::open(file).map_err(|e| e.to_string())?;
            r.seek(SeekFrom::Start(start)).map_err(|e| e.to_string())?;
            let bias_layer = (a.cut_how == "bias").then(|| t.name.strip_prefix("blk.").and_then(|x| x.strip_suffix(".ffn_gate_inp.bias")).and_then(|l| l.parse::<u32>().ok())).flatten();
            if let Some(l) = bias_layer.filter(|_| t.kind == 0 || t.kind == 1) {
                let mut row = vec![0u8; len as usize];
                r.read_exact(&mut row).map_err(|e| e.to_string())?;
                for e in a.cut.get(&l).into_iter().flatten() {
                    let i = *e as usize;
                    if t.kind == 0 && (i + 1) * 4 <= row.len() {
                        row[i * 4..i * 4 + 4].copy_from_slice(&OFF_F32.to_le_bytes());
                    } else if t.kind == 1 && (i + 1) * 2 <= row.len() {
                        row[i * 2..i * 2 + 2].copy_from_slice(&OFF_F16.to_le_bytes());
                    }
                }
                w.write_all(&row).map_err(|e| e.to_string())?;
            } else {
                let mut left = len;
                while left > 0 {
                    let n = left.min(buf.len() as u64) as usize;
                    r.read_exact(&mut buf[..n]).map_err(|e| e.to_string())?;
                    w.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                    left -= n as u64;
                }
            }
            at += len;
        }
        w.flush().map_err(|e| e.to_string())?;
        Ok(())
    })();
    match res {
        Ok(()) => std::fs::rename(&part, out).map_err(|e| e.to_string()),
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            Err(e)
        }
    }
}

// ---------------------------------------------------------------- history and heatmap

pub fn history(notes_dir: &Path) -> Vec<Value> {
    std::fs::read_to_string(notes_dir.join("history.jsonl")).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

pub fn add_history(notes_dir: &Path, entry: &Value) -> std::io::Result<()> {
    std::fs::create_dir_all(notes_dir)?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(notes_dir.join("history.jsonl"))?;
    writeln!(f, "{entry}")
}

pub fn heatmap(notes_dir: &Path) -> Value {
    js::read_json_strict(&notes_dir.join("heatmap.json")).unwrap_or(Value::Null)
}

/// The sweep's rows: one per kind, or one per kind and layer.
pub fn sweep_rows(g: &Gguf, by_layer: bool) -> Vec<(String, String)> {
    let mut out = vec![];
    for (kind, layers, _, _) in parts_of(g) {
        if by_layer && !layers.is_empty() {
            for l in layers {
                out.push((format!("{kind}.{l}"), format!("{}, layer {l}", kind_label(kind))));
            }
        } else {
            out.push((kind.to_string(), kind_label(kind).to_string()));
        }
    }
    out
}

// ---------------------------------------------------------------- the routes

fn rung_view(r: &Rung, heads: &mut Headers) -> Value {
    let size = if r.here { std::fs::metadata(&r.file).map(|x| crate::lab_gguf::round1(x.len() as f64 / GB)).ok() } else { None };
    let _ = heads;
    json!({ "id": r.id, "label": r.label, "method": r.method, "bits": js::num(r.bits), "here": r.here, "healed": r.healed, "sizeGB": size.map(js::num).unwrap_or(Value::Null) })
}

fn spec_state(cfg: &Value, id: &str) -> Value {
    match crate::lab_spec::spec(cfg, id) {
        Ok(s) => json!({ "ready": s.ready, "waiting": if s.ready { Value::Null } else { json!(s.waiting) } }),
        Err(e) => json!({ "ready": false, "waiting": e }),
    }
}

/// POST /api/lab/dials { model, setting }: the dials for one model (or the models to choose from).
pub fn view(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let bd = body(c);
    let choices: Vec<Value> = crate::lab::lab_brains(&cfg, &b.machine)
        .into_iter()
        .filter_map(|x| {
            let f = crate::lab_view::inspect(&x).ok().flatten()?;
            let ty = js::string_or_empty(f.get("fileType")).to_uppercase();
            (f.get("fullSize") == Some(&json!(true)) || ty == "Q8_0").then(|| json!({ "id": x["id"], "name": x["name"], "fileType": ty, "sizeGB": f.get("sizeGB").cloned().unwrap_or(Value::Null) }))
        })
        .collect();
    if get(&bd, "model").is_none_or(|v| !v.is_string() || v == "") {
        return Reply::ok(json!({ "models": choices }));
    }
    let m = match model(b, get(&bd, "model")) {
        Ok(m) => m,
        Err(e) => return Reply::ok(json!({ "models": choices, "problem": e })),
    };
    let help = engine_help(b);
    let features = engine_features(help.as_deref());
    let setting = Setting::from_json(get(&bd, "setting"));
    let mut heads = Headers::default();
    let a = plan(&cfg, &m, &setting, &features, &mut heads);
    let parts: Vec<Value> = parts_of(&m.g)
        .into_iter()
        .map(|(k, layers, n, bytes)| json!({ "id": k, "label": kind_label(k), "layers": layers, "paramsB": js::num(js::round(n / 1e8) / 10.0), "sourceGB": js::num(crate::lab_gguf::round1(bytes / GB)) }))
        .collect();
    let held = crate::lab_quality::held_out_view(&lab_dir(&cfg));
    let lib_packs = crate::library::dir(&b.home).is_dir();
    let tools = |n: &str| crate::lab_view::tool(&cfg, &b.machine, n).found;
    Reply::ok(json!({
        "models": choices,
        "model": { "id": m.brain["id"], "name": m.brain["name"], "fileType": m.source_type, "sizeGB": m.facts.get("sizeGB").cloned().unwrap_or(Value::Null),
                   "experts": m.facts.get("experts").cloned().unwrap_or(json!(0)), "used": m.facts.get("used").cloned().unwrap_or(json!(0)), "arch": m.facts.get("arch").cloned().unwrap_or(Value::Null) },
        "parts": parts,
        "rungs": m.rungs.iter().map(|r| rung_view(r, &mut heads)).collect::<Vec<_>>(),
        "base": base_rung(&m.rungs).id,
        "specs": { "wickbook": spec_state(&cfg, "wickbook"), "trellis": spec_state(&cfg, "trellis"), "heal": spec_state(&cfg, "heal") },
        "engine": ENGINE.iter().map(|(id, what, key, ask)| json!({ "id": id, "what": what, "key": key, "ask": ask, "here": has(&features, id) })).collect::<Vec<_>>(),
        "routerBias": router_has_bias(&m.g),
        "usageMap": crate::lab_usage::read_peek(&cfg, &m.brain).is_some(),
        "tableRows": js::exists(&m.notes_dir.join("table-rows.json")),
        "tiers": TIERS.iter().map(|(id, label, _)| json!({ "id": id, "label": label })).collect::<Vec<_>>(),
        "heldOut": held,
        "lookup": lib_packs,
        "tools": { "quantize": tools("llama-quantize"), "perplexity": tools("llama-perplexity"), "imatrix": tools("llama-imatrix"), "server": tools("llama-server") },
        "reference": js::exists(&m.notes_dir.join("reference-odds.kld")),
        "setting": setting.to_json(),
        "estimate": estimate_view(&a),
        "history": history(&m.notes_dir),
        "heatmap": heatmap(&m.notes_dir),
        "busy": b.lab.busy(),
    }))
}

fn estimate_view(a: &Assembly) -> Value {
    json!({ "sizeGB": js::num(crate::lab_gguf::round1(a.bytes / GB)), "bitsPerWeight": js::num(bits_per_weight(a)), "problems": a.problems, "notes": a.notes, "cutHow": a.cut_how })
}

/// POST /api/lab/dials/estimate { model, setting }: size, bits a weight and what stands in the way, from the headers
/// alone (fast enough to call on every turn of a dial).
pub fn estimate(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let m = match model(b, get(&bd, "model")) {
        Ok(m) => m,
        Err(e) => return Reply::err(400, &e),
    };
    let features = engine_features(engine_help(b).as_deref());
    let a = plan(&b.cfg(), &m, &Setting::from_json(get(&bd, "setting")), &features, &mut Headers::default());
    Reply::ok(estimate_view(&a))
}

/// POST /api/lab/dials/clear { model }: frees the disk: the model's rungs, last assembled file and reference odds.
pub fn clear(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return crate::lab_jobs::not_local();
    }
    if b.lab.job().is_some_and(|j| j.kind.starts_with("dials")) {
        return Reply::err(400, "A dials job is running. Stop it first.");
    }
    let bd = body(c);
    let m = match model(b, get(&bd, "model")) {
        Ok(m) => m,
        Err(e) => return Reply::err(400, &e),
    };
    // The big files and the reference odds go; the history and heatmap stay.
    let _ = std::fs::remove_dir_all(&m.big);
    let _ = std::fs::remove_file(m.notes_dir.join("reference-odds.kld"));
    let _ = std::fs::remove_file(m.notes_dir.join("reference.json"));
    Reply::ok(json!({ "cleared": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(name: &str, dims: &[u64]) -> Tensor {
        Tensor { name: name.into(), dims: dims.to_vec(), kind: 1, offset: 0, room: 0.0, bytes: 0.0 }
    }

    #[test]
    fn parts_by_name() {
        assert_eq!(part_of(&t("blk.3.attn_q.weight", &[8, 8])), Some(("attn", Some(3))));
        assert_eq!(part_of(&t("blk.3.ffn_up_exps.weight", &[8, 4, 4])), Some(("exps", Some(3))));
        assert_eq!(part_of(&t("blk.3.ffn_down_shexp.weight", &[8, 4])), Some(("ffn", Some(3))));
        assert_eq!(part_of(&t("blk.3.ffn_gate_inp.weight", &[8, 4])), None);
        assert_eq!(part_of(&t("blk.3.attn_norm.weight", &[8])), None);
        assert_eq!(part_of(&t("token_embd.weight", &[8, 16])), Some(("embed", None)));
        assert_eq!(part_of(&t("per_layer_token_embd.weight", &[128, 1000])), Some(("table", None)));
    }

    #[test]
    fn a_setting_is_cleaned_and_the_layer_wins() {
        let s = Setting::from_json(Some(&json!({ "parts": { "attn": "q4_k", "attn.2": "q8_0", "bogus": "q2_k", "exps.x": "q2_k", "ffn": "" }, "cut": 2.7, "drop": ["rare", "nope"], "heal": true })));
        assert_eq!(s.parts.len(), 2);
        assert_eq!(s.cut, 2);
        assert_eq!(s.drop, vec!["rare"]);
        assert!(s.heal && !s.lookup);
        assert_eq!(s.rung_for(Some(("attn", Some(2)))), Some("q8_0"));
        assert_eq!(s.rung_for(Some(("attn", Some(1)))), Some("q4_k"));
        assert_eq!(s.rung_for(Some(("ffn", Some(1)))), None);
        assert_eq!(s.rung_for(None), None);
    }

    #[test]
    fn tiers_and_keep_lists() {
        let dir = std::env::temp_dir().join(format!("ls-dials-tiers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(table_keep(&dir, &["rare".into()]).is_err());
        std::fs::create_dir_all(&dir).unwrap();
        let uses: Vec<u32> = (0..20).collect();
        std::fs::write(dir.join("table-rows.json"), json!({ "uses": uses }).to_string()).unwrap();
        // 20 rows: busy 1, warm 3, cool 6, rare 10, busiest first (row 19 is busiest).
        assert_eq!(table_keep(&dir, &[]).unwrap().len(), 20);
        assert_eq!(table_keep(&dir, &["rare".into()]).unwrap(), (10..20).collect::<Vec<u32>>());
        assert_eq!(table_keep(&dir, &["rare".into(), "cool".into(), "warm".into()]).unwrap(), vec![19]);
        let _ = std::fs::remove_dir_all(&dir);
        let mut cut = BTreeMap::new();
        cut.insert(0, vec![1, 3]);
        assert_eq!(keep_list(&cut, 4, 2), json!([[0, 2], [0, 1, 2, 3]]));
        assert_eq!(engine_features(Some("... LLAMA_TABLE_KEEP=<file> ...")), vec![("expertSkip".to_string(), false), ("tableKeep".to_string(), true)]);
        assert!(engine_features(None).iter().all(|x| !x.1));
    }
}
