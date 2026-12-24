//! Matching by meaning (Nov 11 in Bob: loop-help.js tool groups by meaning, recall.js MemoryVectors, topics.js and
//! howtos.js vectors, embed-prefix.js): the Memory slot's embedding model (Settings, housekeeping.embedModel,
//! nomic-embed-text unless changed) turns the message into a vector, and that vector picks
//!
//! - the tool groups the message means, besides the ones its words name (at most 2, each above 0.62 against the
//!   group's description or one of its example asks);
//! - with "Relevant memories only" on, the memory lines that fit (above 0.55);
//! - the topic notes that fit (above 0.5), and a saved how-to (above 0.78).
//!
//! Only while the embedding model is in use anyway (housekeeping or "Relevant memories only" on), never in the Gaming
//! session, and never more than 1.5 seconds of a turn: what isn't back by then is matched by words, as when there is
//! no embedding model. The model runs on its own small server on the processor, started through the engine launcher
//! (library_embed.rs `start_embed`), never here.
//!
//! On disk, as Bob keeps them (inn/bob): tool-group-vectors.json { model, groups: { id: { hash, vecs } } } and
//! memory-vectors.json { model, vecs: { key: vector } }.
//!
//! The memory lines' vectors are filled in the idle housekeeping round (hk_brain.rs). Lightsmith's difference: the
//! lines a turn finds without a vector are also embedded in the background after the turn's look-up.

use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::Env;

/// embed-prefix.js EMBED_PREFIX_V: vectors made with the search openings carry this mark.
pub const PREFIX_V: i64 = 1;
/// How long a turn waits for a vector (brain-chats.js raceTimeout 1500).
pub const TURN_WAIT: Duration = Duration::from_millis(1500);
/// loop-help.js MEANING_MIN and MEANING_TOP.
pub const GROUP_MIN: f64 = 0.62;
pub const GROUP_TOP: usize = 2;
/// recall.js VEC_BATCH and VEC_PER_RUN.
const VEC_BATCH: usize = 32;
const VEC_PER_RUN: usize = 256;
/// embedder.js MAX_CHARS: longer texts are cut so one batch always fits.
const MAX_CHARS: usize = 6000;

/// embed-prefix.js embedModel.
pub fn embed_model(cfg: &Value) -> String {
    cfg.pointer("/housekeeping/embedModel").filter(|v| crate::js::truthy(Some(v))).map(|v| crate::js::string(Some(v))).unwrap_or_else(|| "nomic-embed-text".into())
}

fn nomic(model: &str) -> bool {
    model.to_lowercase().contains("nomic")
}

/// Google's EmbeddingGemma, both releases: their model cards ask for the same openings.
pub fn gemma(model: &str) -> bool {
    model.to_lowercase().contains("embeddinggemma")
}

/// embed-prefix.js asDoc: what goes before a text to be found ("search_document: " for nomic), and EmbeddingGemma's.
pub fn as_doc(model: &str, t: &str) -> String {
    if gemma(model) { as_titled(model, "", t) } else if nomic(model) { format!("search_document: {t}") } else { t.to_string() }
}

/// `as_doc` for a text with a title. EmbeddingGemma has a place for it; for others it is the first line.
pub fn as_titled(model: &str, title: &str, t: &str) -> String {
    if gemma(model) {
        return format!("title: {} | text: {t}", if title.trim().is_empty() { "none" } else { title.trim() });
    }
    as_doc(model, &format!("{title}\n{t}"))
}

/// embed-prefix.js asQuery: what goes before a question ("search_query: " for nomic), and EmbeddingGemma's.
pub fn as_query(model: &str, t: &str) -> String {
    if gemma(model) { format!("task: search result | query: {t}") } else if nomic(model) { format!("search_query: {t}") } else { t.to_string() }
}

/// embed-prefix.js vecKey: the memory vectors file starts again under a new key.
pub fn vec_key(model: &str) -> String {
    if nomic(model) || gemma(model) { format!("{model}#p{PREFIX_V}") } else { model.to_string() }
}

/// embed-prefix.js freshVec: a record's vector, when it was made with the search openings.
pub fn fresh_vec(r: &Value) -> Option<Vec<f64>> {
    if r.get("vp").and_then(Value::as_i64) != Some(PREFIX_V) {
        return None;
    }
    vector(r.get("vec")?)
}

