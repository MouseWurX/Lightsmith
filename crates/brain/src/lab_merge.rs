// The Forge's home ways written to disk (lab-merge.js mixFloats, mixGguf, stackGguf; lab-refusals.js readDirections,
// pickLayers, removeDirection, removeRefusals; lab-gguf.js writeGgufFrom, decodeFloats, encodeFloats): a new full-size
// brain file mixed from two relatives, stacked from layer ranges, or with the refusal direction taken out of its
// output weights. Everything works one tensor at a time, on the processor, and the numbers are worked as Node works
// them: each weight is read as a 32-bit float, every sum and product is done in 64 bits, and each result is stored
// back as a 32-bit float before it is written in the tensor's own type.
//
// A file is written as "<name>.part" and renamed when whole, so a stopped or failed write leaves nothing half-made.

use crate::js;
use crate::lab_cut::{align, elem, encode_floats, float_at, io_err, read_full, settings_bytes, Signal, STOPPED};
use crate::lab_gguf::{brain_facts, read_gguf, Gguf, Tensor};
use crate::lab_home::{block_of, can_mix, stack_layers};
use serde_json::{json, Value};
use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

/// lab-gguf.js FLOAT_TYPES: F32, F16 and BF16, the only kinds worked as numbers.
pub(crate) fn is_float(kind: u32) -> bool {
    matches!(kind, 0 | 1 | 30)
}

fn bytes_u(x: f64) -> u64 {
    if x.is_finite() && x > 0.0 {
        x as u64
    } else {
        0
    }
}

/// readTensorBytes: one tensor's bytes from an open file.
pub(crate) fn read_tensor_bytes(f: &mut File, g: &Gguf, t: &Tensor) -> Result<Vec<u8>, String> {
    let mut b = vec![0u8; bytes_u(t.bytes) as usize];
    f.seek(SeekFrom::Start(bytes_u(g.data_start) + t.offset)).map_err(io_err)?;
    if read_full(f, &mut b).map_err(io_err)? != b.len() {
        return Err(format!("{} ends early in the file.", t.name));
    }
    Ok(b)
}

/// decodeFloats: a tensor's numbers as 32-bit floats.
pub(crate) fn decode_floats(b: &[u8], kind: u32) -> Result<Vec<f32>, String> {
    if !is_float(kind) {
        return Err(format!("Type {kind} isn't a full-size number type."));
    }
    Ok((0..b.len() / elem(kind)).map(|i| float_at(b, kind, i) as f32).collect())
}

/// readTensorFloats.
pub(crate) fn read_tensor_floats(f: &mut File, g: &Gguf, t: &Tensor) -> Result<Vec<f32>, String> {
    decode_floats(&read_tensor_bytes(f, g, t)?, t.kind)
}

// ---------------------------------------------------------------- writeGgufFrom

/// A tensor of the file being written: its name, shape, type and bytes. Its data comes from the writer's callback.
pub(crate) struct OutTensor {
    pub name: String,
    pub dims: Vec<u64>,
    pub kind: u32,
    pub bytes: f64,
}

