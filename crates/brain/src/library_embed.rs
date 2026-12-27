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
// While it is being made it is `meaning.building`, with the same two files and progress.json, written after every batch,
// so a build that was stopped (the app closed, the computer restarted) carries on from its last batch.
//
// Vectors made by one model are never compared with another's: a pack built with a different model is searched by
// keywords only until it is rebuilt.

use crate::agent::meaning::{as_query, as_titled, gemma};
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

/// How many of an EmbeddingGemma vector's numbers are kept. The model is trained so that its first 256 stand alone
/// (English score 67.78, against 68.46 for all 768, says its card), and nine million passages then take 2.3 GB, not 7.
const GEMMA_KEPT: usize = 256;

/// The part of a model's vector that is stored: `quantize` scales it to length 1 again, as a cut vector needs.
fn stored<'a>(model: &str, v: &'a [f32]) -> &'a [f32] {
    if gemma(model) { &v[..v.len().min(GEMMA_KEPT)] } else { v }
}

/// Whether two names are one embedding model: a file's folder, its ending and how it is compressed don't matter, so an
/// index made elsewhere works with the copy on this computer.
pub fn same_model(a: &str, b: &str) -> bool {
    fn plain(m: &str) -> String {
        let m = m.trim().rsplit(['/', '\\']).next().unwrap_or("").to_lowercase();
        let m = m.strip_suffix(".gguf").unwrap_or(&m);
        let cut = m.rfind(['-', '.']).filter(|i| {
            let t = &m[i + 1..];
            matches!(t, "f16" | "bf16" | "f32") || (t.starts_with('q') && t[1..].starts_with(|c: char| c.is_ascii_digit()))
        });
        m[..cut.unwrap_or(m.len())].to_string()
    }
    a == b || plain(a) == plain(b)
}

/// Something that turns texts into vectors. `model` names it, so vectors from two models are never mixed.
pub trait Embedder {
    fn model(&self) -> String;
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String>;
    /// Whether the model still answers: after an error, whether it was the text's fault or the model is gone.
    fn up(&self) -> bool {
        true
    }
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
            let why = v["error"]["message"].as_str().map(|m| format!(": {m}")).unwrap_or_default();
            return Err(format!("the embedding model answered {status}{why}"));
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

/// What `build` made: the pieces with a vector, and the ones the model would not take, each with why (the first few).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Made {
    pub count: usize,
    pub dim: usize,
    pub skipped: usize,
    pub problems: Vec<String>,
}

/// The skipped pieces named in about.json and the finished message's detail.
const NAMED: usize = 20;
/// This many pieces refused in a row means the model is at fault, not the pieces.
const REFUSED_IN_A_ROW: usize = 3 * BATCH;
/// A refused piece is halved until it is taken or shorter than this, in characters.
const SHORTEST: usize = 200;

/// Where a build is, kept in meaning.building/progress.json after every batch.
#[derive(Debug, Clone, PartialEq)]
struct Progress {
    model: String,
    /// The pieces this was made from: a pack that changed starts over.
    pieces: String,
    of: usize,
    done: usize,
    made: Made,
}

/// A fingerprint of the pieces, in order (FNV-1a, 64 bits).
fn fingerprint(pieces: &[(String, String, String)]) -> String {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |b: u8| h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    for (id, title, text) in pieces {
        for part in [id, title, text] {
            part.bytes().for_each(&mut eat);
            eat(0xff);
        }
    }
    format!("{h:016x}")
}

fn read_progress(work: &Path) -> Option<Progress> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(work.join("progress.json")).ok()?).ok()?;
    let n = |k: &str| v[k].as_u64().map(|n| n as usize);
    let t = |k: &str| v[k].as_str().map(str::to_string);
    let problems = v["problems"].as_array()?.iter().filter_map(|p| p.as_str().map(str::to_string)).collect();
    Some(Progress { model: t("model")?, pieces: t("pieces")?, of: n("of")?, done: n("done")?, made: Made { count: n("count")?, dim: n("dim")?, skipped: n("skipped")?, problems } })
}

/// Written beside and moved over, so a crash leaves the last whole count.
fn write_progress(work: &Path, p: &Progress) -> std::io::Result<()> {
    let v = json!({ "model": p.model, "pieces": p.pieces, "of": p.of, "done": p.done, "count": p.made.count, "dim": p.made.dim, "skipped": p.made.skipped, "problems": p.made.problems });
    let next = work.join("progress.next");
    std::fs::write(&next, v.to_string())?;
    std::fs::rename(&next, work.join("progress.json"))
}

/// How far a stopped build of the pack at `pack_dir` got: { model, done, of }, or null when there is none.
pub fn stopped_at(pack_dir: &Path) -> Value {
    read_progress(&pack_dir.join("meaning.building")).map(|p| json!({ "model": p.model, "done": p.done, "of": p.of })).unwrap_or(Value::Null)
}