/// A JSON array of numbers as a vector (None when empty or not numbers).
pub fn vector(v: &Value) -> Option<Vec<f64>> {
    let a = v.as_array()?;
    let out: Vec<f64> = a.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>()?;
    (!out.is_empty()).then_some(out)
}

/// topics.js cosine: 0 for vectors of different lengths.
pub fn cosine(a: &[f64], b: &[f64]) -> f64 {
    if a.is_empty() || b.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let (mut d, mut x, mut y) = (0.0, 0.0, 0.0);
    for i in 0..a.len() {
        d += a[i] * b[i];
        x += a[i] * a[i];
        y += b[i] * b[i];
    }
    if x != 0.0 && y != 0.0 { d / (x * y).sqrt() } else { 0.0 }
}

/// What turns texts into vectors: None when no embedding model answers (words are matched then).
pub type Embed = dyn Fn(&[String]) -> Option<Vec<Vec<f64>>> + Send + Sync;

/// hk-run's condition for a vector (brain-chats.js wantVec, brain-prompting.js meaningGroups): the embedding model is
/// in use anyway (housekeeping or "Relevant memories only" on), and the session isn't Gaming.
pub fn wanted(cfg: &Value) -> bool {
    let hk = crate::js::truthy(crate::housekeeping::hk_settings(cfg).get("enabled"));
    (hk || super::recall::recall_on(cfg)) && crate::status::current_session(cfg)["id"] != "light"
}

/// housekeeping.js embed's "no embedding model" memory: a miss is tried again after 10 minutes.
static MISSED: Mutex<Option<Instant>> = Mutex::new(None);

/// housekeeping.js noEmbed = false: the model may be here now (a setting that needs it was just switched on).
pub fn try_again() {
    *MISSED.lock().unwrap() = None;
}

/// The embedding model on this computer through the engine launcher (housekeeping.js embed, embedder.js): None when
/// it isn't downloaded or can't start. Gaming never starts it (embedder.js embed).
pub fn live(cfg: &Value) -> Option<Box<Embed>> {
    if crate::status::current_session(cfg)["id"] == "light" {
        return None;
    }
    if MISSED.lock().unwrap().is_some_and(|at| at.elapsed() < Duration::from_secs(600)) {
        return None;
    }
    let model = embed_model(cfg);
    let found = cfg.as_object().and_then(|m| crate::config::catalog_file_for(m, &model)).and_then(|f| f.get("gguf").map(|g| crate::js::string(Some(g)))).filter(|g| Path::new(g).is_file());
    let Some(file) = found else {
        *MISSED.lock().unwrap() = Some(Instant::now());
        return None;
    };
    let cfg = cfg.clone();
    Some(Box::new(move |texts: &[String]| {
        use crate::library_embed::Embedder;
        let e = crate::library_embed::Live { cfg: cfg.clone(), model: file.clone() };
        let cut: Vec<String> = texts.iter().map(|t| crate::js::slice(t, MAX_CHARS).to_string()).collect();
        match e.embed(&cut) {
            Ok(v) => Some(v.into_iter().map(|r| r.into_iter().map(f64::from).collect()).collect()),
            Err(_) => {
                *MISSED.lock().unwrap() = Some(Instant::now());
                None
            }
        }
    }))
}

/// Runs `f` on its own thread and waits at most `wait` for it (raceTimeout): what comes later is dropped, while the
/// work itself goes on (a first load of the model, filling a vectors file).
pub fn within<T: Send + 'static>(wait: Duration, f: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new().name("meaning".into()).spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(wait).ok().flatten()
}

/// The message's vector for this turn (brain-chats.js recall: asQuery, 1.5 s).
pub fn query_vec(cfg: &Value, embed: std::sync::Arc<Embed>, text: &str) -> Option<Vec<f64>> {
    let q = as_query(&embed_model(cfg), text);
    within(TURN_WAIT, move || embed(&[q]).and_then(|mut v| v.pop()))
}

// ---------------------------------------------------------------- tool groups

