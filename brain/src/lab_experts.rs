// Experts from several models (Bob's lab-moe.js, Dec 6 2026, newer than the parity recordings): 2 to 8 models of the
// same kind and size become the experts of one new model. Each layer's feed-forward tables are laid end to end, one
// expert per model, byte for byte, so running files work as well as full-size ones. A small new router picks the
// experts for each word: it points at the words typed for each expert when the first model's word table is full size,
// else it starts at random. Everything outside the experts comes from the first model.
//
// A home way (kind "experts" of /api/lab/home/plan and /start, lab_home.rs and lab_home_run.rs). Free, on this
// computer. The Forge's rented "stitch" (forge_ways.rs) is another thing: it also trains the router.

use crate::js;
use crate::lab_cut::{encode_floats, io_err, read_full, Signal, STOPPED};
use crate::lab_gguf::{brain_facts, read_gguf, round1, ty, Gguf, Tensor};
use crate::lab_home::block_of;
use crate::lab_merge::{decode_floats, is_float, read_tensor_bytes, write_gguf_from, OutTensor, Seeded};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Seek, SeekFrom};
use std::path::Path;

pub const MIN: usize = 2;
pub const MAX: usize = 8;

/// One expert to be: its name, its file and a few words on what it is good at.
#[derive(Clone, Debug)]
pub struct Expert {
    pub name: String,
    pub gguf: String,
    pub words: String,
}

struct Open<'a> {
    x: &'a Expert,
    g: Gguf,
}

/// The kinds that can become experts, and the kind the new model is.
fn kind_after(arch: &str) -> Option<&'static str> {
    match arch {
        "llama" => Some("llama"),
        "qwen3" => Some("qwen3moe"),
        _ => None,
    }
}

/// "ffn_gate", "ffn_up" or "ffn_down" for a layer's feed-forward table, else "".
fn ffn_part(name: &str) -> &str {
    if block_of(name) < 0 {
        return "";
    }
    ["ffn_gate", "ffn_up", "ffn_down"].into_iter().find(|p| name[4..].split_once('.').and_then(|(_, r)| r.strip_suffix(".weight")) == Some(p)).unwrap_or("")
}

fn by_name<'a>(g: &'a Gguf, name: &str) -> Option<&'a Tensor> {
    g.tensors.iter().rev().find(|t| t.name == name)
}

fn embedding_length(g: &Gguf, arch: &str) -> f64 {
    let n = js::number(g.meta.get(&format!("{arch}.embedding_length")));
    if n.is_finite() { n } else { 0.0 }
}

fn text(v: Option<&Value>, or: &str) -> String {
    let s = js::string_or_empty(v);
    if s.is_empty() { or.into() } else { s }
}

/// canExperts: "" when these files can be put together, else why not.
fn can_join(files: &[Open]) -> String {
    let base = &files[0];
    let f = brain_facts(&base.g);
    let (arch, name) = (js::string_or_empty(f.get("arch")), &base.x.name);
    if js::truthy(f.get("experts")) {
        return format!("{name} already has experts. Pick models without experts (dense models).");
    }
    if kind_after(&arch).is_none() {
        return format!("{name} is a {} model. The Lab can make experts from Llama-kind models (Llama, Mistral) and Qwen 3 models so far.", if arch.is_empty() { "different kind of" } else { &arch });
    }
    if base.g.kvs.iter().any(|kv| kv.kind == ty::ARRAY && kv.key.starts_with(&format!("{arch}."))) {
        return format!("{name} keeps a setting per layer, and the Lab can't carry those into a mixture-of-experts model yet.");
    }
    let dims = |t: &Tensor| t.dims.iter().map(|d| d.to_string()).collect::<Vec<_>>().join("x");
    for o in &files[1..] {
        let (fo, other) = (brain_facts(&o.g), &o.x.name);
        if fo.get("arch") != f.get("arch") {
            return format!("{other} is a {} model and {name} is {arch}. Only models of the same kind become experts together.", text(fo.get("arch"), "different"));
        }
        if fo.get("layers") != f.get("layers") {
            return format!("{other} has {} layers and {name} has {}. They must be the same size of model.", js::string(fo.get("layers")), js::string(f.get("layers")));
        }
        for t in base.g.tensors.iter().filter(|t| !ffn_part(&t.name).is_empty()) {
            let Some(u) = by_name(&o.g, &t.name) else { return format!("{other} has no {}, so it isn't the same shape of model.", t.name) };
            if u.dims != t.dims {
                return format!("{} is {} in {name} and {} in {other}. They aren't the same shape of model.", t.name, dims(t), dims(u));
            }
            if u.kind != t.kind {
                return format!("{other} stores its {} tables another way than {name} does. Use the same kind of file for all of them (all Q4_K_M, or all full size).", ffn_part(&t.name));
            }
        }
    }
    String::new()
}

