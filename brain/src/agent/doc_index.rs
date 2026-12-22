//! Semantic document search (doc-index.js) and "Live document index" (doc-more.js DocWatcher): with "Read and search
//! documents" and its meaning search on, find_in_documents also finds files that mean what was asked in other words.
//!
//! How: while the app is idle (never in the Gaming session), the housekeeping round (hk_brain.rs `tick`) reads the
//! documents in the folders the assistant may read, cuts their words into pieces of about 1,200 letters and asks the
//! Memory slot's embedding model (meaning.rs) for each piece's vector. A search turns the question into a vector the
//! same way and takes the pieces closest to it.
//!
//! On disk, as Bob keeps it (inn/bob/doc-index.json): { v: 1, model, files: { path: { k: "size:mtime", p: [[start,
//! length, vector]] } }, lastFull }, each vector squeezed to one signed byte a number and written as base64. Never the
//! words themselves: a snippet is read from the file when it is found. Files that changed are done again, files that
//! are gone are dropped once a whole walk got through, secret files are never read. Turning the switch off deletes the
//! file. Nothing is sent anywhere.
//!
//! The index is held in memory once read (it can be tens of megabytes), one per data folder.
//!
//! With Live document index on, the system's own file-change notes (the notify crate: inotify, FSEvents,
//! ReadDirectoryChangesW) say which documents were saved, added or deleted, and those are read again about 20 seconds
//! later instead of at the next idle round. A folder the system can't listen to (some network drives) is left to the
//! idle round.

use super::doc_text::DOC_EXT;
use super::meaning::{as_doc, Embed};
use super::my_docs::{self, Walked, TEXT_EXT};
use super::run_tools::{is_inside, is_sensitive_in};
use crate::js;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// doc-index.js INDEX.
const FILES: usize = 3000;
const PIECES_PER_FILE: usize = 40;
const PIECE: usize = 1200;
const OVERLAP: usize = 200;
const PER_RUN: usize = 150;
const RUN: Duration = Duration::from_secs(90);
const BATCH: usize = 16;
const HITS: usize = 8;
const MIN_SCORE: f64 = 0.45;
/// How many files one walk looks at, and for how long.
const WALK_FILES: usize = 20_000;
const WALK: Duration = Duration::from_secs(60);
/// refreshFiles max: changed files read again in one go.
const REFRESH: usize = 20;

/// docFreshOn.
pub fn fresh_on(cfg: &Value) -> bool {
    cfg.get("docFresh") == Some(&Value::Bool(true)) && my_docs::meaning_on(cfg)
}

/// housekeeping.js docRoots: the folders the assistant may read, without the app's own.
pub fn doc_roots(cfg: &Value) -> Vec<PathBuf> {
    let inn = cfg.get("innDir").and_then(Value::as_str).unwrap_or("");
    my_docs::read_roots(cfg).into_iter().filter(|r| r != inn).map(PathBuf::from).collect()
}

/// pieces: where each piece starts and how long it is, in UTF-16 units. They overlap a little, so a sentence cut in
/// two is whole in one of them.
fn pieces(s: &[u16]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let blank = |a: usize, b: usize| js::trim(&String::from_utf16_lossy(&s[a..b])).encode_utf16().count();
    if s.is_empty() || blank(0, s.len()) == 0 {
        return out;
    }
    let mut at = 0;
    while at < s.len() && out.len() < PIECES_PER_FILE {
        let mut end = s.len().min(at + PIECE);
        if end < s.len() {
            // End on a space.
            if let Some(sp) = s[..=end].iter().rposition(|c| *c == u16::from(b' ')).filter(|sp| *sp > at + PIECE / 2) {
                end = sp;
            }
        }
        if blank(at, end) >= 20 {
            out.push((at, end - at));
        }
        if end >= s.len() {
            break;
        }
        at = (at + 1).max(end.saturating_sub(OVERLAP));
    }
    out
}

/// squeeze: a vector made one long, then one signed byte a number.
fn squeeze(v: &[f64]) -> Vec<i8> {
    let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    let n = if n == 0.0 || n.is_nan() { 1.0 } else { n };
    v.iter().map(|x| js::round(x / n * 127.0).clamp(-127.0, 127.0) as i8).collect()
}