/// The vectors and ids of a stopped build, cut back to what progress.json counts (a crash can leave half a batch).
fn carry_on(work: &Path, p: &Progress) -> Option<String> {
    let f = std::fs::OpenOptions::new().write(true).open(work.join("vectors.i8")).ok()?;
    let bytes = (p.made.count * p.made.dim) as u64;
    if f.metadata().ok()?.len() < bytes {
        return None;
    }
    let ids: Vec<String> = std::fs::read_to_string(work.join("ids.txt")).ok()?.lines().take(p.made.count).map(|l| format!("{l}\n")).collect();
    if ids.len() < p.made.count {
        return None;
    }
    f.set_len(bytes).ok()?;
    Some(ids.concat())
}

/// One piece's vector, for a piece whose batch failed: tried alone, then its first half, and so on. Ok(Err) is a piece
/// the model won't take, with why; Err is a model that is gone.
fn alone(e: &dyn Embedder, text: &str) -> Result<Result<Vec<f32>, String>, String> {
    let mut text = text.to_string();
    loop {
        let why = match e.embed(std::slice::from_ref(&text)) {
            Ok(mut v) => return v.pop().map(Ok).ok_or_else(|| "the embedding model gave no vector".into()),
            Err(why) => why,
        };
        if !e.up() {
            return Err(why);
        }
        let half = text.chars().count() / 2;
        if half < SHORTEST {
            return Ok(Err(why));
        }
        text = text.chars().take(half).collect();
    }
}

/// A piece as the model is given it, cut to `MAX_CHARS`: the text alone for a model with its own place for the title.
fn piece_text(model: &str, title: &str, text: &str) -> String {
    let room = if gemma(model) { MAX_CHARS } else { MAX_CHARS.saturating_sub(title.encode_utf16().count() + 1) };
    as_titled(model, title, &crate::js::slice(text, room))
}

/// Makes the vectors for every piece of the pack at `pack_dir`, written into `meaning.building` and moved into place
/// when whole. `pieces` is (id, title, text), in the same order each time. `progress(done, of)` after each batch.
/// `stop()` or an error ends it early: the old vectors (if any) stay, and the next build with the same model and pieces
/// carries on from the last batch. A piece the model won't take is left out and counted, never the end of the build.
pub fn build(pack_dir: &Path, pieces: &[(String, String, String)], e: &dyn Embedder, today: &str, progress: &mut dyn FnMut(usize, usize), stop: &dyn Fn() -> bool) -> Result<Made, String> {
    let io = |e: std::io::Error| e.to_string();
    let work = pack_dir.join("meaning.building");
    let mut at = Progress { model: e.model(), pieces: fingerprint(pieces), of: pieces.len(), done: 0, made: Made::default() };
    let kept = read_progress(&work).filter(|p| p.model == at.model && p.pieces == at.pieces && p.done <= at.of && (!gemma(&p.model) || p.made.dim <= GEMMA_KEPT)).and_then(|p| carry_on(&work, &p).map(|ids| (p, ids)));
    let mut vec_file;
    let mut id_file;
    match kept {
        Some((p, ids)) => {
            at = p;
            std::fs::write(work.join("ids.txt"), ids).map_err(io)?;
            let more = |name: &str| std::fs::OpenOptions::new().append(true).open(work.join(name)).map_err(io);
            (vec_file, id_file) = (more("vectors.i8")?, more("ids.txt")?);
            progress(at.done, at.of);
        }
        None => {
            let _ = std::fs::remove_dir_all(&work);
            std::fs::create_dir_all(&work).map_err(io)?;
            vec_file = std::fs::File::create(work.join("vectors.i8")).map_err(io)?;
            id_file = std::fs::File::create(work.join("ids.txt")).map_err(io)?;
        }
    }
    let mut refused = 0usize;
    for chunk in pieces[at.done..].chunks(BATCH) {
        if stop() {
            return Err("stopped".into());
        }
        let texts: Vec<String> = chunk.iter().map(|(_, t, x)| piece_text(&at.model, t, x)).collect();
        // One bad piece fails its whole batch, so that batch is done again piece by piece.
        let vs: Vec<Result<Vec<f32>, String>> = match e.embed(&texts) {
            Ok(v) => v.into_iter().map(Ok).collect(),
            Err(why) if !e.up() => return Err(why),
            Err(_) => texts.iter().map(|t| alone(e, t)).collect::<Result<_, _>>()?,
        };
        let (mut bytes, mut ids) = (Vec::new(), String::new());
        for ((id, title, _), v) in chunk.iter().zip(vs) {
            let v = match v {
                Ok(v) => v,
                Err(why) => {
                    refused += 1;
                    if refused >= REFUSED_IN_A_ROW || (at.made.count == 0 && refused >= pieces.len().min(BATCH)) {
                        return Err(format!("the embedding model refused {refused} pieces in a row, the last because {why}"));
                    }
                    at.made.skipped += 1;
                    if at.made.problems.len() < NAMED {
                        at.made.problems.push(format!("{title} ({id}): {why}"));
                    }
                    continue;
                }
            };
            refused = 0;
            let v = stored(&at.model, &v);
            if at.made.dim == 0 {
                at.made.dim = v.len();
            } else if v.len() != at.made.dim {
                return Err(format!("the embedding model changed its vector size ({} then {})", at.made.dim, v.len()));
            }
            bytes.extend(quantize(v).iter().map(|x| *x as u8));
            ids.push_str(&id.replace(['\n', '\r'], " "));
            ids.push('\n');
            at.made.count += 1;
        }
        vec_file.write_all(&bytes).and_then(|_| id_file.write_all(ids.as_bytes())).map_err(io)?;
        at.done += chunk.len();
        write_progress(&work, &at).map_err(io)?;
        progress(at.done, at.of);
    }
    drop((vec_file, id_file));
    let Made { count, dim, skipped, problems } = at.made;
    std::fs::write(work.join("about.json"), json!({ "model": at.model, "dim": dim, "count": count, "skipped": skipped, "problems": problems, "built": today }).to_string()).map_err(io)?;
    let live = pack_dir.join("meaning");
    forget(&live);
    let _ = std::fs::remove_dir_all(&live);
    std::fs::rename(&work, &live).map_err(io)?;
    let _ = std::fs::remove_file(live.join("progress.json"));
    Ok(Made { count, dim, skipped, problems })
}

