// Meaning-based search for the knowledge library, beside the keyword (tantivy) search in library.rs. Each pack can
// carry a vector for every piece, made by a small embedding model; a lookup then runs both searches and blends them
// with reciprocal rank fusion, so "velocity" finds a passage that says "speed".
//
// The embedding model is swappable: anything behind the `Embedder` trait. In the app it is a GGUF embedding model run
// by Lamplight through the engine launcher (`Engines::start_embed`, on the processor when the card is full); tests pass
// a fake. Which model: the Models project's pick (Bob app/model-lab/specs/), set in Settings as
// `knowledgeEmbedModel`. Blank is off, which is the default.
//
// On disk, beside a pack's tantivy index:
//
//   <pack>/meaning/about.json   { model, dim, count, built }
//   <pack>/meaning/ids.txt      the piece ids, one a line, in vector order
//   <pack>/meaning/vectors.i8   count x dim signed bytes: each vector scaled to length 1, then times 127
//
// Vectors made by one model are never compared with another's: a pack built with a different model is searched by
// keywords only until it is rebuilt.

use crate::library::Hit;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// The settings key: the embedding model file. Blank (the default) leaves meaning search off.
pub const SETTING: &str = "knowledgeEmbedModel";
/// Reciprocal rank fusion's constant (the usual 60).
pub const RRF_K: f64 = 60.0;
/// Pieces embedded per call.
pub const BATCH: usize = 32;
/// Longest piece text sent to the model, in characters (small embedding models read about 512 tokens).
const MAX_CHARS: usize = 1800;

/// Something that turns texts into vectors. `model` names it, so vectors from two models are never mixed.
pub trait Embedder {
    fn model(&self) -> String;
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String>;
}

/// An embedding model served by Lamplight on this computer (llama-server with --embedding), through its
/// OpenAI-style /v1/embeddings. Connect time limit only: a long batch takes as long as it needs.
pub struct Lamplight {
    pub port: u16,
    pub model: String,
}

impl Embedder for Lamplight {
    fn model(&self) -> String {
        self.model.clone()
    }
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        let body = json!({ "input": texts, "model": self.model }).to_string();
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], self.port));
        let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(10)).map_err(|e| format!("the embedding model isn't answering ({e})"))?;
        // HTTP/1.0: the answer comes whole, never chunked.
        let head = format!("POST /v1/embeddings HTTP/1.0\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", self.port, body.len());
        s.write_all(head.as_bytes()).and_then(|_| s.write_all(body.as_bytes())).map_err(|e| e.to_string())?;
        let mut got = Vec::new();
        s.read_to_end(&mut got).map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&got);
        let status: u16 = text.split_whitespace().nth(1).and_then(|x| x.parse().ok()).unwrap_or(0);
        let v: Value = serde_json::from_str(text.split_once("\r\n\r\n").map(|x| x.1).unwrap_or("")).unwrap_or(Value::Null);
        if status != 200 {
            return Err(format!("the embedding model answered {status}"));
        }
        vectors_of(&v, texts.len())
    }
}

/// The vectors in an /v1/embeddings answer, in input order.
pub fn vectors_of(v: &Value, want: usize) -> Result<Vec<Vec<f32>>, String> {
    let mut rows: Vec<(usize, Vec<f32>)> = v["data"]
        .as_array()
        .ok_or("the embedding model's answer had no data")?
        .iter()
        .enumerate()
        .map(|(i, d)| (d["index"].as_u64().map(|x| x as usize).unwrap_or(i), d["embedding"].as_array().map(|a| a.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect()).unwrap_or_default()))
        .collect();
    rows.sort_by_key(|r| r.0);
    if rows.len() != want || rows.iter().any(|r| r.1.is_empty()) {
        return Err(format!("the embedding model gave {} vectors for {want} texts", rows.len()));
    }
    Ok(rows.into_iter().map(|r| r.1).collect())
}

/// A vector scaled to length 1 and stored as signed bytes.
pub fn quantize(v: &[f32]) -> Vec<i8> {
    let len = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    let s = if len > 0.0 { 127.0 / len } else { 0.0 };
    v.iter().map(|x| (x * s).round().clamp(-127.0, 127.0) as i8).collect()
}

fn dot(a: &[i8], b: &[i8]) -> i32 {
    a.iter().zip(b).map(|(x, y)| i32::from(*x) * i32::from(*y)).sum()
}

/// What `build` made.
#[derive(Debug, Clone, PartialEq)]
pub struct Made {
    pub count: usize,
    pub dim: usize,
}