/// alike: how close a question's vector and a stored piece are, from -1 to 1.
fn alike(q: &[f64], b: &[i8]) -> f64 {
    let (mut d, mut n) = (0.0, 0.0);
    for (x, y) in q.iter().zip(b) {
        d += x * f64::from(*y);
        n += x * x;
    }
    if n > 0.0 { d / (n.sqrt() * 127.0) } else { 0.0 }
}

#[derive(Clone, Debug, PartialEq)]
struct Piece {
    at: usize,
    len: usize,
    vec: Vec<i8>,
}

#[derive(Clone, Debug, Default)]
struct Indexed {
    key: String,
    pieces: Vec<Piece>,
}

#[derive(Clone, Debug, Default)]
struct Data {
    model: String,
    files: BTreeMap<String, Indexed>,
    last_full: f64,
}

impl Data {
    fn read(file: &Path) -> Data {
        let v: Value = std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let mut d = Data { model: v.get("model").and_then(Value::as_str).unwrap_or("").to_string(), last_full: v.get("lastFull").and_then(Value::as_f64).unwrap_or(0.0), ..Data::default() };
        for (f, x) in v.get("files").and_then(Value::as_object).into_iter().flatten() {
            let pieces = x.get("p").and_then(Value::as_array).into_iter().flatten().filter_map(|p| {
                let vec = crate::crypto::base64_decode(p.get(2)?.as_str()?).into_iter().map(|b| b as i8).collect();
                Some(Piece { at: p.get(0)?.as_u64()? as usize, len: p.get(1)?.as_u64()? as usize, vec })
            });
            d.files.insert(f.clone(), Indexed { key: x.get("k").and_then(Value::as_str).unwrap_or("").to_string(), pieces: pieces.collect() });
        }
        d
    }

    fn save(&self, file: &Path) {
        let mut files = Map::new();
        for (f, x) in &self.files {
            let p: Vec<Value> = x.pieces.iter().map(|p| json!([p.at, p.len, crate::voice::base64(&p.vec.iter().map(|b| *b as u8).collect::<Vec<u8>>())])).collect();
            files.insert(f.clone(), json!({ "k": x.key, "p": p }));
        }
        let _ = crate::saving::save_json(file, &json!({ "v": 1, "model": self.model, "files": files, "lastFull": js::num(self.last_full) }), 0);
    }
}

/// One data folder's index: held once read, and what is going on with it.
#[derive(Default)]
struct Slot {
    data: Mutex<Option<Data>>,
    building: AtomicBool,
    stop: AtomicBool,
    /// Counts the times the index was deleted: work begun before that is not saved after it.
    cleared: AtomicU64,
}

fn slot(data_dir: &Path) -> Arc<Slot> {
    static S: OnceLock<Mutex<HashMap<PathBuf, Arc<Slot>>>> = OnceLock::new();
    S.get_or_init(Default::default).lock().unwrap().entry(data_dir.to_path_buf()).or_default().clone()
}

fn file_of(data_dir: &Path) -> PathBuf {
    data_dir.join("doc-index.json")
}

impl Slot {
    /// DocIndex.load, then `f` on it: another model's index starts again.
    fn with<R>(&self, data_dir: &Path, model: Option<&str>, f: impl FnOnce(&mut Data) -> R) -> R {
        let mut held = self.data.lock().unwrap();
        let d = held.get_or_insert_with(|| Data::read(&file_of(data_dir)));
        if let Some(m) = model {
            if !d.model.is_empty() && d.model != m {
                *d = Data::default();
            }
            d.model = m.to_string();
        }
        f(d)
    }
}

/// Holds `building` while an update runs.
struct Building<'a>(&'a Slot);

impl<'a> Building<'a> {
    fn begin(s: &'a Slot) -> Option<Building<'a>> {
        (!s.building.swap(true, Ordering::SeqCst)).then_some(Building(s))
    }
}

impl Drop for Building<'_> {
    fn drop(&mut self) {
        self.0.building.store(false, Ordering::SeqCst);
    }
}

/// What the index needs of the settings.
pub struct Docs<'a> {
    pub cfg: &'a Value,
    pub config_file: &'a Path,
    pub data_dir: &'a Path,
}

