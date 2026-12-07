// The Lab's own cutter and what it works from (lab-gguf.js writeGguf, checkKeep, readCounts, busiest; lab-fold.js
// foldGguf; lab-plan.js lessonSkills and maskFor): a new brain file written from an old one with only the kept experts,
// or with the other experts folded into them, or a reader file without its sight or hearing part; the per-expert
// counts llama-imatrix leaves; and the lesson text those counts are made on.
//
// Everything here works in pieces: a 20 GB brain is never held in memory, and Stop is looked at between pieces. A file
// is written as "<name>.part" and renamed when whole, so a stopped or failed cut leaves nothing half-made.

use crate::js::{self, get, truthy};
use crate::lab_gguf::{brain_facts, is_expert_tensor, read_gguf, tensor_bytes, ty, Gguf};
use serde_json::{json, Value};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// A job's Stop button (Node's AbortSignal): pressed once, seen everywhere the job looks.
#[derive(Clone, Default, Debug)]
pub struct Signal(Arc<AtomicBool>);

impl Signal {
    pub fn abort(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn aborted(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
    /// The flag itself, for the streamed asks (agent::stream::chat).
    pub fn flag(&self) -> &AtomicBool {
        &self.0
    }
}

pub const STOPPED: &str = "Stopped.";

/// Per-expert counts by layer: a layer without counts is None (a hole in Node's array).
pub type Counts = Vec<Option<Vec<f64>>>;

pub(crate) fn io_err(e: std::io::Error) -> String {
    e.to_string()
}

/// The JSON of a counts or keep table: a layer without a row is null, as JSON.stringify writes a hole.
pub fn rows_json<T: Clone>(rows: &[Option<Vec<T>>]) -> Value
where
    Value: From<T>,
{
    Value::Array(rows.iter().map(|r| r.as_ref().map(|x| Value::Array(x.iter().cloned().map(Value::from).collect())).unwrap_or(Value::Null)).collect())
}

/// readCounts: the per-expert counts llama-imatrix writes (blk.N.ffn_gate_exps.weight.counts and the up ones, F32).
pub fn read_counts(file: &Path) -> Result<Counts, String> {
    let g = read_gguf(file)?;
    let mut f = File::open(file).map_err(io_err)?;
    let mut layers: Counts = vec![];
    for t in &g.tensors {
        let Some(li) = counts_layer(&t.name) else { continue };
        if t.kind != 0 {
            continue;
        }
        if layers.get(li).is_some_and(Option::is_some) {
            continue;
        }
        let n = if t.bytes.is_finite() && t.bytes > 0.0 { t.bytes as usize } else { 0 };
        let mut b = vec![0u8; n];
        f.seek(SeekFrom::Start(g.data_start as u64 + t.offset)).map_err(io_err)?;
        let got = read_full(&mut f, &mut b).map_err(io_err)?;
        b.truncate(got);
        if layers.len() <= li {
            layers.resize(li + 1, None);
        }
        layers[li] = Some(b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f64).collect());
    }
    Ok(layers)
}

/// /^blk\.(\d+)\.ffn_(gate|up|gate_up)_exps\.weight\.counts$/: the layer.
fn counts_layer(name: &str) -> Option<usize> {
    let rest = name.strip_prefix("blk.")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let tail = rest[digits..].strip_prefix('.')?;
    if ["ffn_gate_exps.weight.counts", "ffn_up_exps.weight.counts", "ffn_gate_up_exps.weight.counts"].contains(&tail) {
        rest[..digits].parse().ok()
    } else {
        None
    }
}

pub(crate) fn read_full(f: &mut File, b: &mut [u8]) -> std::io::Result<usize> {
    let mut n = 0;
    while n < b.len() {
        let k = f.read(&mut b[n..])?;
        if k == 0 {
            break;
        }
        n += k;
    }
    Ok(n)
}

/// busiest: the n busiest experts of each layer, by count (ties by number), in number order.
pub fn busiest(counts: &Counts, n: usize) -> Vec<Option<Vec<usize>>> {
    counts
        .iter()
        .map(|row| {
            row.as_ref().map(|r| {
                let mut v: Vec<(f64, usize)> = r.iter().copied().zip(0..).collect();
                v.sort_by(|a, b| by_desc(a.0, b.0).then(a.1.cmp(&b.1)));
                let mut ids: Vec<usize> = v.into_iter().take(n).map(|x| x.1).collect();
                ids.sort();
                ids
            })
        })
        .collect()
}

/// `b - a` as a sort answer (NaN counts as equal, as a comparator giving NaN does).
fn by_desc(a: f64, b: f64) -> std::cmp::Ordering {
    let d = b - a;
    if d > 0.0 {
        std::cmp::Ordering::Greater
    } else if d < 0.0 {
        std::cmp::Ordering::Less
    } else {
        std::cmp::Ordering::Equal
    }
}

/// `Number(t.name.split('.')[1])` as an index, when it is one.
fn layer_of(name: &str) -> Option<usize> {
    let n = js::str_number(name.split('.').nth(1).unwrap_or(""));
    (n.is_finite() && n >= 0.0 && n == n.trunc()).then_some(n as usize)
}

/// `keep[li]` when it is a list.
fn keep_row(keep: &Value, li: usize) -> Option<&Vec<Value>> {
    keep.get(li).and_then(Value::as_array)
}

/// checkKeep: '' when the keep list fits the file, else why not. `keep` is whatever the list came as (a file of one's
/// own may hold anything).
pub fn check_keep(g: &Gguf, keep: &Value) -> String {
    let f = brain_facts(g);
    let experts = js::number(f.get("experts"));
    let used = js::number(f.get("used"));
    if experts == 0.0 {
        return "This brain has no experts to cut (it isn't a mixture-of-experts brain).".into();
    }
    if js::number(f.get("groups")) > 1.0 {
        return "This brain groups its experts, and cutting them would break the groups. The Lab can't cut it yet.".into();
    }
    let layers: Vec<usize> = f["expertLayers"].as_array().into_iter().flatten().map(|x| js::number(Some(x)) as usize).collect();
    // `keep?.[f.expertLayers[0]]?.length`: a list's length, or a text's.
    let first = layers.first().and_then(|li| keep.get(*li));
    let n = match first {
        Some(Value::Array(a)) => a.len(),
        Some(Value::String(s)) => js::len16(s),
        _ => 0,
    };
    if n == 0 {
        return "The keep list is empty.".into();
    }
    if (n as f64) < used {
        return format!("The keep list keeps {n} experts, but this brain picks {} for every word, so it needs at least {}.", js::num_text(used), js::num_text(used));
    }
    if (n as f64) >= experts {
        return format!("The keep list keeps all {} experts, so there's nothing to cut.", js::num_text(experts));
    }
    for li in &layers {
        let Some(row) = keep_row(keep, *li).filter(|r| r.len() == n) else { return format!("The keep list has no list of {n} for layer {li}.") };
        let mut seen: Vec<String> = vec![];
        for x in row {
            let key = x.to_string();
            if seen.contains(&key) {
                return format!("The keep list for layer {li} has a repeat or a number that isn't an expert.");
            }
            seen.push(key);
        }
        let bad = row.iter().any(|x| match x.as_f64() {
            Some(v) => v != v.trunc() || v < 0.0 || v >= experts,
            None => true,
        });
        if bad {
            return format!("The keep list for layer {li} has a repeat or a number that isn't an expert.");
        }
    }
    for t in &g.tensors {
        if is_expert_tensor(&t.name) && tensor_bytes(t.kind, &t.dims).is_none() {
            return format!("{} is stored in a way the Lab can't cut (type {}).", t.name, t.kind);
        }
    }
    String::new()
}

/// A keep list as whole expert numbers per layer (after check_keep said it fits).
fn keep_ids(keep: &Value, li: usize) -> Option<Vec<usize>> {
    keep_row(keep, li).map(|r| {
        let mut v: Vec<usize> = r.iter().map(|x| x.as_f64().unwrap_or(0.0) as usize).collect();
        v.sort();
        v
    })
}

/// maskFor: Brain Engine's mask, one list per layer it runs (null for a layer without experts, which keeps them all).
pub fn mask_for(keep: &Value, facts: &serde_json::Map<String, Value>) -> Value {
    let engine_layers = js::number(facts.get("engineLayers"));
    let n = if engine_layers > 0.0 {
        engine_layers as usize
    } else {
        let layers = js::number(facts.get("layers"));
        let layers = if layers.is_nan() { 0.0 } else { layers };
        (layers as usize).max(keep.as_array().map(Vec::len).unwrap_or(0))
    };
    Value::Array((0..n).map(|i| keep.get(i).filter(|r| r.is_array()).cloned().unwrap_or(Value::Null)).collect())
}

// ---------------------------------------------------------------- writing a GGUF file

/// One setting's bytes (lab-gguf.js encodeKv), for a setting being changed.
fn encode_kv(key: &str, kind: u32, value: &Value) -> Result<Vec<u8>, String> {
    let mut b = (key.len() as u64).to_le_bytes().to_vec();
    b.extend(key.as_bytes());
    b.extend(kind.to_le_bytes());
    let n = js::number(Some(value));
    // Buffer's writers take the number as JavaScript would store it in that many bytes.
    let int = |n: f64| if n.is_finite() { n.trunc() as i128 } else { 0 };
    match kind {
        ty::STRING => {
            let s = js::string(Some(value));
            b.extend((s.len() as u64).to_le_bytes());
            b.extend(s.as_bytes());
        }
        ty::U8 => b.push(int(n) as u8),
        ty::I8 => b.push(int(n) as i8 as u8),
        ty::U16 => b.extend((int(n) as u16).to_le_bytes()),
        ty::I16 => b.extend((int(n) as i16).to_le_bytes()),
        ty::U32 => b.extend((int(n) as u32).to_le_bytes()),
        ty::I32 => b.extend((int(n) as i32).to_le_bytes()),
        ty::F32 => b.extend((n as f32).to_le_bytes()),
        ty::BOOL => b.push(u8::from(truthy(Some(value)))),
        ty::U64 => b.extend((int(n) as u64).to_le_bytes()),
        ty::I64 => b.extend((int(n) as i64).to_le_bytes()),
        ty::F64 => b.extend(n.to_le_bytes()),
        _ => return Err(format!("Can't change a value of type {kind}.")),
    }
    Ok(b)
}

/// A tensor of the new file: where its bytes come from.
struct OutTensor {
    name: String,
    dims: Vec<u64>,
    kind: u32,
    bytes: f64,
    /// Where it was in the old file's data, and how long it was there.
    from: u64,
    src_bytes: f64,
    /// For a cut tensor: the size of one expert's slab and the experts kept, in order.
    cut: Option<(f64, Vec<usize>)>,
    /// For a folded tensor: its layer and part.
    fold: Option<(usize, String)>,
    out_offset: u64,
}

pub(crate) fn align(x: u64, a: u64) -> u64 {
    x.div_ceil(a) * a
}

/// The settings of `g` as bytes, the ones in `set` written again with their new values (kvsFrom).
pub(crate) fn settings_bytes(src: &mut File, g: &Gguf, set: &[(String, Value)]) -> Result<Vec<Vec<u8>>, String> {
    let mut out = vec![];
    let mut seen: Vec<&str> = vec![];
    for kv in &g.kvs {
        if let Some((k, v)) = set.iter().find(|(k, _)| *k == kv.key) {
            if kv.kind == ty::ARRAY {
                return Err(format!("Can't change {}.", kv.key));
            }
            out.push(encode_kv(k, kv.kind, v)?);
            seen.push(k);
        } else {
            let mut b = vec![0u8; (kv.end - kv.start) as usize];
            src.seek(SeekFrom::Start(kv.start)).map_err(io_err)?;
            read_full(src, &mut b).map_err(io_err)?;
            out.push(b);
        }
    }
    for (k, _) in set {
        if !seen.contains(&k.as_str()) {
            return Err(format!("This file has no setting called {k}."));
        }
    }
    Ok(out)
}

/// The header of a new file: the 24 opening bytes, the settings, each tensor's line (with its place set), padded.
fn header(version: u32, kvs: &[Vec<u8>], tensors: &mut [OutTensor], alignment: u64) -> Vec<u8> {
    let mut b = b"GGUF".to_vec();
    b.extend(version.to_le_bytes());
    b.extend((tensors.len() as u64).to_le_bytes());
    b.extend((kvs.len() as u64).to_le_bytes());
    for k in kvs {
        b.extend(k);
    }
    let mut off = 0u64;
    for t in tensors.iter_mut() {
        b.extend((t.name.len() as u64).to_le_bytes());
        b.extend(t.name.as_bytes());
        b.extend((t.dims.len() as u32).to_le_bytes());
        for d in &t.dims {
            b.extend(d.to_le_bytes());
        }
        b.extend(t.kind.to_le_bytes());
        b.extend(off.to_le_bytes());
        t.out_offset = off;
        off = align(off + bytes_u(t.bytes), alignment);
    }
    let pad = align(b.len() as u64, alignment) as usize - b.len();
    b.extend(std::iter::repeat_n(0u8, pad));
    b
}

fn bytes_u(x: f64) -> u64 {
    if x.is_finite() && x > 0.0 {
        x as u64
    } else {
        0
    }
}

/// What writeGguf does to the file: keep only some experts, leave some tensors out, change some settings.
pub struct Cut<'a> {
    pub keep: Option<&'a Value>,
    pub drop: &'a dyn Fn(&str) -> bool,
    pub set: Vec<(String, Value)>,
}

