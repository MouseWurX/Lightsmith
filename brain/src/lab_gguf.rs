// The Computer Science Lab's own GGUF reader (lab-gguf.js readGguf, brainFacts, readerFacts, tensorBytes,
// isExpertTensor) and what the Lab makes of it (lab-measure.js inspect, cutSizes, fitWords): every header setting with
// where it sits in the file, every tensor's name, shape, type and place, and the facts the Lab page shows (experts,
// layers, the guesser's layers, weights in billions, the reader's senses).
//
// engine/gguf.rs is gguf.js, the engine's smaller reader that keeps only the keys a start needs; this one keeps them
// all, as the Lab's does. Only the header is read, in pieces, so a 20 GB brain never has to fit in memory. Writing
// (cutting experts, the Lab's jobs) is not ported.
//
// Values come back as Node gives them: numbers, true or false, text, and an array as { array: <count> }. Errors carry
// Node's words, because GET /api/lab shows them for a brain it can't read.

use crate::js;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;

/// GGUF value types (lab-gguf.js T).
pub mod ty {
    pub const U8: u32 = 0;
    pub const I8: u32 = 1;
    pub const U16: u32 = 2;
    pub const I16: u32 = 3;
    pub const U32: u32 = 4;
    pub const I32: u32 = 5;
    pub const F32: u32 = 6;
    pub const BOOL: u32 = 7;
    pub const STRING: u32 = 8;
    pub const ARRAY: u32 = 9;
    pub const U64: u32 = 10;
    pub const I64: u32 = 11;
    pub const F64: u32 = 12;
}

fn fixed(t: u32) -> Option<u64> {
    Some(match t {
        0 | 1 | 7 => 1,
        2 | 3 => 2,
        4..=6 => 4,
        10..=12 => 8,
        _ => return None,
    })
}

/// ggml tensor types: (values per block, bytes per block). Unknown types can still be copied, never cut.
fn block(t: u32) -> Option<(f64, f64)> {
    Some(match t {
        0 => (1.0, 4.0),
        1 => (1.0, 2.0),
        2 => (32.0, 18.0),
        3 => (32.0, 20.0),
        6 => (32.0, 22.0),
        7 => (32.0, 24.0),
        8 => (32.0, 34.0),
        9 => (32.0, 36.0),
        10 => (256.0, 84.0),
        11 => (256.0, 110.0),
        12 => (256.0, 144.0),
        13 => (256.0, 176.0),
        14 => (256.0, 210.0),
        15 => (256.0, 292.0),
        16 => (256.0, 66.0),
        17 => (256.0, 74.0),
        18 => (256.0, 98.0),
        19 => (256.0, 50.0),
        20 => (32.0, 18.0),
        21 => (256.0, 110.0),
        22 => (256.0, 82.0),
        23 => (256.0, 136.0),
        24 => (1.0, 1.0),
        25 => (1.0, 2.0),
        26 => (1.0, 4.0),
        27 | 28 => (1.0, 8.0),
        29 => (256.0, 56.0),
        30 => (1.0, 2.0),
        34 => (256.0, 54.0),
        35 => (256.0, 66.0),
        39 => (32.0, 17.0),
        _ => return None,
    })
}

/// general.file_type's name (FILE_TYPES).
fn file_type_name(key: &str) -> Option<&'static str> {
    Some(match key {
        "0" => "F32",
        "1" => "F16",
        "2" => "Q4_0",
        "3" => "Q4_1",
        "7" => "Q8_0",
        "8" => "Q5_0",
        "9" => "Q5_1",
        "10" => "Q2_K",
        "11" => "Q3_K_S",
        "12" => "Q3_K_M",
        "13" => "Q3_K_L",
        "14" => "Q4_K_S",
        "15" => "Q4_K_M",
        "16" => "Q5_K_S",
        "17" => "Q5_K_M",
        "18" => "Q6_K",
        "32" => "BF16",
        _ => return None,
    })
}

/// One header setting: its value, and where its bytes start and end in the file.
#[derive(Debug, Clone, PartialEq)]
pub struct Kv {
    pub key: String,
    pub kind: u32,
    pub value: Value,
    pub start: u64,
    pub end: u64,
}

/// One tensor: name, shape, ggml type, place in the data, the room up to the next one, and its bytes (worked out
/// from its type and shape, else the room).
#[derive(Debug, Clone, PartialEq)]
pub struct Tensor {
    pub name: String,
    pub dims: Vec<u64>,
    pub kind: u32,
    pub offset: u64,
    pub room: f64,
    pub bytes: f64,
}

