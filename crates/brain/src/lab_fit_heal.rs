// The expert heal for Fit a big model (Bob's src/moe-heal.js, src/moe-dequant.js; handoffs issue 33). Rerouting
// (Lamplight's stand-ins) lets an expert that is already loaded do the work of one that would have to come off the
// drive. The heal nudges each stand-in towards the experts it stood in for and saves the nudge as an adapter (a LoRA
// file), so the model file is never changed and the adapter can be taken off again.
//
// Per layer, for each expert s that stood in, and the experts c it stood in for (counted from the engine's log):
//   inputs   what the experts really read, from a capture by llama-act-dump: a row filed under c whose activation is
//            s's own is a word where s stood in for c. With too few real rows, or no capture, random numbers shaped by
//            the layer's own norm weights and pushed towards the router's direction for the expert.
//   targets  on c's inputs, what c itself would have written; on s's own inputs, what s writes now.
//   fit      only s's output weights move: ridge least squares, then cut to `rank`. That is exactly a LoRA on
//            ffn_down_exps, which the engine applies for each expert.
//   kept     only where fresh samples show the stand-in error falling by MIN_GAIN or more, and by more than s's own
//            work moves.
// Lossy by nature: rerouting changes the words and the heal only narrows the gap. Unproven in our lab, as we have yet
// to test. Runs on the processor; each finished layer is saved, so a stopped heal carries on where it was.

use crate::js::{self, get};
use crate::lab_cut::{encode_floats, io_err, read_full, Signal};
use crate::lab_experts::{kv_bytes, kv_text};
use crate::lab_gguf::{read_gguf, ty, Tensor};
use crate::lab_merge::{decode_floats, write_gguf_from, OutTensor};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

const RIDGES: [f64; 3] = [0.01, 0.1, 1.0];
/// Fewer real stand-in rows than this in the half that fits, and the made-up inputs are used.
const MIN_REAL_ROWS: usize = 16;
/// The stand-in error must fall by at least this share on fresh samples.
const MIN_GAIN: f64 = 0.05;

#[derive(Clone, Debug)]
pub struct Opts {
    pub rank: usize,
    /// Samples for each fit; 0 = twice the expert's hidden size (fewer and the fit learns the noise).
    pub samples: usize,
    /// The share of the fit given to the stand-in work.
    pub strength: f64,
    pub max_pairs: usize,
    pub cover: f64,
    pub tilt: f64,
    pub seed: u32,
    pub min_gain: f64,
    /// The folder llama-act-dump wrote.
    pub capture: Option<PathBuf>,
}

impl Default for Opts {
    fn default() -> Opts {
        Opts { rank: 8, samples: 0, strength: 0.25, max_pairs: 24, cover: 0.95, tilt: 3.0, seed: 1, min_gain: MIN_GAIN, capture: None }
    }
}

// ---------------------------------------------------------------- who stood in for whom

/// Counted from the engine's log at -lv 5: layer, then (missing expert, stand-in), then how often.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pairs {
    pub layers: BTreeMap<usize, BTreeMap<(usize, usize), u64>>,
    pub lines: u64,
}

impl Pairs {
    /// "stand-ins: word W layer L: n (missing->stand-in ...)", whole lines only. A stand-in of -1 was dropped.
    pub fn read(&mut self, text: &str) {
        for line in text.lines() {
            let Some((_, rest)) = line.split_once("stand-ins: word ") else { continue };
            let Some((_, rest)) = rest.split_once(" layer ") else { continue };
            let Some((layer, rest)) = rest.split_once(':') else { continue };
            let Some(list) = rest.split_once('(').and_then(|(_, r)| r.split_once(')')).map(|(l, _)| l) else { continue };
            let Ok(layer) = layer.trim().parse::<usize>() else { continue };
            for p in list.split_whitespace() {
                let Some((c, s)) = p.split_once("->") else { continue };
                if let (Ok(c), Ok(s)) = (c.parse::<usize>(), s.parse::<usize>()) {
                    if c != s {
                        *self.layers.entry(layer).or_default().entry((c, s)).or_default() += 1;
                    }
                }
            }
            self.lines += 1;
        }
    }
    pub fn to_json(&self) -> Value {
        let layers: Map<String, Value> = self.layers.iter().map(|(l, m)| (l.to_string(), m.iter().map(|((c, s), n)| (format!("{c}>{s}"), json!(n))).collect::<Map<_, _>>().into())).collect();
        json!({ "layers": layers, "lines": self.lines })
    }
    pub fn from_json(v: &Value) -> Pairs {
        let mut out = Pairs { lines: v["lines"].as_u64().unwrap_or(0), ..Pairs::default() };
        for (l, m) in v["layers"].as_object().into_iter().flatten() {
            let Ok(l) = l.parse() else { continue };
            for (k, n) in m.as_object().into_iter().flatten() {
                if let (Some((Ok(c), Ok(s))), Some(n)) = (k.split_once('>').map(|(c, s)| (c.parse(), s.parse())), n.as_u64()) {
                    out.layers.entry(l).or_default().insert((c, s), n);
                }
            }
        }
        out
    }
}

/// A stand-in to heal: the expert, and the experts it covers with how often.
#[derive(Clone, Debug, PartialEq)]
pub struct Standin {
    pub s: usize,
    pub covers: Vec<(usize, u64)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub layer: usize,
    pub standins: Vec<Standin>,
}

/// Which stand-ins to heal: in each layer the busiest pairs, until `cover` of its stand-ins or `max_pairs`.
pub fn heal_plan(pairs: &Pairs, o: &Opts) -> Vec<Item> {
    let mut out = vec![];
    for (&layer, m) in &pairs.layers {
        let mut list: Vec<(usize, usize, u64)> = m.iter().map(|(&(c, s), &n)| (c, s, n)).collect();
        list.sort_by_key(|&(c, s, n)| (std::cmp::Reverse(n), s, c));
        let total: u64 = list.iter().map(|p| p.2).sum();
        let mut got = 0;
        let mut by: BTreeMap<usize, Vec<(usize, u64)>> = BTreeMap::new();
        for &(c, s, n) in list.iter().take(o.max_pairs) {
            if got as f64 >= o.cover * total as f64 {
                break;
            }
            got += n;
            by.entry(s).or_default().push((c, n));
        }
        if !by.is_empty() {
            out.push(Item { layer, standins: by.into_iter().map(|(s, covers)| Standin { s, covers }).collect() });
        }
    }
    out
}