/// writeGguf: `dst` from `src`. Returns how many experts the new file has.
pub fn write_gguf(src: &Path, dst: &Path, cut: Cut, on_progress: &mut dyn FnMut(f64), signal: &Signal) -> Result<f64, String> {
    let g = read_gguf(src)?;
    let f = brain_facts(&g);
    let experts = js::number(f.get("experts"));
    let layers: Vec<usize> = f["expertLayers"].as_array().into_iter().flatten().map(|x| js::number(Some(x)) as usize).collect();
    let mut set = cut.set;
    let mut n = 0usize;
    if let Some(keep) = cut.keep {
        let why = check_keep(&g, keep);
        if !why.is_empty() {
            return Err(why);
        }
        n = layers.first().and_then(|li| keep_row(keep, *li)).map(Vec::len).unwrap_or(0);
        set.push((format!("{}.expert_count", js::string(f.get("arch"))), json!(n)));
    }
    let mut sfd = File::open(src).map_err(io_err)?;
    let part = js::ps(dst) + ".part";
    let mut tensors = vec![];
    for t in g.tensors.iter().filter(|t| !(cut.drop)(&t.name)) {
        let li = layer_of(&t.name);
        let rows = match (cut.keep, li) {
            (Some(k), Some(li)) if is_expert_tensor(&t.name) => keep_ids(k, li),
            _ => None,
        };
        let (dims, bytes, cut) = match rows {
            Some(rows) => {
                if t.dims.last().map(|d| *d as f64) != Some(experts) {
                    return Err(format!("{} doesn't have one slab per expert.", t.name));
                }
                let slab = t.bytes / experts;
                let mut d = t.dims.clone();
                if let Some(last) = d.last_mut() {
                    *last = n as u64;
                }
                (d, slab * n as f64, Some((slab, rows)))
            }
            None => (t.dims.clone(), t.bytes, None),
        };
        tensors.push(OutTensor { name: t.name.clone(), dims, kind: t.kind, bytes, from: t.offset, src_bytes: t.bytes, cut, fold: None, out_offset: 0 });
    }
    let kvs = settings_bytes(&mut sfd, &g, &set)?;
    let alignment = g.alignment as u64;
    let head = header(g.version, &kvs, &mut tensors, alignment);
    let res = (|| -> Result<(), String> {
        let mut out = File::create(&part).map_err(io_err)?;
        out.write_all(&head).map_err(io_err)?;
        let total = tensors.iter().map(|t| t.bytes).sum::<f64>();
        let total = if total == 0.0 { 1.0 } else { total };
        let mut done = 0u64;
        let mut last_tick = 0u64;
        let data_start = g.data_start as u64;
        let mut copy = |out: &mut File, from: u64, to: u64, len: u64, done: &mut u64| -> Result<(), String> {
            const CHUNK: u64 = 64 << 20;
            let mut buf = vec![0u8; CHUNK.min(len) as usize];
            let mut p = 0;
            while p < len {
                if signal.aborted() {
                    return Err(STOPPED.into());
                }
                let k = CHUNK.min(len - p) as usize;
                sfd.seek(SeekFrom::Start(from + p)).map_err(io_err)?;
                if read_full(&mut sfd, &mut buf[..k]).map_err(io_err)? != k {
                    return Err("The brain file ended early while copying.".into());
                }
                out.seek(SeekFrom::Start(to + p)).map_err(io_err)?;
                out.write_all(&buf[..k]).map_err(io_err)?;
                *done += k as u64;
                if *done - last_tick > 256 << 20 {
                    last_tick = *done;
                    on_progress(*done as f64 / total);
                }
                p += k as u64;
            }
            Ok(())
        };
        let hl = head.len() as u64;
        for (i, t) in tensors.iter().enumerate() {
            let (from, to) = (data_start + t.from, hl + t.out_offset);
            match &t.cut {
                None => copy(&mut out, from, to, bytes_u(t.src_bytes), &mut done)?,
                Some((slab, rows)) => {
                    let s = bytes_u(*slab);
                    for (k, r) in rows.iter().enumerate() {
                        copy(&mut out, from + *r as u64 * s, to + k as u64 * s, s, &mut done)?;
                    }
                }
            }
            let end = t.out_offset + bytes_u(t.bytes);
            let pad = align(end, alignment) - end;
            if pad > 0 && i + 1 < tensors.len() {
                out.seek(SeekFrom::Start(to + bytes_u(t.bytes))).map_err(io_err)?;
                out.write_all(&vec![0u8; pad as usize]).map_err(io_err)?;
            }
        }
        out.sync_all().map_err(io_err)?;
        drop(out);
        std::fs::rename(&part, dst).map_err(io_err)
    })();
    if let Err(e) = res {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    on_progress(1.0);
    Ok(if n > 0 { n as f64 } else { experts })
}

// ---------------------------------------------------------------- folding (lab-fold.js)

const SAMPLE: usize = 128;
const FOLD_PARTS: [&str; 8] = ["ffn_gate_exps.weight", "ffn_up_exps.weight", "ffn_down_exps.weight", "ffn_gate_inp.weight", "ffn_gate_exps.bias", "ffn_up_exps.bias", "ffn_down_exps.bias", "ffn_gate_inp.bias"];

fn part_of(name: &str) -> Option<(usize, String)> {
    let rest = name.strip_prefix("blk.")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return None;
    }
    let part = rest[digits..].strip_prefix('.')?;
    if part.is_empty() {
        return None;
    }
    Some((rest[..digits].parse().ok()?, part.to_string()))
}