/// Brings the meaning index at `pack_dir` in line with `pieces`, all the pack's own as (id, title, text), after a few of
/// them changed: only pieces it has no vector for go through the model, and rows of pieces that are gone leave. A piece
/// is known by its id, so one whose text changes needs a new id. With no index yet, or one from another model, all of
/// it is made. A piece the model won't take is left out, as in `build`.
pub fn follow(pack_dir: &Path, pieces: &[(String, String, String)], e: &dyn Embedder, today: &str) -> Result<(), String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let model = e.model();
    let live = pack_dir.join("meaning");
    let Some(old) = load(pack_dir).filter(|v| same_model(&v.model, &model)) else {
        return build(pack_dir, pieces, e, today, &mut |_, _| {}, &|| false).map(|_| ());
    };
    let io = |e: std::io::Error| e.to_string();
    let wanted: HashMap<&str, usize> = pieces.iter().enumerate().map(|(i, p)| (p.0.as_str(), i)).collect();
    let mut have = std::collections::HashSet::new();
    let (mut ids, mut data) = (String::new(), Vec::<u8>::new());
    let mut gone = false;
    for (i, row) in old.data.chunks_exact(old.dim).enumerate() {
        let id = old.ids.get(i);
        if wanted.contains_key(id) && have.insert(id) {
            ids.push_str(id);
            ids.push('\n');
            data.extend(row.iter().map(|x| *x as u8));
        } else {
            gone = true;
        }
    }
    let new: Vec<&(String, String, String)> = pieces.iter().filter(|p| !have.contains(p.0.as_str())).collect();
    if new.is_empty() && !gone {
        return Ok(());
    }
    let mut count = have.len();
    for chunk in new.chunks(BATCH) {
        let texts: Vec<String> = chunk.iter().map(|(_, t, x)| piece_text(&model, t, x)).collect();
        let vs: Vec<Result<Vec<f32>, String>> = match e.embed(&texts) {
            Ok(v) => v.into_iter().map(Ok).collect(),
            Err(why) if !e.up() => return Err(why),
            Err(_) => texts.iter().map(|t| alone(e, t)).collect::<Result<_, _>>()?,
        };
        for ((id, _, _), v) in chunk.iter().zip(vs) {
            let Ok(v) = v else { continue };
            // An index made elsewhere can hold the whole vectors.
            let v = if v.len() == old.dim { &v[..] } else { stored(&model, &v) };
            if v.len() != old.dim {
                return Err(format!("the embedding model changed its vector size ({} then {})", old.dim, v.len()));
            }
            data.extend(quantize(v).iter().map(|x| *x as u8));
            ids.push_str(&id.replace(['\n', '\r'], " "));
            ids.push('\n');
            count += 1;
        }
    }
    let next = pack_dir.join("meaning.next");
    let _ = std::fs::remove_dir_all(&next);
    std::fs::create_dir_all(&next).map_err(io)?;
    std::fs::write(next.join("vectors.i8"), &data).map_err(io)?;
    std::fs::write(next.join("ids.txt"), &ids).map_err(io)?;
    std::fs::write(next.join("about.json"), json!({ "model": old.model, "dim": old.dim, "count": count, "built": today }).to_string()).map_err(io)?;
    std::fs::remove_dir_all(&live).map_err(io)?;
    std::fs::rename(&next, &live).map_err(io)?;
    forget(&live);
    Ok(())
}

