// Before and after maps (asked for by the Models project): how a model's experts changed from the original, to after a
// cut, to after a heal, for every expert on every layer, on one colour scale. Made from the model files alone: no model
// is loaded and no graphics card is used. It takes the fNRI difference map (lab_watch.rs `change_map`) further: three
// files, a different number of experts kept on each layer, and pictures for a model card, light and dark
// (lab_maps_pic.rs).
//
// - The files are GGUF, in one part or several (-00001-of-00003), of any type lab_watch.rs `unpack_row` reads.
// - Which of the original's experts each kept one is: the keep list, when one is given or lies beside the cut file; else
//   it is worked out by matching the weights.
// - 8 rows of each expert's tensors are read, the same ones in every file (lab_watch.rs `sample_rows`), so a map is a
//   sample, not a full comparison. "Changed" is the size of the difference as a share of the original's own size.
// - A map is kept in <lab>/maps/<id>/: map.json (every number), about.json (what the page lists) and the pictures.
//
// GET /api/lab/maps; POST /api/lab/maps/{make,stop,show,delete}, on this computer only.

use crate::js::{self, get};
use crate::lab::{lab_dir, lab_on};
use crate::lab_cut::Signal;
use crate::lab_gguf::{read_gguf, Gguf, Tensor};
use crate::lab_watch::{brain_by, keep_beside, packed_bytes, row_bytes, sample_rows, type_name, unpack_row};
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Which kinds of weights besides the experts are followed, layer by layer.
pub const OTHERS: [&str; 3] = ["Attention or Mamba", "Shared experts, dense layers", "Router"];
/// Two experts whose weights point the same way this much are the same expert, squeezed or healed.
const SAME: f64 = 0.5;
/// A kept expert further than this from its original means the keep list belongs to other files.
const NOT_SAME: f64 = 0.9;

/// A model's weights, in one file or in parts.
pub struct Weights {
    pub heads: Vec<Gguf>,
    files: Vec<std::fs::File>,
    /// (part, tensor) of every tensor, part after part.
    list: Vec<(usize, usize)>,
}

/// The parts of a model named like model-00001-of-00003.gguf; else the file itself.
fn parts_of_name(file: &Path) -> Vec<PathBuf> {
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let re = regex::Regex::new(r"(?i)^(.*-)(\d{5})-of-(\d{5})(\.gguf)$").unwrap();
    match re.captures(&name) {
        Some(m) if (1..=999).contains(&m[3].parse::<usize>().unwrap_or(0)) => (1..=m[3].parse::<usize>().unwrap()).map(|i| file.with_file_name(format!("{}{i:05}-of-{}{}", &m[1], &m[3], &m[4]))).collect(),
        _ => vec![file.to_path_buf()],
    }
}

impl Weights {
    pub fn open(file: &Path) -> Result<Weights, String> {
        let mut w = Weights { heads: vec![], files: vec![], list: vec![] };
        for (i, p) in parts_of_name(file).iter().enumerate() {
            if i > 0 && !p.is_file() {
                return Err(format!("{} is one part of a model and {} isn't beside it.", js::ps(file), p.file_name().unwrap_or_default().to_string_lossy()));
            }
            let g = read_gguf(p)?;
            w.list.extend((0..g.tensors.len()).map(|t| (i, t)));
            w.heads.push(g);
            w.files.push(std::fs::File::open(p).map_err(|e| e.to_string())?);
        }
        Ok(w)
    }

    pub fn tensors(&self) -> impl Iterator<Item = &Tensor> {
        self.list.iter().map(|(p, t)| &self.heads[*p].tensors[*t])
    }

    /// One row of the tensor at `at` in the list.
    pub fn row(&mut self, at: usize, r: usize) -> Result<Vec<f32>, String> {
        let (p, t) = self.list[at];
        let (g, t) = (&self.heads[p], &self.heads[p].tensors[t]);
        let n = row_bytes(t);
        let mut buf = vec![0u8; n];
        let f = &mut self.files[p];
        f.seek(SeekFrom::Start(g.data_start as u64 + t.offset + (r * n) as u64)).map_err(|e| e.to_string())?;
        f.read_exact(&mut buf).map_err(|_| format!("{} ends early in the file.", t.name))?;
        Ok(unpack_row(&buf, t.kind, t.dims[0] as usize))
    }
}