/// Makes the vectors for every piece of the pack at `pack_dir`, written into `meaning.building` and moved into place
/// when whole. `pieces` is (id, title, text) in any order. `progress(done, of)` after each batch; `stop()` ends it
/// early, leaving the old vectors (if any) untouched.
pub fn build(pack_dir: &Path, pieces: &[(String, String, String)], e: &dyn Embedder, today: &str, progress: &mut dyn FnMut(usize, usize), stop: &dyn Fn() -> bool) -> Result<Made, String> {
    let work = pack_dir.join("meaning.building");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    let mut vec_file = std::io::BufWriter::new(std::fs::File::create(work.join("vectors.i8")).map_err(|e| e.to_string())?);
    let mut ids = String::new();
    let mut dim = 0usize;
    for (n, chunk) in pieces.chunks(BATCH).enumerate() {
        if stop() {
            drop(vec_file);
            let _ = std::fs::remove_dir_all(&work);
            return Err("stopped".into());
        }
        let texts: Vec<String> = chunk.iter().map(|(_, t, x)| crate::js::slice(&format!("{t}\n{x}"), MAX_CHARS)).collect();
        let vs = e.embed(&texts)?;
        for ((id, _, _), v) in chunk.iter().zip(vs) {
            if dim == 0 {
                dim = v.len();
            } else if v.len() != dim {
                return Err(format!("the embedding model changed its vector size ({} then {})", dim, v.len()));
            }
            vec_file.write_all(&quantize(&v).iter().map(|x| *x as u8).collect::<Vec<u8>>()).map_err(|e| e.to_string())?;
            ids.push_str(&id.replace(['\n', '\r'], " "));
            ids.push('\n');
        }
        progress(((n + 1) * BATCH).min(pieces.len()), pieces.len());
    }
    vec_file.flush().map_err(|e| e.to_string())?;
    drop(vec_file);
    std::fs::write(work.join("ids.txt"), ids).map_err(|e| e.to_string())?;
    std::fs::write(work.join("about.json"), json!({ "model": e.model(), "dim": dim, "count": pieces.len(), "built": today }).to_string()).map_err(|e| e.to_string())?;
    let live = pack_dir.join("meaning");
    forget(&live);
    let _ = std::fs::remove_dir_all(&live);
    std::fs::rename(&work, &live).map_err(|e| e.to_string())?;
    Ok(Made { count: pieces.len(), dim })
}

/// A pack's vectors in memory.
pub struct Vectors {
    pub model: String,
    pub dim: usize,
    pub ids: Vec<String>,
    pub data: Vec<i8>,
}

fn cache() -> &'static Mutex<HashMap<PathBuf, (u64, Arc<Vectors>)>> {
    static C: OnceLock<Mutex<HashMap<PathBuf, (u64, Arc<Vectors>)>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Drops the cached vectors of `dir` (before it is replaced or removed, so Windows can move it).
pub fn forget(dir: &Path) {
    cache().lock().unwrap_or_else(|e| e.into_inner()).remove(dir);
}

/// The vectors of the pack at `pack_dir`, if it has any (read once, kept while the files don't change).
pub fn load(pack_dir: &Path) -> Option<Arc<Vectors>> {
    let dir = pack_dir.join("meaning");
    let stamp = std::fs::metadata(dir.join("about.json")).and_then(|m| m.modified()).ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64;
    if let Some((s, v)) = cache().lock().unwrap_or_else(|e| e.into_inner()).get(&dir) {
        if *s == stamp {
            return Some(v.clone());
        }
    }
    let about: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("about.json")).ok()?).ok()?;
    let dim = about["dim"].as_u64()? as usize;
    let ids: Vec<String> = std::fs::read_to_string(dir.join("ids.txt")).ok()?.lines().map(str::to_string).collect();
    let data: Vec<i8> = std::fs::read(dir.join("vectors.i8")).ok()?.into_iter().map(|b| b as i8).collect();
    if dim == 0 || data.len() != ids.len() * dim {
        return None;
    }
    let v = Arc::new(Vectors { model: about["model"].as_str().unwrap_or("").to_string(), dim, ids, data });
    cache().lock().unwrap_or_else(|e| e.into_inner()).insert(dir, (stamp, v.clone()));
    Some(v)
}