/// A pack's vectors in memory.
pub struct Vectors {
    pub model: String,
    pub dim: usize,
    pub ids: Ids,
    pub data: Vec<i8>,
}

/// Every piece's id, in one text: millions of small strings of their own would take four times the memory.
#[derive(Debug, PartialEq)]
pub struct Ids {
    text: String,
    ends: Vec<usize>,
}

impl Ids {
    /// From ids.txt: one id a line.
    fn new(text: String) -> Ids {
        let mut ends: Vec<usize> = text.match_indices('\n').map(|(i, _)| i).collect();
        if !text.is_empty() && !text.ends_with('\n') {
            ends.push(text.len());
        }
        Ids { text, ends }
    }
    pub fn len(&self) -> usize {
        self.ends.len()
    }
    pub fn is_empty(&self) -> bool {
        self.ends.is_empty()
    }
    pub fn get(&self, i: usize) -> &str {
        let from = if i == 0 { 0 } else { self.ends[i - 1] + 1 };
        self.text[from..self.ends[i]].trim_end_matches('\r')
    }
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
    let ids = Ids::new(std::fs::read_to_string(dir.join("ids.txt")).ok()?);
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
    let cores = std::thread::available_parallelism().map_or(1, |c| c.get());
    nearest_on(v, query, n, cores.min(v.ids.len() / ROWS_A_THREAD + 1))
}

/// Fewer rows than this are not worth another thread.
const ROWS_A_THREAD: usize = 20_000;

/// `nearest` on `threads` threads. Each keeps only its best `n`; the answer is the same whatever the number.
fn nearest_on(v: &Vectors, query: &[i8], n: usize, threads: usize) -> Vec<(String, f32)> {
    use std::cmp::Reverse;
    // The largest is the best: the highest score, then the first id.
    let best = |first: usize, rows: &[i8]| {
        let mut top = std::collections::BinaryHeap::with_capacity(n + 1);
        for (i, row) in rows.chunks_exact(v.dim).enumerate() {
            let s = dot(row, query);
            if top.len() < n || top.peek().is_some_and(|Reverse((worst, _, _))| s >= *worst) {
                top.push(Reverse((s, Reverse(v.ids.get(first + i)), first + i)));
                if top.len() > n {
                    top.pop();
                }
            }
        }
        top.into_iter().map(|Reverse(t)| t).collect::<Vec<_>>()
    };
    let share = v.ids.len().div_ceil(threads.max(1)).max(1);
    let mut all = std::thread::scope(|s| {
        let parts: Vec<_> = v.data.chunks(share * v.dim).enumerate().map(|(k, rows)| s.spawn(move || best(k * share, rows))).collect();
        parts.into_iter().flat_map(|p| p.join().unwrap_or_default()).collect::<Vec<_>>()
    });
    all.sort_by(|a, b| b.cmp(a));
    all.truncate(n);
    all.into_iter().map(|(s, Reverse(id), _)| (id.to_string(), s as f32 / (127.0 * 127.0))).collect()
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
pub fn live(cfg: &Value) -> Option<Live> {
    let e = Live { cfg: cfg.clone(), model: model_of(cfg)? };
    e.up().then_some(e)
}

/// The app's embedding server with `model` in it. Memory and library search share the one server and may name different
/// models, so each call has it to itself and loads its own model first when the other's is in (or the engine stopped).
/// Without that, a long index build would go on with another model's vectors.
pub struct Live {
    pub cfg: Value,
    pub model: String,
}

impl Live {
    fn turn(&self) -> (std::sync::MutexGuard<'static, ()>, Result<Lamplight, String>) {
        static TURN: Mutex<()> = Mutex::new(());
        let turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        (turn, engines().start_embed(&self.cfg, &self.model).map(|port| Lamplight { port, model: self.model.clone() }))
    }
}

impl Embedder for Live {
    fn model(&self) -> String {
        self.model.clone()
    }
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        let (_turn, e) = self.turn();
        e?.embed(texts)
    }
    fn up(&self) -> bool {
        self.turn().1.is_ok()
    }
}