/// A keep list's rows as numbers in order, as the cutters write the experts; empty for a layer without a row.
pub fn keep_rows(layers: &Value) -> Vec<Vec<usize>> {
    let row = |r: &Value| {
        let mut v: Vec<usize> = r.as_array().into_iter().flatten().filter_map(Value::as_u64).map(|x| x as usize).collect();
        v.sort_unstable();
        v
    };
    layers.as_array().into_iter().flatten().map(row).collect()
}

fn slab_re() -> regex::Regex {
    regex::Regex::new(r"^blk\.(\d+)\.ffn_(gate|up|down|gate_up)_exps\.weight$").unwrap()
}

/// What a file holds, by layer.
struct Shape {
    /// Each layer's expert tensors: (place in the list, name).
    slabs: Vec<Vec<usize>>,
    /// Experts on each layer (0: none).
    experts: Vec<usize>,
    /// Each layer's other weights that are followed: (kind in OTHERS, place).
    others: Vec<Vec<(usize, usize)>>,
    names: HashMap<String, usize>,
    /// The type most of the experts are stored in.
    kind: u32,
}

fn dim(t: &Tensor, i: usize) -> usize {
    t.dims.get(i).copied().unwrap_or(1) as usize
}

fn other_kind(name: &str) -> Option<usize> {
    if name == "ffn_gate_inp.weight" {
        return Some(2);
    }
    if !name.ends_with(".weight") || name.contains("norm") || name.contains("gate_inp") || name.contains("_exps") {
        return None;
    }
    if name.starts_with("attn") || name.starts_with("ssm") {
        return Some(0);
    }
    name.starts_with("ffn_").then_some(1)
}

fn shape_of(w: &Weights, what: &str) -> Result<Shape, String> {
    let (slab, blk) = (slab_re(), regex::Regex::new(r"^blk\.(\d+)\.(.+)$").unwrap());
    let mut s = Shape { slabs: vec![], experts: vec![], others: vec![], names: HashMap::new(), kind: 0 };
    let mut bad: Vec<u32> = vec![];
    let mut sizes: HashMap<u32, f64> = HashMap::new();
    for (at, t) in w.tensors().enumerate() {
        s.names.insert(t.name.clone(), at);
        let Some(m) = blk.captures(&t.name) else { continue };
        let Some(l) = m[1].parse::<usize>().ok().filter(|l| *l < 4096) else { continue };
        while s.experts.len() <= l {
            s.experts.push(0);
            s.slabs.push(vec![]);
            s.others.push(vec![]);
        }
        let is_slab = slab.is_match(&t.name);
        let other = if is_slab { None } else { other_kind(&m[2]).filter(|_| dim(t, 1) > 1 && dim(t, 2) == 1) };
        if !is_slab && other.is_none() {
            continue;
        }
        if packed_bytes(t.kind, dim(t, 0)).is_none() {
            if !bad.contains(&t.kind) {
                bad.push(t.kind);
            }
            continue;
        }
        if let Some(k) = other {
            s.others[l].push((k, at));
            continue;
        }
        let n = dim(t, 2);
        if s.experts[l] != 0 && s.experts[l] != n {
            return Err(format!("{what}: layer {l}'s expert weights don't agree on how many experts there are ({} and {n}).", s.experts[l]));
        }
        s.experts[l] = n;
        s.slabs[l].push(at);
        *sizes.entry(t.kind).or_default() += dim(t, 0) as f64 * dim(t, 1) as f64 * n as f64;
    }
    if !bad.is_empty() {
        return Err(format!("{what} keeps some weights in a way the map can't read ({}).", bad.iter().map(|t| type_name(*t)).collect::<Vec<_>>().join(", ")));
    }
    if s.experts.iter().all(|n| *n == 0) {
        return Err(format!("{what} has no experts. These maps are for mixture-of-experts models."));
    }
    s.kind = sizes.iter().max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(a.0))).map_or(0, |x| *x.0);
    Ok(s)
}

/// About how far rounding alone moves weights stored as `t`, as a share of their size: llama.cpp's own packing of
/// random bell-curve numbers, no importance matrix. Real weights differ, so this is an estimate.
pub fn rounding(t: u32) -> f64 {
    match t {
        0 | 1 | 30 => 0.0,
        8 => 0.005,
        14 => 0.017,
        13 | 6 | 7 => 0.035,
        12 | 2 | 3 | 20 | 23 => 0.075,
        39 => 0.114,
        11 | 21 => 0.14,
        18 => 0.18,
        22 => 0.25,
        10 => 0.27,
        17 => 0.30,
        16 => 0.34,
        29 | 19 => 0.47,
        41 => 0.60,
        _ => 0.72,
    }
}