/// The ids of the `n` pieces nearest `query` (already quantized), nearest first; ties by id so the order is stable.
pub fn nearest(v: &Vectors, query: &[i8], n: usize) -> Vec<(String, f32)> {
    if query.len() != v.dim || n == 0 {
        return Vec::new();
    }
    let mut all: Vec<(i32, usize)> = v.data.chunks(v.dim).enumerate().map(|(i, row)| (dot(row, query), i)).collect();
    all.sort_by(|a, b| b.0.cmp(&a.0).then(v.ids[a.1].cmp(&v.ids[b.1])));
    all.into_iter().take(n).map(|(s, i)| (v.ids[i].clone(), s as f32 / (127.0 * 127.0))).collect()
}

/// Reciprocal rank fusion of ranked lists of hits: each hit scores the sum of 1 / (RRF_K + rank) over the lists it is
/// in (rank from 1). Best first; ties by pack, then piece id, so the same lookup gives the same order (prompt cache).
pub fn fuse(lists: &[Vec<Hit>], n: usize) -> Vec<Hit> {
    let mut by: HashMap<(String, String), (f64, Hit)> = HashMap::new();
    for list in lists {
        for (r, h) in list.iter().enumerate() {
            let e = by.entry((h.pack.clone(), h.fact.id.clone())).or_insert((0.0, h.clone()));
            e.0 += 1.0 / (RRF_K + (r + 1) as f64);
        }
    }
    let mut out: Vec<(f64, Hit)> = by.into_values().collect();
    out.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.pack.cmp(&b.1.pack)).then(a.1.fact.id.cmp(&b.1.fact.id)));
    out.into_iter()
        .take(n)
        .map(|(s, mut h)| {
            h.score = s as f32;
            h
        })
        .collect()
}