/// loop-help.js GROUP_EXAMPLES: a few ways people ask for each group's job.
pub const GROUP_EXAMPLES: &[(&str, &[&str])] = &[
    ("pictures", &["paint me something", "I want a picture of my dog as a knight", "make a song for my mum", "a short clip of waves", "a sound for a door creaking", "what would that look like"]),
    ("diagrams", &["show the steps as boxes and arrows", "lay out how these parts connect", "chart who reports to whom", "map out the plan visually"]),
    ("documents", &["put this in a file for me", "keep a spreadsheet of these numbers", "look through my documents for the lease", "change line 12 in that script", "where in my code is the login handled"]),
    ("parts3d", &["I need a part I can print", "make a holder for my phone", "turn this drawing into a model"]),
    ("sandbox", &["work out what I owe", "how many days between these dates", "split this bill three ways", "convert 5 miles to km exactly"]),
    ("memory", &["stop keeping notes about that"]),
    ("howtos", &["do it the way you did last time", "keep those steps for next time"]),
    ("selfwork", &["give yourself a new button", "fix the bug in my project", "improve your own code"]),
    ("cloud", &["this needs a bigger brain than you have", "ask an online model"]),
    ("files", &["clear out my downloads", "put these photos in folders by year", "zip that folder up"]),
    ("run", &["start my dev server", "install that package", "run the tests"]),
    ("schedules", &["do this for me every morning", "check it each Friday"]),
    ("apps", &["open notepad and type a note", "click the save button for me"]),
    ("browser", &["log into the site and download my bill", "fill in that form"]),
    ("office", &["make this into a pdf", "turn the slides into a word document", "shrink this video"]),
    ("security", &["is this email a scam", "is my computer safe", "scan this file for viruses"]),
];

fn examples(id: &str) -> &'static [&'static str] {
    GROUP_EXAMPLES.iter().find(|(g, _)| *g == id).map(|(_, e)| *e).unwrap_or(&[])
}

/// loop-help.js meaningPick: the best `GROUP_TOP` groups above `GROUP_MIN`, each scored by its best line.
pub fn meaning_pick(q: &[f64], vecs: &[(String, Vec<Vec<f64>>)]) -> Vec<String> {
    if q.is_empty() {
        return Vec::new();
    }
    let mut scored: Vec<(String, f64)> = vecs.iter().map(|(id, list)| (id.clone(), list.iter().map(|v| if v.is_empty() { 0.0 } else { cosine(q, v) }).fold(0.0, f64::max))).filter(|(_, s)| *s >= GROUP_MIN).collect();
    // A stable sort, best first: equal scores keep the groups' order, as Node's sort does.
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    scored.into_iter().take(GROUP_TOP).map(|(id, _)| id).collect()
}

/// loop-help.js GroupVectors.for: each group's vectors (its description and its examples), kept in
/// tool-group-vectors.json and made again when its lines or the embedding model change. `groups` is (id, what), in
/// the groups' order. None when the embedding model gave nothing.
pub fn group_vectors(data_dir: &Path, model: &str, groups: &[(String, String)], embed: &Embed) -> Option<Vec<(String, Vec<Vec<f64>>)>> {
    let file = data_dir.join("tool-group-vectors.json");
    let mut d: Value = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    if d.get("model").and_then(Value::as_str) != Some(model) {
        d["model"] = json!(model);
        d["groups"] = json!({});
    }
    if !d.get("groups").is_some_and(Value::is_object) {
        d["groups"] = json!({});
    }
    let mut out = Vec::new();
    let mut changed = false;
    for (id, what) in groups {
        let mut lines = vec![if what.is_empty() { id.clone() } else { what.clone() }];
        lines.extend(examples(id).iter().map(|s| s.to_string()));
        let hash = crate::js::slice(&crate::hash::md5_hex(lines.join("\n").as_bytes()), 12).to_string();
        if d["groups"][id]["hash"].as_str() != Some(hash.as_str()) {
            let v = embed(&lines.iter().map(|l| as_doc(model, l)).collect::<Vec<_>>())?;
            d["groups"][id] = json!({ "hash": hash, "vecs": v });
            changed = true;
        }
        let vecs: Vec<Vec<f64>> = d["groups"][id]["vecs"].as_array().map(|a| a.iter().map(|v| vector(v).unwrap_or_default()).collect()).unwrap_or_default();
        out.push((id.clone(), vecs));
    }
    if changed {
        let _ = crate::saving::save_json(&file, &d, 0);
    }
    Some(out)
}