/// writeGgufFrom: a whole new GGUF from its settings (as bytes) and its tensors, each tensor's bytes asked of `data`
/// in turn, so a big brain is never held in memory at once. Answers how many tensors and the file's size.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_gguf_from(dst: &Path, version: u32, alignment: f64, kvs: &[Vec<u8>], tensors: &[OutTensor], data: &mut dyn FnMut(usize) -> Result<Vec<u8>, String>, on_progress: &mut dyn FnMut(f64), signal: &Signal) -> Result<(usize, u64), String> {
    let alignment = if alignment.is_finite() && alignment >= 1.0 { alignment as u64 } else { 32 };
    let part = js::ps(dst) + ".part";
    if let Some(d) = dst.parent() {
        std::fs::create_dir_all(d).map_err(io_err)?;
    }
    let mut head = b"GGUF".to_vec();
    head.extend(if version == 0 { 3 } else { version }.to_le_bytes());
    head.extend((tensors.len() as u64).to_le_bytes());
    head.extend((kvs.len() as u64).to_le_bytes());
    for k in kvs {
        head.extend(k);
    }
    let mut offsets = vec![];
    let mut off = 0u64;
    for t in tensors {
        head.extend((t.name.len() as u64).to_le_bytes());
        head.extend(t.name.as_bytes());
        head.extend((t.dims.len() as u32).to_le_bytes());
        for d in &t.dims {
            head.extend(d.to_le_bytes());
        }
        head.extend(t.kind.to_le_bytes());
        head.extend(off.to_le_bytes());
        offsets.push(off);
        off = align(off + bytes_u(t.bytes), alignment);
    }
    let pad = align(head.len() as u64, alignment) as usize - head.len();
    head.extend(std::iter::repeat_n(0u8, pad));
    let res = (|| -> Result<(), String> {
        let mut out = File::create(&part).map_err(io_err)?;
        out.write_all(&head).map_err(io_err)?;
        let total: f64 = tensors.iter().map(|t| t.bytes).sum();
        let total = if total == 0.0 { 1.0 } else { total };
        let mut done = 0.0;
        for (i, t) in tensors.iter().enumerate() {
            if signal.aborted() {
                return Err(STOPPED.into());
            }
            let b = data(i)?;
            if b.len() as f64 != t.bytes {
                return Err(format!("{}: expected {} bytes, got {}.", t.name, js::num_text(t.bytes), b.len()));
            }
            out.seek(SeekFrom::Start(head.len() as u64 + offsets[i])).map_err(io_err)?;
            out.write_all(&b).map_err(io_err)?;
            done += t.bytes;
            on_progress(done / total);
        }
        let end = head.len() as u64 + tensors.last().map(|t| align(offsets[tensors.len() - 1] + bytes_u(t.bytes), alignment)).unwrap_or(0);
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
    Ok((tensors.len(), std::fs::metadata(dst).map(|m| m.len()).unwrap_or(0)))
}

/// The settings of `src` as bytes for a new file, with general.name set to `name` when the file has one (kvsFrom).
fn kvs_named(f: &mut File, g: &Gguf, mut set: Vec<(String, Value)>, name: &str) -> Result<Vec<Vec<u8>>, String> {
    if g.meta.contains_key("general.name") {
        set.push(("general.name".into(), json!(name)));
    }
    settings_bytes(f, g, &set)
}

fn open(p: &str) -> Result<File, String> {
    File::open(p).map_err(|e| crate::lab_gguf::node_error(&e, "open", Some(Path::new(p))))
}

// ---------------------------------------------------------------- mixing (lab-merge.js)

/// shareOf: the share of the second brain, from a lean of -100 (all first) to 100 (all second).
pub fn share_of(lean: Option<&Value>) -> f64 {
    let n = js::number(lean);
    let n = if n.is_nan() { 0.0 } else { n };
    (0.5 + n / 200.0).clamp(0.0, 1.0)
}

/// Math.sign: NaN for NaN, the zero itself for a zero, else 1 or -1.
fn sign(x: f64) -> f64 {
    if x.is_nan() || x == 0.0 {
        x
    } else if x > 0.0 {
        1.0
    } else {
        -1.0
    }
}

/// magnitudeAt: a quantile of |x| from a sample of about 200,000 (NaN when there is nothing to sample, as Node's
/// undefined, which no size is ever at least).
fn magnitude_at(arr: &[f32], keep: f64) -> f64 {
    let n = arr.len();
    let step = (n / 200_000).max(1);
    let mut s: Vec<f64> = arr.iter().step_by(step).map(|x| (*x as f64).abs()).collect();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let k = ((s.len() as f64 * (1.0 - keep)).floor()).max(0.0).min(s.len() as f64 - 1.0);
    if k < 0.0 {
        return f64::NAN;
    }
    s[k as usize]
}

/// The ways to mix, as the page lists them: id, label, whether it needs the parent both models came from, hint. The
/// first three are in the parity recordings; Bob added the rest after them (lab-merge.js MIX_WAYS, Dec 6 2026).
pub const MIX_WAYS: [(&str, &str, bool, &str); 7] = [
    ("even", "An even mix", false, "The plain average of every weight, with a lean towards one side if you want it."),
    ("slerp", "A smooth blend", false, "Follows the arc between the two instead of the straight line, so each weight keeps its size. The usual pick."),
    ("task", "Add what each learned", true, "Needs the parent both came from. Adds both models' changes onto the parent. Strength above 100% pushes the changes further."),
    ("ties", "Keep what each changed", true, "Needs the parent both came from. Keeps only the biggest changes, and where the two pull opposite ways, the stronger side wins."),
    ("dare", "Drop and rescale", true, "Needs the parent. Drops part of each model's changes at random and scales up the rest, so the two interfere less."),
    ("dare_ties", "Drop, rescale, then vote", true, "Needs the parent. Drops and rescales first, then the two vote on which way each weight moves."),
    ("breadcrumbs", "Keep the middle changes", true, "Needs the parent. Drops the smallest changes and the few largest outliers, and keeps the ones in between."),
];

pub fn is_mix(how: &str) -> bool {
    MIX_WAYS.iter().any(|w| w.0 == how)
}

/// Whether a way works against the parent both models came from.
pub fn needs_parent(how: &str) -> bool {
    MIX_WAYS.iter().any(|w| w.0 == how && w.2)
}

/// The label of a way ("" for one there isn't).
pub fn mix_label(how: &str) -> &'static str {
    MIX_WAYS.iter().find(|w| w.0 == how).map(|w| w.1).unwrap_or("")
}