/// What readGguf returns.
#[derive(Debug, Clone, PartialEq)]
pub struct Gguf {
    pub version: u32,
    pub kvs: Vec<Kv>,
    /// Every setting by key (a repeated key: the last value, in the first one's place).
    pub meta: Map<String, Value>,
    pub tensors: Vec<Tensor>,
    pub data_start: f64,
    pub alignment: f64,
    pub size: u64,
    pub header_end: u64,
}

const TOO_SOON: &str = "This file ends too soon to be a GGUF brain.";

struct Reader {
    f: File,
    size: u64,
    pos: u64,
    buf: Vec<u8>,
    start: u64,
}

impl Reader {
    /// The next n bytes (Node reads a megabyte at a time; it fails only when the file has fewer than n left).
    fn need(&mut self, n: u64) -> Result<(), String> {
        if self.pos >= self.start && self.pos.saturating_add(n) <= self.start + self.buf.len() as u64 {
            return Ok(());
        }
        if n > 0 && self.pos.saturating_add(n) > self.size {
            return Err(TOO_SOON.into());
        }
        let want = n.max(1 << 20).min(self.size.saturating_sub(self.pos)).max(n);
        self.f.seek(SeekFrom::Start(self.pos)).map_err(|e| e.to_string())?;
        let mut b = vec![0u8; want as usize];
        let mut got = 0usize;
        while got < b.len() {
            match self.f.read(&mut b[got..]) {
                Ok(0) => break,
                Ok(k) => got += k,
                Err(e) => return Err(node_error(&e, "read", None)),
            }
        }
        if (got as u64) < n {
            return Err(TOO_SOON.into());
        }
        b.truncate(got);
        self.buf = b;
        self.start = self.pos;
        Ok(())
    }
    fn take(&mut self, n: u64) -> Result<&[u8], String> {
        self.need(n)?;
        let at = (self.pos - self.start) as usize;
        self.pos += n;
        Ok(&self.buf[at..at + n as usize])
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn str(&mut self) -> Result<String, String> {
        let n = self.u64()?;
        if n > 1 << 24 {
            return Err("A name in this file is too long; it may not be a GGUF brain.".into());
        }
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
    fn scalar(&mut self, t: u32) -> Result<Value, String> {
        let s = fixed(t).ok_or_else(|| format!("Unknown GGUF value type {t}."))?;
        let b = self.take(s)?;
        let f = match t {
            0 => b[0] as f64,
            1 => b[0] as i8 as f64,
            2 => u16::from_le_bytes([b[0], b[1]]) as f64,
            3 => i16::from_le_bytes([b[0], b[1]]) as f64,
            4 => u32::from_le_bytes(b[..4].try_into().unwrap()) as f64,
            5 => i32::from_le_bytes(b[..4].try_into().unwrap()) as f64,
            6 => f32::from_le_bytes(b[..4].try_into().unwrap()) as f64,
            7 => return Ok(Value::Bool(b[0] != 0)),
            10 => u64::from_le_bytes(b[..8].try_into().unwrap()) as f64,
            11 => i64::from_le_bytes(b[..8].try_into().unwrap()) as f64,
            _ => f64::from_le_bytes(b[..8].try_into().unwrap()),
        };
        // A NaN or infinite F32/F64 stays a number in Node; JSON writes it as null, as js::num does.
        Ok(js::num(f))
    }
    fn val(&mut self, t: u32) -> Result<Value, String> {
        if t == ty::STRING {
            return Ok(Value::String(self.str()?));
        }
        if t == ty::ARRAY {
            let it = self.u32()?;
            let n = self.u64()?;
            if let Some(s) = fixed(it) {
                self.pos = self.pos.saturating_add(s.saturating_mul(n));
                return Ok(json!({ "array": js::num(n as f64) }));
            }
            let mut i = 0u64;
            while i < n {
                self.val(it)?;
                i += 1;
            }
            return Ok(json!({ "array": js::num(n as f64) }));
        }
        self.scalar(t)
    }
}

/// tensorBytes: the bytes a tensor's type and shape take, or None for a type the Lab doesn't know or a first
/// dimension that isn't whole blocks.
pub fn tensor_bytes(kind: u32, dims: &[u64]) -> Option<f64> {
    let (per, bytes) = block(kind)?;
    // No sizes at all: `undefined % per` is NaN, which doesn't count as a remainder, so Node's answer is NaN.
    let first = dims.first().map_or(f64::NAN, |d| *d as f64);
    if first % per != 0.0 && !first.is_nan() {
        return None;
    }
    Some(dims.iter().skip(1).fold((first / per) * bytes, |a, n| a * *n as f64))
}

/// An error as Node's fs words it ("ENOENT: no such file or directory, open '<file>'"), for the common kinds.
pub(crate) fn node_error(e: &std::io::Error, syscall: &str, file: Option<&Path>) -> String {
    use std::io::ErrorKind as K;
    let (code, words) = match e.kind() {
        K::NotFound => ("ENOENT", "no such file or directory"),
        K::PermissionDenied => ("EACCES", "permission denied"),
        K::IsADirectory => ("EISDIR", "illegal operation on a directory"),
        _ => return e.to_string(),
    };
    match file {
        Some(f) => format!("{code}: {words}, {syscall} '{}'", js::ps(f)),
        None => format!("{code}: {words}, {syscall}"),
    }
}

/// readGguf: the whole header of a GGUF file.
pub fn read_gguf(file: &Path) -> Result<Gguf, String> {
    let f = File::open(file).map_err(|e| node_error(&e, "open", Some(file)))?;
    let size = f.metadata().map_err(|e| node_error(&e, "fstat", Some(file)))?.len();
    let mut r = Reader { f, size, pos: 0, buf: vec![], start: 0 };
    r.need(4)?;
    if &r.buf[..4] != b"GGUF" {
        return Err(format!("{} isn't a GGUF brain file.", js::ps(file)));
    }
    r.pos = 4;
    let version = r.u32()?;
    if version < 2 {
        return Err("This GGUF file is too old (version 1). Get a newer copy of the brain.".into());
    }
    let n_t = r.u64()?;
    let n_kv = r.u64()?;
    let mut kvs = vec![];
    let mut meta = Map::new();
    let mut i = 0u64;
    while i < n_kv {
        let start = r.pos;
        let key = r.str()?;
        let kind = r.u32()?;
        let value = r.val(kind)?;
        kvs.push(Kv { key: key.clone(), kind, value: value.clone(), start, end: r.pos });
        meta.insert(key, value);
        i += 1;
    }
    let mut tensors = vec![];
    let mut i = 0u64;
    while i < n_t {
        let name = r.str()?;
        let nd = r.u32()?;
        let mut dims = Vec::with_capacity(nd.min(16) as usize);
        for _ in 0..nd {
            dims.push(r.u64()?);
        }
        let kind = r.u32()?;
        let offset = r.u64()?;
        tensors.push(Tensor { name, dims, kind, offset, room: 0.0, bytes: 0.0 });
        i += 1;
    }
    let a = js::number(meta.get("general.alignment"));
    let alignment = if a.is_nan() || a == 0.0 { 32.0 } else { a };
    let data_start = (r.pos as f64 / alignment).ceil() * alignment;
    // Sorted by place in the data (a stable sort, as Array.prototype.sort is): each tensor's room runs to the next.
    let mut order: Vec<usize> = (0..tensors.len()).collect();
    order.sort_by_key(|&i| tensors[i].offset);
    for (k, &i) in order.iter().enumerate() {
        let next = match order.get(k + 1) {
            Some(&j) => tensors[j].offset as f64,
            None => size as f64 - data_start,
        };
        let t = &mut tensors[i];
        t.room = next - t.offset as f64;
        t.bytes = tensor_bytes(t.kind, &t.dims).unwrap_or(t.room);
    }
    Ok(Gguf { version, kvs, meta, tensors, data_start, alignment, size, header_end: r.pos })
}

impl Gguf {
    /// The reader's answer as Node's JSON gives it (for tests and parity).
    pub fn to_json(&self) -> Value {
        json!({
            "version": self.version,
            "kvs": self.kvs.iter().map(|k| json!({ "key": k.key, "type": k.kind, "value": k.value, "start": k.start, "end": k.end })).collect::<Vec<_>>(),
            "meta": self.meta,
            "tensors": self.tensors.iter().map(|t| json!({
                "name": t.name, "dims": t.dims.iter().map(|d| js::num(*d as f64)).collect::<Vec<_>>(), "type": t.kind,
                "offset": js::num(t.offset as f64), "room": js::num(t.room), "bytes": js::num(t.bytes),
            })).collect::<Vec<_>>(),
            "dataStart": js::num(self.data_start), "alignment": js::num(self.alignment), "size": js::num(self.size as f64),
            "headerEnd": js::num(self.header_end as f64),
        })
    }
}

/// isExpertTensor: /^blk\.\d+\.(ffn_(gate|up|down|gate_up)_exps\.(weight|bias|scale)|ffn_gate_inp\.(weight|bias)|exp_probs_b\.bias)$/
/// Lightsmith adds Ergo's per-expert norm scale, `ffn_post_exp_norm.weight` ([width, experts], llama.cpp's ergo arch),
/// so a cut slices it with the experts instead of leaving it whole.
pub fn is_expert_tensor(name: &str) -> bool {
    let Some(rest) = name.strip_prefix("blk.") else { return false };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return false;
    }
    let Some(tail) = rest[digits..].strip_prefix('.') else { return false };
    if tail == "exp_probs_b.bias" || tail == "ffn_gate_inp.weight" || tail == "ffn_gate_inp.bias" || tail == "ffn_post_exp_norm.weight" {
        return true;
    }
    for part in ["gate", "up", "down", "gate_up"] {
        for end in ["weight", "bias", "scale"] {
            if tail == format!("ffn_{part}_exps.{end}") {
                return true;
            }
        }
    }
    false
}

/// `meta[k] || ''` and its text in a template string.
fn meta_or_empty(meta: &Map<String, Value>, k: &str) -> Value {
    meta.get(k).filter(|v| js::truthy(Some(v))).cloned().unwrap_or(json!(""))
}

/// `Number(x) || 0`.
fn num0(v: Option<&Value>) -> f64 {
    let n = js::number(v);
    if n.is_nan() {
        0.0
    } else {
        n
    }
}

/// Math.round(x * 10) / 10.
pub fn round1(x: f64) -> f64 {
    js::round(x * 10.0) / 10.0
}

const GB: f64 = 1024.0 * 1024.0 * 1024.0;

/// brainFacts: what a brain file is, in the words the Lab shows. Keys in Node's order.
pub fn brain_facts(g: &Gguf) -> Map<String, Value> {
    let m = &g.meta;
    let arch = meta_or_empty(m, "general.architecture");
    let a = js::string(Some(&arch));
    let k = |s: &str| m.get(&format!("{a}.{s}"));
    let experts = num0(k("expert_count"));
    let used = num0(k("expert_used_count"));
    let groups = num0(k("expert_group_count"));
    let layers = num0(k("block_count"));
    // Brains with their own guesser count its layer in block_count; the engine doesn't.
    let mtp = layers.min(num0(k("nextn_predict_layers")));
    let ft = m.get("general.file_type");
    let mut expert_layers: Vec<f64> = vec![];
    for t in &g.tensors {
        if !is_expert_tensor(&t.name) {
            continue;
        }
        let n = js::str_number(t.name.split('.').nth(1).unwrap_or(""));
        if n.is_finite() && n == n.trunc() && !expert_layers.contains(&n) {
            expert_layers.push(n);
        }
    }
    expert_layers.sort_by(|x, y| x.partial_cmp(y).unwrap());
    let (mut all, mut exp, mut b_all, mut b_exp, mut b_embd) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    let tied = !g.tensors.iter().any(|t| t.name == "output.weight");
    for t in &g.tensors {
        let n = t.dims.iter().fold(1.0, |a, d| a * *d as f64);
        all += n;
        let is_exp = is_expert_tensor(&t.name);
        if is_exp {
            exp += n;
        }
        let b = if t.bytes.is_nan() { 0.0 } else { t.bytes };
        b_all += b;
        if is_exp {
            b_exp += b;
        }
        if t.name == "token_embd.weight" && !tied {
            b_embd = b;
        }
    }
    let params_b = js::round((all / 1e9) * 10.0) / 10.0;
    let active_b = if experts != 0.0 && used != 0.0 { js::round(((all - exp + (exp * used) / experts) / 1e9) * 10.0) / 10.0 } else { params_b };
    let file_type = match ft {
        None | Some(Value::Null) => String::new(),
        Some(v) => file_type_name(&js::string(Some(v))).map(str::to_string).unwrap_or_else(|| format!("type {}", js::string(Some(v)))),
    };
    let full_size = matches!(ft, Some(Value::Number(n)) if n.as_f64().is_some_and(|f| f == 0.0 || f == 1.0 || f == 32.0));
    let denom = b_all - b_exp - b_embd + if experts != 0.0 { (b_exp * used) / experts } else { 0.0 };
    let share = if experts != 0.0 && used != 0.0 && denom > 0.0 { js::round(((b_exp * used) / experts / denom) * 100.0) / 100.0 } else { 0.0 };
    let mut o = Map::new();
    o.insert("arch".into(), arch);
    o.insert("name".into(), meta_or_empty(m, "general.name"));
    o.insert("experts".into(), js::num(experts));
    o.insert("used".into(), js::num(used));
    o.insert("groups".into(), js::num(groups));
    o.insert("layers".into(), js::num(layers));
    o.insert("mtp".into(), js::num(mtp));
    o.insert("engineLayers".into(), js::num(layers - mtp));
    o.insert("expertLayers".into(), Value::Array(expert_layers.into_iter().map(js::num).collect()));
    o.insert("fileType".into(), json!(file_type));
    o.insert("fullSize".into(), json!(full_size));
    o.insert("size".into(), js::num(g.size as f64));
    o.insert("params".into(), js::num(all));
    o.insert("paramsB".into(), js::num(params_b));
    o.insert("activeB".into(), js::num(active_b));
    o.insert("expertShare".into(), js::num(share));
    o
}

/// readerFacts: which senses a picture and sound reader (mmproj) file holds.
pub fn reader_facts(g: &Gguf) -> Value {
    let has = |key: &str, pre: &str| match g.meta.get(key) {
        Some(Value::Bool(true)) => true,
        None => g.tensors.iter().any(|t| t.name.starts_with(pre)),
        _ => false,
    };
    json!({ "sight": has("clip.has_vision_encoder", "v."), "hearing": has("clip.has_audio_encoder", "a."), "size": js::num(g.size as f64) })
}

/// The facts read last for "<brain file>|<reader file>", with the brain file's time then.
type FactsCache = HashMap<String, (Option<std::time::SystemTime>, Map<String, Value>)>;
static FACTS: Mutex<Option<FactsCache>> = Mutex::new(None);

/// lab-measure.js inspect: a brain's facts with its reader's senses and the sizes in GB, cached by brain file and its
/// time (as Node's factsCache: a reader changed under the same brain file keeps the old answer). Ok(None) when the
/// brain file isn't there; Err with Node's words when it can't be read.
pub fn inspect(gguf: &str, mmproj: Option<&str>) -> Result<Option<Map<String, Value>>, String> {
    let key = format!("{gguf}|{}", mmproj.unwrap_or(""));
    let Ok(meta) = std::fs::metadata(gguf) else { return Ok(None) };
    let st = meta.modified().ok();
    if let Some((s, v)) = FACTS.lock().unwrap().get_or_insert_with(HashMap::new).get(&key) {
        if *s == st {
            return Ok(Some(v.clone()));
        }
    }
    let g = read_gguf(Path::new(gguf))?;
    let mut v = brain_facts(&g);
    let reader = mmproj.filter(|p| !p.is_empty()).and_then(|p| read_gguf(Path::new(p)).ok()).map(|r| reader_facts(&r));
    v.insert("sight".into(), json!(reader.as_ref().is_some_and(|r| r["sight"] == true)));
    v.insert("hearing".into(), json!(reader.as_ref().is_some_and(|r| r["hearing"] == true)));
    v.insert("readerGB".into(), js::num(reader.as_ref().map(|r| round1(js::number(r.get("size")) / GB)).unwrap_or(0.0)));
    v.insert("sizeGB".into(), js::num(round1(g.size as f64 / GB)));
    FACTS.lock().unwrap().get_or_insert_with(HashMap::new).insert(key, (st, v.clone()));
    Ok(Some(v))
}

/// cutSizes: the expert counts the cut offers, from a little under the brain's own down to its picks per word, each
/// with the file size it gives (the experts taken as 0.9 of the file, as Node calls it).
pub fn cut_sizes(facts: &Map<String, Value>) -> Vec<Value> {
    let share = 0.9;
    let experts = js::number(facts.get("experts"));
    if experts == 0.0 || experts.is_nan() {
        return vec![];
    }
    let used = js::number(facts.get("used"));
    let size = js::number(facts.get("size"));
    let mut steps: Vec<f64> = vec![];
    let all: Vec<f64> = [0.75, 0.6, 0.5, 0.4, 0.3, 0.25].iter().map(|x| used.max(js::round((experts * x) / 8.0) * 8.0)).collect();
    for (i, n) in all.iter().enumerate() {
        if *n < experts && all.iter().position(|y| y == n) == Some(i) {
            steps.push(*n);
        }
    }
    steps.into_iter().map(|n| json!({ "keep": js::num(n), "gb": js::num(round1((size * (1.0 - share) + size * share * (n / experts)) / GB)) })).collect()
}

/// fitWords: what fits where, in words.
pub fn fit_words(gb: f64, card_gb: f64) -> String {
    let here = if card_gb != 0.0 {
        if gb + 1.0 <= card_gb {
            "Fits this replicant matrix's card."
        } else if gb + 1.0 <= card_gb * 1.6 {
            "Runs on this replicant matrix, partly on the processor."
        } else {
            "Too big for this replicant matrix's card."
        }
    } else {
        ""
    };
    let hand = if gb + 1.5 <= 16.0 {
        if gb + 3.0 <= 16.0 {
            "Fits a 16 GB handheld."
        } else {
            "Fits a 16 GB handheld, but only just."
        }
    } else {
        "Too big for a 16 GB handheld."
    };
    let phone = if gb <= 5.0 { "Small enough for phones." } else { "Too big for phones." };
    [here, hand, phone].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------- fixtures for tests

/// A value to write into a test GGUF file, with its type.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub enum W {
    U8(u8),
    I8(i8),
    U16(u16),
    I16(i16),
    U32(u32),
    I32(i32),
    F32(f32),
    Bool(bool),
    Str(String),
    U64(u64),
    I64(i64),
    F64(f64),
    /// An array: the item type and the items (each written without its own type).
    Arr(u32, Vec<W>),
}

impl W {
    fn kind(&self) -> u32 {
        match self {
            W::U8(_) => ty::U8,
            W::I8(_) => ty::I8,
            W::U16(_) => ty::U16,
            W::I16(_) => ty::I16,
            W::U32(_) => ty::U32,
            W::I32(_) => ty::I32,
            W::F32(_) => ty::F32,
            W::Bool(_) => ty::BOOL,
            W::Str(_) => ty::STRING,
            W::U64(_) => ty::U64,
            W::I64(_) => ty::I64,
            W::F64(_) => ty::F64,
            W::Arr(..) => ty::ARRAY,
        }
    }
    fn put(&self, b: &mut Vec<u8>) {
        match self {
            W::U8(x) => b.push(*x),
            W::I8(x) => b.extend(x.to_le_bytes()),
            W::U16(x) => b.extend(x.to_le_bytes()),
            W::I16(x) => b.extend(x.to_le_bytes()),
            W::U32(x) => b.extend(x.to_le_bytes()),
            W::I32(x) => b.extend(x.to_le_bytes()),
            W::F32(x) => b.extend(x.to_le_bytes()),
            W::Bool(x) => b.push(u8::from(*x)),
            W::Str(s) => {
                b.extend((s.len() as u64).to_le_bytes());
                b.extend(s.as_bytes());
            }
            W::U64(x) => b.extend(x.to_le_bytes()),
            W::I64(x) => b.extend(x.to_le_bytes()),
            W::F64(x) => b.extend(x.to_le_bytes()),
            W::Arr(it, items) => {
                b.extend(it.to_le_bytes());
                b.extend((items.len() as u64).to_le_bytes());
                for x in items {
                    x.put(b);
                }
            }
        }
    }
}

/// A tensor to write into a test GGUF file: name, shape, ggml type and offset in the data.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct TensorSpec {
    pub name: String,
    pub dims: Vec<u64>,
    pub kind: u32,
    pub offset: u64,
}