/// Which original expert each of `b`'s experts on a layer is, by the row in the middle of its first tensor.
fn match_layer(a: &mut Weights, sa: &Shape, b: &mut Weights, sb: &Shape, l: usize) -> Result<Vec<usize>, String> {
    let at = sb.slabs[l][0];
    let (tb, name) = { let t = b.tensors().nth(at).unwrap(); (t.dims.clone(), t.name.clone()) };
    let other = sa.names.get(&name).copied();
    let ta = other.map(|o| a.tensors().nth(o).unwrap().dims.clone());
    let unlike = || format!("Layer {l}'s experts aren't built like the original's. Pick the model the cut was made from.");
    let (Some(other), Some(ta)) = (other, ta) else { return Err(unlike()) };
    if ta[..2] != tb[..2] {
        return Err(unlike());
    }
    let per = tb[1] as usize;
    let rows = |w: &mut Weights, at: usize, n: usize| -> Result<Vec<Vec<f32>>, String> {
        (0..n)
            .map(|e| {
                let mut y = w.row(at, e * per + per / 2)?;
                let size = y.iter().map(|x| x * x).sum::<f32>().sqrt();
                y.iter_mut().for_each(|x| *x /= size.max(f32::MIN_POSITIVE));
                Ok(y)
            })
            .collect()
    };
    let (ra, rb) = (rows(a, other, sa.experts[l])?, rows(b, at, sb.experts[l])?);
    let mut out = vec![];
    for y in &rb {
        let best = ra.iter().enumerate().map(|(e, x)| (e, x.iter().zip(y).map(|(p, q)| p * q).sum::<f32>() as f64)).max_by(|p, q| p.1.total_cmp(&q.1));
        match best {
            Some((e, c)) if c > SAME && !out.contains(&e) => out.push(e),
            _ => return Err(format!("It can't be told from the weights which of the original's experts layer {l} kept. Give the cut's keep list.")),
        }
    }
    Ok(out)
}

/// For every layer, the original expert each of the file's experts is.
fn line_up(a: &mut Weights, sa: &Shape, b: &mut Weights, sb: &Shape, keep: Option<&[Vec<usize>]>) -> Result<Vec<Vec<usize>>, String> {
    if sa.experts.len() != sb.experts.len() {
        return Err(format!("The original has {} layers and the cut model {}, so they can't be lined up.", sa.experts.len(), sb.experts.len()));
    }
    let with: Vec<usize> = (0..sa.experts.len()).filter(|l| sa.experts[*l] > 0).collect();
    let keep = match keep {
        // A list with a row for each layer, or only for the layers that have experts.
        Some(k) if k.len() == with.len() && k.len() != sa.experts.len() => {
            let mut all = vec![vec![]; sa.experts.len()];
            with.iter().zip(k).for_each(|(l, r)| all[*l] = r.clone());
            Some(all)
        }
        Some(k) if k.len() <= sa.experts.len() => {
            let mut all = k.to_vec();
            all.resize(sa.experts.len(), vec![]);
            Some(all)
        }
        Some(k) => return Err(format!("The keep list has {} layers and the model {}.", k.len(), sa.experts.len())),
        None => None,
    };
    let mut out = vec![];
    for l in 0..sa.experts.len() {
        let (n, of) = (sb.experts[l], sa.experts[l]);
        out.push(match &keep {
            _ if n > of => return Err(format!("Layer {l} has {n} experts and the original's {of}. Pick the model the cut was made from.")),
            _ if n == 0 => vec![],
            _ if n == of && keep.as_ref().map_or(true, |k| k[l].is_empty() || k[l].len() == n) => (0..n).collect(),
            Some(k) => {
                let r = &k[l];
                let ok = !r.is_empty() && r.len() <= n && r.iter().all(|e| *e < of) && r.windows(2).all(|w| w[0] != w[1]);
                if !ok {
                    return Err(format!("The keep list doesn't fit layer {l}: it names {} experts and the file has {n} of the original's {of}.", r.len()));
                }
                // Fewer than the file has: the rest are empty places, left out of the map.
                r.clone()
            }
            None => match_layer(a, sa, b, sb, l)?,
        });
    }
    Ok(out)
}

/// The three stages' files.
pub struct Ask {
    pub original: PathBuf,
    pub cut: Option<PathBuf>,
    pub healed: Option<PathBuf>,
    pub keep: Option<Vec<Vec<usize>>>,
}

/// Four figures are plenty for a colour.
fn short(x: f64) -> Value {
    if x == 0.0 { json!(0) } else { json!(format!("{x:.3e}").parse::<f64>().unwrap_or(0.0)) }
}