fn file_type_word(g: &Gguf) -> String {
    let names = [(0, "F32"), (1, "F16"), (2, "Q4_0"), (3, "Q4_1"), (7, "Q8_0"), (8, "Q5_0"), (9, "Q5_1"), (10, "Q2_K"), (11, "Q3_K_S"), (12, "Q3_K_M"), (13, "Q3_K_L"), (14, "Q4_K_S"), (15, "Q4_K_M"), (16, "Q5_K_S"), (17, "Q5_K_M"), (18, "Q6_K"), (32, "BF16")];
    let ft = js::string(g.meta.get("general.file_type"));
    names.iter().find(|(n, _)| ft == n.to_string()).map(|(_, w)| w.to_string()).unwrap_or_default()
}

/// foldWhyNot: '' when the file can be folded.
fn fold_why_not(g: &Gguf) -> String {
    let f = brain_facts(g);
    if js::number(f.get("experts")) == 0.0 {
        return "This brain has no experts to fold (it isn't a mixture-of-experts brain).".into();
    }
    // Lightsmith: Ergo's experts have no gate part and a norm each; the Forge folds them (pod/fold.py), this file can be cut
    if g.tensors.iter().any(|t| t.name.ends_with(".ffn_post_exp_norm.weight")) {
        return "This brain's experts have no gate part and a norm scale each (Ergo), and folding here doesn't handle that yet. Cut it without folding here, or fold it on the Forge.".into();
    }
    for t in &g.tensors {
        if !is_expert_tensor(&t.name) {
            continue;
        }
        let part = part_of(&t.name).map(|p| p.1).unwrap_or_default();
        if !FOLD_PARTS.contains(&part.as_str()) {
            return format!("This brain's experts have a part folding doesn't handle yet ({part}). Cut it without folding.");
        }
        if ![0, 1, 30].contains(&t.kind) {
            let ft = file_type_word(g);
            return format!("Folding blends the experts' numbers, so it needs the full-size file (F16 or BF16). This one is a running file{}. Start from the full-size copy, or cut without folding.", if ft.is_empty() { String::new() } else { format!(" ({ft})") });
        }
    }
    String::new()
}