/// What an update did.
#[derive(Debug, Default, PartialEq)]
pub struct Did {
    pub added: usize,
    pub dropped: usize,
    /// Files still to do next time.
    pub left: usize,
    /// Another update was running, so nothing was done.
    pub busy: bool,
}

fn stamp_of(m: &std::fs::Metadata) -> String {
    my_docs::stamp(m)
}

/// The pieces of one file with their vectors. None when the embedding model gave nothing.
fn embed_file(cfg: &Value, file: &Path, meta: &std::fs::Metadata, model: &str, embed: &Embed) -> Option<Vec<Piece>> {
    let text: Vec<u16> = my_docs::read_words(cfg, file, meta).encode_utf16().collect();
    let mut out = Vec::new();
    for part in pieces(&text).chunks(BATCH) {
        let words: Vec<String> = part.iter().map(|(at, len)| as_doc(model, &js::squash_space(&String::from_utf16_lossy(&text[*at..at + len])))).collect();
        let got = embed(&words)?;
        out.extend(part.iter().zip(got).filter(|(_, v)| !v.is_empty()).map(|((at, len), v)| Piece { at: *at, len: *len, vec: squeeze(&v) }));
    }
    Some(out)
}

/// DocIndex.fill: the index brought up to date with `roots`. New and changed files are read and embedded (at most 150
/// files or 90 seconds a go), files that are gone are dropped once a whole walk got through.
pub fn fill(p: &Docs, roots: &[PathBuf], embed: &Embed, model: &str, now: f64) -> Did {
    let s = slot(p.data_dir);
    let Some(_building) = Building::begin(&s) else { return Did { busy: true, ..Did::default() } };
    s.stop.store(false, Ordering::SeqCst);
    let cleared = s.cleared.load(Ordering::SeqCst);
    let start = Instant::now();
    let have: HashMap<String, String> = s.with(p.data_dir, Some(model), |d| d.files.iter().map(|(f, x)| (f.clone(), x.key.clone())).collect());
    let mut seen: HashSet<String> = HashSet::new();
    let mut todo: Vec<(PathBuf, String, std::fs::Metadata)> = Vec::new();
    let want: Vec<&str> = DOC_EXT.iter().chain(TEXT_EXT).copied().collect();
    let ended = my_docs::walk_files(&|f| is_sensitive_in(p.cfg, p.config_file, f), roots, &want, WALK_FILES, WALK, &s.stop, &mut |file, meta| {
        // The rest stay out, so the index keeps its size.
        if seen.len() >= FILES {
            return Some("cap");
        }
        let name = js::ps(file);
        let key = stamp_of(meta);
        if have.get(&name) != Some(&key) {
            todo.push((file.to_path_buf(), key, meta.clone()));
        }
        seen.insert(name);
        None
    });
    let whole = matches!(ended, Walked { stopped: "" | "cap", .. });
    let same = |s: &Slot| s.cleared.load(Ordering::SeqCst) == cleared;
    let mut did = Did::default();
    if whole && same(&s) {
        did.dropped = s.with(p.data_dir, None, |d| {
            let before = d.files.len();
            d.files.retain(|f, _| seen.contains(f));
            before - d.files.len()
        });
    }
    for (file, key, meta) in &todo {
        if s.stop.load(Ordering::SeqCst) || !same(&s) || did.added >= PER_RUN || start.elapsed() > RUN {
            break;
        }
        let Some(pieces) = embed_file(p.cfg, file, meta, model, embed) else { break };
        if !same(&s) {
            break;
        }
        s.with(p.data_dir, None, |d| d.files.insert(js::ps(file), Indexed { key: key.clone(), pieces }));
        did.added += 1;
    }
    did.left = todo.len() - did.added;
    if same(&s) {
        s.with(p.data_dir, None, |d| {
            let first = d.last_full == 0.0;
            if whole && did.left == 0 {
                d.last_full = now;
            }
            if did.added + did.dropped > 0 || (first && d.last_full > 0.0 && !d.files.is_empty()) {
                d.save(&file_of(p.data_dir));
            }
        });
    }
    did
}