/// How far two readings of the same rows are apart, and the first one's size (both squared and summed).
fn apart(base: &[f32], y: &[f32]) -> (f64, f64) {
    base.iter().zip(y).fold((0.0, 0.0), |(d, s), (a, b)| (d + ((a - b) as f64).powi(2), s + (*a as f64).powi(2)))
}

/// The maps' numbers. Lists are layers of the original's experts; null is an expert cut out, or a layer without any.
/// `strength`: each expert's size against its layer's average in the original. `change`: how far it moved: "cut" and
/// "healed" from the original, "heal" from the cut model. `others`: the same for each kind in OTHERS, by layer.
pub fn make(ask: &Ask, on: &mut dyn FnMut(f64), stop: &Signal) -> Result<Value, String> {
    let mut o = Weights::open(&ask.original)?;
    let so = shape_of(&o, "The original")?;
    // (name, its weights, its shape, which original each expert is)
    let mut stages: Vec<(&str, Weights, Shape, Vec<Vec<usize>>)> = vec![];
    for (key, words, file) in [("cut", "The cut model", &ask.cut), ("healed", "The healed model", &ask.healed)] {
        let Some(file) = file else { continue };
        let mut w = Weights::open(file)?;
        let s = shape_of(&w, words)?;
        // A heal moves no expert to another place, so the cut's own list holds for it.
        let map = match stages.first().filter(|c| c.2.experts == s.experts) {
            Some(c) => c.3.clone(),
            None => line_up(&mut o, &so, &mut w, &s, ask.keep.as_deref())?,
        };
        stages.push((key, w, s, map));
    }
    if stages.is_empty() {
        return Err("Pick the cut or the healed model to compare with the original.".into());
    }
    let layers = so.experts.len();
    let both = stages.len() == 2;
    let mut strength: Vec<(&str, Vec<Value>)> = std::iter::once("original").chain(stages.iter().map(|s| s.0)).map(|k| (k, vec![])).collect();
    let mut change: Vec<(&str, Vec<Value>)> = stages.iter().map(|s| s.0).chain(both.then_some("heal")).map(|k| (k, vec![])).collect();
    let mut others: Vec<(&str, Vec<Vec<Value>>)> = change.iter().map(|c| (c.0, vec![vec![]; OTHERS.len()])).collect();
    let mut rows_read = 0usize;
    let mut moved = vec![];
    for l in 0..layers {
        if stop.aborted() {
            return Err("You stopped it.".into());
        }
        on(l as f64 / layers as f64);
        let n = so.experts[l];
        // Where each original expert is in each stage.
        let place: Vec<Vec<Option<usize>>> = stages.iter().map(|s| { let mut p = vec![None; n]; s.3[l].iter().enumerate().for_each(|(i, e)| p[*e] = Some(i)); p }).collect();
        // Sums of squares: the original's (own) and each stage's size, and the differences as in `change`, each with
        // what it is a share of.
        let mut size = vec![vec![(0f64, 0usize); n]; stages.len() + 1];
        let mut diff = vec![vec![(0f64, 0f64); n]; change.len()];
        for &at in &so.slabs[l] {
            let t = o.tensors().nth(at).unwrap().clone();
            let per = dim(&t, 1);
            let same: Vec<usize> = stages.iter().map(|s| s.2.names.get(&t.name).copied().filter(|x| { let u = s.1.tensors().nth(*x).unwrap(); u.dims[..2] == t.dims[..2] }).ok_or_else(|| format!("{} isn't built the same in every file. Pick models made from this original.", t.name))).collect::<Result<_, _>>()?;
            for e in 0..n {
                for r in sample_rows(0, per) {
                    let y = o.row(at, e * per + r)?;
                    rows_read += 1;
                    let add = |s: &mut (f64, usize), y: &[f32]| { s.0 += y.iter().map(|v| (*v as f64).powi(2)).sum::<f64>(); s.1 += y.len(); };
                    add(&mut size[0][e], &y);
                    let mut ys: Vec<Option<Vec<f32>>> = vec![];
                    for (i, s) in stages.iter_mut().enumerate() {
                        let Some(p) = place[i][e] else { ys.push(None); continue };
                        let z = s.1.row(same[i], p * per + r)?;
                        rows_read += 1;
                        add(&mut size[i + 1][e], &z);
                        let (d, b) = apart(&y, &z);
                        diff[i][e].0 += d;
                        diff[i][e].1 += b;
                        ys.push(Some(z));
                    }
                    if let [Some(c), Some(h)] = &ys[..] {
                        let (d, b) = apart(c, h);
                        diff[2][e].0 += d;
                        diff[2][e].1 += b;
                    }
                }
            }
        }
        let rms = |x: (f64, usize)| if x.1 > 0 { Some((x.0 / x.1 as f64).sqrt()) } else { None };
        let mean = size[0].iter().filter_map(|x| rms(*x)).sum::<f64>() / n.max(1) as f64;
        for (i, s) in strength.iter_mut().enumerate() {
            s.1.push(json!(size[i].iter().map(|x| rms(*x).filter(|_| mean > 0.0).map_or(Value::Null, |v| short(v / mean))).collect::<Vec<_>>()));
        }
        for (i, c) in change.iter_mut().enumerate() {
            let v: Vec<Option<f64>> = diff[i].iter().map(|x| if x.1 > 0.0 { Some((x.0 / x.1).sqrt()) } else { None }).collect();
            if i == 0 {
                moved.extend(v.iter().flatten().copied());
            }
            c.1.push(json!(v.into_iter().map(|x| x.map_or(Value::Null, short)).collect::<Vec<_>>()));
        }
        // Everything else on the layer that is followed.
        let mut sums = vec![vec![(0f64, 0f64); OTHERS.len()]; change.len()];
        for &(kind, at) in &so.others[l] {
            let t = o.tensors().nth(at).unwrap().clone();
            let router = kind == 2;
            let same: Vec<Option<usize>> = stages.iter().map(|s| s.2.names.get(&t.name).copied().filter(|x| { let u = s.1.tensors().nth(*x).unwrap(); dim(u, 0) == dim(&t, 0) && packed_bytes(u.kind, dim(u, 0)).is_some() && (router || dim(u, 1) == dim(&t, 1)) })).collect();
            // A cut takes rows out of the router; only experts every stage kept are compared.
            let rows: Vec<usize> = if router { (0..n.min(dim(&t, 1))).filter(|e| place.iter().all(|p| p[*e].is_some())).collect() } else { (0..dim(&t, 1)).collect() };
            for r in sample_rows(0, rows.len()).into_iter().map(|i| rows[i]) {
                let y = o.row(at, r)?;
                rows_read += 1;
                let mut ys: Vec<Option<Vec<f32>>> = vec![];
                for (i, s) in stages.iter_mut().enumerate() {
                    let row = if router { place[i][r] } else { Some(r) };
                    let (Some(at), Some(row)) = (same[i], row) else { ys.push(None); continue };
                    let z = s.1.row(at, row)?;
                    rows_read += 1;
                    let (d, b) = apart(&y, &z);
                    sums[i][kind].0 += d;
                    sums[i][kind].1 += b;
                    ys.push(Some(z));
                }
                if let [Some(c), Some(h)] = &ys[..] {
                    let (d, b) = apart(c, h);
                    sums[2][kind].0 += d;
                    sums[2][kind].1 += b;
                }
            }
        }
        for (i, x) in others.iter_mut().enumerate() {
            for k in 0..OTHERS.len() {
                x.1[k].push(if sums[i][k].1 > 0.0 { short((sums[i][k].0 / sums[i][k].1).sqrt()) } else { Value::Null });
            }
        }
    }
    moved.sort_by(f64::total_cmp);
    if moved.get(moved.len() / 2).is_some_and(|m| *m > NOT_SAME) {
        return Err("Most kept experts look nothing like the original ones they should be. Check that the keep list and the original belong to this cut.".into());
    }
    on(1.0);
    let obj = |l: Vec<(&str, Vec<Value>)>| Value::Object(l.into_iter().map(|(k, v)| (k.to_string(), Value::Array(v))).collect());
    let kinds: Vec<(&str, u32)> = std::iter::once(("original", so.kind)).chain(stages.iter().map(|s| (s.0, s.2.kind))).collect();
    Ok(json!({
        "format": "lightsmith-change-map", "layers": layers, "experts": so.experts.iter().max(), "expertsBefore": so.experts,
        "kept": Value::Object(stages.iter().map(|s| (s.0.to_string(), json!(s.3.iter().map(Vec::len).collect::<Vec<_>>()))).collect()),
        "types": Value::Object(kinds.iter().map(|k| (k.0.to_string(), json!(type_name(k.1)))).collect()),
        "rounding": Value::Object(kinds.iter().map(|k| (k.0.to_string(), json!(rounding(k.1)))).collect()),
        "strength": obj(strength), "change": obj(change),
        "others": Value::Object(others.into_iter().map(|(k, v)| (k.to_string(), json!(v))).collect()), "rows": rows_read,
    }))
}