/// The bytes of a GGUF header with these settings and tensors (version 3, no weights).
#[doc(hidden)]
pub fn header_bytes(kv: &[(String, W)], tensors: &[TensorSpec]) -> Vec<u8> {
    let mut b = b"GGUF".to_vec();
    b.extend(3u32.to_le_bytes());
    b.extend((tensors.len() as u64).to_le_bytes());
    b.extend((kv.len() as u64).to_le_bytes());
    for (k, v) in kv {
        W::Str(k.clone()).put(&mut b);
        b.extend(v.kind().to_le_bytes());
        v.put(&mut b);
    }
    for t in tensors {
        W::Str(t.name.clone()).put(&mut b);
        b.extend((t.dims.len() as u32).to_le_bytes());
        for d in &t.dims {
            b.extend(d.to_le_bytes());
        }
        b.extend(t.kind.to_le_bytes());
        b.extend(t.offset.to_le_bytes());
    }
    b
}

/// Writes a test GGUF file and stretches it to `size` bytes without writing them (engine::gguf::stretch).
#[doc(hidden)]
pub fn write_fixture(path: &Path, kv: &[(String, W)], tensors: &[TensorSpec], size: u64) -> std::io::Result<()> {
    use std::io::Write;
    let b = header_bytes(kv, tensors);
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut f = File::create(path)?;
    f.write_all(&b)?;
    crate::engine::gguf::stretch(&f, size.max(b.len() as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(name: &str, dims: &[u64], kind: u32, offset: u64) -> TensorSpec {
        TensorSpec { name: name.into(), dims: dims.to_vec(), kind, offset }
    }
    fn k(s: &str, w: W) -> (String, W) {
        (s.to_string(), w)
    }
    fn dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ls-lab-gguf-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn expert_tensor_names_follow_the_pattern() {
        for yes in ["blk.0.ffn_gate_exps.weight", "blk.12.ffn_gate_up_exps.scale", "blk.3.ffn_gate_inp.bias", "blk.9.exp_probs_b.bias", "blk.1.ffn_down_exps.bias", "blk.5.ffn_post_exp_norm.weight"] {
            assert!(is_expert_tensor(yes), "{yes}");
        }
        for no in ["blk.x.ffn_gate_exps.weight", "blk..ffn_up_exps.weight", "blk.1.ffn_up_exps.weight.counts", "blk.1.ffn_up.weight", "x.blk.1.ffn_up_exps.weight", "blk.1.exp_probs_b.weight", "blk.١.ffn_up_exps.weight"] {
            assert!(!is_expert_tensor(no), "{no}");
        }
    }

    #[test]
    fn tensor_bytes_follow_the_block_table() {
        assert_eq!(tensor_bytes(0, &[4, 3]), Some(48.0));
        assert_eq!(tensor_bytes(12, &[512, 2, 2]), Some(2.0 * 144.0 * 4.0));
        assert_eq!(tensor_bytes(12, &[100]), None);
        assert_eq!(tensor_bytes(31, &[32]), None);
        assert!(tensor_bytes(0, &[]).unwrap().is_nan());
    }

    #[test]
    fn reads_every_setting_and_tensor() {
        let d = dir("all");
        let f = d.join("moe.gguf");
        let kv = vec![
            k("general.architecture", W::Str("qwen3moe".into())),
            k("general.name", W::Str("Test MoE".into())),
            k("general.file_type", W::U32(15)),
            k("general.alignment", W::U32(64)),
            k("qwen3moe.block_count", W::U32(3)),
            k("qwen3moe.expert_count", W::U32(8)),
            k("qwen3moe.expert_used_count", W::U32(2)),
            k("qwen3moe.nextn_predict_layers", W::U8(1)),
            k("x.i8", W::I8(-3)),
            k("x.f32", W::F32(0.5)),
            k("x.bool", W::Bool(true)),
            k("x.i64", W::I64(-9)),
            k("x.f64", W::F64(2.25)),
            k("x.arr", W::Arr(ty::I32, vec![W::I32(1), W::I32(2)])),
            k("x.strs", W::Arr(ty::STRING, vec![W::Str("a".into()), W::Str("bc".into())])),
            k("x.nested", W::Arr(ty::ARRAY, vec![W::Arr(ty::U8, vec![W::U8(1)])])),
        ];
        let tensors = vec![
            t("token_embd.weight", &[256, 10], 12, 0),
            t("blk.0.ffn_gate_exps.weight", &[256, 4, 8], 12, 4096),
            t("blk.2.ffn_up_exps.weight", &[256, 4, 8], 12, 2048),
            t("output.weight", &[256, 10], 12, 1 << 20),
            t("odd", &[100], 99, 2 << 20),
        ];
        write_fixture(&f, &kv, &tensors, 10 << 20).unwrap();
        let g = read_gguf(&f).unwrap();
        assert_eq!(g.version, 3);
        assert_eq!(g.kvs.len(), kv.len());
        assert_eq!(g.meta["x.i8"], json!(-3));
        assert_eq!(g.meta["x.f32"], json!(0.5));
        assert_eq!(g.meta["x.bool"], json!(true));
        assert_eq!(g.meta["x.arr"], json!({ "array": 2 }));
        assert_eq!(g.meta["x.strs"], json!({ "array": 2 }));
        assert_eq!(g.meta["x.nested"], json!({ "array": 1 }));
        assert_eq!(g.alignment, 64.0);
        assert_eq!(g.data_start % 64.0, 0.0);
        assert_eq!(g.kvs[0].start, 24);
        assert_eq!(g.kvs[1].start, g.kvs[0].end);
        // Sorted by offset: token_embd (0) runs to blk.2 (2048), blk.2 to blk.0 (4096).
        assert_eq!(g.tensors[0].room, 2048.0);
        assert_eq!(g.tensors[0].bytes, 1440.0);
        assert_eq!(g.tensors[2].room, 2048.0);
        assert_eq!(g.tensors[4].bytes, (10u64 << 20) as f64 - g.data_start - (2u64 << 20) as f64);
        let facts = brain_facts(&g);
        assert_eq!(facts["expertLayers"], json!([0, 2]));
        assert_eq!(facts["fileType"], "Q4_K_M");
        assert_eq!(facts["fullSize"], false);
        assert_eq!((facts["mtp"].clone(), facts["engineLayers"].clone()), (json!(1), json!(2)));
        assert_eq!(facts["params"], json!(256 * 10 * 2 + 256 * 4 * 8 * 2 + 100));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn node_words_for_files_that_are_not_brains() {
        let d = dir("bad");
        std::fs::write(d.join("empty.gguf"), b"").unwrap();
        assert_eq!(read_gguf(&d.join("empty.gguf")).unwrap_err(), TOO_SOON);
        std::fs::write(d.join("text.gguf"), b"hello there").unwrap();
        assert_eq!(read_gguf(&d.join("text.gguf")).unwrap_err(), format!("{} isn't a GGUF brain file.", js::ps(&d.join("text.gguf"))));
        let mut v1 = b"GGUF".to_vec();
        v1.extend(1u32.to_le_bytes());
        std::fs::write(d.join("v1.gguf"), &v1).unwrap();
        assert!(read_gguf(&d.join("v1.gguf")).unwrap_err().contains("version 1"));
        let mut cut = header_bytes(&[k("general.name", W::Str("x".into()))], &[]);
        cut.truncate(cut.len() - 1);
        std::fs::write(d.join("cut.gguf"), &cut).unwrap();
        assert_eq!(read_gguf(&d.join("cut.gguf")).unwrap_err(), TOO_SOON);
        let mut odd = b"GGUF".to_vec();
        odd.extend(3u32.to_le_bytes());
        odd.extend(0u64.to_le_bytes());
        odd.extend(1u64.to_le_bytes());
        W::Str("k".into()).put(&mut odd);
        odd.extend(13u32.to_le_bytes());
        odd.extend([0u8; 8]);
        std::fs::write(d.join("odd.gguf"), &odd).unwrap();
        assert_eq!(read_gguf(&d.join("odd.gguf")).unwrap_err(), "Unknown GGUF value type 13.");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn cut_sizes_and_fit_words_follow_node() {
        let mut f = Map::new();
        f.insert("experts".into(), json!(128));
        f.insert("used".into(), json!(8));
        f.insert("size".into(), json!(18556686752u64));
        let c = cut_sizes(&f);
        assert_eq!(c.iter().map(|x| x["keep"].as_u64().unwrap()).collect::<Vec<_>>(), vec![96, 80, 64, 48, 40, 32]);
        f.insert("experts".into(), json!(8));
        f.insert("used".into(), json!(2));
        // 8 * 0.75 / 8 rounds to 1 block of 8 (not under 8); the rest round to 8 or 0, so only the picks per word stay.
        assert_eq!(cut_sizes(&f).iter().map(|x| x["keep"].as_u64().unwrap()).collect::<Vec<_>>(), vec![2]);
        assert_eq!(fit_words(4.0, 0.0), "Fits a 16 GB handheld. Small enough for phones.");
        assert_eq!(fit_words(14.0, 12.0), "Runs on this replicant matrix, partly on the processor. Fits a 16 GB handheld, but only just. Too big for phones.");
    }
}
