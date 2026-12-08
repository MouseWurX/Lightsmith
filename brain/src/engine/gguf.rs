// The header of a GGUF brain file (src/gguf.js ggufInfo): the key/value list before the weights, never the weights.
// Only the keys the engine needs are kept: the architecture and names, the chat templates, the context the brain was
// made for, the chat memory's shape, its own guesser (MTP, counted only when its tensors are really there) and its
// experts per layer.

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;

/// What gguf.js returns. `None` from [`info`] when the file can't be read as GGUF.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Info {
    pub arch: String,
    pub name: String,
    pub template: String,
    pub tool_template: String,
    /// The longest context the brain was made for (`<arch>.context_length`), or None.
    pub ctx_train: Option<u64>,
    pub shape: Option<Shape>,
    pub origin: String,
    /// Its own guesser's layers (0 when the header says so but the tensors aren't there).
    pub mtp: u64,
    pub mtp_in_header: u64,
    pub experts: u64,
    /// Qwen 4's MTP head fingerprint (Lamplight's mtp-head-id): 16 hex of sha256 over the names and bytes of the head
    /// layer's nextn.enorm, nextn.hnorm, attn_q_norm and attn_k_norm. Empty when not read (not Qwen 4, no head).
    pub mtp_head: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shape {
    pub layers: u64,
    pub mem_layers: u64,
    pub per_token: u64,
}