fn open(list: &[Expert]) -> (Vec<Open<'_>>, Vec<String>) {
    let (mut files, mut problems) = (vec![], vec![]);
    for x in list {
        match read_gguf(Path::new(&x.gguf)) {
            Ok(g) => files.push(Open { x, g }),
            Err(e) => problems.push(format!("{}: {e}", x.name)),
        }
    }
    (files, problems)
}

/// planExperts: the problems, the notes and the new file's bytes. Nothing is written.
pub fn plan(list: &[Expert], used: f64) -> (Vec<String>, Vec<String>, f64) {
    let mut notes = vec![];
    if list.len() < MIN {
        return (vec![format!("Pick at least {MIN} models to become experts.")], notes, 0.0);
    }
    if list.len() > MAX {
        return (vec![format!("{MAX} experts at most.")], notes, 0.0);
    }
    let (files, mut problems) = open(list);
    if !problems.is_empty() {
        return (problems, notes, 0.0);
    }
    let (n, u) = (files.len(), used.floor());
    let why = can_join(&files);
    if !(u >= 1.0 && u <= n as f64) {
        problems.push(format!("Experts per word goes from 1 to {n}."));
    }
    if !why.is_empty() {
        problems.push(why);
        return (problems, notes, 0.0);
    }
    let base = &files[0];
    let facts = brain_facts(&base.g);
    let ffn: f64 = base.g.tensors.iter().filter(|t| !ffn_part(&t.name).is_empty()).map(|t| t.bytes).sum();
    let bytes = base.g.size as f64 + ffn * (n as f64 - 1.0) + js::number(facts.get("layers")) * n as f64 * embedding_length(&base.g, &js::string(facts.get("arch"))) * 4.0;
    if !by_name(&base.g, "token_embd.weight").is_some_and(|t| is_float(t.kind)) {
        notes.push(format!("{}'s word table is quantized ({}), so the router starts at random instead of from each expert's words. Use full-size files to point it with words.", base.x.name, js::string(facts.get("fileType"))));
    } else if list.iter().any(|x| x.words.trim().is_empty()) {
        notes.push("An expert without words gets a random place in the router.".into());
    }
    notes.push(format!("{n} experts, {} working on each word: about {} GB. Its speed is roughly that of running {} of the models, not one.", js::num_text(u), js::num_text(round1(bytes / 1e9)), js::num_text(u)));
    notes.push("The new model's router is untrained, and the model often rambles until it is fine-tuned. Evaluate it before you rely on it. Unproven in our lab, as we have yet to test.".into());
    (problems, notes, bytes)
}

/// readTokens: the word list from the file, for the router's words. Nothing else needs it.
fn read_tokens(f: &mut File, g: &Gguf) -> Result<Vec<String>, String> {
    let Some(kv) = g.kvs.iter().find(|k| k.key == "tokenizer.ggml.tokens" && k.kind == ty::ARRAY) else { return Ok(vec![]) };
    let mut b = vec![0u8; (kv.end - kv.start) as usize];
    f.seek(SeekFrom::Start(kv.start)).map_err(io_err)?;
    read_full(f, &mut b).map_err(io_err)?;
    let u64_at = |o: usize| b.get(o..o + 8).map(|x| u64::from_le_bytes(x.try_into().unwrap()) as usize);
    let short = || "The word list in this file ends early.".to_string();
    // The key's length and the key, the array's type, its item type, its count, then the items.
    let mut o = 8 + u64_at(0).ok_or_else(short)? + 4;
    if b.get(o..o + 4) != Some(&ty::STRING.to_le_bytes()[..]) {
        return Ok(vec![]);
    }
    let n = u64_at(o + 4).ok_or_else(short)?;
    o += 12;
    let mut out = vec![];
    for _ in 0..n {
        let len = u64_at(o).ok_or_else(short)?;
        o += 8;
        out.push(String::from_utf8_lossy(b.get(o..o + len).ok_or_else(short)?).into_owned());
        o += len;
    }
    Ok(out)
}