fn f16_to_f32(h: u16) -> f64 {
    let s = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let e = ((h >> 10) & 0x1f) as i32;
    let m = (h & 0x3ff) as f64;
    if e == 0 {
        return s * m * 2f64.powi(-24);
    }
    if e == 31 {
        return if m != 0.0 { f64::NAN } else { s * f64::INFINITY };
    }
    s * (1.0 + m / 1024.0) * 2f64.powi(e - 15)
}

fn f32_to_f16(v: f32) -> u16 {
    let x = v.to_bits();
    let sign = ((x >> 16) & 0x8000) as u16;
    let e = ((x >> 23) & 0xff) as i32 - 127 + 15;
    let m = x & 0x7f_ffff;
    if v.is_nan() {
        return sign | 0x7e00;
    }
    if e >= 31 {
        return sign | 0x7c00;
    }
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        let mm = (m | 0x80_0000) >> (1 - e);
        return sign | ((mm + 0x1000) >> 13) as u16;
    }
    sign | ((e as u32) << 10) as u16 | ((m + 0x1000) >> 13) as u16
}

pub(crate) fn float_at(b: &[u8], kind: u32, i: usize) -> f64 {
    match kind {
        0 => f32::from_le_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]) as f64,
        1 => f16_to_f32(u16::from_le_bytes([b[i * 2], b[i * 2 + 1]])),
        _ => f32::from_bits((u16::from_le_bytes([b[i * 2], b[i * 2 + 1]]) as u32) << 16) as f64,
    }
}

pub(crate) fn elem(kind: u32) -> usize {
    if kind == 0 {
        4
    } else {
        2
    }
}

pub(crate) fn encode_floats(a: &[f32], kind: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(a.len() * elem(kind));
    for v in a {
        match kind {
            0 => out.extend(v.to_le_bytes()),
            1 => out.extend(f32_to_f16(*v).to_le_bytes()),
            _ => {
                let x = v.to_bits();
                let h = (x.wrapping_add(0x7fff).wrapping_add((x >> 16) & 1) >> 16) as u16;
                out.extend(h.to_le_bytes())
            }
        }
    }
    out
}