const WANT: &[&str] = &[
    "general.architecture",
    "general.name",
    "general.basename",
    "general.size_label",
    "tokenizer.chat_template",
    "tokenizer.chat_template.tool_use",
    "general.base_model.0.repo_url",
    "general.source.url",
    "general.source.huggingface.repository",
    "general.alignment",
];
const SHAPE: &[&str] = &[
    ".context_length",
    ".block_count",
    ".attention.head_count_kv",
    ".attention.key_length",
    ".attention.value_length",
    ".full_attention_interval",
    ".rope.scaling.type",
    ".nextn_predict_layers",
    ".expert_count",
];
const MAX_HEADER: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone)]
enum V {
    Num(f64),
    Str(String),
    List(Vec<f64>),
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

struct Reader {
    f: File,
    pos: u64,
}

impl Reader {
    fn bytes(&mut self, n: u64) -> Result<Vec<u8>, String> {
        if self.pos + n > MAX_HEADER {
            return Err("GGUF header too large".into());
        }
        self.f.seek(SeekFrom::Start(self.pos)).map_err(|e| e.to_string())?;
        let mut b = vec![0u8; n as usize];
        self.f.read_exact(&mut b).map_err(|_| "GGUF file ends early".to_string())?;
        self.pos += n;
        Ok(b)
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, String> {
        Ok(u64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }
    fn str(&mut self) -> Result<String, String> {
        let n = self.u64()?;
        Ok(String::from_utf8_lossy(&self.bytes(n)?).into_owned())
    }
    fn num(&mut self, t: u32) -> Result<f64, String> {
        let b = self.bytes(fixed(t).ok_or("unknown GGUF value type")?)?;
        Ok(match t {
            0 => b[0] as f64,
            1 => b[0] as i8 as f64,
            2 => u16::from_le_bytes([b[0], b[1]]) as f64,
            3 => i16::from_le_bytes([b[0], b[1]]) as f64,
            4 => u32::from_le_bytes(b[..4].try_into().unwrap()) as f64,
            5 => i32::from_le_bytes(b[..4].try_into().unwrap()) as f64,
            6 => f32::from_le_bytes(b[..4].try_into().unwrap()) as f64,
            7 => (b[0] != 0) as u8 as f64,
            10 => u64::from_le_bytes(b[..8].try_into().unwrap()) as f64,
            11 => i64::from_le_bytes(b[..8].try_into().unwrap()) as f64,
            _ => f64::from_le_bytes(b[..8].try_into().unwrap()),
        })
    }
    fn value(&mut self, t: u32, keep: bool) -> Result<Option<V>, String> {
        if t == 8 {
            if keep {
                return Ok(Some(V::Str(self.str()?)));
            }
            let n = self.u64()?;
            self.pos += n;
            return Ok(None);
        }
        if t == 9 {
            let it = self.u32()?;
            let count = self.u64()?;
            if let Some(size) = fixed(it) {
                if keep && count <= 4096 && it != 7 {
                    let mut out = Vec::with_capacity(count as usize);
                    for _ in 0..count {
                        out.push(self.num(it)?);
                    }
                    return Ok(Some(V::List(out)));
                }
                self.pos += size * count;
                return Ok(None);
            }
            for _ in 0..count {
                self.value(it, false)?;
            }
            return Ok(None);
        }
        let size = fixed(t).ok_or_else(|| format!("unknown GGUF value type {t}"))?;
        if !keep {
            self.pos += size;
            return Ok(None);
        }
        Ok(Some(V::Num(self.num(t)?)))
    }
}

type Key = (std::path::PathBuf, u64, Option<std::time::SystemTime>);
static CACHE: Mutex<Option<HashMap<Key, Option<Info>>>> = Mutex::new(None);

/// The header of `file`, read once per file, size and time (as gguf.js caches it).
pub fn info(file: &Path) -> Option<Info> {
    let meta = std::fs::metadata(file).ok()?;
    let key = (file.to_path_buf(), meta.len(), meta.modified().ok());
    if let Some(hit) = CACHE.lock().unwrap().get_or_insert_with(HashMap::new).get(&key) {
        return hit.clone();
    }
    let out = read(file).ok();
    CACHE.lock().unwrap().get_or_insert_with(HashMap::new).insert(key, out.clone());
    out
}

fn read(file: &Path) -> Result<Info, String> {
    let mut r = Reader { f: File::open(file).map_err(|e| e.to_string())?, pos: 0 };
    if r.bytes(4)? != b"GGUF" {
        return Err("not GGUF".into());
    }
    if r.u32()? < 2 {
        return Err("GGUF v1 is not supported".into());
    }
    let tensors = r.u64()?;
    let kvs = r.u64()?;
    let mut kv: HashMap<String, V> = HashMap::new();
    for _ in 0..kvs {
        let k = r.str()?;
        let t = r.u32()?;
        let keep = WANT.contains(&k.as_str()) || SHAPE.iter().any(|x| k.ends_with(x));
        if let Some(v) = r.value(t, keep)? {
            kv.insert(k, v);
        }
    }
    let s = |k: &str| match kv.get(k) {
        Some(V::Str(s)) => s.clone(),
        _ => String::new(),
    };
    let arch = s("general.architecture");
    let n = |k: &str| match kv.get(&format!("{arch}.{k}")) {
        Some(V::Num(x)) if x.is_finite() && *x != 0.0 => Some(*x),
        Some(V::Str(t)) => t.trim().parse::<f64>().ok().filter(|x| *x != 0.0),
        _ => None,
    };
    let name = ["general.name", "general.basename", "general.size_label"].iter().map(|k| s(k)).filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
    let origin = ["general.source.huggingface.repository", "general.base_model.0.repo_url", "general.source.url"].iter().map(|k| s(k)).find(|x| !x.is_empty()).unwrap_or_default();
    let mut out = Info {
        name,
        template: s("tokenizer.chat_template"),
        tool_template: s("tokenizer.chat_template.tool_use"),
        ctx_train: n("context_length").map(|x| x as u64),
        shape: if arch.is_empty() { None } else { shape_of(&kv, &arch) },
        origin,
        mtp: n("nextn_predict_layers").map(|x| x as u64).unwrap_or(0),
        mtp_in_header: 0,
        mtp_head: String::new(),
        experts: n("expert_count").map(|x| x as u64).unwrap_or(0),
        arch,
    };
    if out.mtp > 0 {
        // Qwen 4 reads every tensor entry, to find where the data starts and fingerprint its MTP head.
        let all = out.arch.eq_ignore_ascii_case("qwen4exp");
        let mut found = false;
        let mut head: Option<String> = None;
        let mut entries: HashMap<String, (Vec<u64>, u32, u64)> = HashMap::new();
        let mut i = 0;
        while i < tensors.min(200_000) && (all || !found) {
            let name = r.str()?;
            let nd = r.u32()? as u64;
            let mut dims = Vec::with_capacity(nd as usize);
            for _ in 0..nd {
                dims.push(r.u64()?);
            }
            let typ = r.u32()?;
            let off = r.u64()?;
            if name.contains(".nextn.eh_proj") && is_word_end(&name, ".nextn.eh_proj") {
                found = true;
                head = name.split('.').nth(1).map(String::from);
            }
            if all && (name.contains(".nextn.") || name.ends_with("_norm.weight")) {
                entries.insert(name, (dims, typ, off));
            }
            i += 1;
        }
        if !found {
            out.mtp_in_header = out.mtp;
            out.mtp = 0;
        } else if let (true, Some(layer)) = (all && i == tensors, head) {
            let align = match kv.get("general.alignment") {
                Some(V::Num(a)) if *a >= 1.0 => *a as u64,
                _ => 32,
            };
            let base = r.pos.div_ceil(align) * align;
            out.mtp_head = head_print(&mut r.f, base, &layer, &entries).unwrap_or_default();
        }
    }
    Ok(out)
}

/// The tensors Lamplight's mtp-head-id hashes, in its order, on the MTP head's layer.
pub const MTP_HEAD_TENSORS: [&str; 4] = ["nextn.enorm.weight", "nextn.hnorm.weight", "attn_q_norm.weight", "attn_k_norm.weight"];

/// One sha256 over each tensor's name then its bytes, in `MTP_HEAD_TENSORS` order; the first 16 hex. All must be F32.
fn head_print(f: &mut File, base: u64, layer: &str, entries: &HashMap<String, (Vec<u64>, u32, u64)>) -> Option<String> {
    let mut h = crate::hash::Sha256::default();
    for t in MTP_HEAD_TENSORS {
        let name = format!("blk.{layer}.{t}");
        let (dims, typ, off) = entries.get(&name)?;
        let n: u64 = dims.iter().product::<u64>().checked_mul(4)?;
        if *typ != 0 || n > 1 << 24 {
            return None;
        }
        f.seek(SeekFrom::Start(base + off)).ok()?;
        let mut b = vec![0u8; n as usize];
        f.read_exact(&mut b).ok()?;
        h.update(name.as_bytes());
        h.update(&b);
    }
    Some(h.hex()[..16].to_string())
}

// /\.nextn\.eh_proj\b/: the match must end at a word boundary.
fn is_word_end(s: &str, pat: &str) -> bool {
    s.match_indices(pat).any(|(i, m)| s[i + m.len()..].chars().next().is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_')))
}

fn shape_of(kv: &HashMap<String, V>, arch: &str) -> Option<Shape> {
    let g = |k: &str| kv.get(&format!("{arch}.{k}"));
    let num = |k: &str| match g(k) {
        Some(V::Num(x)) => *x,
        _ => 0.0,
    };
    let layers = num("block_count") as u64;
    let k_len = num("attention.key_length");
    let v_len = match num("attention.value_length") {
        x if x != 0.0 => x,
        _ => k_len,
    };
    let heads = g("attention.head_count_kv")?;
    if layers == 0 || k_len == 0.0 {
        return None;
    }
    let per_layer: Vec<f64> = match heads {
        V::List(l) => l.iter().take(layers as usize).copied().collect(),
        V::Num(h) => {
            let every = match num("full_attention_interval") {
                x if x != 0.0 => x as u64,
                _ => 1,
            };
            (0..layers).map(|i| if (i + 1) % every == 0 { *h } else { 0.0 }).collect()
        }
        V::Str(_) => (0..layers).map(|_| f64::NAN).collect(),
    };
    let mem_layers = per_layer.iter().filter(|h| **h > 0.0).count() as u64;
    let per_token: f64 = per_layer.iter().map(|h| h * (k_len + v_len)).sum();
    (per_token > 0.0).then_some(Shape { layers, mem_layers, per_token: per_token as u64 })
}

/// Writes a GGUF header (string and u32 keys, named tensors) and stretches the file to `size` bytes without writing
/// them (a sparse file). For tests: fixtures that look like real brains to the engine builder, with nothing in them.
#[doc(hidden)]
pub fn write_fixture(path: &Path, kv: &[(String, serde_json::Value)], tensors: &[String], size: u64) -> std::io::Result<()> {
    use std::io::Write;
    let s = |b: &mut Vec<u8>, t: &str| {
        b.extend((t.len() as u64).to_le_bytes());
        b.extend(t.as_bytes());
    };
    let mut b = b"GGUF".to_vec();
    b.extend(3u32.to_le_bytes());
    b.extend((tensors.len() as u64).to_le_bytes());
    b.extend((kv.len() as u64).to_le_bytes());
    for (k, v) in kv {
        s(&mut b, k);
        match v {
            serde_json::Value::String(t) => {
                b.extend(8u32.to_le_bytes());
                s(&mut b, t);
            }
            other => {
                b.extend(4u32.to_le_bytes());
                b.extend((other.as_u64().unwrap_or(0) as u32).to_le_bytes());
            }
        }
    }
    for t in tensors {
        s(&mut b, t);
        b.extend(1u32.to_le_bytes());
        b.extend(16u64.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        b.extend(0u64.to_le_bytes());
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut f = File::create(path)?;
    f.write_all(&b)?;
    stretch(&f, size.max(b.len() as u64))
}

/// Makes a file `size` bytes long without writing them, so a test's stand-in model has a real size on disk listings
/// but takes no space. Mac and Linux file systems leave the gap unallocated on their own; NTFS allocates it unless the
/// file is first marked sparse, which would fill a Windows computer with tens of gigabytes.
pub fn stretch(f: &File, size: u64) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;
        use windows_sys::Win32::System::IO::DeviceIoControl;
        let mut got = 0u32;
        // SAFETY: the handle is the open file's own and stays valid for the call; no buffers are passed.
        let ok = unsafe { DeviceIoControl(f.as_raw_handle() as _, FSCTL_SET_SPARSE, std::ptr::null(), 0, std::ptr::null_mut(), 0, &mut got, std::ptr::null_mut()) };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    f.set_len(size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Lamplight's mtp-head-id, checked on npc's files Dec 8 2026: one sha256 over each head tensor's full name, then
    /// its F32 bytes, in MTP_HEAD_TENSORS order. Here a small Qwen 4 file with real tensor data.
    #[test]
    fn fingerprints_qwen4s_mtp_head_like_lamplight() {
        let dir = std::env::temp_dir().join(format!("ls-gguf-head-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let s = |b: &mut Vec<u8>, t: &str| {
            b.extend((t.len() as u64).to_le_bytes());
            b.extend(t.as_bytes());
        };
        let mut tensors: Vec<(String, Vec<u8>)> = vec![("blk.40.nextn.eh_proj.weight".into(), vec![0u8; 16])];
        for (k, t) in MTP_HEAD_TENSORS.iter().enumerate() {
            let data: Vec<u8> = (0..(8 + k * 4)).flat_map(|i| (i as f32 * 0.5 + k as f32).to_le_bytes()).collect();
            tensors.push((format!("blk.40.{t}"), data));
        }
        let mut b = b"GGUF".to_vec();
        b.extend(3u32.to_le_bytes());
        b.extend((tensors.len() as u64).to_le_bytes());
        b.extend(2u64.to_le_bytes());
        s(&mut b, "general.architecture");
        b.extend(8u32.to_le_bytes());
        s(&mut b, "qwen4exp");
        s(&mut b, "qwen4exp.nextn_predict_layers");
        b.extend(4u32.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        let mut off = 0u64;
        let mut offs = vec![];
        for (name, data) in &tensors {
            s(&mut b, name);
            b.extend(1u32.to_le_bytes());
            b.extend((data.len() as u64 / 4).to_le_bytes());
            b.extend(0u32.to_le_bytes());
            b.extend(off.to_le_bytes());
            offs.push(off);
            off = (off + data.len() as u64).div_ceil(32) * 32;
        }
        let base = (b.len() as u64).div_ceil(32) * 32;
        b.resize(base as usize, 0);
        for ((_, data), o) in tensors.iter().zip(&offs) {
            b.resize((base + o) as usize, 0);
            b.extend(data);
        }
        let f = dir.join("q4.gguf");
        std::fs::write(&f, &b).unwrap();
        let mut h = crate::hash::Sha256::default();
        for (name, data) in &tensors[1..] {
            h.update(name.as_bytes());
            h.update(data);
        }
        let i = info(&f).unwrap();
        assert_eq!(i.mtp, 1);
        assert_eq!(i.mtp_head, h.hex()[..16]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_the_shape_and_counts_a_guesser_only_with_its_tensors() {
        let dir = std::env::temp_dir().join(format!("ls-gguf-{}", std::process::id()));
        let kv = |mtp: bool| {
            let mut v = vec![
                ("general.architecture".to_string(), json!("qwen35moe")),
                ("general.name".to_string(), json!("Test")),
                ("qwen35moe.context_length".to_string(), json!(262144)),
                ("qwen35moe.block_count".to_string(), json!(40)),
                ("qwen35moe.attention.head_count_kv".to_string(), json!(2)),
                ("qwen35moe.attention.key_length".to_string(), json!(256)),
                ("qwen35moe.full_attention_interval".to_string(), json!(4)),
                ("qwen35moe.expert_count".to_string(), json!(256)),
                ("tokenizer.ggml.tokens".to_string(), json!("skipped")),
            ];
            if mtp {
                v.push(("qwen35moe.nextn_predict_layers".to_string(), json!(1)));
            }
            v
        };
        let a = dir.join("a.gguf");
        write_fixture(&a, &kv(true), &["blk.40.nextn.eh_proj.weight".into()], 1 << 20).unwrap();
        let i = info(&a).unwrap();
        assert_eq!((i.arch.as_str(), i.ctx_train, i.experts, i.mtp), ("qwen35moe", Some(262144), 256, 1));
        assert_eq!(i.shape, Some(Shape { layers: 40, mem_layers: 10, per_token: 10 * 2 * 512 }));
        let b = dir.join("b.gguf");
        write_fixture(&b, &kv(true), &["blk.40.nextn.eh_proj_extra".into()], 4096).unwrap();
        let i = info(&b).unwrap();
        assert_eq!((i.mtp, i.mtp_in_header), (0, 1));
        std::fs::write(dir.join("c.gguf"), b"nope").unwrap();
        assert!(info(&dir.join("c.gguf")).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