/// roughTokens: words to word numbers by the longest piece that fits, a rough stand-in for the model's own splitter.
/// Good enough to point a router; not for anything else.
fn rough_tokens(text: &str, tokens: &[String]) -> Vec<usize> {
    let mut ids: HashMap<&str, usize> = HashMap::new();
    for (i, t) in tokens.iter().enumerate() {
        ids.entry(t).or_insert(i);
    }
    let space = if ids.contains_key("Ġthe") || ids.contains_key("Ġa") { "Ġ" } else if ids.contains_key("▁the") || ids.contains_key("▁a") { "▁" } else { " " };
    let mut out = vec![];
    for word in text.split_whitespace() {
        let whole = format!("{space}{word}");
        let mut s = whole.as_str();
        while !s.is_empty() {
            let ends: Vec<usize> = s.char_indices().map(|(i, c)| i + c.len_utf8()).take(24).collect();
            match ends.iter().rev().find_map(|e| ids.get(&s[..*e]).map(|id| (*id, *e))) {
                Some((id, e)) => {
                    out.push(id);
                    s = &s[e..];
                }
                None => s = &s[ends[0]..],
            }
        }
    }
    out
}

/// routerRows: one unit-length direction per expert, the same in every layer, and how they were made.
fn router_rows(f: &mut File, files: &[Open], embd: usize, seed: &str) -> Result<(Vec<f32>, &'static str), String> {
    let g = &files[0].g;
    let emb = by_name(g, "token_embd.weight").filter(|t| is_float(t.kind));
    let tokens = if emb.is_some() && files.iter().any(|x| !x.x.words.trim().is_empty()) { read_tokens(f, g)? } else { vec![] };
    let (mut out, mut by_words) = (vec![], 0);
    for (e, x) in files.iter().enumerate() {
        let ids = rough_tokens(&x.x.words, &tokens);
        let mut row = vec![0f64; embd];
        match emb.filter(|_| !ids.is_empty()) {
            Some(t) => {
                by_words += 1;
                let per = embd * if t.kind == 0 { 4 } else { 2 };
                for id in ids {
                    let mut b = vec![0u8; per];
                    f.seek(SeekFrom::Start(g.data_start as u64 + t.offset + (id * per) as u64)).map_err(io_err)?;
                    if read_full(f, &mut b).map_err(io_err)? != per {
                        return Err("The word table ends early in the file.".into());
                    }
                    for (r, v) in row.iter_mut().zip(decode_floats(&b, t.kind)?) {
                        *r = (*r + v as f64) as f32 as f64;
                    }
                }
            }
            None => {
                let mut r = Seeded::new(&format!("{seed}|{e}"));
                row.iter_mut().for_each(|x| *x = (r.draw() * 2.0 - 1.0) as f32 as f64);
            }
        }
        let len = row.iter().map(|x| x * x).sum::<f64>().sqrt();
        let len = if len == 0.0 || len.is_nan() { 1.0 } else { len };
        out.extend(row.iter().map(|x| (x / len) as f32));
    }
    Ok((out, if by_words == files.len() { "words" } else if by_words > 0 { "some words" } else { "random" }))
}

pub(crate) fn kv_bytes(key: &str, kind: u32, value: &[u8]) -> Vec<u8> {
    let mut b = (key.len() as u64).to_le_bytes().to_vec();
    b.extend(key.as_bytes());
    b.extend(kind.to_le_bytes());
    b.extend(value);
    b
}

pub(crate) fn kv_text(key: &str, value: &str) -> Vec<u8> {
    kv_bytes(key, ty::STRING, &[&(value.len() as u64).to_le_bytes()[..], value.as_bytes()].concat())
}