// ---------------------------------------------------------------- the model's weights

/// The model's tensors by name, across the parts of a split file.
pub struct Weights {
    at: HashMap<String, (PathBuf, u64, Tensor)>,
    pub arch: String,
}

impl Weights {
    pub fn open(files: &[PathBuf]) -> Result<Weights, String> {
        let mut w = Weights { at: HashMap::new(), arch: String::new() };
        for f in files {
            let g = read_gguf(f)?;
            if w.arch.is_empty() {
                w.arch = js::string_or_empty(g.meta.get("general.architecture"));
            }
            for t in g.tensors {
                w.at.insert(t.name.clone(), (f.clone(), g.data_start as u64 + t.offset, t));
            }
        }
        Ok(w)
    }
    fn dims(&self, name: &str) -> Option<&[u64]> {
        self.at.get(name).map(|x| x.2.dims.as_slice())
    }
    /// `n` values from value `from` on. Both fall on whole rows.
    fn read(&self, name: &str, from: usize, n: usize) -> Result<Vec<f32>, String> {
        let (file, start, t) = self.at.get(name).ok_or_else(|| format!("{name} isn't in the model file."))?;
        let cols = t.dims[0] as usize;
        let row = crate::lab_watch::packed_bytes(t.kind, cols).ok_or_else(|| format!("{name} is stored in a way the heal can't read yet (type {}).", t.kind))?;
        let mut b = vec![0u8; n / cols * row];
        let mut f = File::open(file).map_err(io_err)?;
        f.seek(SeekFrom::Start(start + (from / cols * row) as u64)).map_err(io_err)?;
        if read_full(&mut f, &mut b).map_err(io_err)? != b.len() {
            return Err("The model file ends early.".into());
        }
        Ok(crate::lab_watch::unpack_row(&b, t.kind, n))
    }
    fn whole(&self, name: &str) -> Result<Vec<f32>, String> {
        self.read(name, 0, self.dims(name).unwrap_or(&[]).iter().product::<u64>() as usize)
    }
}

/// A layer's expert tables: their sizes and where the gate and up weights are.
struct Shape {
    ff: usize,
    embd: usize,
    experts: usize,
    down: String,
    gate: String,
    up: String,
    /// Gate and up in one table, gate first.
    joined: bool,
    norm: Option<String>,
    router: Option<String>,
}

fn shape(w: &Weights, layer: usize) -> Option<Shape> {
    let n = |x: &str| format!("blk.{layer}.{x}.weight");
    let here = |x: &str| Some(n(x)).filter(|k| w.at.contains_key(k));
    let down = here("ffn_down_exps")?;
    let (gate, up, joined) = match (here("ffn_gate_exps"), here("ffn_up_exps"), here("ffn_gate_up_exps")) {
        (Some(g), Some(u), _) => (g, u, false),
        (_, _, Some(gu)) => (gu.clone(), gu, true),
        _ => return None,
    };
    let &[ff, embd, experts] = w.dims(&down)? else { return None };
    Some(Shape { ff: ff as usize, embd: embd as usize, experts: experts as usize, down, gate, up, joined, norm: here("ffn_norm").or_else(|| here("post_attention_norm")), router: here("ffn_gate_inp") })
}

/// One expert: gate and up (ff rows of embd), down (embd rows of ff).
struct Expert {
    g: Vec<f32>,
    u: Vec<f32>,
    d: Vec<f32>,
}

fn expert(w: &Weights, sh: &Shape, e: usize) -> Result<Expert, String> {
    let n = sh.ff * sh.embd;
    let slab = if sh.joined { 2 * n } else { n };
    Ok(Expert { g: w.read(&sh.gate, e * slab, n)?, u: w.read(&sh.up, e * slab + if sh.joined { n } else { 0 }, n)?, d: w.read(&sh.down, e * n, n)? })
}

// ---------------------------------------------------------------- the maths (row-major)

/// A dot product in eight lanes, which the compiler can put on the processor's vector units.
fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut acc = [0f32; 8];
    let (ca, cb) = (a.chunks_exact(8), b.chunks_exact(8));
    let tail: f32 = ca.remainder().iter().zip(cb.remainder()).map(|(x, y)| x * y).sum();
    for (x, y) in ca.zip(cb) {
        for i in 0..8 {
            acc[i] += x[i] * y[i];
        }
    }
    acc.iter().sum::<f32>() + tail
}

/// mulberry32, then Box-Muller.
struct Rng(u32);
impl Rng {
    fn draw(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x6d2b_79f5);
        let a = self.0;
        let mut t = (a ^ (a >> 15)).wrapping_mul(a | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        (t ^ (t >> 14)) as f64 / 4294967296.0
    }
    fn gauss(&mut self) -> f64 {
        let mut u = 0.0;
        while u == 0.0 {
            u = self.draw();
        }
        (-2.0 * u.ln()).sqrt() * (2.0 * std::f64::consts::PI * self.draw()).cos()
    }
}

/// n made-up inputs: gamma * (random + tilt * the router's direction for the expert).
fn samples(n: usize, gamma: &[f32], dir: Option<&[f32]>, tilt: f64, seed: u32) -> Vec<f32> {
    let mut r = Rng(seed);
    let mut x = Vec::with_capacity(n * gamma.len());
    for _ in 0..n {
        for (i, g) in gamma.iter().enumerate() {
            x.push((*g as f64 * (r.gauss() + dir.map_or(0.0, |d| tilt * d[i] as f64))) as f32);
        }
    }
    x
}