/// Every number of a map (or a list of lists), nulls left out.
pub fn numbers(v: &Value) -> Vec<f64> {
    match v {
        Value::Array(a) => a.iter().flat_map(numbers).collect(),
        Value::Object(o) => o.values().flat_map(numbers).collect(),
        x => x.as_f64().into_iter().collect(),
    }
}

/// A share as a percentage with two figures.
pub fn percent(x: f64) -> String {
    let p = x * 100.0;
    if p == 0.0 {
        "0%".into()
    } else if p < 0.01 {
        "under 0.01%".into()
    } else if p < 1.0 {
        format!("{}%", (p * 100.0).round() / 100.0)
    } else if p < 10.0 {
        format!("{}%", (p * 10.0).round() / 10.0)
    } else {
        format!("{}%", p.round())
    }
}

/// What the maps say, in words, so the colours are never the only way to know.
pub fn in_words(m: &Value) -> Vec<String> {
    let mut out = vec![];
    let mean = |v: &Value| { let n = numbers(v); if n.is_empty() { 0.0 } else { n.iter().sum::<f64>() / n.len() as f64 } };
    let total: f64 = numbers(&m["expertsBefore"]).iter().sum();
    let stage = if m["kept"]["cut"].is_array() { "cut" } else { "healed" };
    let kept: Vec<f64> = numbers(&m["kept"][stage]).into_iter().filter(|n| *n > 0.0).collect();
    let (lo, hi) = kept.iter().fold((f64::MAX, 0f64), |(a, b), n| (a.min(*n), b.max(*n)));
    let sum: f64 = kept.iter().sum();
    if sum < total {
        out.push(format!("The cut kept {sum} of {total} experts, {} on each layer.", if lo == hi { lo.to_string() } else { format!("between {lo} and {hi}") }));
    } else {
        out.push("No expert was taken out.".into());
    }
    for (k, words) in [("cut", "After the cut, the experts that stayed are"), ("healed", "After the heal, they are"), ("heal", "The heal alone moved them")] {
        let c = &m["change"][k];
        if !c.is_array() {
            continue;
        }
        let most = c.as_array().unwrap().iter().enumerate().map(|(l, r)| (l, mean(r))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0, 0.0));
        let from = if k == "heal" { "" } else { " from the original" };
        out.push(if numbers(c).iter().all(|x| *x == 0.0) {
            format!("{words} {}.", if k == "heal" { "by nothing: no expert was changed" } else { "exactly the original's" })
        } else {
            format!("{words} {}{} on average{from}, most on layer {} ({}).", if k == "heal" { "by " } else { "" }, percent(mean(c)), most.0, percent(most.1))
        });
    }
    let last = if m["others"]["heal"].is_array() { "heal" } else { stage };
    let rest: Vec<String> = OTHERS.iter().enumerate().filter_map(|(i, w)| { let n = numbers(&m["others"][last][i]); (!n.is_empty()).then(|| format!("{} {}", w.to_lowercase(), percent(n.iter().sum::<f64>() / n.len() as f64))) }).collect();
    if !rest.is_empty() {
        out.push(format!("Other weights, changed on average {}: {}.", if last == "heal" { "by the heal" } else { "from the original" }, rest.join(", ")));
    }
    let round = numbers(&m["rounding"]).into_iter().fold(0.0, f64::max);
    if round > 0.0 {
        let types: Vec<String> = ["original", "cut", "healed"].iter().filter_map(|k| m["types"][*k].as_str().map(|t| format!("{k} {t}"))).collect();
        out.push(format!("These files are packed ({}), and rounding alone can look like a change of about {} (an estimate). For what the cut and the heal did, make the map from the BF16 files, before packing.", types.join(", "), percent(round)));
    }
    out
}