/// expertsGguf: writes the new model. Answers how the router was made and the new model's kind.
pub fn write(list: &[Expert], used: f64, name: &str, out: &Path, on_progress: &mut dyn FnMut(f64), signal: &Signal) -> Result<(&'static str, &'static str), String> {
    let (files, problems) = open(list);
    if let Some(p) = problems.into_iter().next() {
        return Err(p);
    }
    if files.len() < MIN {
        return Err(format!("Pick at least {MIN} models to become experts."));
    }
    let why = can_join(&files);
    if !why.is_empty() {
        return Err(why);
    }
    let (g, n) = (&files[0].g, files.len());
    let arch = js::string(brain_facts(g).get("arch"));
    let to = kind_after(&arch).expect("checked by can_join");
    let embd = embedding_length(g, &arch) as usize;
    let mut fds = files.iter().map(|x| File::open(&x.x.gguf).map_err(io_err)).collect::<Result<Vec<_>, _>>()?;
    let (rows, way) = router_rows(&mut fds[0], &files, embd, name)?;
    let router = encode_floats(&rows, 0);

    // The settings: the kind's own keys move to the new kind's name, and the expert counts are added.
    let mut kvs = vec![];
    for kv in &g.kvs {
        if kv.key == "general.architecture" {
            kvs.push(kv_text(&kv.key, to));
            continue;
        }
        if kv.key == "general.name" {
            kvs.push(kv_text(&kv.key, name));
            continue;
        }
        let mut raw = vec![0u8; (kv.end - kv.start) as usize];
        fds[0].seek(SeekFrom::Start(kv.start)).map_err(io_err)?;
        read_full(&mut fds[0], &mut raw).map_err(io_err)?;
        if let Some(rest) = kv.key.strip_prefix(&format!("{arch}.")).filter(|_| to != arch) {
            let key = format!("{to}.{rest}");
            raw = [&(key.len() as u64).to_le_bytes()[..], key.as_bytes(), &raw[8 + kv.key.len()..]].concat();
        }
        kvs.push(raw);
    }
    let u = if used.is_finite() && used >= 1.0 { (used.floor() as usize).min(n) } else { MIN.min(n) };
    let ff = js::number(g.meta.get(&format!("{arch}.feed_forward_length")));
    let mut count = |k: &str, v: u32| kvs.push(kv_bytes(&format!("{to}.{k}"), ty::U32, &v.to_le_bytes()));
    count("expert_count", n as u32);
    count("expert_used_count", u as u32);
    if to != "llama" && ff > 0.0 {
        count("expert_feed_forward_length", ff as u32);
    }

    // The tables: everything from the first model; each layer's feed-forward tables become one table of all experts,
    // and the router comes right before them. Stacking along the last size is laying the tables end to end.
    enum From<'a> {
        Base(&'a Tensor),
        Router,
        Experts(Vec<&'a Tensor>),
    }
    let (mut from, mut tensors) = (vec![], vec![]);
    for t in &g.tensors {
        let part = ffn_part(&t.name);
        if part.is_empty() {
            tensors.push(OutTensor { name: t.name.clone(), dims: t.dims.clone(), kind: t.kind, bytes: t.bytes });
            from.push(From::Base(t));
            continue;
        }
        let li = block_of(&t.name);
        if part == "ffn_gate" || (part == "ffn_up" && by_name(g, &format!("blk.{li}.ffn_gate.weight")).is_none()) {
            tensors.push(OutTensor { name: format!("blk.{li}.ffn_gate_inp.weight"), dims: vec![embd as u64, n as u64], kind: 0, bytes: router.len() as f64 });
            from.push(From::Router);
        }
        let twins = files.iter().map(|x| by_name(&x.g, &t.name).expect("checked by can_join")).collect();
        let mut dims = t.dims.clone();
        dims.push(n as u64);
        tensors.push(OutTensor { name: format!("blk.{li}.{part}_exps.weight"), dims, kind: t.kind, bytes: t.bytes * n as f64 });
        from.push(From::Experts(twins));
    }
    let mut data = |i: usize| -> Result<Vec<u8>, String> {
        if signal.aborted() {
            return Err(STOPPED.into());
        }
        match &from[i] {
            From::Base(t) => read_tensor_bytes(&mut fds[0], g, t),
            From::Router => Ok(router.clone()),
            From::Experts(twins) => {
                let mut all = vec![];
                for (k, t) in twins.iter().enumerate() {
                    all.extend(read_tensor_bytes(&mut fds[k], &files[k].g, t)?);
                }
                Ok(all)
            }
        }
    };
    write_gguf_from(out, g.version, g.alignment, &kvs, &tensors, &mut data, on_progress, signal)?;
    Ok((way, to))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lab_gguf::{header_bytes, TensorSpec, W};

    struct Tmp(std::path::PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A tiny dense model of `arch`: 2 layers, 4 numbers wide, its feed-forward tables filled with `fill`.
    fn dense(dir: &Path, name: &str, arch: &str, fill: f32, wide: u64) -> Expert {
        let k = |s: &str, w: W| (s.to_string(), w);
        let words = ["Ġcode", "Ġstory", "Ġa", "s"].map(|s| W::Str(s.into())).to_vec();
        let kv = [
            k("general.architecture", W::Str(arch.into())), k("general.name", W::Str(name.into())), k("general.file_type", W::U32(0)),
            k(&format!("{arch}.block_count"), W::U32(2)), k(&format!("{arch}.embedding_length"), W::U32(4)), k(&format!("{arch}.feed_forward_length"), W::U32(wide as u32)),
            k("tokenizer.ggml.tokens", W::Arr(ty::STRING, words)),
        ];
        let (mut specs, mut data, mut off) = (vec![], vec![], 0u64);
        let mut add = |n: String, dims: Vec<u64>, v: Vec<f32>| {
            specs.push(TensorSpec { name: n, dims, kind: 0, offset: off });
            data.resize(off as usize, 0u8);
            v.iter().for_each(|x| data.extend(x.to_le_bytes()));
            off = (data.len() as u64).div_ceil(32) * 32;
        };
        add("token_embd.weight".into(), vec![4, 4], vec![3.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
        for b in 0..2 {
            add(format!("blk.{b}.attn_q.weight"), vec![4, 4], vec![fill * 100.0; 16]);
            for p in ["ffn_gate", "ffn_up", "ffn_down"] {
                add(format!("blk.{b}.{p}.weight"), if p == "ffn_down" { vec![wide, 4] } else { vec![4, wide] }, vec![fill + b as f32; 4 * wide as usize]);
            }
        }
        let mut b = header_bytes(&kv, &specs);
        b.resize(b.len().div_ceil(32) * 32, 0);
        b.extend(&data);
        b.resize(b.len().div_ceil(32) * 32, 0);
        let f = dir.join(format!("{name}.gguf"));
        std::fs::write(&f, b).unwrap();
        Expert { name: name.into(), gguf: js::ps(&f), words: String::new() }
    }

    fn tmp(tag: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("ls-lab-experts-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(d)
    }

    #[test]
    fn three_models_become_three_experts_byte_for_byte() {
        let t = tmp("join");
        let mut list = vec![dense(&t.0, "A", "llama", 1.0, 8), dense(&t.0, "B", "llama", 2.0, 8), dense(&t.0, "C", "llama", 3.0, 8)];
        list[0].words = "code".into();
        list[1].words = "story".into();
        let (p, notes, bytes) = plan(&list, 2.0);
        assert!(p.is_empty(), "{p:?}");
        assert!(bytes > 0.0 && notes.iter().any(|n| n.contains("random place")), "{notes:?}");
        let out = t.0.join("out.gguf");
        assert_eq!(write(&list, 2.0, "Three", &out, &mut |_| {}, &Signal::default()).unwrap(), ("some words", "llama"));
        let g = read_gguf(&out).unwrap();
        assert_eq!((js::number(g.meta.get("llama.expert_count")), js::number(g.meta.get("llama.expert_used_count"))), (3.0, 2.0));
        assert_eq!(g.meta["general.name"], "Three");
        let up = by_name(&g, "blk.1.ffn_up_exps.weight").unwrap();
        assert_eq!(up.dims, vec![4, 8, 3]);
        let mut f = File::open(&out).unwrap();
        let v = decode_floats(&read_tensor_bytes(&mut f, &g, up).unwrap(), 0).unwrap();
        assert_eq!((v[0], v[31], v[32], v[95]), (2.0, 2.0, 3.0, 4.0), "one model's table after another");
        let q = decode_floats(&read_tensor_bytes(&mut f, &g, by_name(&g, "blk.0.attn_q.weight").unwrap()).unwrap(), 0).unwrap();
        assert_eq!(q[0], 100.0, "attention comes from the first model");
        let r = decode_floats(&read_tensor_bytes(&mut f, &g, by_name(&g, "blk.0.ffn_gate_inp.weight").unwrap()).unwrap(), 0).unwrap();
        assert_eq!((&r[..4], &r[4..8]), (&[1.0, 0.0, 0.0, 0.0][..], &[0.0, 1.0, 0.0, 0.0][..]), "each expert points at its words");
        assert!((r[8..12].iter().map(|x| x * x).sum::<f32>() - 1.0).abs() < 1e-5, "a random one is still one long");
        assert!(by_name(&g, "blk.0.ffn_up.weight").is_none());
    }

    #[test]
    fn qwen_moves_to_its_experts_kind_and_a_stop_leaves_no_file() {
        let t = tmp("qwen");
        let list = vec![dense(&t.0, "A", "qwen3", 1.0, 8), dense(&t.0, "B", "qwen3", 2.0, 8)];
        let out = t.0.join("out.gguf");
        assert_eq!(write(&list, 9.0, "Two", &out, &mut |_| {}, &Signal::default()).unwrap(), ("random", "qwen3moe"));
        let g = read_gguf(&out).unwrap();
        let n = |k: &str| js::number(g.meta.get(k));
        assert_eq!(g.meta["general.architecture"], "qwen3moe");
        assert_eq!((n("qwen3moe.expert_used_count"), n("qwen3moe.expert_feed_forward_length"), n("qwen3moe.block_count")), (2.0, 8.0, 2.0));
        assert!(!g.meta.contains_key("qwen3.block_count"));
        let (gone, stop) = (t.0.join("gone.gguf"), Signal::default());
        stop.abort();
        assert_eq!(write(&list, 1.0, "X", &gone, &mut |_| {}, &stop).unwrap_err(), STOPPED);
        assert!(!gone.exists() && !t.0.join("gone.gguf.part").exists());
        assert!(plan(&[list[0].clone(), out_expert(&out)], 1.0).0[0].contains("Only models of the same kind"));
        assert!(plan(&[out_expert(&out), list[0].clone()], 1.0).0[0].contains("already has experts"));
    }

    fn out_expert(p: &Path) -> Expert {
        Expert { name: "Made".into(), gguf: js::ps(p), words: String::new() }
    }

    #[test]
    fn what_cannot_be_joined_says_why() {
        let t = tmp("why");
        let (a, b, wide) = (dense(&t.0, "A", "llama", 1.0, 8), dense(&t.0, "B", "qwen3", 2.0, 8), dense(&t.0, "W", "llama", 1.0, 16));
        let other = dense(&t.0, "O", "gemma4", 1.0, 8);
        let first = |l: &[Expert], u: f64| plan(l, u).0.first().cloned().unwrap_or_default();
        assert!(first(std::slice::from_ref(&a), 1.0).contains("at least 2"));
        assert!(first(&vec![a.clone(); 9], 1.0).contains("8 experts at most"));
        assert!(first(&[a.clone(), b], 1.0).contains("same kind"));
        assert!(first(&[a.clone(), wide], 1.0).contains("the same shape"));
        assert!(first(&[other.clone(), other], 1.0).contains("Llama-kind"));
        assert!(first(&[a.clone(), a.clone()], 3.0).contains("from 1 to 2"));
        assert!(first(&[a.clone(), out_expert(&t.0.join("none.gguf"))], 1.0).starts_with("Made: "));
    }

    #[test]
    fn words_split_by_the_longest_piece() {
        let tokens: Vec<String> = ["Ġa", "Ġcode", "s", "x"].map(String::from).to_vec();
        assert_eq!(rough_tokens("codes  qx", &tokens), vec![1, 2, 3]);
        assert!(rough_tokens("code", &[]).is_empty());
    }
}