/// MIX_WAYS as GET /api/lab sends it.
pub fn mix_ways() -> Value {
    MIX_WAYS.iter().map(|(id, label, parent, hint)| json!({ "id": id, "label": label, "parent": parent, "hint": hint })).collect()
}

/// How the parent ways treat the changes: the share of each model's changes kept, and how hard they are pushed onto
/// the parent (1 = as learned).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dose {
    pub density: f64,
    pub strength: f64,
}

impl Dose {
    /// From the form's two percentages; an empty one is the way's own usual amount.
    pub fn of(how: &str, density: Option<&Value>, strength: Option<&Value>) -> Dose {
        let pct = |v: Option<&Value>| Some(js::number(v)).filter(|n| *n > 0.0).map(|n| n / 100.0);
        Dose { density: pct(density).unwrap_or(match how { "ties" => 0.2, "breadcrumbs" => 0.9, _ => 0.5 }), strength: pct(strength).unwrap_or(1.0) }
    }
}

/// A small fixed random source, so the same mix of the same files gives the same model every time.
pub(crate) struct Seeded(u32);

impl Seeded {
    pub(crate) fn new(text: &str) -> Seeded {
        let mut h = 2_166_136_261u32;
        for u in text.encode_utf16() {
            h = (h ^ u as u32).wrapping_mul(16_777_619);
        }
        Seeded(if h == 0 { 1 } else { h })
    }
    /// The next number from 0 up to 1.
    pub(crate) fn draw(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f64 / 4_294_967_296.0
    }
}

/// The ways that work against the parent: each model's changes, trimmed, dropped or voted on, put back on the parent.
fn mix_changes(how: &str, a: &[f32], b: &[f32], w: f64, p: &[f32], dose: Dose, seed: &str) -> Vec<f32> {
    /// The share of the largest changes Breadcrumbs leaves out.
    const OUTLIERS: f64 = 0.01;
    let n = a.len();
    let (d, strength) = (if dose.density.is_nan() || dose.density == 0.0 { 0.2 } else { dose.density }.clamp(0.01, 1.0), dose.strength);
    let mut da: Vec<f32> = (0..n).map(|i| (a[i] as f64 - p[i] as f64) as f32).collect();
    let mut db: Vec<f32> = (0..n).map(|i| (b[i] as f64 - p[i] as f64) as f32).collect();
    let add = |x: &dyn Fn(usize) -> f64, y: &dyn Fn(usize) -> f64| -> Vec<f32> { (0..n).map(|i| (p[i] as f64 + strength * ((1.0 - w) * x(i) + w * y(i))) as f32).collect() };
    if how == "dare" || how == "dare_ties" {
        // DARE (Yu et al. 2023): each change is dropped with chance 1 - d, and a kept one is scaled by 1 / d.
        let (mut ra, mut rb) = (Seeded::new(&format!("a|{seed}")), Seeded::new(&format!("b|{seed}")));
        for i in 0..n {
            da[i] = if ra.draw() < d { (da[i] as f64 / d) as f32 } else { 0.0 };
            db[i] = if rb.draw() < d { (db[i] as f64 / d) as f32 } else { 0.0 };
        }
    }
    match how {
        "task" | "dare" => return add(&|i| da[i] as f64, &|i| db[i] as f64),
        "breadcrumbs" => {
            // Model Breadcrumbs (Davari and Belilovsky 2023): the changes between the smallest and the largest, by size.
            let band = |x: &[f32]| (magnitude_at(x, d + OUTLIERS), magnitude_at(x, OUTLIERS));
            let (la, lb) = (band(&da), band(&db));
            let keep = |x: f32, (lo, hi): (f64, f64)| if (x as f64).abs() >= lo && (x as f64).abs() <= hi { x as f64 } else { 0.0 };
            return add(&|i| keep(da[i], la), &|i| keep(db[i], lb));
        }
        _ => {}
    }
    // TIES (Yadav et al. 2023), and the vote half of DARE-TIES: trim (TIES only), elect a sign, average the agreeing.
    let trim = how == "ties";
    let (ta, tb) = if trim { (magnitude_at(&da, d), magnitude_at(&db, d)) } else { (0.0, 0.0) };
    let kept = |x: f32, t: f64| if !trim || ((x as f64).abs() >= t && t > 0.0) { x as f64 } else { 0.0 };
    (0..n)
        .map(|i| {
            let (x, y) = (kept(da[i], ta), kept(db[i], tb));
            let s = sign((1.0 - w) * x + w * y);
            let (mut sum, mut cnt) = (0f64, 0f64);
            if x != 0.0 && sign(x) == s {
                sum += (1.0 - w) * x;
                cnt += 1.0 - w;
            }
            if y != 0.0 && sign(y) == s {
                sum += w * y;
                cnt += w;
            }
            (p[i] as f64 + strength * if cnt != 0.0 && !cnt.is_nan() { sum / cnt } else { 0.0 }) as f32
        })
        .collect()
}