/// About a pack's vectors, for the Library panel: the model and count, or null when it has none.
pub fn about(pack_dir: &Path) -> Value {
    std::fs::read_to_string(pack_dir.join("meaning").join("about.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

// ---------------------------------------------------------------- in the app

/// The embedding server, started only through the engine launcher (never spawned here).
pub(crate) fn engines() -> &'static crate::engine::Engines {
    static E: OnceLock<crate::engine::Engines> = OnceLock::new();
    E.get_or_init(|| crate::engine::Engines::on(crate::engine::platform()))
}

/// The model named in Settings, or None when meaning search is off (blank, the default).
pub fn model_of(cfg: &Value) -> Option<String> {
    cfg.get(SETTING).and_then(Value::as_str).map(str::trim).filter(|m| !m.is_empty()).map(str::to_string)
}

/// The embedding model, loaded on its own server if it isn't yet. None when meaning search is off or it can't load
/// (lookup then searches by keywords only, as before).
pub fn live(cfg: &Value) -> Option<Lamplight> {
    let model = model_of(cfg)?;
    let port = engines().start_embed(cfg, &model).ok()?;
    Some(Lamplight { port, model })
}

/// The meaning half of a lookup: the pieces nearest `query` in each pack that is on and has vectors from model `e`,
/// best first.
pub fn by_meaning(lib: &Path, cfg: &Value, query: &str, n: usize, e: &dyn Embedder) -> Vec<Hit> {
    let Ok(mut qv) = e.embed(&[query.to_string()]) else { return Vec::new() };
    let Some(qv) = qv.pop() else { return Vec::new() };
    let q = quantize(&qv);
    let model = e.model();
    let mut out = Vec::new();
    for p in crate::library::packs(lib).0.into_iter().filter(|p| crate::library::pack_on(cfg, &p.id)) {
        let Some(v) = load(&lib.join(&p.id)) else { continue };
        if v.model != model {
            continue;
        }
        out.extend(crate::library::hits_by_id(lib, &p, &nearest(&v, &q, n)));
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.pack.cmp(&b.pack)).then(a.fact.id.cmp(&b.fact.id)));
    out.truncate(n);
    out
}

/// A lookup: keyword search, blended with meaning search when `e` is given (reciprocal rank fusion). The best `n`
/// pieces, in a stable order.
pub fn search_with(lib: &Path, cfg: &Value, query: &str, n: usize, e: Option<&dyn Embedder>) -> Vec<Hit> {
    let Some(e) = e else { return crate::library::search(lib, cfg, query, n) };
    let words = crate::library::search(lib, cfg, query, n * 2);
    let meaning = by_meaning(lib, cfg, query, n * 2, e);
    if meaning.is_empty() {
        let mut w = words;
        w.truncate(n);
        return w;
    }
    fuse(&[words, meaning], n)
}

/// The lookup every caller uses: keywords only, unless Search by meaning names a model and some pack that is on has
/// vectors from it.
pub fn search(lib: &Path, cfg: &Value, query: &str, n: usize) -> Vec<Hit> {
    let wanted = model_of(cfg).is_some_and(|m| crate::library::packs(lib).0.iter().any(|p| crate::library::pack_on(cfg, &p.id) && about(&lib.join(&p.id))["model"] == json!(m)));
    match wanted.then(|| live(cfg)).flatten() {
        Some(e) => search_with(lib, cfg, query, n, Some(&e)),
        None => crate::library::search(lib, cfg, query, n),
    }
}

/// Builds one pack's meaning index with `e`, reporting progress as that pack's job.
pub fn build_pack(lib: &Path, id: &str, e: &dyn Embedder, today: &str) -> Result<Made, String> {
    let dir = lib.join(id);
    crate::library_get::say(id, "busy", "Reading the pack");
    let pieces = crate::library::pieces(&dir)?;
    build(&dir, &pieces, e, today, &mut |d, of| crate::library_get::say(id, "busy", &format!("Building its meaning index: {d} of {of} pieces")), &|| false)
}

/// POST /api/knowledge/packs/meaning {id}: builds a pack's meaning index in the background with the model in Search
/// by meaning. Local callers only. Also what a job queue job calls (curl to this route), so long builds can wait
/// their turn there.
pub fn post_meaning(b: &crate::Brain, c: &crate::Call) -> crate::Reply {
    if !c.local {
        return crate::Reply::err(403, "Only this computer can build knowledge packs.");
    }
    let id = c.body.as_ref().and_then(|v| v.get("id")).and_then(Value::as_str).unwrap_or("").to_string();
    let lib = crate::library::dir(&b.home);
    if !crate::library::valid_id(&id) || !lib.join(&id).join("pack.json").is_file() {
        return crate::Reply::err(400, "no such pack");
    }
    let cfg = b.cfg();
    if model_of(&cfg).is_none() {
        return crate::Reply::ok(json!({ "ok": false, "problems": ["Pick an embedding model in Settings > Tools > Search by meaning first."] }));
    }
    if crate::library_get::busy(&id) {
        return crate::Reply::ok(json!({ "ok": true, "id": id, "already": true }));
    }
    crate::library_get::say(&id, "busy", "Loading the embedding model");
    let job = id.clone();
    std::thread::spawn(move || {
        let Some(e) = live(&cfg) else {
            crate::library_get::say(&job, "failed", "The embedding model could not be loaded. Check the name in Search by meaning.");
            return;
        };
        let today = crate::agent::run_tools::ymd(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0));
        match build_pack(&lib, &job, &e, &today) {
            Ok(m) => crate::library_get::say(&job, "done", &format!("Meaning index ready: {} pieces.", m.count)),
            Err(x) => crate::library_get::say(&job, "failed", &x),
        }
    });
    crate::Reply::ok(json!({ "ok": true, "id": id }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::Fact;

    /// A fake model: a few words, each its own direction, so texts sharing a meaning word end up near each other.
    struct Words;
    impl Embedder for Words {
        fn model(&self) -> String {
            "fake-words".into()
        }
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            let dims = [["speed", "velocity", "fast"], ["acid", "ph", "base"], ["bridge", "beam", "load"]];
            Ok(texts.iter().map(|t| { let t = t.to_lowercase(); dims.iter().map(|w| w.iter().filter(|x| t.contains(*x)).count() as f32 + 0.01).collect() }).collect())
        }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ls-embed-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn hit(pack: &str, id: &str) -> Hit {
        Hit { fact: Fact { plugin: pack.into(), id: id.into(), topic: String::new(), title: id.into(), text: String::new(), patch: String::new(), source: String::new(), date: String::new(), licence: String::new() }, pack: pack.into(), pack_name: pack.into(), kind: "reference".into(), score: 0.0 }
    }

    #[test]
    fn vectors_are_built_loaded_and_searched_by_meaning() {
        let d = tmp("build");
        let pieces = vec![
            ("p1".to_string(), "Kinematics".to_string(), "How fast a body moves: its speed.".to_string()),
            ("p2".to_string(), "Acids".to_string(), "A low pH means an acid.".to_string()),
            ("p3".to_string(), "Beams".to_string(), "A beam carries a load across a bridge.".to_string()),
        ];
        let mut seen = vec![];
        let made = build(&d, &pieces, &Words, "2026-12-07", &mut |a, b| seen.push((a, b)), &|| false).unwrap();
        assert_eq!(made, Made { count: 3, dim: 3 });
        assert_eq!(seen.last(), Some(&(3, 3)));
        assert_eq!(about(&d)["model"], json!("fake-words"));
        let v = load(&d).unwrap();
        // "velocity" is not in any piece, but means what p1 says.
        let q = quantize(&Words.embed(&["velocity".into()]).unwrap()[0]);
        assert_eq!(nearest(&v, &q, 1)[0].0, "p1");
        let q = quantize(&Words.embed(&["what holds up a bridge".into()]).unwrap()[0]);
        assert_eq!(nearest(&v, &q, 1)[0].0, "p3");
        assert!(nearest(&v, &[1, 2], 3).is_empty(), "a vector of another size is never compared");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_stopped_build_keeps_the_old_vectors() {
        let d = tmp("stop");
        let one = vec![("a".to_string(), "Speed".to_string(), "speed".to_string())];
        build(&d, &one, &Words, "2026-12-06", &mut |_, _| {}, &|| false).unwrap();
        assert!(build(&d, &one, &Words, "2026-12-07", &mut |_, _| {}, &|| true).is_err());
        assert_eq!(about(&d)["built"], json!("2026-12-06"));
        assert!(!d.join("meaning.building").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn fusion_rewards_agreement_and_keeps_a_stable_order() {
        let words = vec![hit("phys", "a"), hit("phys", "b"), hit("chem", "c")];
        let meaning = vec![hit("phys", "b"), hit("chem", "d"), hit("phys", "a")];
        let f = fuse(&[words.clone(), meaning.clone()], 3);
        let ids: Vec<&str> = f.iter().map(|h| h.fact.id.as_str()).collect();
        // a and b are in both lists with ranks 1+3 and 2+1: b's sum is higher.
        assert_eq!(ids, vec!["b", "a", "d"]);
        assert_eq!(fuse(&[words, meaning], 3), f, "the same lookup gives the same order");
        // Equal scores: ordered by pack then id.
        let tie = fuse(&[vec![hit("z", "1")], vec![hit("a", "9")]], 2);
        assert_eq!(tie.iter().map(|h| h.pack.as_str()).collect::<Vec<_>>(), vec!["a", "z"]);
    }

    #[test]
    fn an_answer_with_vectors_out_of_order_is_put_back_in_order() {
        let v = json!({ "data": [ { "index": 1, "embedding": [0.0, 1.0] }, { "index": 0, "embedding": [1.0, 0.0] } ] });
        assert_eq!(vectors_of(&v, 2).unwrap(), vec![vec![1.0, 0.0], vec![0.0, 1.0]]);
        assert!(vectors_of(&v, 3).is_err());
        assert!(vectors_of(&json!({ "error": "no" }), 1).is_err());
    }

    #[test]
    fn a_lookup_blends_both_searches_and_falls_back_to_keywords() {
        let lib = tmp("lib");
        let meta = crate::library::Pack { id: "phys".into(), name: "Physics".into(), kind: "reference".into(), licence: "CC BY 4.0".into(), source: "test".into(), facts: 0, built: String::new() };
        let lines = vec![
            r#"{"id":"k1","title":"Kinematics","text":"How fast a body moves is its speed."}"#.to_string(),
            r#"{"id":"b1","title":"Bridges","text":"A beam carries a load."}"#.to_string(),
        ];
        crate::library::build(&lib, &meta, lines.into_iter(), "2026-12-07").unwrap();
        let cfg = json!({ "knowledgeLookup": true });
        // Keywords alone can't find "velocity".
        assert!(search_with(&lib, &cfg, "velocity", 3, None).is_empty());
        // No vectors yet: meaning search adds nothing and keywords still answer.
        assert_eq!(search_with(&lib, &cfg, "beam", 3, Some(&Words))[0].fact.id, "b1");
        let made = build_pack(&lib, "phys", &Words, "2026-12-07").unwrap();
        assert_eq!(made.count, 2);
        let got = search_with(&lib, &cfg, "velocity", 3, Some(&Words));
        assert_eq!(got[0].fact.id, "k1", "found by meaning");
        assert_eq!(got[0].pack_name, "Physics");
        // A pack ticked off is never searched, by either half.
        let off = json!({ "knowledgeLookup": true, "knowledgePacks": { "phys": false } });
        assert!(search_with(&lib, &off, "velocity", 3, Some(&Words)).is_empty());
        // Search by meaning blank: the plain lookup is keywords only and never starts a model.
        assert!(model_of(&cfg).is_none());
        assert!(search(&lib, &cfg, "velocity", 3).is_empty());
        let _ = std::fs::remove_dir_all(&lib);
    }
}