/// DocIndex.refreshFiles: just these files, read again now, or dropped when they are gone, can't be read any more or
/// left the folders the assistant may read.
pub fn refresh(p: &Docs, files: &[PathBuf], embed: &Embed, model: &str) -> Did {
    let s = slot(p.data_dir);
    let Some(_building) = Building::begin(&s) else { return Did { busy: true, ..Did::default() } };
    let cleared = s.cleared.load(Ordering::SeqCst);
    let roots = my_docs::read_roots(p.cfg);
    let mut did = Did::default();
    let mut seen: HashSet<&PathBuf> = HashSet::new();
    for file in files.iter().filter(|f| seen.insert(f)).take(REFRESH) {
        let name = js::ps(file);
        let ext = super::doc_text::ext_of(&name);
        let known = DOC_EXT.iter().chain(TEXT_EXT).any(|e| *e == ext);
        let meta = std::fs::metadata(file).ok().filter(|m| m.is_file() && known && roots.iter().any(|r| is_inside(Path::new(r), file)) && !is_sensitive_in(p.cfg, p.config_file, file));
        let had = s.with(p.data_dir, Some(model), |d| d.files.get(&name).map(|x| x.key.clone()));
        let Some(meta) = meta else {
            if had.is_some() {
                s.with(p.data_dir, None, |d| d.files.remove(&name));
                did.dropped += 1;
            }
            continue;
        };
        let key = stamp_of(&meta);
        if had.as_ref() == Some(&key) {
            continue;
        }
        let Some(pieces) = embed_file(p.cfg, file, &meta, model, embed) else { break };
        if s.cleared.load(Ordering::SeqCst) != cleared {
            return did;
        }
        s.with(p.data_dir, None, |d| d.files.insert(name, Indexed { key, pieces }));
        did.added += 1;
    }
    if did.added + did.dropped > 0 && s.cleared.load(Ordering::SeqCst) == cleared {
        s.with(p.data_dir, None, |d| d.save(&file_of(p.data_dir)));
    }
    did
}

/// DocIndex.view: how many files and pieces are in, whether an update runs, and when everything was last in.
pub fn view(data_dir: &Path) -> Value {
    let s = slot(data_dir);
    let building = s.building.load(Ordering::SeqCst);
    s.with(data_dir, None, |d| json!({ "files": d.files.values().filter(|f| !f.pieces.is_empty()).count(), "pieces": d.files.values().map(|f| f.pieces.len()).sum::<usize>(), "building": building, "lastFull": js::num(d.last_full) }))
}

/// housekeeping.js forgetDocIndex: the switch went off, so the index goes and an update running now stops.
pub fn clear(data_dir: &Path) {
    let s = slot(data_dir);
    s.stop.store(true, Ordering::SeqCst);
    let mut held = s.data.lock().unwrap();
    s.cleared.fetch_add(1, Ordering::SeqCst);
    *held = None;
    let _ = std::fs::remove_file(file_of(data_dir));
}

/// housekeeping.js pause: the user is back, so an idle update stops after the file it is on.
pub fn pause(data_dir: &Path) {
    slot(data_dir).stop.store(true, Ordering::SeqCst);
}

/// An update is running now.
pub fn building(data_dir: &Path) -> bool {
    slot(data_dir).building.load(Ordering::SeqCst)
}

/// A file that means what was asked: the piece closest to the question.
#[derive(Debug, Clone, PartialEq)]
pub struct Near {
    pub file: PathBuf,
    pub at: usize,
    pub len: usize,
    pub score: f64,
}

/// Whether anything is indexed yet.
pub fn has_pieces(data_dir: &Path) -> bool {
    slot(data_dir).with(data_dir, None, |d| d.files.values().any(|f| !f.pieces.is_empty()))
}

/// The model the index was made with (housekeeping.js docsByMeaning asks with that one).
pub fn model_of(data_dir: &Path) -> String {
    slot(data_dir).with(data_dir, None, |d| d.model.clone())
}