/// The meaning half of a lookup: the pieces nearest `query` in each pack that is on and has vectors from model `e`,
/// best first.
pub fn by_meaning(lib: &Path, cfg: &Value, query: &str, n: usize, e: &dyn Embedder) -> Vec<Hit> {
    let Ok(mut qv) = e.embed(&[as_query(&e.model(), query)]) else { return Vec::new() };
    let Some(qv) = qv.pop() else { return Vec::new() };
    let model = e.model();
    let q = quantize(stored(&model, &qv));
    // An index made elsewhere can hold the whole vectors.
    let whole = quantize(&qv);
    let mut out = Vec::new();
    // Pages looked up are searched apart (looked_up.rs).
    for p in crate::library::packs(lib).0.into_iter().filter(|p| crate::library::pack_on(cfg, &p.id) && p.kind != crate::looked_up::KIND) {
        let Some(v) = load(&lib.join(&p.id)) else { continue };
        if !same_model(&v.model, &model) {
            continue;
        }
        out.extend(crate::library::hits_by_id(lib, &p, &nearest(&v, if v.dim == q.len() { &q } else { &whole }, n)));
    }
    out.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.pack.cmp(&b.pack)).then(a.fact.id.cmp(&b.fact.id)));
    out.truncate(n);
    out
}

/// The pieces of one pack nearest `query`, best first; none when its vectors are another model's.
pub fn nearest_in(lib: &Path, p: &crate::library::Pack, query: &str, n: usize, e: &dyn Embedder) -> Vec<Hit> {
    let model = e.model();
    let Some(v) = load(&lib.join(&p.id)).filter(|v| same_model(&v.model, &model)) else { return Vec::new() };
    let Some(qv) = e.embed(&[as_query(&model, query)]).ok().and_then(|mut q| q.pop()) else { return Vec::new() };
    let kept = stored(&model, &qv);
    crate::library::hits_by_id(lib, p, &nearest(&v, &quantize(if v.dim == kept.len() { kept } else { &qv }), n))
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
    let mut all = fuse(&[words, meaning], 4 * n);
    // Meaning knows nothing of a code name or a version: the passage that has it still comes first.
    crate::library::Whole::new(query).first(&mut all);
    all.truncate(n);
    all
}

/// Whether Search by meaning names a model, and some pack that is on has vectors from it.
fn wanted(lib: &Path, cfg: &Value) -> bool {
    model_of(cfg).is_some_and(|m| crate::library::packs(lib).0.iter().any(|p| crate::library::pack_on(cfg, &p.id) && p.kind != crate::looked_up::KIND && about(&lib.join(&p.id))["model"].as_str().is_some_and(|x| same_model(x, &m))))
}

/// How near a question a fact and a passage must be to be about it, for a model this was measured on. Something is
/// always nearest, and scores from two models can't be compared, so a model with no entry here gets no such say.
///
/// - Facts, one line each: of 40 messages about nothing in the packs the nearest was 0.739, and right facts for 40
///   reworded questions ran from 0.702 to 0.870 (27 Dec 2026, docs/handoffs/lightwell-names-and-meaning.md).
/// - Passages of some 1,100 characters: 0.80 was measured by the Models project on Wikipedia (Dec 2026).
fn near_enough(model: &str) -> Option<(f32, f32)> {
    model.to_lowercase().contains("embeddinggemma-2").then_some((0.75, 0.80))
}

/// The facts and passages that are about `query` by their meaning, best first: `by_meaning` with the far ones left out.
pub fn meant(lib: &Path, cfg: &Value, query: &str, n: usize, e: &dyn Embedder) -> Vec<Hit> {
    let Some((fact, passage)) = near_enough(&e.model()) else { return Vec::new() };
    let mut hits = by_meaning(lib, cfg, query, n, e);
    hits.retain(|h| h.score >= if crate::library::holds_facts(lib, &h.pack) { fact } else { passage });
    hits
}

/// Below this the best fact found by its words is about something else, for the models in `near_enough`: right facts
/// so found came to 0.73 and more, and half the notes on 80 messages about nothing in the packs to less than 0.70.
const UNLIKE: f32 = 0.70;

/// Whether one of these facts could be about `query`, by its meaning; yes when that can't be told.
pub fn likely(query: &str, facts: &[Hit], e: &dyn Embedder) -> bool {
    let model = e.model();
    if near_enough(&model).is_none() {
        return true;
    }
    let texts: Vec<String> = std::iter::once(as_query(&model, query)).chain(facts.iter().map(|h| piece_text(&model, &h.fact.title, &h.fact.text))).collect();
    let Ok(v) = e.embed(&texts) else { return true };
    let v: Vec<Vec<i8>> = v.iter().map(|v| quantize(stored(&model, v))).collect();
    v[1..].iter().any(|f| dot(f, &v[0]) as f32 / (127.0 * 127.0) >= UNLIKE)
}

/// What a message's lookup asks of the meaning model.
pub trait Near {
    /// See `meant`.
    fn meant(&self, query: &str) -> Vec<Hit>;
    /// See `likely`.
    fn likely(&self, query: &str, facts: &[Hit]) -> bool;
}

/// The app's own model, waited on until `until`: the first question after a start goes by words alone while it loads.
pub struct Within<'a> {
    pub lib: &'a Path,
    pub cfg: &'a Value,
    pub n: usize,
    pub until: std::time::Instant,
}