/// mixFloats: one tensor mixed. `w` is the share of b; `p` the parent's numbers for the ways that need them; `seed`
/// the tensor's name, for DARE's random drop.
pub fn mix_floats(how: &str, a: &[f32], b: &[f32], w: f64, p: Option<&[f32]>, dose: Dose, seed: &str) -> Result<Vec<f32>, String> {
    let n = a.len();
    let mut out = vec![0f32; n];
    let lerp = |out: &mut Vec<f32>| {
        for i in 0..n {
            out[i] = ((1.0 - w) * a[i] as f64 + w * b[i] as f64) as f32;
        }
    };
    match how {
        "even" => lerp(&mut out),
        "slerp" => {
            let (mut dot, mut na, mut nb) = (0f64, 0f64, 0f64);
            for i in 0..n {
                let (x, y) = (a[i] as f64, b[i] as f64);
                dot += x * y;
                na += x * x;
                nb += y * y;
            }
            na = na.sqrt();
            nb = nb.sqrt();
            // JavaScript's truthiness and Math.min / Math.max, which keep a NaN.
            let t = |x: f64| x != 0.0 && !x.is_nan();
            let clamp = |x: f64| if x.is_nan() { x } else { x.clamp(-1.0, 1.0) };
            let cos = if t(na) && t(nb) { clamp(dot / (na * nb)) } else { 1.0 };
            if cos.abs() > 0.9995 || !t(na) || !t(nb) {
                lerp(&mut out);
            } else {
                let th = cos.acos();
                let s = th.sin();
                let (fa, fb) = (((1.0 - w) * th).sin() / s, (w * th).sin() / s);
                for i in 0..n {
                    out[i] = (fa * a[i] as f64 + fb * b[i] as f64) as f32;
                }
            }
        }
        _ if needs_parent(how) => {
            let p = p.ok_or_else(|| format!("{} needs the parent brain.", mix_label(how)))?;
            return Ok(mix_changes(how, a, b, w, p, dose, seed));
        }
        _ => return Err(format!("There's no mixing method called {how}.")),
    }
    Ok(out)
}

/// The last tensor of `g` by this name (new Map(...).get: a name given twice is its last table).
fn by_name<'a>(g: &'a Gguf, name: &str) -> Option<&'a Tensor> {
    g.tensors.iter().rev().find(|t| t.name == name)
}