// ---------------------------------------------------------------- the page and the routes

/// The map being made: its id, its progress and its Stop. One at a time.
#[derive(Default)]
pub struct Maps {
    now: Mutex<Option<(String, f64, Signal)>>,
    /// Why the last one failed.
    failed: Mutex<String>,
}

impl Maps {
    fn now(&self) -> std::sync::MutexGuard<'_, Option<(String, f64, Signal)>> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn failed(&self) -> std::sync::MutexGuard<'_, String> {
        self.failed.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Frees the place when the thread ends, however it ends.
struct Done(Brain);

impl Drop for Done {
    fn drop(&mut self) {
        *self.0.lab.maps().now() = None;
        self.0.lab.broadcast(&self.0, json!({ "type": "lab-maps" }));
    }
}

fn maps_dir(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("maps")
}

/// GET /api/lab/maps: the models here made of experts, the maps so far (newest first) and the one being made.
pub fn get_maps(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    if !lab_on(&cfg) {
        return Reply::err(403, "The Lab is off.");
    }
    let models: Vec<Value> = crate::lab::lab_brains(&cfg, &b.machine)
        .iter()
        .filter_map(|x| {
            let f = crate::lab_gguf::inspect(&js::string_or_empty(x.get("gguf")), None).ok()??;
            (js::number(f.get("experts")) > 0.0).then(|| json!({ "id": x["id"], "name": x["name"], "experts": f["experts"], "layers": f["layers"], "type": f["fileType"], "gguf": x["gguf"] }))
        })
        .collect();
    let mut maps: Vec<Value> = std::fs::read_dir(maps_dir(&cfg)).into_iter().flatten().flatten().filter_map(|e| js::read_json(&e.path().join("about.json"))).collect();
    maps.sort_by(|a, b| js::number(b.get("at")).total_cmp(&js::number(a.get("at"))));
    let now = b.lab.maps().now().as_ref().map(|n| json!({ "name": n.0, "progress": n.1 })).unwrap_or(Value::Null);
    Reply::ok(json!({ "models": models, "maps": maps, "making": now, "failed": *b.lab.maps().failed() }))
}

/// A stage's file: a model in the Lab by its id, or a GGUF file by its path. (its name, the file)
fn file_of(b: &Brain, cfg: &Value, v: Option<&Value>, what: &str) -> Result<Option<(String, PathBuf)>, String> {
    let t = js::trim(&js::string_or_empty(v)).trim_matches('"').to_string();
    if t.is_empty() {
        return Ok(None);
    }
    if let Some(m) = brain_by(b, cfg, Some(&json!(t))) {
        return Ok(Some((js::string_or_empty(m.get("name")), PathBuf::from(js::string_or_empty(m.get("gguf"))))));
    }
    let p = PathBuf::from(&t);
    if !t.to_lowercase().ends_with(".gguf") || !p.is_file() {
        return Err(format!("{what} isn't a GGUF file on this computer. A model in safetensors files has to be converted to a BF16 GGUF first."));
    }
    Ok(Some((p.file_stem().unwrap_or_default().to_string_lossy().into_owned(), p)))
}

fn start(b: &Brain, cfg: &Value, bd: &Value) -> Result<Value, String> {
    let (oname, original) = file_of(b, cfg, get(bd, "original"), "The original")?.ok_or("Pick the original model.")?;
    let cut = file_of(b, cfg, get(bd, "cut"), "The cut model")?;
    let healed = file_of(b, cfg, get(bd, "healed"), "The healed model")?;
    let last = healed.as_ref().or(cut.as_ref()).ok_or("Pick the cut or the healed model to compare with the original.")?;
    let files: Vec<&PathBuf> = [Some(&original), cut.as_ref().map(|c| &c.1), healed.as_ref().map(|h| &h.1)].into_iter().flatten().collect();
    if files.iter().enumerate().any(|(i, f)| files[..i].contains(f)) {
        return Err("Two stages are the same file. Pick a different one for each.".into());
    }
    let named = js::trim(&js::string_or_empty(get(bd, "keepFile"))).trim_matches('"').to_string();
    let list = |j: &Value| ["layers", "keep"].iter().map(|k| &j[*k]).find(|l| l.is_array()).map(keep_rows);
    let keep = if named.is_empty() {
        // Beside the first file that was cut; the weights tell when there is none.
        let f = &cut.as_ref().unwrap_or(last).1;
        let g = read_gguf(f)?;
        let facts = crate::lab_gguf::brain_facts(&g);
        keep_beside(&json!({ "gguf": js::ps(f) }), js::number(facts.get("layers")), js::number(facts.get("experts"))).map(|k| keep_rows(&k.1))
    } else {
        Some(js::read_json(Path::new(&named)).as_ref().and_then(list).filter(|l| !l.is_empty()).ok_or("That keep file has no list of experts in it.")?)
    };
    let title = js::trim(&js::string_or_empty(get(bd, "name"))).chars().take(80).collect::<String>();
    let name = if title.is_empty() { last.0.clone() } else { title };
    let stamp: String = js::iso_time(js::now_ms()).chars().filter(char::is_ascii_digit).take(14).collect();
    let slug: String = crate::place::slug_of(&name).chars().take(40).collect();
    let id = format!("{}-{stamp}", if slug.is_empty() { "map" } else { slug.trim_matches('-') });
    let stop = Signal::default();
    {
        let mut now = b.lab.maps().now();
        if now.is_some() {
            return Err("A map is already being made. One at a time.".into());
        }
        *now = Some((name.clone(), 0.0, stop.clone()));
    }
    b.lab.maps().failed().clear();
    let names = json!({ "original": oname, "cut": cut.as_ref().map(|c| &c.0), "healed": healed.as_ref().map(|h| &h.0) });
    let ask = Ask { original, cut: cut.map(|c| c.1), healed: healed.map(|h| h.1), keep };
    let (done, dir, me) = (Done(b.twin()), maps_dir(cfg).join(&id), b.twin());
    let (started, at) = (json!({ "started": id }), js::num(js::now_ms().floor()));
    std::thread::Builder::new()
        .name("lab-maps".into())
        .spawn(move || {
            let _done = done;
            let made = (|| -> Result<(), String> {
                let mut last = std::time::Instant::now();
                let mut on = |p: f64| {
                    if let Some(n) = me.lab.maps().now().as_mut() {
                        n.1 = p;
                    }
                    if last.elapsed().as_millis() > 1000 {
                        last = std::time::Instant::now();
                        me.lab.broadcast(&me, json!({ "type": "lab-maps" }));
                    }
                };
                let mut m = make(&ask, &mut on, &stop)?;
                m["name"] = json!(name);
                m["names"] = names;
                m["words"] = json!(in_words(&m));
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                let mut pictures = vec![];
                for (what, dark) in [("change", false), ("change", true), ("strength", false), ("strength", true)] {
                    let f = dir.join(format!("{what}-{}.png", if dark { "dark" } else { "light" }));
                    std::fs::write(&f, crate::lab_maps_pic::picture(&m, what, dark)).map_err(|e| e.to_string())?;
                    pictures.push(json!({ "what": what, "dark": dark, "file": js::ps(&f) }));
                }
                crate::forge::write_json(&dir.join("map.json"), &m).map_err(|e| e.to_string())?;
                let about = json!({ "id": id, "name": m["name"], "names": m["names"], "types": m["types"], "words": m["words"], "pictures": pictures, "at": at, "dir": js::ps(&dir) });
                crate::forge::write_json(&dir.join("about.json"), &about).map_err(|e| e.to_string())
            })();
            if let Err(e) = made {
                if !dir.join("about.json").exists() && dir.exists() {
                    let _ = std::fs::remove_dir_all(&dir);
                }
                *me.lab.maps().failed() = e;
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(started)
}

/// POST /api/lab/maps/{make,stop,show,delete}. make: { original, cut?, healed?, keepFile?, name? }, each stage a model's id or
/// the path of a GGUF file. show: { id, what, dark }, a picture in its folder.
pub fn post_maps(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    if !lab_on(&cfg) {
        return Reply::err(403, "The Lab is off.");
    }
    if !c.local {
        return Reply::err(403, "Maps can only be made on this computer.");
    }
    let bd = crate::lab_jobs::body(c);
    crate::lab_play::reply(match c.path.strip_prefix("/api/lab/maps/").unwrap_or("") {
        "make" => start(b, &cfg, &bd),
        "stop" => {
            if let Some(n) = b.lab.maps().now().as_ref() {
                n.2.abort();
            }
            Ok(json!({ "stopping": true }))
        }
        "show" => {
            let (id, what, dark) = (js::string_or_empty(bd.get("id")), js::string_or_empty(bd.get("what")), js::truthy(bd.get("dark")));
            let name = format!("{}-{}.png", if what == "strength" { "strength" } else { "change" }, if dark { "dark" } else { "light" });
            let f = maps_dir(&cfg).join(&id).join(name);
            if !crate::lab_rent::id_ok(&id) || !f.is_file() {
                Err("There is no map by that name.".into())
            } else if crate::shell::open::reveal(b, &js::ps(&f)) {
                Ok(json!({ "shown": true }))
            } else {
                Err(format!("This computer has no program to show it with. The picture is {}", js::ps(&f)))
            }
        }
        "delete" => {
            let id = js::string_or_empty(bd.get("id"));
            let dir = maps_dir(&cfg).join(&id);
            if !crate::lab_rent::id_ok(&id) || !dir.join("about.json").is_file() {
                Err("There is no map by that name.".into())
            } else {
                std::fs::remove_dir_all(&dir).map(|_| json!({ "deleted": id })).map_err(|e| e.to_string())
            }
        }
        _ => return Reply::err(404, "no"),
    })
}