/// silu(X G') * (X U'): what an expert works out before its output weights.
fn hidden(e: &Expert, x: &[f32], embd: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(x.len() / embd * (e.g.len() / embd));
    for row in x.chunks_exact(embd) {
        for (g, u) in e.g.chunks_exact(embd).zip(e.u.chunks_exact(embd)) {
            let v = dot(g, row);
            out.push(v / (1.0 + (-v).exp()) * dot(u, row));
        }
    }
    out
}

/// H W', W rows of `cols`.
fn times_t(h: &[f32], w: &[f32], cols: usize) -> Vec<f32> {
    h.chunks_exact(cols).flat_map(|row| w.chunks_exact(cols).map(move |wr| dot(row, wr))).collect()
}

/// acc (a x b) += w A'B.
fn add_tn(acc: &mut [f32], x: &[f32], y: &[f32], a: usize, b: usize, w: f64) {
    for (xr, yr) in x.chunks_exact(a).zip(y.chunks_exact(b)) {
        for (xv, out) in xr.iter().zip(acc.chunks_exact_mut(b)) {
            let v = w as f32 * xv;
            if v != 0.0 {
                out.iter_mut().zip(yr).for_each(|(o, y)| *o += v * y);
            }
        }
    }
}

/// X of (S + lambda I) X = R, S n x n symmetric, R n x m, by Cholesky.
fn ridge_solve(s: &[f32], r: &[f32], n: usize, m: usize, lambda: f64) -> Vec<f64> {
    let mut l = vec![0f64; n * n];
    for i in 0..n {
        for j in 0..=i {
            let k: f64 = (0..j).map(|k| l[i * n + k] * l[j * n + k]).sum();
            let v = s[i * n + j] as f64 + if i == j { lambda } else { 0.0 } - k;
            l[i * n + j] = if i == j { v.max(1e-12).sqrt() } else { v / l[j * n + j] };
        }
    }
    // Forward then back, whole rows of X at a time.
    let mut x: Vec<f64> = r.iter().map(|v| *v as f64).collect();
    let take = |x: &mut [f64], i: usize, k: usize, f: f64| {
        if f != 0.0 {
            for c in 0..m {
                x[i * m + c] -= f * x[k * m + c];
            }
        }
    };
    for i in 0..n {
        for k in 0..i {
            take(&mut x, i, k, l[i * n + k]);
        }
        x[i * m..(i + 1) * m].iter_mut().for_each(|v| *v /= l[i * n + i]);
    }
    for i in (0..n).rev() {
        for k in i + 1..n {
            take(&mut x, i, k, l[k * n + i]);
        }
        x[i * m..(i + 1) * m].iter_mut().for_each(|v| *v /= l[i * n + i]);
    }
    x
}

/// Gram-Schmidt on the k columns of an n x k matrix.
fn orth(a: &mut [f64], n: usize, k: usize) {
    for j in 0..k {
        for p in 0..j {
            let d: f64 = (0..n).map(|i| a[i * k + j] * a[i * k + p]).sum();
            for i in 0..n {
                a[i * k + j] -= d * a[i * k + p];
            }
        }
        let s = (0..n).map(|i| a[i * k + j] * a[i * k + j]).sum::<f64>().sqrt();
        let s = if s > 0.0 { s } else { 1.0 };
        for i in 0..n {
            a[i * k + j] /= s;
        }
    }
}

/// The best A (r x cols) and B (rows x r) with B A close to M: a random range finder, then a small eigen solve.
fn low_rank(m: &[f32], rows: usize, cols: usize, r: usize, seed: u32) -> (Vec<f32>, Vec<f32>) {
    let k = (r + 8).min(cols).min(rows);
    let r = r.min(k);
    let mut rand = Rng(seed);
    let mul = |src: &[f64]| {
        let mut out = vec![0f64; rows * k];
        for (row, o) in m.chunks_exact(cols).zip(out.chunks_exact_mut(k)) {
            for (v, s) in row.iter().zip(src.chunks_exact(k)) {
                o.iter_mut().zip(s).for_each(|(o, s)| *o += *v as f64 * s);
            }
        }
        out
    };
    let mul_t = |src: &[f64]| {
        let mut out = vec![0f64; cols * k];
        for (row, s) in m.chunks_exact(cols).zip(src.chunks_exact(k)) {
            for (v, o) in row.iter().zip(out.chunks_exact_mut(k)) {
                o.iter_mut().zip(s).for_each(|(o, s)| *o += *v as f64 * s);
            }
        }
        out
    };
    let om: Vec<f64> = (0..cols * k).map(|_| rand.gauss()).collect();
    let mut q = mul(&om);
    orth(&mut q, rows, k);
    for _ in 0..2 {
        let mut z = mul_t(&q);
        orth(&mut z, cols, k);
        q = mul(&z);
        orth(&mut q, rows, k);
    }
    let z = mul_t(&q); // M is close to Q Z'
    let mut c = vec![0f64; k * k];
    for a in 0..k {
        for b in 0..k {
            c[a * k + b] = (0..cols).map(|t| z[t * k + a] * z[t * k + b]).sum();
        }
    }
    // Z'Z's eigenvectors, by Jacobi.
    let mut w = vec![0f64; k * k];
    (0..k).for_each(|i| w[i * k + i] = 1.0);
    for _ in 0..30 {
        let off: f64 = (0..k).flat_map(|p| (p + 1..k).map(move |q| (p, q))).map(|(p, q)| c[p * k + q] * c[p * k + q]).sum();
        if off < 1e-20 {
            break;
        }
        for p in 0..k {
            for q in p + 1..k {
                let apq = c[p * k + q];
                if apq.abs() < 1e-30 {
                    continue;
                }
                let th = (c[q * k + q] - c[p * k + p]) / (2.0 * apq);
                let t = if th < 0.0 { -1.0 } else { 1.0 } / (th.abs() + (th * th + 1.0).sqrt());
                let co = 1.0 / (t * t + 1.0).sqrt();
                let si = t * co;
                let turn = |v: &mut [f64], i: usize, j: usize| {
                    let (a, b) = (v[i], v[j]);
                    v[i] = co * a - si * b;
                    v[j] = si * a + co * b;
                };
                for i in 0..k {
                    turn(&mut c, i * k + p, i * k + q);
                }
                for i in 0..k {
                    turn(&mut c, p * k + i, q * k + i);
                }
                for i in 0..k {
                    turn(&mut w, i * k + p, i * k + q);
                }
            }
        }
    }
    let mut order: Vec<usize> = (0..k).collect();
    order.sort_by(|a, b| c[b * k + b].total_cmp(&c[a * k + a]));
    let (mut a, mut b) = (vec![0f32; r * cols], vec![0f32; rows * r]);
    for (j, col) in order.into_iter().take(r).enumerate() {
        for i in 0..rows {
            b[i * r + j] = (0..k).map(|x| q[i * k + x] * w[x * k + col]).sum::<f64>() as f32;
        }
        for t in 0..cols {
            a[j * cols + t] = (0..k).map(|x| z[t * k + x] * w[x * k + col]).sum::<f64>() as f32;
        }
    }
    (a, b)
}