/// DocIndex.search: the files closest in meaning to the question's vector, at most 8, best first; only files in
/// `roots` that the assistant may still read.
pub fn search(p: &Docs, q: &[f64], roots: &[PathBuf]) -> Vec<Near> {
    let mut best: Vec<Near> = slot(p.data_dir).with(p.data_dir, None, |d| {
        d.files
            .iter()
            .filter_map(|(f, x)| {
                let mut top: Option<(f64, &Piece)> = None;
                for piece in &x.pieces {
                    let s = alike(q, &piece.vec);
                    if top.as_ref().is_none_or(|(t, _)| s > *t) {
                        top = Some((s, piece));
                    }
                }
                top.filter(|(s, _)| *s >= MIN_SCORE).map(|(score, piece)| Near { file: PathBuf::from(f), at: piece.at, len: piece.len, score })
            })
            .collect()
    });
    best.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal));
    let may = my_docs::read_roots(p.cfg);
    best.into_iter().filter(|n| roots.iter().any(|r| is_inside(r, &n.file)) && may.iter().any(|r| is_inside(Path::new(r), &n.file)) && !is_sensitive_in(p.cfg, p.config_file, &n.file)).take(HITS).collect()
}

// ---- Live document index (doc-more.js DocWatcher) ------------------------------------------------------------------

/// How long after a change the changed documents are read again.
pub const WATCH_WAIT: Duration = Duration::from_secs(20);
/// The most changed files held for one reading.
const PENDING: usize = 500;

/// DocWatcher.heard: whether a change to `file` under `root` is about a document the index covers (not a hidden file
/// or folder, Office's lock file or a secret).
fn heard(p: &Docs, root: &Path, file: &Path) -> bool {
    let real = js::real(root);
    let rel = file.strip_prefix(root).or_else(|_| file.strip_prefix(&real)).unwrap_or(file);
    let hidden = rel.components().any(|c| {
        let n = c.as_os_str().to_string_lossy();
        n.starts_with('.') || n.starts_with("~$")
    });
    let ext = super::doc_text::ext_of(&js::ps(file));
    !hidden && DOC_EXT.iter().chain(TEXT_EXT).any(|e| *e == ext) && !is_sensitive_in(p.cfg, p.config_file, file)
}

/// The folders listened to now. Dropping it stops the listening.
pub struct Watch {
    watcher: notify::RecommendedWatcher,
    roots: Vec<PathBuf>,
    /// The folders it was last told to listen to, those that couldn't be too.
    asked: Vec<PathBuf>,
}

/// What a change hands over: the changed documents. The ones it gives back (a reply was being written) are tried
/// again after the next wait.
pub type OnChange = dyn FnMut(Vec<PathBuf>) -> Vec<PathBuf> + Send;