/// foldTargets: which kept expert each other one folds into (the most alike router row).
fn fold_targets(rows: &[f32], e: usize, h: usize, kept: &[usize]) -> Vec<(usize, usize)> {
    let norm: Vec<f64> = (0..e)
        .map(|x| {
            let s: f64 = (0..h).map(|k| (rows[x * h + k] as f64).powi(2)).sum();
            let n = s.sqrt();
            if n == 0.0 || n.is_nan() {
                1.0
            } else {
                n
            }
        })
        .collect();
    let mut out = vec![];
    for d in 0..e {
        if kept.contains(&d) {
            continue;
        }
        let (mut best, mut bs) = (kept[0], f64::NEG_INFINITY);
        for &t in kept {
            let mut s = 0.0;
            for k in 0..h {
                s += rows[d * h + k] as f64 * rows[t * h + k] as f64;
            }
            s /= norm[d] * norm[t];
            if s > bs {
                bs = s;
                best = t;
            }
        }
        out.push((d, best));
    }
    out
}

/// alignNeurons: perm[slot of t] = neuron of d, the most alike pairs first.
fn align_neurons(ft: &[f32], fd: &[f32], i: usize, s: usize) -> Vec<i64> {
    let mut sim = vec![0f32; i * i];
    for a in 0..i {
        for b in 0..i {
            let mut x = 0.0f64;
            for k in 0..s {
                x += ft[a * s + k] as f64 * fd[b * s + k] as f64;
            }
            sim[a * i + b] = x as f32;
        }
    }
    let mut order: Vec<usize> = (0..i * i).collect();
    order.sort_by(|x, y| by_desc(sim[*x] as f64, sim[*y] as f64).then(x.cmp(y)));
    let mut perm = vec![-1i64; i];
    let mut used = vec![false; i];
    let mut left = i;
    for o in order {
        if left == 0 {
            break;
        }
        let (a, b) = (o / i, o % i);
        if perm[a] >= 0 || used[b] {
            continue;
        }
        perm[a] = b as i64;
        used[b] = true;
        left -= 1;
    }
    perm
}

/// foldWeights: how much each member of a group weighs (members[0] is the kept expert).
fn fold_weights(members: &[usize], counts: Option<&Vec<f64>>) -> Vec<f64> {
    if let Some(c) = counts {
        let w: Vec<f64> = members.iter().map(|e| c.get(*e).copied().filter(|x| !x.is_nan()).unwrap_or(0.0).max(0.0)).collect();
        let sum: f64 = w.iter().sum();
        if sum > 0.0 {
            return w.iter().map(|x| x / sum).collect();
        }
        return members.iter().enumerate().map(|(i, _)| if i > 0 { 0.0 } else { 1.0 }).collect();
    }
    let n = members.len();
    members.iter().enumerate().map(|(i, _)| if i > 0 { 0.5 / (n - 1) as f64 } else if n > 1 { 0.5 } else { 1.0 }).collect()
}

/// foldUse: one use table from several skills' counts (every skill weighs the same in each layer).
pub fn fold_use(list: &[Counts]) -> Counts {
    let l = list.iter().map(Vec::len).max().unwrap_or(0);
    (0..l)
        .map(|li| {
            let rows: Vec<&Vec<f64>> = list.iter().filter_map(|c| c.get(li).and_then(|r| r.as_ref())).filter(|r| !r.is_empty()).collect();
            let first = rows.first()?;
            let mut out = vec![0.0; first.len()];
            for r in &rows {
                let t: f64 = r.iter().sum();
                let t = if t == 0.0 || t.is_nan() { 1.0 } else { t };
                for (e, v) in r.iter().enumerate() {
                    if e < out.len() {
                        out[e] += v / t;
                    } else {
                        out.push(v / t);
                    }
                }
            }
            Some(out)
        })
        .collect()
}

struct Member {
    e: usize,
    w: f64,
    perm: Option<Vec<i64>>,
}

struct Plan {
    kept: Vec<usize>,
    groups: Vec<(usize, Vec<Member>)>,
    h: usize,
    i: usize,
}