fn sq(a: &[f32]) -> f64 {
    a.iter().map(|v| *v as f64 * *v as f64).sum()
}

// ---------------------------------------------------------------- a capture from llama-act-dump

/// experts/info.json { n_embd, n_ff, dtype }; experts/layer-L/expert-E.{in,act}.f16, a row for each word it was picked.
struct Capture {
    dir: PathBuf,
    kind: u32,
}

fn open_capture(dir: Option<&Path>, sh: &Shape) -> Option<Capture> {
    let dir = dir?.join("experts");
    let info = js::read_json(&dir.join("info.json"))?;
    let kind = match info["dtype"].as_str()? { "f16" => 1, "f32" => 0, _ => return None };
    (info["n_embd"].as_u64()? as usize == sh.embd && info["n_ff"].as_u64()? as usize == sh.ff).then_some(Capture { dir, kind })
}

impl Capture {
    fn file(&self, layer: usize, e: usize, what: &str, width: usize) -> Vec<f32> {
        let f = self.dir.join(format!("layer-{layer}")).join(format!("expert-{e}.{what}.{}", if self.kind == 1 { "f16" } else { "f32" }));
        let mut b = std::fs::read(f).unwrap_or_default();
        let row = width * if self.kind == 1 { 2 } else { 4 };
        b.truncate(b.len() / row * row);
        decode_floats(&b, self.kind).unwrap_or_default()
    }
    /// The inputs filed under `from` where the logged activation is `s`'s own, up to `max`, evenly spread.
    fn rows_of(&self, layer: usize, from: usize, s: &Expert, sh: &Shape, max: usize) -> Vec<f32> {
        let (x, act) = (self.file(layer, from, "in", sh.embd), self.file(layer, from, "act", sh.ff));
        let keep: Vec<&[f32]> = x
            .chunks_exact(sh.embd)
            .zip(act.chunks_exact(sh.ff))
            .filter(|(x, a)| {
                let d: f64 = hidden(s, x, sh.embd).iter().zip(*a).map(|(h, a)| ((h - a) as f64).powi(2)).sum();
                let t = sq(a);
                // Within 20%: the 16-bit input's rounding moves it by up to about 7%, another expert's is 100% and more.
                t > 0.0 && d <= 0.04 * t
            })
            .map(|(x, _)| x)
            .collect();
        let n = keep.len().min(max);
        (0..n).flat_map(|i| keep[i * keep.len() / n].iter().copied()).collect()
    }
}

/// Every other row: one half fits, the other checks.
fn halves(x: &[f32], embd: usize) -> (Vec<f32>, Vec<f32>) {
    let (mut a, mut b) = (vec![], vec![]);
    for (i, row) in x.chunks_exact(embd).enumerate() {
        if i % 2 == 0 { a.extend_from_slice(row) } else { b.extend_from_slice(row) }
    }
    (a, b)
}

// ---------------------------------------------------------------- one layer

/// What the heal found for one stand-in. A and B are there when it is kept.
#[derive(Clone, Debug, Default)]
pub struct Healed {
    pub s: usize,
    pub real: bool,
    pub rows: usize,
    pub before: f64,
    pub after: f64,
    pub own: f64,
    pub gain: f64,
    pub keep: bool,
    a: Vec<f32>,
    b: Vec<f32>,
}

#[derive(Clone, Debug, Default)]
pub struct Layer {
    pub layer: usize,
    ff: usize,
    embd: usize,
    experts: usize,
    rank: usize,
    pub healed: Vec<Healed>,
}