impl Watch {
    /// Listens for changed documents, handing them to `on_change` at most once every `wait`. None when this system
    /// can't listen at all.
    pub fn start(cfg: &Value, config_file: &Path, data_dir: &Path, wait: Duration, mut on_change: Box<OnChange>) -> Option<Watch> {
        let (tx, rx) = std::sync::mpsc::channel::<Vec<PathBuf>>();
        let watcher = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
            // Reading a file is not a change (inotify also tells of opens and closes).
            if let Some(ev) = ev.ok().filter(|e| !e.kind.is_access()) {
                let _ = tx.send(ev.paths);
            }
        })
        .ok()?;
        let (cfg, config_file, data_dir) = (cfg.clone(), config_file.to_path_buf(), data_dir.to_path_buf());
        std::thread::Builder::new()
            .name("documents-watch".into())
            .spawn(move || {
                let docs = Docs { cfg: &cfg, config_file: &config_file, data_dir: &data_dir };
                let roots = doc_roots(&cfg);
                let mut pending: Vec<PathBuf> = Vec::new();
                let mut due: Option<Instant> = None;
                loop {
                    let got = match due {
                        None => rx.recv().map_err(|_| std::sync::mpsc::RecvTimeoutError::Disconnected),
                        Some(at) => rx.recv_timeout(at.saturating_duration_since(Instant::now())),
                    };
                    match got {
                        Ok(paths) => {
                            for f in paths {
                                let root = roots.iter().find(|r| is_inside(r, &f));
                                if root.is_some_and(|r| heard(&docs, r, &f)) && !pending.contains(&f) {
                                    pending.push(f);
                                }
                            }
                            pending.drain(..pending.len().saturating_sub(PENDING));
                            if due.is_none() && !pending.is_empty() {
                                due = Some(Instant::now() + wait);
                            }
                        }
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                            pending = on_change(std::mem::take(&mut pending));
                            due = (!pending.is_empty()).then(|| Instant::now() + wait);
                        }
                        // The watch was dropped: Live document index is off, or the app closes.
                        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                }
            })
            .ok()?;
        Some(Watch { watcher, roots: Vec::new(), asked: Vec::new() })
    }

    /// Listens to these folders already.
    pub fn wants(&self, want: &[PathBuf]) -> bool {
        self.asked == want
    }

    /// DocWatcher.sync: listens to exactly these folders. A folder that can't be listened to is left to the idle
    /// round.
    pub fn sync(&mut self, want: &[PathBuf]) {
        use notify::Watcher;
        self.asked = want.to_vec();
        let gone: Vec<PathBuf> = self.roots.iter().filter(|r| !want.contains(r)).cloned().collect();
        for r in gone {
            let _ = self.watcher.unwatch(&r);
            self.roots.retain(|x| *x != r);
        }
        for r in want {
            if !self.roots.contains(r) && self.watcher.watch(r, notify::RecursiveMode::Recursive).is_ok() {
                self.roots.push(r.clone());
            }
        }
    }

    #[cfg(test)]
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake embedding model: rent and lease words point one way, cooking words another.
    fn fake(texts: &[String]) -> Option<Vec<Vec<f64>>> {
        let has = |t: &str, list: &[&str]| list.iter().filter(|w| t.to_lowercase().contains(**w)).count() as f64;
        Some(texts.iter().map(|t| vec![has(t, &["rent", "lease", "monthly payment"]), has(t, &["soup", "onion", "cook"]), 0.05]).collect())
    }

    struct Home {
        dir: PathBuf,
        cfg: Value,
    }

    impl Home {
        fn new(tag: &str) -> Home {
            let dir = js::real(&std::env::temp_dir()).join(format!("ls-doc-index-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("docs")).unwrap();
            std::fs::create_dir_all(dir.join("data")).unwrap();
            let cfg = json!({ "docTools": true, "docMeaning": true, "docFresh": true, "innDir": dir.join("inn"), "dataDir": dir.join("data"), "readRoots": [dir.join("docs"), dir.join("inn")] });
            Home { dir, cfg }
        }
        fn doc(&self, name: &str, text: &str) -> PathBuf {
            let f = self.dir.join("docs").join(name);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(&f, text).unwrap();
            f
        }
        fn docs(&self) -> Docs<'_> {
            Docs { cfg: &self.cfg, config_file: Path::new("/none/config.json"), data_dir: Path::new(self.cfg["dataDir"].as_str().unwrap()) }
        }
        fn fill(&self) -> Did {
            fill(&self.docs(), &doc_roots(&self.cfg), &fake, "nomic-embed-text", 5.0)
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn pieces_overlap_and_end_on_a_space() {
        let text: Vec<u16> = "word ".repeat(600).encode_utf16().collect();
        let p = pieces(&text);
        assert_eq!(p[0], (0, 1199));
        assert_eq!(p[1].0, 999);
        assert_eq!(p.last().unwrap().0 + p.last().unwrap().1, 3000);
        assert!(pieces(&"   ".encode_utf16().collect::<Vec<_>>()).is_empty());
        assert!(pieces(&"too short".encode_utf16().collect::<Vec<_>>()).is_empty());
        let long: Vec<u16> = "a".repeat(200_000).encode_utf16().collect();
        assert_eq!(pieces(&long).len(), PIECES_PER_FILE);
    }

    #[test]
    fn a_squeezed_vector_keeps_its_direction() {
        let v = [3.0, -4.0, 0.0];
        assert_eq!(squeeze(&v), vec![76, -102, 0]);
        assert!((alike(&v, &squeeze(&v)) - 1.0).abs() < 0.01);
        assert_eq!(alike(&[0.0], &[1]), 0.0);
    }

    #[test]
    fn the_index_finds_by_meaning_and_follows_the_files() {
        let h = Home::new("fill");
        let lease = h.doc("lease.txt", "From May the monthly payment for the flat will increase by ten percent.");
        let soup = h.doc("notes/soup.md", "Cut one onion and cook the soup for an hour on low heat.");
        h.doc(".env", "RENT=lease lease lease lease lease");
        h.doc(".hidden/rent.txt", "The lease and the rent of a hidden place, long enough to index.");
        assert_eq!(h.fill(), Did { added: 2, ..Did::default() });
        let v = view(h.docs().data_dir);
        assert_eq!((v["files"].as_u64(), v["pieces"].as_u64(), v["building"].as_bool(), v["lastFull"].as_f64()), (Some(2), Some(2), Some(false), Some(5.0)));
        let q = fake(&["my rent".into()]).unwrap().remove(0);
        let near = search(&h.docs(), &q, &doc_roots(&h.cfg));
        assert_eq!(near.iter().map(|n| n.file.clone()).collect::<Vec<_>>(), vec![lease.clone()]);
        assert!(near[0].score > 0.9);
        assert!(search(&h.docs(), &q, &[h.dir.join("docs").join("notes")]).is_empty(), "only in the folders asked about");
        // The file on disk reads back the same, and holds no words.
        let raw = std::fs::read_to_string(h.dir.join("data").join("doc-index.json")).unwrap();
        assert!(!raw.contains("monthly"));
        slot(h.docs().data_dir).data.lock().unwrap().take();
        assert_eq!(search(&h.docs(), &q, &doc_roots(&h.cfg)), near);
        // Nothing changed: nothing is read again. A file that goes is dropped, a changed one done again.
        assert_eq!(h.fill(), Did::default());
        std::fs::remove_file(&soup).unwrap();
        std::fs::write(&lease, "The lease ends in June, and the rent with it, so look for a new flat.").unwrap();
        assert_eq!(h.fill(), Did { added: 1, dropped: 1, ..Did::default() });
        // No model here: the file waits for the next round.
        h.doc("late.txt", "The rent for the garage is due on the first of the month.");
        let none = fill(&h.docs(), &doc_roots(&h.cfg), &|_: &[String]| None, "nomic-embed-text", 6.0);
        assert_eq!(none, Did { left: 1, ..Did::default() });
        // Another embedding model starts the index again.
        assert_eq!(fill(&h.docs(), &doc_roots(&h.cfg), &fake, "bge", 7.0).added, 2);
        assert_eq!(model_of(h.docs().data_dir), "bge");
        clear(h.docs().data_dir);
        assert!(!h.dir.join("data").join("doc-index.json").exists() && !has_pieces(h.docs().data_dir));
    }

    #[test]
    fn changed_files_are_read_again_and_gone_ones_dropped() {
        let h = Home::new("refresh");
        let a = h.doc("a.txt", "The lease and the rent, long enough to be a piece.");
        let outside = h.dir.join("other.txt");
        std::fs::write(&outside, "The lease and the rent, but not in a folder that may be read.").unwrap();
        let go = |files: &[PathBuf]| refresh(&h.docs(), files, &fake, "nomic-embed-text");
        assert_eq!(go(&[a.clone(), a.clone(), outside]), Did { added: 1, ..Did::default() });
        assert_eq!(go(&[a.clone()]), Did::default());
        std::fs::remove_file(&a).unwrap();
        assert_eq!(go(&[a]), Did { dropped: 1, ..Did::default() });
    }

    #[test]
    fn a_saved_document_is_heard_and_one_handed_back_comes_again() {
        let h = Home::new("watch");
        let (tx, rx) = std::sync::mpsc::channel();
        let mut first = true;
        let on = Box::new(move |files: Vec<PathBuf>| {
            let _ = tx.send(files.clone());
            // The first time a reply is being written: they come again.
            if std::mem::take(&mut first) { files } else { Vec::new() }
        });
        let mut w = Watch::start(&h.cfg, Path::new("/none/config.json"), h.docs().data_dir, Duration::from_millis(200), on).unwrap();
        w.sync(&[h.dir.join("docs"), h.dir.join("not-there")]);
        assert_eq!(w.roots(), [h.dir.join("docs")]);
        h.doc("~$lease.docx", "x");
        h.doc("picture.png", "x");
        let f = h.doc("lease.txt", "The rent goes up.");
        let wait = Duration::from_secs(20);
        assert_eq!(rx.recv_timeout(wait).unwrap(), vec![f.clone()]);
        assert_eq!(rx.recv_timeout(wait).unwrap(), vec![f]);
        w.sync(&[]);
        assert!(w.roots().is_empty());
    }
}