/// mixGguf: every full-size weight table mixed; anything else (counts, integer tables) comes from the first brain.
#[allow(clippy::too_many_arguments)]
pub fn mix_gguf(a: &str, b: &str, parent: &str, how: &str, lean: Option<&Value>, dose: Dose, name: &str, out: &Path, on_progress: &mut dyn FnMut(f64), signal: &Signal) -> Result<(), String> {
    let ga = read_gguf(Path::new(a))?;
    let gb = read_gguf(Path::new(b))?;
    let gp = if needs_parent(how) { Some(read_gguf(Path::new(parent))?) } else { None };
    let why = can_mix(&ga, &gb, "the first brain", "the second brain");
    if !why.is_empty() {
        return Err(why);
    }
    if let Some(gp) = &gp {
        let why = can_mix(&ga, gp, "the first brain", "the parent");
        if !why.is_empty() {
            return Err(why);
        }
    }
    let w = share_of(lean);
    let mut fa = open(a)?;
    let mut fb = open(b)?;
    let mut fp = if gp.is_some() { Some(open(parent)?) } else { None };
    let kvs = kvs_named(&mut fa, &ga, vec![], name)?;
    let tensors: Vec<OutTensor> = ga.tensors.iter().map(|t| OutTensor { name: t.name.clone(), dims: t.dims.clone(), kind: t.kind, bytes: t.bytes }).collect();
    let mut data = |i: usize| -> Result<Vec<u8>, String> {
        if signal.aborted() {
            return Err(STOPPED.into());
        }
        let t = &ga.tensors[i];
        let o = by_name(&gb, &t.name).ok_or_else(|| format!("{} has no partner.", t.name))?;
        if !is_float(t.kind) || !is_float(o.kind) {
            return read_tensor_bytes(&mut fa, &ga, t);
        }
        let x = read_tensor_floats(&mut fa, &ga, t)?;
        let y = read_tensor_floats(&mut fb, &gb, o)?;
        let p = match (&gp, fp.as_mut()) {
            (Some(gp), Some(f)) => Some(read_tensor_floats(f, gp, by_name(gp, &t.name).ok_or_else(|| format!("The parent has no {}.", t.name))?)?),
            _ => None,
        };
        Ok(encode_floats(&mix_floats(how, &x, &y, w, p.as_deref(), dose, &t.name)?, t.kind))
    };
    write_gguf_from(out, ga.version, ga.alignment, &kvs, &tensors, &mut data, on_progress, signal)?;
    Ok(())
}

// ---------------------------------------------------------------- stacking (lab-merge.js stackGguf)

/// The part of a tensor's name after "blk.N.".
fn after_block(name: &str) -> &str {
    if block_of(name) < 0 {
        return name;
    }
    let rest = &name[4..];
    let k = rest.find('.').map(|x| x + 1).unwrap_or(rest.len());
    &rest[k..]
}

/// stackGguf: a taller (or shorter) brain from layer ranges of one or two matching brains, renumbered. Every tensor
/// outside the layers comes first, in its own order, then the layers.
pub fn stack_gguf(a: &str, b: &str, ranges: &[Value], name: &str, out: &Path, on_progress: &mut dyn FnMut(f64), signal: &Signal) -> Result<(), String> {
    let ga = read_gguf(Path::new(a))?;
    let gb = if b.is_empty() { None } else { Some(read_gguf(Path::new(b))?) };
    let fa = brain_facts(&ga);
    let fb = gb.as_ref().map(brain_facts);
    if let Some(gb) = &gb {
        let why = can_mix(&ga, gb, "the first brain", "the second brain");
        if !why.is_empty() {
            return Err(why);
        }
    }
    let layers = stack_layers(ranges, js::number(fa.get("layers")), fb.as_ref().map(|f| js::number(f.get("layers"))).unwrap_or(0.0))?;
    if layers.iter().any(|x| x.0) && gb.is_none() {
        return Err("A range is from the second brain, but none is picked.".into());
    }
    let mut fda = open(a)?;
    let mut fdb = if gb.is_some() { Some(open(b)?) } else { None };
    let set = vec![(format!("{}.block_count", js::string(fa.get("arch"))), json!(layers.len()))];
    let kvs = kvs_named(&mut fda, &ga, set, name)?;
    // (from the second brain, the tensor) for each tensor written.
    let mut plan: Vec<(bool, &Tensor)> = vec![];
    let mut tensors: Vec<OutTensor> = vec![];
    for t in ga.tensors.iter().filter(|t| block_of(&t.name) < 0) {
        plan.push((false, t));
        tensors.push(OutTensor { name: t.name.clone(), dims: t.dims.clone(), kind: t.kind, bytes: t.bytes });
    }
    let first: Vec<&Tensor> = ga.tensors.iter().filter(|t| block_of(&t.name) == 0).collect();
    for (i, (from_b, li)) in layers.iter().enumerate() {
        let g = if *from_b { gb.as_ref().expect("a second brain") } else { &ga };
        let which = if *from_b { "the second brain" } else { "the first brain" };
        let block: Vec<&Tensor> = g.tensors.iter().filter(|t| block_of(&t.name) == *li).collect();
        if block.len() != first.len() {
            return Err(format!("Layer {li} of {which} has {} weight tables and layer 0 has {}; the layers don't match, so they can't be renumbered.", block.len(), first.len()));
        }
        for t in block {
            let twin = first.iter().find(|x| after_block(&x.name) == after_block(&t.name));
            if twin.is_none_or(|x| x.dims != t.dims) {
                return Err(format!("{} doesn't have the same shape as layer 0's, so it can't take its place in the stack.", t.name));
            }
            plan.push((*from_b, t));
            tensors.push(OutTensor { name: format!("blk.{i}.{}", after_block(&t.name)), dims: t.dims.clone(), kind: t.kind, bytes: t.bytes });
        }
    }
    let mut data = |i: usize| -> Result<Vec<u8>, String> {
        let (from_b, t) = plan[i];
        if from_b {
            if signal.aborted() {
                return Err(STOPPED.into());
            }
            return read_tensor_bytes(fdb.as_mut().expect("the second brain's file"), gb.as_ref().expect("a second brain"), t);
        }
        if block_of(&t.name) >= 0 && signal.aborted() {
            return Err(STOPPED.into());
        }
        read_tensor_bytes(&mut fda, &ga, t)
    };
    write_gguf_from(out, ga.version, ga.alignment, &kvs, &tensors, &mut data, on_progress, signal)?;
    Ok(())
}