/// None when Stop was pressed on the way.
pub fn heal_layer(w: &Weights, item: &Item, o: &Opts, stop: &Signal) -> Result<Option<Layer>, String> {
    let Some(sh) = shape(w, item.layer) else { return Ok(Some(Layer { layer: item.layer, ..Layer::default() })) };
    let (ff, embd) = (sh.ff, sh.embd);
    let n = if o.samples > 0 { o.samples } else { 2 * ff };
    let rank = o.rank.min(ff).min(embd);
    let gamma = match &sh.norm {
        Some(x) => w.whole(x)?,
        None => vec![1.0; embd],
    };
    let router = sh.router.as_ref().map(|x| w.whole(x)).transpose()?;
    let dir_of = |e: usize| {
        router.as_ref().map(|r| {
            let d: Vec<f32> = r[e * embd..(e + 1) * embd].iter().zip(&gamma).map(|(a, g)| a * g).collect();
            let len = sq(&d).sqrt();
            let len = if len > 0.0 { len } else { 1.0 };
            d.iter().map(|v| (*v as f64 / len) as f32).collect::<Vec<f32>>()
        })
    };
    let cap = open_capture(o.capture.as_deref(), &sh);
    let mut healed = vec![];
    for st in &item.standins {
        if stop.aborted() {
            return Ok(None);
        }
        let s = st.s;
        if s >= sh.experts || st.covers.iter().any(|c| c.0 >= sh.experts) {
            continue;
        }
        let ws = expert(w, &sh, s)?;
        let seed = |e: usize, k: u32| o.seed.wrapping_mul(1_000_003).wrapping_add(item.layer as u32 * 9176).wrapping_add(e as u32 * 131).wrapping_add(k);
        let made_up = |e: usize, k: u32| samples(n, &gamma, dir_of(e).as_deref(), o.tilt, seed(e, k));

        // The inputs: real rows when the capture has enough, else made up. (expert, how often, fit, check)
        type Cover = (usize, u64, Vec<f32>, Vec<f32>);
        let mut real: Option<((Vec<f32>, Vec<f32>), Vec<Cover>, usize)> = None;
        if let Some(cap) = &cap {
            let own = halves(&cap.rows_of(item.layer, s, &ws, &sh, 2 * n), embd);
            let per: Vec<Cover> = st.covers.iter().map(|&(c, k)| { let (a, b) = halves(&cap.rows_of(item.layer, c, &ws, &sh, 2 * n), embd); (c, k, a, b) }).filter(|x| !x.2.is_empty() && !x.3.is_empty()).collect();
            let fit: usize = per.iter().map(|x| x.2.len() / embd).sum();
            let rows = fit + per.iter().map(|x| x.3.len() / embd).sum::<usize>();
            if fit >= MIN_REAL_ROWS && !own.0.is_empty() && !own.1.is_empty() {
                real = Some((own, per, rows));
            }
        }
        let (is_real, rows) = (real.is_some(), real.as_ref().map_or(0, |r| r.2));
        let (own, covers) = match real {
            Some((own, per, _)) => (own, per),
            None => ((made_up(s, 1), made_up(s, 5)), st.covers.iter().map(|&(c, k)| (c, k, made_up(c, 2), made_up(c, 3))).collect()),
        };

        let total = covers.iter().map(|x| x.1).sum::<u64>().max(1) as f64;
        // H'H and H'R, so the solve gives the change to the output weights, turned on its side.
        let (mut hh, mut hr) = (vec![0f32; ff * ff], vec![0f32; ff * embd]);
        // Its own work: the targets are what it writes now, so they only add to H'H.
        let ho = hidden(&ws, &own.0, embd);
        add_tn(&mut hh, &ho, &ho, ff, ff, (1.0 - o.strength) / (own.0.len() / embd) as f64);
        struct Check { share: f64, h: Vec<f32>, r: Vec<f32>, size: f64 }
        let mut checks = vec![];
        for (c, k, fit, check) in &covers {
            if stop.aborted() {
                return Ok(None);
            }
            let wc = expert(w, &sh, *c)?;
            let gap = |x: &[f32]| {
                let hs = hidden(&ws, x, embd);
                let y = times_t(&hidden(&wc, x, embd), &wc.d, ff);
                let size = sq(&y);
                let r: Vec<f32> = y.iter().zip(times_t(&hs, &ws.d, ff)).map(|(y, s)| y - s).collect();
                (hs, r, size)
            };
            let (hs, r, _) = gap(fit);
            let wt = o.strength * *k as f64 / total / (fit.len() / embd) as f64;
            add_tn(&mut hh, &hs, &hs, ff, ff, wt);
            add_tn(&mut hr, &hs, &r, ff, embd, wt);
            let (h, r, size) = gap(check);
            checks.push(Check { share: *k as f64 / total, h, r, size: if size > 0.0 { size } else { 1.0 } });
        }
        let trace: f64 = (0..ff).map(|i| hh[i * ff + i] as f64).sum::<f64>() / ff as f64;
        let hov = hidden(&ws, &own.1, embd);
        let own_size = sq(&times_t(&hov, &ws.d, ff));
        let own_size = if own_size > 0.0 { own_size } else { 1.0 };
        let mut best: Option<(f64, Healed)> = None;
        for lam in RIDGES {
            if stop.aborted() {
                return Ok(None);
            }
            let dt = ridge_solve(&hh, &hr, ff, embd, lam * if trace > 0.0 { trace } else { 1.0 });
            let mut dd = vec![0f32; embd * ff];
            for f in 0..ff {
                for e in 0..embd {
                    dd[e * ff + f] = dt[f * embd + e] as f32;
                }
            }
            let (a, b) = low_rank(&dd, embd, ff, rank, seed(s, 4));
            let mut low = vec![0f32; embd * ff];
            for (row, br) in low.chunks_exact_mut(ff).zip(b.chunks_exact(rank)) {
                for (bv, ar) in br.iter().zip(a.chunks_exact(ff)) {
                    row.iter_mut().zip(ar).for_each(|(o, x)| *o += bv * x);
                }
            }
            // On the fresh inputs: the stand-in error before and after, and how much its own work moves.
            let (mut before, mut after) = (0.0, 0.0);
            for c in &checks {
                let left: f64 = c.r.iter().zip(times_t(&c.h, &low, ff)).map(|(r, p)| ((r - p) as f64).powi(2)).sum();
                before += c.share * sq(&c.r) / c.size;
                after += c.share * left / c.size;
            }
            let moved = sq(&times_t(&hov, &low, ff)) / own_size;
            let score = before - after - moved;
            if best.as_ref().is_none_or(|x| score > x.0) {
                let gain = if before > 0.0 { (before - after) / before } else { 0.0 };
                best = Some((score, Healed { s, real: is_real, rows, before, after, own: moved, gain, keep: gain >= o.min_gain && moved < before - after, a, b }));
            }
        }
        if let Some((_, mut h)) = best {
            if !h.keep {
                (h.a, h.b) = (vec![], vec![]);
            }
            healed.push(h);
        }
    }
    Ok(Some(Layer { layer: item.layer, ff, embd, experts: sh.experts, rank, healed }))
}

// ---------------------------------------------------------------- the whole heal, and its adapter

fn part(dir: &Path, layer: usize, ext: &str) -> PathBuf {
    dir.join(format!("layer-{layer}.{ext}"))
}