/// brain-prompting.js meaningGroups: the tool groups the message means. `groups` are the groups this brain can use
/// now (id, what); `q` the turn's vector when recall already made it.
pub fn meaning_groups(env: &Env, text: &str, groups: Vec<(String, String)>, q: Option<Vec<f64>>, embed: std::sync::Arc<Embed>) -> Vec<String> {
    if !wanted(&env.cfg) || crate::js::len16(crate::js::trim(text)) < 6 || groups.is_empty() {
        return Vec::new();
    }
    let model = embed_model(&env.cfg);
    let dir = env.home.data_dir.clone();
    let (m2, e2) = (model.clone(), embed.clone());
    let Some(vecs) = within(TURN_WAIT, move || group_vectors(&dir, &m2, &groups, e2.as_ref())) else { return Vec::new() };
    let q = match q {
        Some(q) => q,
        None => match query_vec(&env.cfg, embed, text) {
            Some(q) => q,
            None => return Vec::new(),
        },
    };
    meaning_pick(&q, &vecs)
}

// ---------------------------------------------------------------- memory lines

/// recall.js lineKey: the first 16 hex of the SHA-1 of the line's words.
pub fn line_key(norm: &str) -> String {
    crate::js::slice(&crate::hash::sha1_hex(norm.as_bytes()), 16).to_string()
}

/// recall.js MemoryVectors.load: the memory lines' vectors under this model's key (empty when another model made
/// them).
///
/// A person's own (Switch user) are held in memory only while they are in, never written beside the owner's.
pub fn memory_vectors(data_dir: &Path, key: &str) -> BTreeMap<String, Vec<f64>> {
    let d = saved_vectors(data_dir);
    if d.get("model").and_then(Value::as_str).is_some_and(|m| m != key) {
        return BTreeMap::new();
    }
    d.get("vecs").and_then(Value::as_object).map(|m| m.iter().filter_map(|(k, v)| vector(v).map(|v| (k.clone(), v))).collect()).unwrap_or_default()
}

fn persons() -> &'static std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, Value>> {
    static P: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, Value>>> = std::sync::OnceLock::new();
    P.get_or_init(Default::default)
}

/// Someone else is in now: the vectors of the one before are dropped.
pub fn forget_person(data_dir: &Path) {
    persons().lock().unwrap().remove(data_dir);
}