impl Within<'_> {
    fn left(&self) -> Duration {
        self.until.saturating_duration_since(std::time::Instant::now())
    }
}

impl Near for Within<'_> {
    fn meant(&self, query: &str) -> Vec<Hit> {
        meant_within(self.lib, self.cfg, query, self.n, self.left())
    }
    fn likely(&self, query: &str, facts: &[Hit]) -> bool {
        let (query, facts) = (query.to_string(), facts.to_vec());
        within(self.lib, self.cfg, self.left(), move |e| likely(&query, &facts, e)).unwrap_or(true)
    }
}

/// `meant` with the app's own model, or nothing when that takes longer than `wait`.
pub fn meant_within(lib: &Path, cfg: &Value, query: &str, n: usize, wait: Duration) -> Vec<Hit> {
    let (at, with, query) = (lib.to_path_buf(), cfg.clone(), query.to_string());
    within(lib, cfg, wait, move |e| meant(&at, &with, &query, n, e)).unwrap_or_default()
}

/// What `ask` gets from the app's own model, if Search by meaning is set up and it answers in time.
fn within<T: Send + 'static>(lib: &Path, cfg: &Value, wait: Duration, ask: impl FnOnce(&Live) -> T + Send + 'static) -> Option<T> {
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
    // One at a time: while the model loads, questions don't pile up behind it.
    static BUSY: AtomicBool = AtomicBool::new(false);
    struct Free;
    impl Drop for Free {
        fn drop(&mut self) {
            BUSY.store(false, SeqCst);
        }
    }
    if wait.is_zero() || !model_of(cfg).is_some_and(|m| near_enough(&m).is_some()) || !wanted(lib, cfg) || BUSY.swap(true, SeqCst) {
        return None;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let cfg = cfg.clone();
    std::thread::spawn(move || {
        let free = Free;
        let got = live(&cfg).map(|e| ask(&e));
        // Free before the answer is out, or the message's next question would find it busy.
        drop(free);
        let _ = tx.send(got);
    });
    rx.recv_timeout(wait).ok().flatten()
}

/// The lookup every caller uses: keywords only, unless Search by meaning names a model and some pack that is on has
/// vectors from it.
pub fn search(lib: &Path, cfg: &Value, query: &str, n: usize) -> Vec<Hit> {
    match wanted(lib, cfg).then(|| live(cfg)).flatten() {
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

/// What the Library says of a finished build.
fn said(m: &Made) -> String {
    match m.skipped {
        0 => format!("Meaning index ready: {} pieces.", m.count),
        n => format!("Meaning index ready: {} pieces. {n} left out because the model would not take them; first: {}", m.count, m.problems.first().map(String::as_str).unwrap_or("")),
    }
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
            Ok(m) => crate::library_get::say(&job, "done", &said(&m)),
            Err(x) => crate::library_get::say(&job, "failed", &format!("{x}. What is done is kept; building again carries on from there.")),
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
        Hit { fact: Fact { plugin: pack.into(), id: id.into(), topic: String::new(), title: id.into(), text: String::new(), patch: String::new(), source: String::new(), date: String::new(), licence: String::new(), ..Fact::default() }, pack: pack.into(), pack_name: pack.into(), kind: "reference".into(), score: 0.0 }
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
        assert_eq!(made, Made { count: 3, dim: 3, skipped: 0, problems: vec![] });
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

    /// A model that turns "at 40" into the direction 40 degrees round.
    struct Round(&'static str);
    impl Embedder for Round {
        fn model(&self) -> String {
            self.0.into()
        }
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            let turn = |t: &String| t.rsplit("at ").next().and_then(|n| n.trim_end_matches('.').parse::<f32>().ok()).unwrap_or(180.0).to_radians();
            Ok(texts.iter().map(|t| vec![turn(t).cos(), turn(t).sin()]).collect())
        }
    }

    #[test]
    fn only_what_is_near_enough_is_meant_and_a_fact_needs_less_than_a_passage() {
        let lib = tmp("meant");
        let ids = |model| {
            let e = Round(model);
            for id in ["m-facts", "pages"] {
                let meta = crate::library::Pack::from_json(&json!({ "id": id, "name": id, "kind": "yours" })).unwrap();
                let lines = [30, 38, 50].map(|n| json!({ "id": format!("{id}{n}"), "title": "Osk", "text": format!("Osk at {n}") }).to_string());
                crate::library::build(&lib, &meta, lines.into_iter(), "2026-12-27").unwrap();
                let pieces = crate::library::pieces(&lib.join(id)).unwrap();
                build(&lib.join(id), &pieces, &e, "2026-12-27", &mut |_, _| {}, &|| false).unwrap();
            }
            std::fs::write(lib.join("m-facts").join("facts.jsonl"), "").unwrap();
            meant(&lib, &json!({}), "at 0", 9, &e).into_iter().map(|h| h.fact.id).collect::<Vec<_>>()
        };
        // cos 30 is 0.87, cos 38 is 0.79 and cos 50 is 0.64.
        assert_eq!(ids("google/embeddinggemma-2-Q8_0.gguf"), ["m-facts30", "pages30", "m-facts38"]);
        assert!(ids("fake-words").is_empty(), "no cut-off is known for this model");
        let at = |n| Hit { fact: Fact { title: "Osk".into(), text: format!("Osk at {n}"), ..Fact::default() }, ..hit("m", "x") };
        let e = Round("embeddinggemma-2");
        assert!(likely("at 0", &[at(60), at(44)], &e) && !likely("at 0", &[at(60), at(47)], &e));
        assert!(likely("at 0", &[at(60)], &Round("fake-words")), "it can't tell");
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_stopped_build_keeps_the_old_vectors() {
        let d = tmp("stop");
        let one = vec![("a".to_string(), "Speed".to_string(), "speed".to_string())];
        build(&d, &one, &Words, "2026-12-06", &mut |_, _| {}, &|| false).unwrap();
        assert!(build(&d, &one, &Words, "2026-12-07", &mut |_, _| {}, &|| true).is_err());
        assert_eq!(about(&d)["built"], json!("2026-12-06"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A model that refuses long texts and any text with "bad" in it, counts what it is asked, and can go away.
    struct Fussy {
        asked: std::cell::RefCell<Vec<String>>,
        gone_after: usize,
    }
    impl Embedder for Fussy {
        fn model(&self) -> String {
            "fussy".into()
        }
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            if self.asked.borrow().len() >= self.gone_after {
                return Err("isn't answering".into());
            }
            if texts.iter().any(|t| t.contains("bad") || t.chars().count() > 1000) {
                return Err("answered 500: input is too large to process".into());
            }
            self.asked.borrow_mut().extend(texts.iter().cloned());
            Ok(texts.iter().map(|t| vec![t.len() as f32, 1.0]).collect())
        }
        fn up(&self) -> bool {
            self.asked.borrow().len() < self.gone_after
        }
    }

    #[test]
    fn a_stopped_build_carries_on_and_a_bad_piece_is_left_out() {
        let d = tmp("resume");
        let mut pieces: Vec<(String, String, String)> = (0..100).map(|i| (format!("p{i}"), format!("Piece {i}"), "text ".repeat(i % 7 + 1))).collect();
        pieces[40].2 = "bad".into();
        pieces[50].2 = "x".repeat(1500);
        let whole = tmp("whole");
        let never = || Fussy { asked: Default::default(), gone_after: usize::MAX };
        let made = build(&whole, &pieces, &never(), "t", &mut |_, _| {}, &|| false).unwrap();
        assert_eq!((made.count, made.skipped), (99, 1), "a long piece is shortened, a bad one left out");
        assert!(made.problems[0].starts_with("Piece 40 (p40): answered 500"), "{:?}", made.problems);
        let v = load(&whole).unwrap();
        assert_eq!((v.ids.get(39), v.ids.get(40), v.ids.get(98)), ("p39", "p41", "p99"));

        // Gone after two batches: the third fails, and what was done is kept.
        let e = Fussy { asked: Default::default(), gone_after: 63 };
        assert_eq!(build(&d, &pieces, &e, "t", &mut |_, _| {}, &|| false), Err("isn't answering".into()));
        assert_eq!(stopped_at(&d), json!({ "model": "fussy", "done": 64, "of": 100 }));
        assert!(about(&d).is_null());
        // A crash in the middle of a batch leaves more than progress.json counts.
        for (f, more) in [("vectors.i8", "zzz"), ("ids.txt", "half")] {
            std::fs::OpenOptions::new().append(true).open(d.join("meaning.building").join(f)).unwrap().write_all(more.as_bytes()).unwrap();
        }
        let e = never();
        let mut seen = vec![];
        assert_eq!(build(&d, &pieces, &e, "t", &mut |a, _| seen.push(a), &|| false).unwrap(), made);
        assert_eq!((seen, e.asked.borrow().len()), (vec![64, 96, 100], 36), "only what was left is asked");
        let (a, b) = (load(&d).unwrap(), load(&whole).unwrap());
        assert!(a.ids == b.ids && a.data == b.data, "the same index as one made in one go");
        assert!(stopped_at(&d).is_null());

        // Another set of pieces starts over; a model that takes nothing fails instead of leaving everything out.
        let e = Fussy { asked: Default::default(), gone_after: 32 };
        assert!(build(&d, &pieces[..40], &e, "t", &mut |_, _| {}, &|| false).is_err());
        let e = never();
        build(&d, &pieces[..39], &e, "t", &mut |_, _| {}, &|| false).unwrap();
        assert_eq!(e.asked.borrow().len(), 39);
        let bad: Vec<_> = (0..200).map(|i| (format!("b{i}"), "B".to_string(), "bad".to_string())).collect();
        let why = build(&d, &bad, &never(), "t", &mut |_, _| {}, &|| false).unwrap_err();
        assert!(why.contains("refused 32 pieces in a row"), "{why}");
        assert_eq!(about(&d)["count"], json!(39), "the old index stays");
        for d in [d, whole] {
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    #[test]
    fn many_threads_find_what_one_sort_finds() {
        // Few different scores, so equal ones have to come in the order of their ids.
        let (dim, n) = (8, 5000);
        let data: Vec<i8> = (0..dim * n).map(|i| ((i * i / 7) % 5) as i8 - 2).collect();
        let v = Vectors { model: "m".into(), dim, ids: Ids::new((0..n).map(|i| format!("p{}\n", (i * 37) % n)).collect()), data };
        let q = [3i8, -1, 2, 0, 1, -2, 1, 3];
        let mut all: Vec<(i32, String)> = (0..n).map(|i| (dot(&v.data[i * dim..(i + 1) * dim], &q), v.ids.get(i).to_string())).collect();
        all.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        for (threads, take) in [(1, 40), (3, 40), (4, 1), (7, 6000)] {
            let got: Vec<String> = nearest_on(&v, &q, take, threads).into_iter().map(|x| x.0).collect();
            assert_eq!(got, all.iter().take(take).map(|x| x.1.clone()).collect::<Vec<_>>(), "{threads} threads");
        }
    }

    #[test]
    fn a_models_name_holds_whatever_its_folder_and_compression() {
        for m in ["embeddinggemma-2-Q8_0.gguf", "C:\\models\\embeddinggemma-2-BF16.gguf", "/m/EmbeddingGemma-2.Q4_K_M.gguf", "google/embeddinggemma-2"] {
            assert!(same_model(m, "embeddinggemma-2"), "{m}");
        }
        assert!(!same_model("embeddinggemma-300m", "embeddinggemma-2"));
        assert!(!same_model("Qwen3-Embedding-0.6B-Q8_0.gguf", "Qwen3-Embedding-4B-Q8_0.gguf"));
        assert!(!same_model("nomic-embed-text-v1.5", "nomic-embed-text-v1"));
    }

    /// Gives 768 numbers a text, the first 256 by its meaning and the rest noise, and remembers what it was given.
    struct Gemma(std::cell::RefCell<Vec<String>>);
    impl Embedder for Gemma {
        fn model(&self) -> String {
            "/m/embeddinggemma-2-Q8_0.gguf".into()
        }
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            self.0.borrow_mut().extend(texts.iter().cloned());
            Ok(Words.embed(texts)?.into_iter().map(|w| (0..768).map(|i| if i < 256 { w[i % 3] } else { 5.0 }).collect()).collect())
        }
    }

    #[test]
    fn embeddinggemma_is_given_its_words_and_keeps_256_numbers() {
        let lib = tmp("gemma");
        let meta = crate::library::Pack { id: "phys".into(), name: "Physics".into(), kind: "reference".into(), licence: String::new(), source: String::new(), facts: 0, built: String::new() };
        let lines = [r#"{"id":"k1","title":"Kinematics","text":"How fast a body moves."}"#, r#"{"id":"b1","title":"Bridges","text":"A beam carries a load."}"#];
        crate::library::build(&lib, &meta, lines.iter().map(|l| l.to_string()), "d").unwrap();
        let e = Gemma(Default::default());
        assert_eq!(build_pack(&lib, "phys", &e, "d").unwrap().dim, 256);
        assert!(e.0.borrow().contains(&"title: Kinematics | text: How fast a body moves.".to_string()), "{:?}", e.0.borrow());
        assert_eq!(by_meaning(&lib, &json!({}), "velocity", 1, &e)[0].fact.id, "k1");
        assert_eq!(e.0.borrow().last().unwrap(), "task: search result | query: velocity");
        // An index made elsewhere: the model's plain name, and every number.
        let dir = lib.join("phys").join("meaning");
        let whole: Vec<u8> = e.embed(&["fast".into(), "beam".into()]).unwrap().iter().flat_map(|v| quantize(v)).map(|x| x as u8).collect();
        std::fs::write(dir.join("vectors.i8"), whole).unwrap();
        std::fs::write(dir.join("ids.txt"), "k1\nb1\n").unwrap();
        forget(&dir);
        std::fs::write(dir.join("about.json"), r#"{"model":"embeddinggemma-2","dim":768,"count":2}"#).unwrap();
        assert_eq!(by_meaning(&lib, &json!({}), "bridge", 1, &e)[0].fact.id, "b1");
        let _ = std::fs::remove_dir_all(&lib);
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