fn save_part(dir: &Path, l: &Layer) -> Result<(), String> {
    let nums: Vec<f32> = l.healed.iter().flat_map(|h| h.a.iter().chain(&h.b)).copied().collect();
    let tmp = part(dir, l.layer, "f32.part");
    std::fs::write(&tmp, encode_floats(&nums, 0)).and_then(|_| std::fs::rename(&tmp, part(dir, l.layer, "f32"))).map_err(io_err)?;
    let list: Vec<Value> = l.healed.iter().map(|h| json!({ "s": h.s, "real": h.real, "rows": h.rows, "before": h.before, "after": h.after, "own": h.own, "gain": h.gain, "keep": h.keep })).collect();
    crate::lab_jobs::write_json(&part(dir, l.layer, "json"), &json!({ "layer": l.layer, "ff": l.ff, "embd": l.embd, "experts": l.experts, "rank": l.rank, "healed": list })).map_err(io_err)
}

pub fn load_part(dir: &Path, layer: usize) -> Option<Layer> {
    let j = js::read_json(&part(dir, layer, "json"))?;
    let n = |v: &Value, k: &str| v[k].as_u64().map(|x| x as usize);
    let f = |v: &Value, k: &str| js::number(get(v, k));
    let mut out = Layer { layer, ff: n(&j, "ff")?, embd: n(&j, "embd")?, experts: n(&j, "experts")?, rank: n(&j, "rank")?, healed: vec![] };
    let nums = decode_floats(&std::fs::read(part(dir, layer, "f32")).ok()?, 0).ok()?;
    let mut at = 0;
    for h in j["healed"].as_array()? {
        let mut x = Healed { s: n(h, "s")?, real: h["real"] == true, rows: n(h, "rows")?, before: f(h, "before"), after: f(h, "after"), own: f(h, "own"), gain: f(h, "gain"), keep: h["keep"] == true, ..Healed::default() };
        if x.keep {
            let (a, b) = (out.rank * out.ff, out.embd * out.rank);
            x.a = nums.get(at..at + a)?.to_vec();
            x.b = nums.get(at + a..at + a + b)?.to_vec();
            at += a + b;
        }
        out.healed.push(x);
    }
    Some(out)
}

/// Every layer of the plan that isn't saved yet, side by side on `threads`. False when Stop was pressed.
pub fn run(files: &[PathBuf], plan: &[Item], dir: &Path, threads: usize, o: &Opts, stop: &Signal, on_layer: &(dyn Fn(usize, usize) + Sync)) -> Result<bool, String> {
    std::fs::create_dir_all(dir).map_err(io_err)?;
    let todo: Vec<&Item> = plan.iter().filter(|it| load_part(dir, it.layer).is_none()).collect();
    let done = AtomicUsize::new(plan.len() - todo.len());
    on_layer(done.load(Ordering::SeqCst), plan.len());
    let w = Weights::open(files)?;
    let next = AtomicUsize::new(0);
    let bad: Mutex<Option<String>> = Mutex::new(None);
    std::thread::scope(|sc| {
        for _ in 0..threads.clamp(1, todo.len().max(1)) {
            sc.spawn(|| {
                while !stop.aborted() && bad.lock().unwrap().is_none() {
                    let Some(it) = todo.get(next.fetch_add(1, Ordering::SeqCst)) else { return };
                    match heal_layer(&w, it, o, stop).and_then(|l| l.map(|l| save_part(dir, &l)).transpose()) {
                        Ok(None) => return,
                        Ok(Some(())) => on_layer(done.fetch_add(1, Ordering::SeqCst) + 1, plan.len()),
                        Err(e) => *bad.lock().unwrap() = Some(e),
                    }
                }
            });
        }
    });
    match bad.into_inner().unwrap() {
        Some(e) => Err(e),
        None => Ok(done.load(Ordering::SeqCst) == plan.len()),
    }
}

/// What an adapter holds: (layers, experts, rank).
pub type Made = (usize, usize, usize);

/// The saved layers as one adapter: a lora_a and lora_b for each healed layer's ffn_down_exps, zeros for the experts
/// left alone, as F16. alpha = rank, so it works at full strength.
pub fn write_adapter(files: &[PathBuf], dir: &Path, plan: &[Item], out: &Path, name: &str) -> Result<Option<Made>, String> {
    let parts: Vec<Layer> = plan.iter().filter_map(|it| load_part(dir, it.layer)).filter(|l| l.healed.iter().any(|h| h.keep)).collect();
    let Some(rank) = parts.first().map(|p| p.rank) else { return Ok(None) };
    let arch = Weights::open(files)?.arch;
    let mut tensors = vec![];
    for p in &parts {
        for (ab, dims) in [("lora_a", [p.ff, rank, p.experts]), ("lora_b", [rank, p.embd, p.experts])] {
            tensors.push(OutTensor { name: format!("blk.{}.ffn_down_exps.weight.{ab}", p.layer), dims: dims.iter().map(|d| *d as u64).collect(), kind: 1, bytes: (dims.iter().product::<usize>() * 2) as f64 });
        }
    }
    let kvs = [kv_text("general.architecture", &arch), kv_text("general.type", "adapter"), kv_text("general.name", name), kv_text("adapter.type", "lora"), kv_bytes(ALPHA, ty::F32, &(rank as f32).to_le_bytes())];
    let mut data = |i: usize| {
        let (p, is_a) = (&parts[i / 2], i % 2 == 0);
        let each = rank * if is_a { p.ff } else { p.embd };
        let mut all = vec![0f32; each * p.experts];
        for h in p.healed.iter().filter(|h| h.keep) {
            all[h.s * each..(h.s + 1) * each].copy_from_slice(if is_a { &h.a } else { &h.b });
        }
        Ok(encode_floats(&all, 1))
    };
    write_gguf_from(out, 3, 32.0, &kvs, &tensors, &mut data, &mut |_| {}, &Signal::default())?;
    Ok(Some((parts.len(), parts.iter().map(|p| p.healed.iter().filter(|h| h.keep).count()).sum(), rank)))
}

const ALPHA: &str = "adapter.lora.alpha";