// ---------------------------------------------------------------- the refusal direction (lab-refusals.js)

/// One layer's direction: its numbers and its strength (length).
#[derive(Clone, Debug)]
pub struct Direction {
    pub v: Vec<f32>,
    pub strength: f64,
}

/// The directions by block, in the order the file gave them (a block given twice keeps its first place, with the
/// last numbers, as a Map does).
pub type Directions = Vec<(f64, Direction)>;

fn dir_of(d: &Directions, li: f64) -> Option<&Direction> {
    d.iter().find(|x| x.0 == li).map(|x| &x.1)
}

/// readDirections: the file llama-cvector-generator writes, direction.N (F32, N counted from 1), as block N-1.
pub fn read_directions(file: &Path) -> Result<Directions, String> {
    let g = read_gguf(file)?;
    let mut f = File::open(file).map_err(|e| crate::lab_gguf::node_error(&e, "open", Some(file)))?;
    let mut out: Directions = vec![];
    for t in &g.tensors {
        let Some(n) = t.name.strip_prefix("direction.").filter(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())) else { continue };
        if t.kind != 0 {
            continue;
        }
        let v = read_tensor_floats(&mut f, &g, t)?;
        let s: f64 = v.iter().map(|x| *x as f64 * *x as f64).sum::<f64>().sqrt();
        let li = js::str_number(n) - 1.0;
        let d = Direction { v, strength: s };
        match out.iter_mut().find(|x| x.0 == li) {
            Some(x) => x.1 = d,
            None => out.push((li, d)),
        }
    }
    if out.is_empty() {
        return Err("The direction file has no directions in it.".into());
    }
    Ok(out)
}

/// refusal-switch.js writeShaped: the directions of `src` for `--control-vector`, turned round and scaled in the layers
/// of `blocks` and zero in the others.
pub fn write_held(src: &Path, out: &Path, blocks: &[f64], strength: f64, signal: &Signal) -> Result<(), String> {
    let g = read_gguf(src)?;
    let mut f = File::open(src).map_err(io_err)?;
    let layer = |t: &Tensor| t.name.strip_prefix("direction.").filter(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())).map(|n| js::str_number(n) - 1.0);
    let kept: Vec<&Tensor> = g.tensors.iter().filter(|t| t.kind == 0 && layer(t).is_some()).collect();
    if kept.is_empty() {
        return Err("The direction file has no directions in it.".into());
    }
    let kvs = settings_bytes(&mut f, &g, &[])?;
    let tensors: Vec<OutTensor> = kept.iter().map(|t| OutTensor { name: t.name.clone(), dims: t.dims.clone(), kind: 0, bytes: t.bytes }).collect();
    let mut data = |i: usize| -> Result<Vec<u8>, String> {
        let w = if layer(kept[i]).is_some_and(|l| blocks.contains(&l)) { -strength.abs() } else { 0.0 };
        let v: Vec<f32> = read_tensor_floats(&mut f, &g, kept[i])?.iter().map(|x| (*x as f64 * w) as f32).collect();
        Ok(encode_floats(&v, 0))
    };
    write_gguf_from(out, g.version, g.alignment, &kvs, &tensors, &mut data, &mut |_| {}, signal).map(|_| ())
}

/// Math.round.
fn round(x: f64) -> f64 {
    js::round(x)
}