/// foldGguf: `dst` with keep[layer] the experts kept and every other expert folded into one of them. Returns (folded
/// experts, experts kept per layer).
pub fn fold_gguf(src: &Path, dst: &Path, keep: &Value, counts: Option<&Counts>, on_progress: &mut dyn FnMut(f64), signal: &Signal) -> Result<(usize, usize), String> {
    let g = read_gguf(src)?;
    let f = brain_facts(&g);
    let why = {
        let w = check_keep(&g, keep);
        if w.is_empty() {
            fold_why_not(&g)
        } else {
            w
        }
    };
    if !why.is_empty() {
        return Err(why);
    }
    let e_all = js::number(f.get("experts")) as usize;
    let layers: Vec<usize> = f["expertLayers"].as_array().into_iter().flatten().map(|x| js::number(Some(x)) as usize).collect();
    let k_n = layers.first().and_then(|li| keep_row(keep, *li)).map(Vec::len).unwrap_or(0);
    let mut fd = File::open(src).map_err(io_err)?;
    let data_start = g.data_start as u64;
    let by_name = |n: &str| g.tensors.iter().find(|t| t.name == n);
    let mut read = |t: &crate::lab_gguf::Tensor, off: u64, len: usize| -> Result<Vec<u8>, String> {
        let mut b = vec![0u8; len];
        fd.seek(SeekFrom::Start(data_start + t.offset + off)).map_err(io_err)?;
        if read_full(&mut fd, &mut b).map_err(io_err)? != len {
            return Err(format!("{} ends early in the file.", t.name));
        }
        Ok(b)
    };
    let mut tensors = vec![];
    for t in &g.tensors {
        let p = if is_expert_tensor(&t.name) { part_of(&t.name) } else { None };
        match p {
            Some((li, part)) if keep_row(keep, li).is_some() => {
                if t.dims.last().map(|d| *d as usize) != Some(e_all) {
                    return Err(format!("{} doesn't have one slab per expert.", t.name));
                }
                let mut d = t.dims.clone();
                if let Some(last) = d.last_mut() {
                    *last = k_n as u64;
                }
                tensors.push(OutTensor { name: t.name.clone(), dims: d, kind: t.kind, bytes: (t.bytes / e_all as f64) * k_n as f64, from: t.offset, src_bytes: t.bytes, cut: None, fold: Some((li, part)), out_offset: 0 });
            }
            _ => tensors.push(OutTensor { name: t.name.clone(), dims: t.dims.clone(), kind: t.kind, bytes: t.bytes, from: t.offset, src_bytes: t.bytes, cut: None, fold: None, out_offset: 0 }),
        }
    }
    let mut sfd = File::open(src).map_err(io_err)?;
    let kvs = settings_bytes(&mut sfd, &g, &[(format!("{}.expert_count", js::string(f.get("arch"))), json!(k_n))])?;
    drop(sfd);
    let alignment = js::number(g.meta.get("general.alignment"));
    let alignment = if alignment.is_nan() || alignment == 0.0 { 32 } else { alignment as u64 };
    let head = header(g.version, &kvs, &mut tensors, alignment);
    let mut plans: Vec<(usize, Plan)> = vec![];
    let mut counted: Vec<usize> = vec![];
    let mut folded = 0usize;
    let part = js::ps(dst) + ".part";
    if let Some(d) = dst.parent() {
        std::fs::create_dir_all(d).map_err(io_err)?;
    }
    let res = (|| -> Result<(), String> {
        let mut out = File::create(&part).map_err(io_err)?;
        out.write_all(&head).map_err(io_err)?;
        let total: f64 = tensors.iter().map(|t| t.bytes).sum();
        let total = if total == 0.0 { 1.0 } else { total };
        let mut done = 0.0;
        for t in &tensors {
            if signal.aborted() {
                return Err(STOPPED.into());
            }
            let src_t = by_name(&t.name).expect("a tensor of the file");
            let data = match &t.fold {
                None => read(src_t, 0, bytes_u(t.bytes) as usize)?,
                Some((li, partname)) => {
                    if !plans.iter().any(|(l, _)| l == li) {
                        let p = plan_for(*li, &g, keep, counts, e_all, &mut read, &mut counted, &mut folded)?;
                        plans.push((*li, p));
                        plans.retain(|(k, _)| *k + 1 >= *li);
                    }
                    let plan = &plans.iter().find(|(l, _)| l == li).expect("planned").1;
                    fold_tensor(src_t, partname, plan, e_all, k_n, &mut read)?
                }
            };
            if data.len() as u64 != bytes_u(t.bytes) {
                return Err(format!("{}: expected {} bytes, got {}.", t.name, js::num_text(t.bytes), data.len()));
            }
            out.seek(SeekFrom::Start(head.len() as u64 + t.out_offset)).map_err(io_err)?;
            out.write_all(&data).map_err(io_err)?;
            done += t.bytes;
            on_progress(done / total);
        }
        let end = head.len() as u64 + tensors.last().map(|t| align(t.out_offset + bytes_u(t.bytes), alignment)).unwrap_or(0);
        out.set_len(end).map_err(io_err)?;
        out.sync_all().map_err(io_err)?;
        drop(out);
        std::fs::rename(&part, dst).map_err(io_err)
    })();
    if let Err(e) = res {
        let _ = std::fs::remove_file(&part);
        return Err(e);
    }
    on_progress(1.0);
    Ok((folded, k_n))
}

type ReadFn<'a> = dyn FnMut(&crate::lab_gguf::Tensor, u64, usize) -> Result<Vec<u8>, String> + 'a;

#[allow(clippy::too_many_arguments)]
fn plan_for(li: usize, g: &Gguf, keep: &Value, counts: Option<&Counts>, e_all: usize, read: &mut ReadFn, counted: &mut Vec<usize>, folded: &mut usize) -> Result<Plan, String> {
    let by_name = |n: String| g.tensors.iter().find(|t| t.name == n);
    let (Some(tg), Some(td), Some(tr), Some(_)) = (by_name(format!("blk.{li}.ffn_gate_exps.weight")), by_name(format!("blk.{li}.ffn_down_exps.weight")), by_name(format!("blk.{li}.ffn_gate_inp.weight")), by_name(format!("blk.{li}.ffn_up_exps.weight"))) else {
        return Err(format!("Layer {li} doesn't have the expert parts folding needs."));
    };
    let h = tg.dims.first().copied().unwrap_or(0) as usize;
    let i = tg.dims.get(1).copied().unwrap_or(0) as usize;
    let kept = keep_ids(keep, li).unwrap_or_default();
    let rb = read(tr, 0, bytes_u(tr.bytes) as usize)?;
    let rows: Vec<f32> = (0..rb.len() / elem(tr.kind)).map(|x| float_at(&rb, tr.kind, x) as f32).collect();
    let targets = fold_targets(&rows, e_all, h, &kept);
    let hs: Vec<usize> = {
        let s = h.min(SAMPLE);
        (0..s).map(|x| (x * h) / s).collect()
    };
    let s = hs.len() * 2;
    let slab_len = |t: &crate::lab_gguf::Tensor| bytes_u(t.bytes / e_all as f64);
    let mut feat = |e: usize| -> Result<Vec<f32>, String> {
        let (gl, dl) = (slab_len(tg), slab_len(td));
        let gb = read(tg, e as u64 * gl, gl as usize)?;
        let db = read(td, e as u64 * dl, dl as usize)?;
        let mut out = vec![0f32; i * s];
        for n in 0..i {
            let mut norm = 0.0f64;
            let o = n * s;
            for (k, hk) in hs.iter().enumerate() {
                let a = float_at(&gb, tg.kind, n * h + hk);
                let b = float_at(&db, td.kind, hk * i + n);
                out[o + k] = a as f32;
                out[o + hs.len() + k] = b as f32;
                norm += a * a + b * b;
            }
            let norm = norm.sqrt();
            let norm = if norm == 0.0 || norm.is_nan() { 1.0 } else { norm };
            for k in 0..s {
                out[o + k] = (out[o + k] as f64 / norm) as f32;
            }
        }
        Ok(out)
    };
    let mut members: Vec<(usize, Vec<usize>)> = kept.iter().map(|t| (*t, vec![*t])).collect();
    for (d, t) in targets {
        if let Some(m) = members.iter_mut().find(|m| m.0 == t) {
            m.1.push(d);
        }
    }
    let mut groups = vec![];
    for (t, list) in members {
        let w = fold_weights(&list, counts.and_then(|c| c.get(li)).and_then(|r| r.as_ref()));
        let ft = if list.len() > 1 { Some(feat(t)?) } else { None };
        let mut g = vec![];
        for (k, e) in list.iter().enumerate() {
            let perm = if k > 0 && w[k] > 0.0 { Some(align_neurons(ft.as_ref().expect("a group"), &feat(*e)?, i, s)) } else { None };
            g.push(Member { e: *e, w: w[k], perm });
        }
        if !counted.contains(&li) {
            *folded += list.len() - 1;
        }
        groups.push((t, g));
    }
    counted.push(li);
    Ok(Plan { kept, groups, h, i })
}