/// How strongly the engine applies an adapter, written into the file (alpha = rank x scale). The engine's own flag for
/// it (--lora-scaled) splits its value at ":", which breaks on a Windows path, and older builds want another form.
pub fn set_scale(file: &Path, scale: f64) -> Result<(), String> {
    use std::io::Write;
    let g = read_gguf(file)?;
    let kv = g.kvs.iter().find(|k| k.key == ALPHA && k.kind == ty::F32).ok_or("That file isn't an adapter the Lab made.")?;
    let rank = g.tensors.iter().find(|t| t.name.ends_with(".lora_a")).and_then(|t| t.dims.get(1)).ok_or("That file isn't an adapter the Lab made.")?;
    let alpha = (*rank as f64 * scale) as f32;
    let mut f = std::fs::OpenOptions::new().write(true).open(file).map_err(io_err)?;
    f.seek(SeekFrom::Start(kv.end - 4)).and_then(|_| f.write_all(&alpha.to_le_bytes())).map_err(io_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    const E: usize = 64;
    const F: usize = 32;
    const X: usize = 4;

    fn draw(seed: &mut u64, n: usize, by: f32) -> Vec<f32> {
        (0..n).map(|_| { *seed = (*seed * 1103515245 + 12345) % 2147483648; (*seed as f64 / 2147483648.0 - 0.5) as f32 * by }).collect()
    }

    struct Tiny {
        dir: PathBuf,
        file: PathBuf,
        g: Vec<f32>,
        u: Vec<f32>,
    }

    /// Four experts: 2 is 0 with its output weights changed (it can be healed), 1 and 3 have nothing in common.
    fn tiny(tag: &str) -> Tiny {
        let dir = std::env::temp_dir().join(format!("ls-fit-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sd = &mut 3u64;
        let (mut g, mut u, mut d) = (draw(sd, E * F * X, 0.1), draw(sd, E * F * X, 0.1), draw(sd, E * F * X, 0.1));
        g.copy_within(0..E * F, 2 * E * F);
        u.copy_within(0..E * F, 2 * E * F);
        let (a, b) = (draw(sd, E * 2, 1.0), draw(sd, F * 2, 1.0));
        for e in 0..E {
            for f in 0..F {
                d[2 * E * F + e * F + f] = d[e * F + f] + 0.3 * (a[e * 2] * b[f * 2] + a[e * 2 + 1] * b[f * 2 + 1]);
            }
        }
        let list: Vec<(&str, Vec<usize>, u32, Vec<f32>)> = vec![
            ("ffn_gate_exps", vec![E, F, X], 0, g.clone()),
            ("ffn_up_exps", vec![E, F, X], 0, u.clone()),
            ("ffn_down_exps", vec![F, E, X], 1, d),
            ("ffn_norm", vec![E], 0, vec![1.0; E]),
            ("ffn_gate_inp", vec![E, X], 0, draw(sd, E * X, 1.0)),
        ];
        let ts: Vec<OutTensor> = list.iter().map(|(n, d, k, v)| OutTensor { name: format!("blk.0.{n}.weight"), dims: d.iter().map(|x| *x as u64).collect(), kind: *k, bytes: (v.len() * if *k == 1 { 2 } else { 4 }) as f64 }).collect();
        let file = dir.join("tiny-moe.gguf");
        write_gguf_from(&file, 3, 32.0, &[kv_text("general.architecture", "qwen3moe")], &ts, &mut |i| Ok(encode_floats(&list[i].3, list[i].2)), &mut |_| {}, &Signal::default()).unwrap();
        Tiny { dir, file, g, u }
    }

    fn pairs(log: &str) -> Pairs {
        let mut p = Pairs::default();
        p.read(log);
        p
    }

    fn easy() -> Opts {
        Opts { min_gain: 0.2, ..Opts::default() }
    }

    #[test]
    fn packed_weights_read_as_llama_cpp_reads_them() {
        let mut all: Value = serde_json::from_str(include_str!("../tests/golden/moe-dequant-ref.json")).unwrap();
        // The small types, packed and read back by llama.cpp's own ggml-quants.c (llama-cpp-sys-2 0.1.161).
        let more: Value = serde_json::from_str(include_str!("../tests/golden/moe-dequant-ref2.json")).unwrap();
        all.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        for (name, f) in all.as_object().unwrap() {
            let hex = f["hex"].as_str().unwrap();
            let b: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
            let y = crate::lab_watch::unpack_row(&b, f["type"].as_u64().unwrap() as u32, f["n"].as_u64().unwrap() as usize);
            assert_eq!(y.len() as u64, f["n"].as_u64().unwrap(), "{name}");
            for p in f["pick"].as_array().unwrap() {
                let (i, v) = (p[0].as_u64().unwrap() as usize, p[1].as_f64().unwrap());
                assert!((y[i] as f64 - v).abs() <= 1e-4 * v.abs().max(1e-3), "{name} [{i}]: {} and {v}", y[i]);
            }
        }
    }

    #[test]
    fn the_small_maths() {
        let m: Vec<f32> = (0..6).flat_map(|i| (0..4).map(move |j| (i + 1) as f32 * if j % 2 == 1 { 2.0 } else { -1.0 })).collect();
        let (a, b) = low_rank(&m, 6, 4, 1, 1);
        let err: f32 = (0..24).map(|k| (m[k] - b[k / 4] * a[k % 4]).powi(2)).sum();
        assert!(err < 1e-6, "a rank-1 matrix comes back whole: {err}");
        let x = ridge_solve(&[4.0, 1.0, 1.0, 3.0], &[1.0, 2.0], 2, 1, 0.0);
        assert!((4.0 * x[0] + x[1] - 1.0).abs() < 1e-9 && (x[0] + 3.0 * x[1] - 2.0).abs() < 1e-9);
    }

    #[test]
    fn the_log_says_who_stood_in_and_the_busiest_are_healed() {
        let p = pairs(&format!("{}llama_moe_cache: stand-ins: word 4 layer 0: 1 (3->0)\nllama_moe_cache: stand-ins: word 5 layer 1: 1 (5->-1)\nnoise\nstand-ins: word 9 lay\n", "llama_moe_cache: stand-ins: word 3 layer 0: 2 (2->0 3->1)\n".repeat(10)));
        assert_eq!((p.layers[&0][&(2, 0)], p.layers[&0][&(3, 1)], p.layers[&0][&(3, 0)], p.layers.get(&1), p.lines), (10, 10, 1, None, 12));
        assert_eq!(Pairs::from_json(&p.to_json()), p);
        let plan = heal_plan(&p, &Opts { cover: 0.9, ..Opts::default() });
        assert_eq!(plan, vec![Item { layer: 0, standins: vec![Standin { s: 0, covers: vec![(2, 10)] }, Standin { s: 1, covers: vec![(3, 10)] }] }]);
    }

    #[test]
    fn a_stand_in_that_can_be_healed_is_and_the_adapter_has_llama_cpps_shapes() {
        let t = tiny("heal");
        let plan = heal_plan(&pairs(&"stand-ins: word 1 layer 0: 2 (2->0 3->1)\n".repeat(10)), &Opts::default());
        let (files, parts, stop) = ([t.file.clone()], t.dir.join("parts"), Signal::default());
        let seen = Mutex::new(vec![]);
        assert!(run(&files, &plan, &parts, 2, &easy(), &stop, &|a, b| seen.lock().unwrap().push((a, b))).unwrap());
        assert_eq!(*seen.lock().unwrap(), [(0, 1), (1, 1)]);
        let l = load_part(&parts, 0).unwrap();
        let (a, b) = (&l.healed[0], &l.healed[1]);
        assert!(a.keep && a.after < a.before * 0.8 && !a.real, "{a:?}");
        assert!(!b.keep && b.gain < a.gain / 2.0, "an unrelated expert is left alone: {} {}", b.gain, a.gain);
        // Started again, it skips what it saved.
        seen.lock().unwrap().clear();
        assert!(run(&files, &plan, &parts, 2, &easy(), &stop, &|a, b| seen.lock().unwrap().push((a, b))).unwrap());
        assert_eq!(*seen.lock().unwrap(), [(1, 1)]);

        let out = t.dir.join("tiny.heal.gguf");
        assert_eq!(write_adapter(&files, &parts, &plan, &out, "Heal").unwrap(), Some((1, 1, 8)));
        let alpha = || read_gguf(&out).unwrap().meta["adapter.lora.alpha"].as_f64();
        let g = read_gguf(&out).unwrap();
        assert_eq!((&g.meta["general.type"], &g.meta["general.architecture"], alpha()), (&json!("adapter"), &json!("qwen3moe"), Some(8.0)));
        let dims: Vec<(&str, &[u64])> = g.tensors.iter().map(|t| (t.name.as_str(), t.dims.as_slice())).collect();
        assert_eq!(dims, [("blk.0.ffn_down_exps.weight.lora_a", &[F as u64, 8, X as u64][..]), ("blk.0.ffn_down_exps.weight.lora_b", &[8, E as u64, X as u64][..])]);
        set_scale(&out, 0.5).unwrap();
        assert_eq!(alpha(), Some(4.0));
        assert!(set_scale(&t.file, 0.5).is_err(), "never written into a model");

        // Nothing helped: no adapter.
        let none = heal_plan(&pairs("stand-ins: word 1 layer 0: 1 (3->1)\n"), &Opts::default());
        run(&files, &none, &t.dir.join("none"), 1, &easy(), &stop, &|_, _| {}).unwrap();
        assert_eq!(write_adapter(&files, &t.dir.join("none"), &none, &t.dir.join("none.gguf"), "x").unwrap(), None);
        stop.abort();
        assert!(!run(&files, &plan, &t.dir.join("stopped"), 1, &easy(), &stop, &|_, _| {}).unwrap());
        let _ = std::fs::remove_dir_all(&t.dir);
    }

    #[test]
    fn with_a_capture_it_learns_from_the_rows_where_it_really_stood_in() {
        let t = tiny("capture");
        let (cap, sd) = (t.dir.join("capture"), &mut 77u64);
        let l0 = cap.join("experts").join("layer-0");
        std::fs::create_dir_all(&l0).unwrap();
        let shift = draw(sd, E, 2.0);
        let mut rows = |n: usize| -> Vec<f32> { draw(sd, n * E, 1.0).iter().enumerate().map(|(i, v)| v + shift[i % E]).collect() };
        let ex = |e: usize| Expert { g: t.g[e * E * F..(e + 1) * E * F].to_vec(), u: t.u[e * E * F..(e + 1) * E * F].to_vec(), d: vec![] };
        let put = |e: usize, list: &[(&[f32], usize)]| {
            let x: Vec<f32> = list.iter().flat_map(|r| r.0.iter().copied()).collect();
            let a: Vec<f32> = list.iter().flat_map(|r| hidden(&ex(r.1), r.0, E)).collect();
            std::fs::write(l0.join(format!("expert-{e}.in.f16")), encode_floats(&x, 1)).unwrap();
            std::fs::write(l0.join(format!("expert-{e}.act.f16")), encode_floats(&a, 1)).unwrap();
        };
        let (a, b, c, few) = (rows(60), rows(25), rows(80), rows(10));
        put(2, &[(&a, 0), (&b, 1)]);
        put(0, &[(&c, 0)]);
        std::fs::write(cap.join("experts").join("info.json"), json!({ "n_embd": E, "n_ff": F, "dtype": "f16" }).to_string()).unwrap();
        let w = Weights::open(&[t.file.clone()]).unwrap();
        let item = Item { layer: 0, standins: vec![Standin { s: 0, covers: vec![(2, 10)] }] };
        let o = Opts { capture: Some(cap), ..easy() };
        let go = || heal_layer(&w, &item, &o, &Signal::default()).unwrap().unwrap().healed.remove(0);
        let h = go();
        assert_eq!((h.real, h.rows), (true, 60), "not the 25 rows where another expert stood in");
        assert!(h.keep && h.after < h.before * 0.8, "{} {}", h.before, h.after);
        put(2, &[(&few, 0)]);
        let h = go();
        assert_eq!((h.real, h.rows), (false, 0), "too few real rows: made-up inputs");
        let _ = std::fs::remove_dir_all(&t.dir);
    }
}