/// pickLayers: which blocks to edit, from the choice (strongest, middle, all) and the directions.
pub fn pick_layers(dirs: &Directions, choice: &str, layers: f64) -> Vec<f64> {
    let mut all: Vec<f64> = dirs.iter().map(|x| x.0).filter(|l| *l >= 0.0 && *l < layers).collect();
    all.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    if choice == "all" {
        return all;
    }
    let third = round(all.len() as f64 / 3.0).max(1.0) as usize;
    if choice == "middle" {
        let s = ((all.len() as f64 - third as f64) / 2.0).floor().max(0.0) as usize;
        return all.iter().skip(s).take(third).copied().collect();
    }
    let st = |l: f64| dir_of(dirs, l).map(|d| d.strength).unwrap_or(f64::NAN);
    let mut by = all.clone();
    by.sort_by(|a, b| {
        let d = st(*b) - st(*a);
        let d = if d == 0.0 || d.is_nan() { a - b } else { d };
        d.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut out: Vec<f64> = by.into_iter().take(third).collect();
    out.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// removeDirection: unit direction r (over the output dimension) taken out of W in place. W holds `slabs` tables of
/// ne1 rows by ne0 columns, as GGUF stores them.
pub fn remove_direction(w: &mut [f32], r: &[f32], ne0: usize, ne1: usize, slabs: usize, strength: f64) {
    let per = ne0 * ne1;
    for s in 0..slabs {
        let base = s * per;
        for j in 0..ne0 {
            let mut d = 0f64;
            for (i, ri) in r.iter().enumerate().take(ne1) {
                d += *ri as f64 * w[base + i * ne0 + j] as f64;
            }
            d *= strength;
            if d != 0.0 && !d.is_nan() {
                for (i, ri) in r.iter().enumerate().take(ne1) {
                    let k = base + i * ne0 + j;
                    w[k] = (w[k] as f64 - d * *ri as f64) as f32;
                }
            }
        }
    }
}

/// The output weights a direction is taken out of: blk.N.(attn_output|attn_o|ffn_down|ffn_down_shexp|ffn_down_exps).weight.
fn out_tensor_layer(name: &str) -> Option<f64> {
    let rest = name.strip_prefix("blk.")?;
    let (n, part) = rest.split_once('.')?;
    if n.is_empty() || !n.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let part = part.strip_suffix(".weight")?;
    ["attn_output", "attn_o", "ffn_down", "ffn_down_shexp", "ffn_down_exps"].contains(&part).then(|| js::str_number(n))
}

/// removeRefusals: the edited brain written. Answers how many tables were edited and the layers, in order.
#[allow(clippy::too_many_arguments)]
pub fn remove_refusals(src: &str, out: &Path, dirs: &Directions, blocks: &[f64], strength: f64, name: &str, on_progress: &mut dyn FnMut(f64), signal: &Signal) -> Result<(usize, Vec<f64>), String> {
    let g = read_gguf(Path::new(src))?;
    let f = brain_facts(&g);
    let mut fd = open(src)?;
    let mut chosen: Vec<f64> = vec![];
    for b in blocks {
        if !chosen.contains(b) {
            chosen.push(*b);
        }
    }
    let mut unit: Vec<(f64, Vec<f32>)> = vec![];
    for li in chosen {
        let Some(d) = dir_of(dirs, li) else { continue };
        if d.strength == 0.0 || d.strength.is_nan() {
            continue;
        }
        unit.push((li, d.v.iter().map(|x| (*x as f64 / d.strength) as f32).collect()));
    }
    if unit.is_empty() {
        return Err("None of the chosen layers has a direction.".into());
    }
    let unit_of = |li: f64| unit.iter().find(|x| x.0 == li).map(|x| &x.1);
    let kvs = kvs_named(&mut fd, &g, vec![], name)?;
    let tensors: Vec<OutTensor> = g.tensors.iter().map(|t| OutTensor { name: t.name.clone(), dims: t.dims.clone(), kind: t.kind, bytes: t.bytes }).collect();
    let mut edited = 0usize;
    let mut data = |i: usize| -> Result<Vec<u8>, String> {
        if signal.aborted() {
            return Err(STOPPED.into());
        }
        let t = &g.tensors[i];
        let r = out_tensor_layer(&t.name).and_then(unit_of).filter(|r| is_float(t.kind) && t.dims.len() >= 2 && t.dims[1] as usize == r.len());
        let Some(r) = r else { return read_tensor_bytes(&mut fd, &g, t) };
        let mut w = read_tensor_floats(&mut fd, &g, t)?;
        let slabs = t.dims[2..].iter().product::<u64>() as usize;
        remove_direction(&mut w, r, t.dims[0] as usize, t.dims[1] as usize, slabs, strength);
        edited += 1;
        Ok(encode_floats(&w, t.kind))
    };
    write_gguf_from(out, g.version, g.alignment, &kvs, &tensors, &mut data, on_progress, signal)?;
    if edited == 0 {
        let _ = std::fs::remove_file(out);
        return Err(format!("None of {}'s output weights matched the direction's size, so nothing was changed.", js::string(f.get("arch"))));
    }
    let mut layers: Vec<f64> = unit.iter().map(|x| x.0).collect();
    layers.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Ok((edited, layers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signs_shares_and_quantiles_are_javascripts() {
        assert_eq!((sign(0.0), sign(-2.0), sign(3.0)), (0.0, -1.0, 1.0));
        assert!(sign(f64::NAN).is_nan());
        assert_eq!((share_of(None), share_of(Some(&json!(-100))), share_of(Some(&json!("50"))), share_of(Some(&json!(400)))), (0.5, 0.0, 0.75, 1.0));
        assert!(magnitude_at(&[], 0.2).is_nan());
        assert_eq!(magnitude_at(&[1.0, -5.0, 3.0, 2.0, -4.0], 0.2), 5.0);
        assert_eq!(after_block("blk.12.ffn_up.weight"), "ffn_up.weight");
        assert_eq!(out_tensor_layer("blk.3.ffn_down_exps.weight"), Some(3.0));
        assert_eq!(out_tensor_layer("blk.3.ffn_up.weight"), None);
    }

    #[test]
    fn every_parent_way_puts_changes_back_on_the_parent() {
        let p = vec![1f32; 1000];
        let a: Vec<f32> = (0..1000).map(|i| 1.0 + i as f32 / 1000.0).collect();
        let b: Vec<f32> = (0..1000).map(|i| 1.0 - i as f32 / 2000.0).collect();
        let go = |how: &str, density: f64, strength: f64| mix_floats(how, &a, &b, 0.5, Some(&p), Dose { density, strength }, "blk.0.ffn_up.weight").unwrap();
        let near = |x: f32, y: f64| assert!((x as f64 - y).abs() < 1e-5, "{x} {y}");
        near(go("task", 0.5, 1.0)[800], 1.0 + 0.5 * 0.8 - 0.5 * 0.4);
        near(go("task", 0.5, 2.0)[800], 1.0 + 0.8 - 0.4);
        // The two pull opposite ways: the stronger side (a) wins the vote and its own change goes in.
        near(go("ties", 0.2, 1.0)[900], 1.9);
        assert_eq!(go("ties", 0.2, 1.0)[100], 1.0, "a small change is trimmed");
        let d = go("dare", 0.5, 1.0);
        assert_eq!(d, go("dare", 0.5, 1.0), "the same mix every time");
        let dropped = d.iter().skip(1).filter(|x| **x == 1.0).count();
        assert!((150..350).contains(&dropped), "about a quarter lose both changes: {dropped}");
        assert_eq!(go("dare", 1.0, 1.0), go("task", 1.0, 1.0), "nothing dropped is plain task arithmetic");
        assert!(go("dare_ties", 0.5, 1.0).iter().any(|x| *x > 2.0), "a kept change is scaled up");
        let c = go("breadcrumbs", 0.5, 1.0);
        assert_eq!((c[100], c[999]), (1.0, 1.0), "the smallest and the largest are left out");
        near(c[800], 1.2);
        assert_eq!(mix_floats("ties", &a, &b, 0.5, None, Dose::of("ties", None, None), "").unwrap_err(), "Keep what each changed needs the parent brain.");
        assert_eq!(Dose::of("ties", Some(&json!("")), Some(&json!(150))), Dose { density: 0.2, strength: 1.5 });
        assert_eq!((Dose::of("dare", None, None).density, Dose::of("breadcrumbs", Some(&json!(40)), None).density), (0.5, 0.4));
    }

    #[test]
    fn layers_are_picked_as_node_picks_them() {
        let d = |s: f64| Direction { v: vec![], strength: s };
        let dirs: Directions = vec![(0.0, d(1.0)), (1.0, d(5.0)), (2.0, d(3.0)), (3.0, d(5.0)), (4.0, d(2.0)), (5.0, d(0.5)), (9.0, d(9.0))];
        assert_eq!(pick_layers(&dirs, "all", 6.0), vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0]);
        assert_eq!(pick_layers(&dirs, "middle", 6.0), vec![2.0, 3.0]);
        assert_eq!(pick_layers(&dirs, "strongest", 6.0), vec![1.0, 3.0]);
        assert_eq!(pick_layers(&vec![], "middle", 6.0), Vec::<f64>::new());
    }
}