fn fold_tensor(t: &crate::lab_gguf::Tensor, part: &str, plan: &Plan, e_all: usize, k_n: usize, read: &mut ReadFn) -> Result<Vec<u8>, String> {
    let per = bytes_u(t.bytes / e_all as f64) as usize;
    let mut out = vec![0u8; per * k_n];
    let n = per / elem(t.kind);
    let (h, i) = (plan.h, plan.i);
    for (slot, k) in plan.kept.iter().enumerate() {
        let group: Vec<&Member> = plan.groups.iter().find(|g| g.0 == *k).map(|g| g.1.iter().filter(|m| m.w > 0.0).collect()).unwrap_or_default();
        if group.len() == 1 && group[0].w == 1.0 {
            let b = read(t, (*k * per) as u64, per)?;
            out[slot * per..(slot + 1) * per].copy_from_slice(&b);
            continue;
        }
        let mut acc = vec![0f32; n];
        let mut add = |idx: usize, v: f64| acc[idx] = (acc[idx] as f64 + v) as f32;
        for m in &group {
            let b = read(t, (m.e * per) as u64, per)?;
            let p = |j: usize| m.perm.as_ref().map(|p| p[j] as usize).unwrap_or(j);
            match part {
                "ffn_gate_inp.weight" | "ffn_gate_inp.bias" | "ffn_down_exps.bias" => {
                    for x in 0..n {
                        add(x, m.w * float_at(&b, t.kind, x));
                    }
                }
                "ffn_gate_exps.bias" | "ffn_up_exps.bias" => {
                    for j in 0..i {
                        add(j, m.w * float_at(&b, t.kind, p(j)));
                    }
                }
                "ffn_down_exps.weight" => {
                    for hh in 0..h {
                        for j in 0..i {
                            add(hh * i + j, m.w * float_at(&b, t.kind, hh * i + p(j)));
                        }
                    }
                }
                _ => {
                    for j in 0..i {
                        let (from, to) = (p(j) * h, j * h);
                        for hh in 0..h {
                            add(to + hh, m.w * float_at(&b, t.kind, from + hh));
                        }
                    }
                }
            }
        }
        out[slot * per..(slot + 1) * per].copy_from_slice(&encode_floats(&acc, t.kind));
    }
    Ok(out)
}

// ---------------------------------------------------------------- the lesson text (lab-plan.js lessonSkills)

/// skillOf: `String(l.skill || l.job || 'lessons').slice(0, 40)`. Err is the TypeError for a lesson that is null.
fn skill_of(l: &Value) -> Result<String, String> {
    if l.is_null() {
        return Err("Cannot read properties of null (reading 'skill')".into());
    }
    let v = [get(l, "skill"), get(l, "job")].into_iter().flatten().find(|v| truthy(Some(v))).cloned().unwrap_or(json!("lessons"));
    Ok(js::slice(&js::string(Some(&v)), 40))
}