fn saved_vectors(data_dir: &Path) -> Value {
    if crate::people::current(data_dir).is_some() {
        return persons().lock().unwrap().get(data_dir).cloned().unwrap_or(Value::Null);
    }
    std::fs::read_to_string(data_dir.join("memory-vectors.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null)
}

/// recall.js MemoryVectors.fill: vectors for the lines that have none (up to 256 a run, 32 at a time), lines that are
/// gone dropped. `lines` are (key, project, text). How many got one.
pub fn fill_memory(data_dir: &Path, model: &str, lines: &[(String, String, String)], embed: &Embed) -> usize {
    let who = crate::people::current(data_dir);
    let key = vec_key(model);
    let d = saved_vectors(data_dir);
    let mut vecs: Map<String, Value> = if d.get("model").and_then(Value::as_str).is_some_and(|m| m != key) { Map::new() } else { d.get("vecs").and_then(Value::as_object).cloned().unwrap_or_default() };
    let before = vecs.len();
    vecs.retain(|k, _| lines.iter().any(|l| &l.0 == k));
    let dropped = before - vecs.len();
    let need: Vec<&(String, String, String)> = lines.iter().filter(|l| !vecs.contains_key(&l.0)).take(VEC_PER_RUN).collect();
    let mut added = 0;
    for part in need.chunks(VEC_BATCH) {
        let texts: Vec<String> = part.iter().map(|(_, p, t)| as_doc(model, &if p.is_empty() { t.clone() } else { format!("{p}: {t}") })).collect();
        let Some(got) = embed(&texts) else { break };
        for (l, v) in part.iter().zip(got) {
            vecs.insert(l.0.clone(), json!(v));
            added += 1;
        }
    }
    if added > 0 || dropped > 0 {
        let v = json!({ "model": key, "vecs": vecs });
        // Someone else came in while these were made: they belong to neither.
        if crate::people::current(data_dir) != who {
            return 0;
        }
        if who.is_some() {
            persons().lock().unwrap().insert(data_dir.to_path_buf(), v);
        } else {
            let _ = crate::saving::save_json(&data_dir.join("memory-vectors.json"), &v, 0);
        }
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    /// A fake embedding model: each text's vector counts a few letters, so close texts are close.
    fn fake(calls: Arc<AtomicUsize>) -> Box<Embed> {
        Box::new(move |texts: &[String]| {
            calls.fetch_add(1, Ordering::SeqCst);
            Some(texts.iter().map(|t| ['a', 'e', 'o', 's', 'p'].iter().map(|c| t.matches(*c).count() as f64 + 0.01).collect()).collect())
        })
    }

    #[test]
    fn embeddinggemma_gets_its_cards_openings() {
        for m in ["embeddinggemma-2", "C:\\models\\EmbeddingGemma-2-Q8_0.gguf", "google/embeddinggemma-300m"] {
            assert_eq!(as_query(m, "hi"), "task: search result | query: hi");
            assert_eq!(as_titled(m, "Sun", "A star."), "title: Sun | text: A star.");
            assert_eq!(as_titled(m, " ", "A star."), "title: none | text: A star.");
            assert_eq!(as_doc(m, "A star."), "title: none | text: A star.");
        }
        assert_eq!(as_titled("nomic-embed-text", "Sun", "A star."), "search_document: Sun\nA star.");
        assert_eq!(as_titled("bge-small", "Sun", "A star."), "Sun\nA star.");
        assert_eq!(vec_key("embeddinggemma-2"), "embeddinggemma-2#p1");
    }

    #[test]
    fn openings_only_for_nomic() {
        assert_eq!(as_query("nomic-embed-text", "hi"), "search_query: hi");
        assert_eq!(as_doc("nomic-embed-text", "hi"), "search_document: hi");
        assert_eq!(as_query("bge-small", "hi"), "hi");
        assert_eq!(vec_key("nomic-embed-text"), "nomic-embed-text#p1");
        assert_eq!(embed_model(&json!({})), "nomic-embed-text");
        assert_eq!(embed_model(&json!({ "housekeeping": { "embedModel": "bge" } })), "bge");
    }

    #[test]
    fn meaning_pick_takes_the_best_two_above_the_bar() {
        let vecs = vec![("pictures".to_string(), vec![vec![1.0, 0.0], vec![0.0, 1.0]]), ("files".to_string(), vec![vec![0.7, 0.7]]), ("run".to_string(), vec![vec![-1.0, 0.0]]), ("office".to_string(), vec![vec![0.9, 0.1]])];
        assert_eq!(meaning_pick(&[1.0, 0.0], &vecs), vec!["pictures", "office"]);
        assert!(meaning_pick(&[], &vecs).is_empty());
        assert!(meaning_pick(&[0.0, -1.0], &vecs).is_empty());
    }

    #[test]
    fn group_vectors_are_kept_and_made_again_only_when_lines_or_model_change() {
        let dir = std::env::temp_dir().join(format!("ls-meaning-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let e = fake(calls.clone());
        let groups = vec![("pictures".to_string(), "pictures, clips and music".to_string()), ("files".to_string(), String::new())];
        let v = group_vectors(&dir, "nomic-embed-text", &groups, e.as_ref()).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].1.len(), 1 + examples("pictures").len());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        group_vectors(&dir, "nomic-embed-text", &groups, e.as_ref()).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2, "kept");
        group_vectors(&dir, "bge", &groups, e.as_ref()).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 4, "another model starts again");
        let none: Box<Embed> = Box::new(|_: &[String]| None);
        assert!(group_vectors(&dir, "other", &groups, none.as_ref()).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn memory_vectors_fill_drop_and_change_with_the_model() {
        let dir = std::env::temp_dir().join(format!("ls-memvec-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let e = fake(Arc::new(AtomicUsize::new(0)));
        let lines = vec![("k1".to_string(), String::new(), "likes tea".to_string()), ("k2".to_string(), "Garden".to_string(), "plant peas".to_string())];
        assert_eq!(fill_memory(&dir, "nomic-embed-text", &lines, e.as_ref()), 2);
        assert_eq!(fill_memory(&dir, "nomic-embed-text", &lines, e.as_ref()), 0);
        assert_eq!(memory_vectors(&dir, "nomic-embed-text#p1").len(), 2);
        assert!(memory_vectors(&dir, "bge").is_empty());
        assert_eq!(fill_memory(&dir, "nomic-embed-text", &lines[..1], e.as_ref()), 0);
        assert_eq!(memory_vectors(&dir, "nomic-embed-text#p1").len(), 1, "a line that's gone is dropped");
        assert_eq!(line_key("likes tea"), crate::js::slice(&crate::hash::sha1_hex(b"likes tea"), 16));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_slow_answer_is_dropped_after_the_wait() {
        assert_eq!(within(Duration::from_millis(20), || { std::thread::sleep(Duration::from_millis(300)); Some(1) }), None);
        assert_eq!(within(Duration::from_millis(500), || Some(2)), Some(2));
    }
}