/// The lessons by skill, in the order each skill first comes: a lessons.jsonl line's "skill" or "job" names its skill;
/// chats and plain text are one skill. Err is what Node throws (a file that isn't there, a lesson that is null).
pub fn lesson_skills(data_dir: &Path, lessons: &Value) -> Result<Vec<(String, Vec<String>)>, String> {
    let mut by: Vec<(String, Vec<String>)> = vec![];
    let mut cur: usize;
    let into = |by: &mut Vec<(String, Vec<String>)>, skill: String| -> usize {
        match by.iter().position(|x| x.0 == skill) {
            Some(i) => i,
            None => {
                by.push((skill, vec![]));
                by.len() - 1
            }
        }
    };
    let add = |by: &mut Vec<(String, Vec<String>)>, at: usize, role: &str, text: Option<&str>| {
        if let Some(t) = text.filter(|t| !t.is_empty()) {
            by[at].1.push(format!("<|im_start|>{role}\n{t}<|im_end|>"));
        }
    };
    let kind = js::string(get(lessons, "kind"));
    if kind == "chats" {
        cur = into(&mut by, "your chats".into());
        let dir = data_dir.join("sessions");
        let mut files: Vec<String> = std::fs::read_dir(&dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        files.sort();
        for f in files.iter().filter(|f| f.ends_with(".json") && !f.ends_with(".summary.json")) {
            // A locked chat (passcode not typed yet) is left out.
            let j = crate::chats::read_vault_json(&dir.join(f)).ok().flatten().unwrap_or(json!([]));
            let list = match &j {
                Value::Array(a) => a.clone(),
                Value::Null => return Err("Cannot read properties of null (reading 'messages')".into()),
                other => match get(other, "messages") {
                    Some(Value::Array(a)) => a.clone(),
                    Some(v) if truthy(Some(v)) && !v.is_string() => return Err("j.messages is not iterable".into()),
                    _ => vec![],
                },
            };
            for m in &list {
                if m.is_null() {
                    return Err("Cannot read properties of null (reading 'role')".into());
                }
                let role = js::string_or_empty(get(m, "role"));
                if role == "user" || role == "assistant" {
                    add(&mut by, cur, &role, get(m, "content").and_then(Value::as_str));
                }
            }
        }
    } else if kind == "file" {
        let file = js::string_or_empty(get(lessons, "file"));
        let raw = std::fs::read(&file).map_err(|e| crate::lab_gguf::node_error(&e, "open", Some(Path::new(&file))))?;
        let raw = String::from_utf8_lossy(&raw).into_owned();
        if file.to_lowercase().ends_with(".jsonl") {
            for line in raw.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)) {
                if js::trim(line).is_empty() {
                    continue;
                }
                let Ok(mut l) = serde_json::from_str::<Value>(line) else { continue };
                js::normalize(&mut l);
                cur = into(&mut by, skill_of(&l)?);
                let msgs = match get(&l, "messages") {
                    None | Some(Value::Null) | Some(Value::Bool(false)) => vec![],
                    Some(Value::Array(a)) => a.clone(),
                    // A text is iterated letter by letter, and a letter has no role or content.
                    Some(Value::String(_)) => vec![],
                    Some(v) if !truthy(Some(v)) => vec![],
                    Some(_) => return Err("l.messages is not iterable".into()),
                };
                for m in &msgs {
                    if m.is_null() {
                        return Err("Cannot read properties of null (reading 'role')".into());
                    }
                    let role = match get(m, "role") {
                        Some(Value::String(r)) if r == "tool" => "user".to_string(),
                        Some(r) => js::string(Some(r)),
                        None => "undefined".into(),
                    };
                    let content = get(m, "content").filter(|c| truthy(Some(c)));
                    match content {
                        Some(Value::String(s)) => add(&mut by, cur, &role, Some(s)),
                        Some(_) => {}
                        None => {
                            let calls: Vec<String> = match get(m, "tool_calls") {
                                Some(Value::Array(a)) => a.iter().map(|c| format!("<tool_call>{}</tool_call>", js::at(c, &["function", "name"]).map(|n| js::string(Some(n))).unwrap_or_else(|| "undefined".into()))).collect(),
                                Some(v) if truthy(Some(v)) => return Err("(m.tool_calls || []).map is not a function".into()),
                                _ => vec![],
                            };
                            add(&mut by, cur, &role, Some(&calls.join("")));
                        }
                    }
                }
            }
        } else {
            cur = into(&mut by, "lessons".into());
            by[cur].1.push(raw);
        }
    }
    by.retain(|x| !x.1.is_empty());
    Ok(by)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busiest_keeps_the_top_in_number_order() {
        let c: Counts = vec![Some(vec![1.0, 9.0, 5.0, 9.0]), None, Some(vec![0.0, 0.0, 1.0, 0.0])];
        assert_eq!(rows_json(&busiest(&c, 2)), json!([[1, 3], null, [0, 2]]));
    }

    #[test]
    fn halves_round_trip() {
        for v in [0.0f32, 1.0, -2.5, 65504.0, 1e-6, 0.333] {
            let h = f32_to_f16(v);
            assert!((f16_to_f32(h) - v as f64).abs() <= (v.abs() as f64) * 1e-3 + 1e-7, "{v}");
        }
        assert_eq!(f32_to_f16(1e10), 0x7c00);
        let b = encode_floats(&[1.5, -3.0], 30);
        assert_eq!((float_at(&b, 30, 0), float_at(&b, 30, 1)), (1.5, -3.0));
    }

    #[test]
    fn fold_weights_follow_node() {
        assert_eq!(fold_weights(&[3, 7], None), vec![0.5, 0.5]);
        assert_eq!(fold_weights(&[3], None), vec![1.0]);
        assert_eq!(fold_weights(&[0, 1], Some(&vec![1.0, 3.0])), vec![0.25, 0.75]);
        assert_eq!(fold_weights(&[0, 1], Some(&vec![0.0, 0.0])), vec![1.0, 0.0]);
    }

    #[test]
    fn masks_have_one_entry_per_engine_layer() {
        let mut f = serde_json::Map::new();
        f.insert("engineLayers".into(), json!(3));
        assert_eq!(mask_for(&json!([[1, 2], null]), &f), json!([[1, 2], null, null]));
        f.insert("engineLayers".into(), json!(0));
        f.insert("layers".into(), json!(1));
        assert_eq!(mask_for(&json!([null, [0]]), &f), json!([null, [0]]));
    }

    #[test]
    fn lessons_by_skill_from_a_lesson_file() {
        let d = std::env::temp_dir().join(format!("ls-lab-cut-lessons-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("lessons.jsonl");
        std::fs::write(&f, "{\"skill\":\"a\",\"messages\":[{\"role\":\"user\",\"content\":\"hi\"},{\"role\":\"assistant\",\"tool_calls\":[{\"function\":{\"name\":\"x\"}}]}]}\r\nnot json\n{\"job\":\"b\",\"messages\":[{\"role\":\"tool\",\"content\":\"done\"}]}\n{\"skill\":\"c\",\"messages\":[]}\n").unwrap();
        let by = lesson_skills(&d, &json!({ "kind": "file", "file": js::ps(&f) })).unwrap();
        assert_eq!(by, vec![("a".to_string(), vec!["<|im_start|>user\nhi<|im_end|>".to_string(), "<|im_start|>assistant\n<tool_call>x</tool_call><|im_end|>".to_string()]), ("b".to_string(), vec!["<|im_start|>user\ndone<|im_end|>".to_string()])]);
        std::fs::write(&f, "null\n").unwrap();
        assert_eq!(lesson_skills(&d, &json!({ "kind": "file", "file": js::ps(&f) })).unwrap_err(), "Cannot read properties of null (reading 'skill')");
        let _ = std::fs::remove_dir_all(&d);
    }
}
