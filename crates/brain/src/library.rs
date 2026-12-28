// The knowledge library: big packs of reference text (textbooks, Wikipedia's science articles, constants and tables,
// software manuals, your own books, and benchmark sets as a pack of their own) that the model's `lookup` tool searches
// next to plugin facts (knowledge.rs). Facts reach a model only through this lookup, never through training.
//
// Where it lives: <home>/knowledge/<pack id>/, beside plugins and outside the app's own folder, so app updates never
// touch it. Each pack folder holds
//
//   pack.json   {"id", "name", "kind": "reference" | "benchmark" | "yours" | "looked-up", "licence", "source", "facts", "built"}
//   index/      a tantivy index of the pack's pieces (title counted twice, topic, text; BM25)
//
// A piece is the same JSON line as a plugin fact (knowledge.rs parse_piece): id, title and text required; topic, patch,
// source, licence, date, status and checkAgain kept, and the text never cut. Packs are built from a fact file (`build`): into <id>.building first, then swapped in, so a
// half-built pack is never searched and a rebuild never loses the old one until the new one is whole. Single pieces go in
// and out of a pack in place (`change`), and `library_embed::follow` does the same for its meaning index.
//
// Pages the assistant looked up are a pack of their own (looked_up.rs). `search` leaves that pack out: only the chat's
// lookup reads it, after every other pack, so no benchmark run ever sees it.
//
// The switch: everything here is searched only while "knowledgeLookup" is on (on unless settings.json says false) (one setting, Look up
// knowledge, in Settings > Tools). Each installed pack is on unless settings.json "knowledgePacks" says {"<id>": false},
// so a benchmark pack can be ticked off to compare books-only with books-plus-answers. Results from a benchmark pack say
// so, and a Benchmarks run made with lookup on is a knowledge system test, not the model's own score.
//
// Nothing here goes off the computer: packs are read and built from local files only.

use crate::knowledge::{parse_piece, Fact};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::SystemTime;
use tantivy::collector::TopDocs;
use tantivy::query::QueryParser;
use tantivy::schema::{Field, Schema, Value as _, STORED, STRING, TEXT};
use tantivy::{Index, IndexReader, IndexWriter, ReloadPolicy, TantivyDocument};

/// The kinds a pack can be.
pub const KINDS: &[&str] = &["reference", "benchmark", "yours", crate::looked_up::KIND];
/// Memory the index writer may use while building (bytes).
const WRITER_BYTES: usize = 128 * 1024 * 1024;
/// And while it changes a few pieces: the least tantivy takes.
const CHANGE_BYTES: usize = 15_000_000;

/// The library folder: <home>/knowledge.
pub fn dir(home: &crate::home::Home) -> PathBuf {
    home.agent_dir.join("knowledge")
}

/// A pack id: 1 to 64 of a-z, 0-9 and '-', not starting with '-'.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && !id.starts_with('-') && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// What pack.json says about a pack.
#[derive(Debug, Clone, PartialEq)]
pub struct Pack {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub licence: String,
    pub source: String,
    pub facts: u64,
    pub built: String,
}

impl Pack {
    pub fn from_json(v: &Value) -> Option<Pack> {
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let id = s("id");
        if !valid_id(&id) {
            return None;
        }
        let kind = if KINDS.contains(&s("kind").as_str()) { s("kind") } else { "reference".into() };
        Some(Pack { name: if s("name").is_empty() { id.clone() } else { s("name") }, id, kind, licence: s("licence"), source: s("source"), facts: v.get("facts").and_then(Value::as_u64).unwrap_or(0), built: s("built") })
    }
    pub fn to_json(&self) -> Value {
        json!({ "id": self.id, "name": self.name, "kind": self.kind, "licence": self.licence, "source": self.source, "facts": self.facts, "built": self.built })
    }
}

/// Whether the pack is ticked on (settings.json "knowledgePacks": {"<id>": false} turns one off; on by default).
pub fn pack_on(cfg: &Value, id: &str) -> bool {
    cfg.get("knowledgePacks").and_then(|m| m.get(id)) != Some(&Value::Bool(false))
}

/// Whether a pack keeps its facts as data (facts.jsonl), whatever it is called: Lightwell serves those as fact lines.
pub fn holds_facts(lib: &Path, id: &str) -> bool {
    lib.join(id).join("facts.jsonl").is_file()
}

/// Every installed pack (a folder with a readable pack.json and an index), sorted by id, and what could not be read.
pub fn packs(lib: &Path) -> (Vec<Pack>, Vec<String>) {
    let mut out = Vec::new();
    let mut problems = Vec::new();
    let Ok(rd) = std::fs::read_dir(lib) else { return (out, problems) };
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    for d in dirs {
        let name = d.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if name.ends_with(".building") || name.ends_with(".old") || name.starts_with('.') {
            continue;
        }
        let meta = std::fs::read_to_string(d.join("pack.json")).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok());
        match meta.as_ref().and_then(Pack::from_json) {
            Some(p) if p.id == name && d.join("index").join("meta.json").is_file() => out.push(p),
            Some(_) => problems.push(format!("{name}: pack.json's id doesn't match its folder, or the index is missing")),
            None => problems.push(format!("{name}: no readable pack.json")),
        }
    }
    (out, problems)
}

struct Fields {
    id: Field,
    topic: Field,
    title: Field,
    text: Field,
    patch: Field,
    source: Field,
    licence: Field,
    /// When the piece was read, how sure it is and when to check it again. An index made before these has none.
    dated: Option<[Field; 3]>,
}

const DATED: [&str; 3] = ["date", "status", "checkAgain"];

fn schema() -> (Schema, Fields) {
    let mut b = Schema::builder();
    let f = Fields {
        id: b.add_text_field("id", STRING | STORED),
        topic: b.add_text_field("topic", TEXT | STORED),
        title: b.add_text_field("title", TEXT | STORED),
        text: b.add_text_field("text", TEXT | STORED),
        patch: b.add_text_field("patch", STORED),
        source: b.add_text_field("source", STORED),
        licence: b.add_text_field("licence", STORED),
        dated: Some(DATED.map(|n| b.add_text_field(n, STORED))),
    };
    (b.build(), f)
}

fn fields_of(s: &Schema) -> Option<Fields> {
    let g = |n: &str| s.get_field(n).ok();
    Some(Fields { id: g("id")?, topic: g("topic")?, title: g("title")?, text: g("text")?, patch: g("patch")?, source: g("source")?, licence: g("licence")?, dated: DATED.iter().map(|n| g(n)).collect::<Option<Vec<_>>>().and_then(|v| v.try_into().ok()) })
}

/// A piece as the index stores it.
fn doc_of(f: &Fields, x: &Fact) -> TantivyDocument {
    let mut d = TantivyDocument::default();
    for (field, text) in [(f.id, &x.id), (f.topic, &x.topic), (f.title, &x.title), (f.text, &x.text), (f.patch, &x.patch), (f.source, &x.source), (f.licence, &x.licence)] {
        d.add_text(field, text);
    }
    for (field, text) in f.dated.iter().flatten().zip([&x.date, &x.status, &x.check_again]).filter(|(_, t)| !t.is_empty()) {
        d.add_text(*field, text);
    }
    d
}

/// And back.
fn piece_of(f: &Fields, pack: &str, d: &TantivyDocument) -> Fact {
    let g = |x: Field| d.get_first(x).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let [date, status, check_again] = f.dated.map_or_else(Default::default, |x| x.map(g));
    Fact { plugin: pack.into(), id: g(f.id), topic: g(f.topic), title: g(f.title), text: g(f.text), patch: g(f.patch), source: g(f.source), date, licence: g(f.licence), status, check_again }
}

/// What a build did.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Built {
    pub facts: u64,
    /// Lines that were skipped, with why (the first 20 only; `skipped` counts them all).
    pub problems: Vec<String>,
    pub skipped: u64,
}

/// Builds (or rebuilds) pack `meta.id` in `lib` from fact lines. The new pack is written beside the old one and
/// swapped in only when whole. `today` goes into pack.json's "built".
pub fn build(lib: &Path, meta: &Pack, lines: impl Iterator<Item = String>, today: &str) -> Result<Built, String> {
    let mut bad: Vec<(usize, String)> = Vec::new();
    let mut lines = Some(lines);
    let mut done = build_from(lib, meta, today, &mut |add: &mut dyn FnMut(Fact)| {
        for (n, line) in lines.take().into_iter().flatten().enumerate() {
            let line = line.trim().trim_start_matches('\u{feff}').to_string();
            if line.is_empty() {
                continue;
            }
            match parse_piece(&meta.id, &line) {
                Ok(x) => add(x),
                Err(why) => bad.push((n + 1, why)),
            }
        }
        Ok(())
    })?;
    done.skipped = bad.len() as u64;
    done.problems = bad.into_iter().take(20).map(|(n, why)| format!("line {n}: {why}")).collect();
    Ok(done)
}

/// Builds pack `meta.id` from whatever `fill` hands to `add` (one piece at a time, so a pack of gigabytes never sits
/// in memory). Swapped in only when whole; an error or no pieces at all leaves the old pack as it was.
pub fn build_from(lib: &Path, meta: &Pack, today: &str, fill: &mut dyn FnMut(&mut dyn FnMut(Fact)) -> Result<(), String>) -> Result<Built, String> {
    build_keeping(lib, meta, today, false, fill)
}

/// `build_from`, and with `keep` the old pack's own files (facts.jsonl, links.jsonl and the like) go into the new one.
pub fn build_keeping(lib: &Path, meta: &Pack, today: &str, keep: bool, fill: &mut dyn FnMut(&mut dyn FnMut(Fact)) -> Result<(), String>) -> Result<Built, String> {
    if !valid_id(&meta.id) {
        return Err("a pack id is 1 to 64 lower-case letters, digits and dashes".into());
    }
    let work = lib.join(format!("{}.building", meta.id));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(work.join("index")).map_err(|e| format!("can't make {}: {e}", work.display()))?;
    let (schema, f) = schema();
    let index = Index::create_in_dir(work.join("index"), schema).map_err(|e| e.to_string())?;
    let mut w: IndexWriter = index.writer(WRITER_BYTES).map_err(|e| e.to_string())?;
    let mut done = Built::default();
    let mut failed: Option<String> = None;
    let filled = fill(&mut |x: Fact| {
        if failed.is_some() {
            return;
        }
        match w.add_document(doc_of(&f, &x)) {
            Ok(_) => done.facts += 1,
            Err(e) => failed = Some(e.to_string()),
        }
    });
    let fail = |w: IndexWriter, why: String| {
        drop(w);
        let _ = std::fs::remove_dir_all(&work);
        Err(why)
    };
    if let Err(e) = filled {
        return fail(w, e);
    }
    if let Some(e) = failed {
        return fail(w, e);
    }
    if done.facts == 0 {
        return fail(w, "no usable lines: each needs id, title and text".into());
    }
    w.commit().map_err(|e| e.to_string())?;
    w.wait_merging_threads().map_err(|e| e.to_string())?;
    let mut p = meta.clone();
    p.facts = done.facts;
    p.built = today.to_string();
    let mut about = p.to_json();
    about["reader"] = json!(crate::library_get::READER);
    std::fs::write(work.join("pack.json"), serde_json::to_string_pretty(&about).unwrap_or_default()).map_err(|e| e.to_string())?;
    let live = lib.join(&meta.id);
    let old = lib.join(format!("{}.old", meta.id));
    if keep {
        for e in std::fs::read_dir(&live).into_iter().flatten().flatten().filter(|e| e.path().is_file() && e.file_name() != "pack.json") {
            if let Err(why) = std::fs::copy(e.path(), work.join(e.file_name())) {
                let _ = std::fs::remove_dir_all(&work);
                return Err(format!("can't copy {}: {why}", e.path().display()));
            }
        }
    }
    let _ = std::fs::remove_dir_all(&old);
    if live.exists() {
        // On Windows an open index holds its files: close ours first, and give a search still running a moment.
        forget(&live);
        rename_soon(&live, &old).map_err(|e| format!("can't move the old pack aside: {e}"))?;
    }
    rename_soon(&work, &live).map_err(|e| format!("can't put the new pack in place: {e}"))?;
    let _ = std::fs::remove_dir_all(&old);
    forget(&live);
    Ok(done)
}

/// Takes the pieces with the ids in `remove` out of pack `meta.id` and puts `add` in (a piece with an id the pack has
/// takes its place), without building the pack again. The pack is made when it isn't there. Its meaning index is the
/// caller's to bring along (`library_embed::follow`). An index made before the date fields drops those of a new piece.
pub fn change(lib: &Path, meta: &Pack, remove: &[String], add: &[Fact], today: &str) -> Result<(), String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let dir = lib.join(&meta.id);
    if !valid_id(&meta.id) || !dir.join("pack.json").is_file() {
        return if add.is_empty() {
            Ok(())
        } else {
            build_keeping(lib, meta, today, true, &mut |put| {
                add.iter().cloned().for_each(put);
                Ok(())
            })
            .map(|_| ())
        };
    }
    let index = Index::open_in_dir(dir.join("index")).map_err(|e| e.to_string())?;
    let f = fields_of(&index.schema()).ok_or("the pack's index is from another version")?;
    let mut w: IndexWriter = index.writer_with_num_threads(1, CHANGE_BYTES).map_err(|e| e.to_string())?;
    for id in remove.iter().chain(add.iter().map(|x| &x.id)) {
        w.delete_term(tantivy::Term::from_field_text(f.id, id));
    }
    for x in add {
        w.add_document(doc_of(&f, x)).map_err(|e| e.to_string())?;
    }
    w.commit().map_err(|e| e.to_string())?;
    w.wait_merging_threads().map_err(|e| e.to_string())?;
    let reader: IndexReader = index.reader_builder().reload_policy(ReloadPolicy::Manual).try_into().map_err(|e: tantivy::TantivyError| e.to_string())?;
    let mut about = about(lib, &meta.id).unwrap_or_else(|| meta.to_json());
    about["facts"] = json!(reader.searcher().num_docs());
    about["built"] = json!(today);
    let next = dir.join("pack.next");
    std::fs::write(&next, serde_json::to_string_pretty(&about).unwrap_or_default()).and_then(|_| rename_soon(&next, &dir.join("pack.json"))).map_err(|e| e.to_string())?;
    // Opened again at the next search, whatever the clock says of pack.json. The vectors didn't change.
    opened().lock().unwrap_or_else(|e| e.into_inner()).remove(&dir);
    Ok(())
}

/// A rename, tried again for up to two seconds while something (a search finishing, a virus scanner) holds a file.
pub(crate) fn rename_soon(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if tries >= 10 => return Err(e),
            Err(_) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
        }
    }
}

fn about(lib: &Path, id: &str) -> Option<Value> {
    serde_json::from_str(std::fs::read_to_string(lib.join(id).join("pack.json")).ok()?.trim_start_matches('\u{feff}')).ok()
}

/// Gives pack `to` the reader version of pack `from`: facts are as good as the passages they came from.
pub(crate) fn copy_reader(lib: &Path, from: &str, to: &str) {
    let (Some(a), Some(mut b)) = (about(lib, from), about(lib, to)) else { return };
    b["reader"] = a["reader"].clone();
    let _ = std::fs::write(lib.join(to).join("pack.json"), serde_json::to_string_pretty(&b).unwrap_or_default());
    forget(&lib.join(to));
}

/// Whether a pack's pages were read by a version of the page readers that broke equations, tables and code
/// (`library_get::READER` is newer than what built it), so it is due to be got or read again. Only packs made from
/// pages count: the app's own sources, your folders, and facts read from either. Packs of ready-made lines don't.
pub fn stale(lib: &Path, p: &Pack) -> bool {
    if about(lib, &p.id).and_then(|v| v["reader"].as_u64()).unwrap_or(0) >= crate::library_get::READER {
        return false;
    }
    let of_pages = |id: &str, kind: &str| kind == "yours" || crate::library_get::sources()["sources"].as_array().into_iter().flatten().any(|s| s["id"] == json!(id) && s["items"].as_array().into_iter().flatten().any(|i| !matches!(i["read"].as_str(), Some("codata" | "elements"))));
    if p.kind == "benchmark" {
        return false;
    }
    match p.id.strip_suffix("-facts").filter(|_| holds_facts(lib, &p.id)) {
        // Facts filed by Sort, or made elsewhere, name no pack here; nothing says their pages were misread.
        Some(base) => about(lib, base).is_some_and(|b| of_pages(base, b["kind"].as_str().unwrap_or(""))) && p.source.starts_with("Facts read from "),
        None => of_pages(&p.id, &p.kind),
    }
}

/// Removes an installed pack (only a folder inside the library, named by a valid id).
pub fn remove(lib: &Path, id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err("no such pack".into());
    }
    let d = lib.join(id);
    if !d.join("pack.json").is_file() {
        return Err("no such pack".into());
    }
    forget(&d);
    std::fs::remove_dir_all(&d).map_err(|e| e.to_string())
}

struct Open {
    stamp: Option<SystemTime>,
    index: Index,
    reader: IndexReader,
}

fn opened() -> &'static Mutex<HashMap<PathBuf, Arc<Open>>> {
    static O: OnceLock<Mutex<HashMap<PathBuf, Arc<Open>>>> = OnceLock::new();
    O.get_or_init(Default::default)
}

fn forget(pack_dir: &Path) {
    crate::library_embed::forget(&pack_dir.join("meaning"));
    opened().lock().unwrap_or_else(|e| e.into_inner()).remove(pack_dir);
}

/// The pack's index, opened once and again only when pack.json changes (a rebuild).
fn open(pack_dir: &Path) -> Result<Arc<Open>, String> {
    let stamp = std::fs::metadata(pack_dir.join("pack.json")).ok().and_then(|m| m.modified().ok());
    let mut o = opened().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(x) = o.get(pack_dir) {
        if x.stamp == stamp {
            return Ok(x.clone());
        }
    }
    let index = Index::open_in_dir(pack_dir.join("index")).map_err(|e| e.to_string())?;
    let reader = index.reader_builder().reload_policy(ReloadPolicy::Manual).try_into().map_err(|e: tantivy::TantivyError| e.to_string())?;
    let x = Arc::new(Open { stamp, index, reader });
    o.insert(pack_dir.to_path_buf(), x.clone());
    Ok(x)
}

/// One piece found in a pack.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub fact: Fact,
    pub pack: String,
    pub pack_name: String,
    pub kind: String,
    pub score: f32,
}

impl Hit {
    pub fn to_json(&self) -> Value {
        let mut v = self.fact.to_json(f64::from(self.score));
        v["pack"] = json!(self.pack);
        v["packName"] = json!(self.pack_name);
        v["kind"] = json!(self.kind);
        v
    }
}

/// Query words only: everything but letters, digits and spaces becomes a space, so the query parser's own syntax
/// (quotes, colons, +, -, brackets) never trips on what a model typed.
fn plain_query(q: &str) -> String {
    let t: String = q.chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    t.split_whitespace().take(32).collect::<Vec<_>>().join(" ")
}

/// The query with each word's other number added ("masses of neutrons" also finds "neutron: mass").
fn both_numbers(q: &str) -> String {
    let mut out = q.to_string();
    for w in q.split(' ').filter(|w| !crate::knowledge::words(w).is_empty()) {
        for v in crate::knowledge::other_numbers(&w.to_lowercase()) {
            out.push(' ');
            out.push_str(&v);
        }
    }
    out
}

/// Word counts over every pack searched, so a word is as rare in one pack's scores as in another's. With each pack's own
/// counts, a word that is rare in a pack about something else ("cut" among theorems) outscored the pack that is about
/// the question.
struct AllPacks<'a>(&'a [(Pack, Arc<Open>, tantivy::Searcher)]);

/// The packs that are on and can be searched, without the pages looked up (looked_up.rs), which are searched apart.
fn open_on(lib: &Path, cfg: &Value) -> Vec<(Pack, Arc<Open>, tantivy::Searcher)> {
    let on = packs(lib).0.into_iter().filter(|p| pack_on(cfg, &p.id) && p.kind != crate::looked_up::KIND);
    opened_of(lib, on)
}

fn opened_of(lib: &Path, packs: impl Iterator<Item = Pack>) -> Vec<(Pack, Arc<Open>, tantivy::Searcher)> {
    packs.filter_map(|p| {
        let o = open(&lib.join(&p.id)).ok()?;
        fields_of(&o.index.schema())?;
        let s = o.reader.searcher();
        Some((p, o, s))
    })
    .collect()
}

/// What a question asks about, weighed over the packs that are on.
pub fn asked(lib: &Path, cfg: &Value, question: &str) -> Asked {
    Asked::new(question, &AllPacks(&open_on(lib, cfg)))
}

impl AllPacks<'_> {
    fn sum(&self, f: &dyn Fn(&tantivy::Searcher) -> tantivy::Result<u64>) -> tantivy::Result<u64> {
        self.0.iter().map(|(_, _, s)| f(s)).sum()
    }
}

impl tantivy::query::Bm25StatisticsProvider for AllPacks<'_> {
    fn total_num_tokens(&self, field: Field) -> tantivy::Result<u64> {
        self.sum(&|s| s.total_num_tokens(field))
    }
    fn total_num_docs(&self) -> tantivy::Result<u64> {
        self.sum(&|s| s.total_num_docs())
    }
    fn doc_freq(&self, term: &tantivy::Term) -> tantivy::Result<u64> {
        self.sum(&|s| s.doc_freq(term))
    }
}

/// Words that say what kind of help is wanted, or where to look ("in Lightwell"), not what about: they don't count for how well a passage fits.
const ASKING: &[&str] = &[
    "about", "all", "am", "answer", "any", "anyone", "because", "been", "best", "better", "but", "cause", "caused",
    "could", "describe", "did", "didn", "does", "doesn", "don", "every", "example", "explain", "find", "get", "give",
    "good", "had", "has", "have", "he", "hello", "help", "her", "hi", "him", "his", "if", "into", "isn", "just",
    "know", "last", "lightwell", "like", "list", "ll", "long", "look", "made", "make", "many", "may", "mean", "meaning", "might",
    "more", "most", "must", "need", "new", "no", "not", "now", "off", "one", "only", "other", "our", "out", "over",
    "please", "re", "s", "said", "say", "says", "she", "should", "show", "since", "so", "some", "such", "symptom",
    "symptoms", "t", "take", "taken", "tell", "than", "thanks", "that", "their", "them", "then", "there", "these",
    "they", "thing", "too", "under", "up", "us", "use", "used", "ve", "very", "want", "was", "way", "we", "were",
    "while", "whose", "will", "without", "work", "would", "write", "yes", "yet", "your",
];

/// Whether a word only asks ("tell", "please") and says nothing of what about.
pub fn is_asking(w: &str) -> bool {
    ASKING.contains(&w)
}

/// A passage's length in words that counts as usual when its words are weighed.
const USUAL_WORDS: f32 = 200.0;

/// The least share of a question's rarity a passage must cover to be shown (`Asked::covered`), and the amount that is
/// enough whatever the share: a long message about a mixture-of-experts model holds many words no passage has. Set by
/// 66 questions about nothing in the library and 879 about something in it (docs/handoffs/meaning-search.md).
const SHARE: f32 = 0.6;
const PLENTY: f32 = 28.0;
/// The least share of a question a one-word name must be for its facts to be shown (`Asked::names`).
const NAMED: f32 = 0.36;

/// The same for a passage's one-word title (`Asked::titled`): higher, since headings are often everyday words ("Install").
const TITLED: f32 = 0.42;

/// The question's words, each with how rare it is over every pack.
#[derive(Clone)]
pub struct Asked {
    words: Vec<(String, f32)>,
    /// The ones written like a code or a gene (TP53, CFTR), which name one thing even in a long message.
    codes: Vec<String>,
    whole: Whole,
    /// The rarity of a word that only `FEW` passages have.
    unheard: f32,
    /// What "how high" and the like ask for (`SAME`).
    how: Option<String>,
    /// Names in the question with a capital, a word at its start aside, whose words next to nothing in the library has.
    names: Vec<Vec<String>>,
    /// Names in it that end in a number, "Sogith 60", and every number it has (`twin`).
    numbered: Vec<(String, String)>,
    numbers: Vec<String>,
    /// All its words in order, for a title said word for word.
    said: Vec<String>,
}

const FEW: f32 = 8.0;

/// What a question names that means something only as a whole: SQLITE_MAX_COLUMN, 3.45.0, 15 April 2024, error 517. The
/// index has their parts, so that "max column" finds them too, and by parts alone 3.45.1 is as near as 3.45.0 and MIN/MAX
/// nearer than the name. Asked for by the Models project.
#[derive(Clone, Default)]
pub struct Whole(Vec<Exact>);

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    /// A name with an underscore. It names one thing in every pack, where many programs have a 1.2.0.
    Code,
    Version,
    Date,
    Number,
}

#[derive(Clone)]
struct Exact {
    kind: Kind,
    /// The ways it may be written, lower case, the first as phrases to search for.
    forms: Vec<String>,
    /// Its words as the index has them.
    parts: Vec<String>,
}

const MONTHS: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];
/// Words before a number that names an error ("error 517"), and what a passage may have there.
const NUMBERED: [&str; 6] = ["error", "code", "errno", "status", "signal", "http"];
/// Words that come with a version, a date or an error number and don't say whose it is.
const WHOSE: &[&str] = &["version", "release", "released", "releasing", "date", "error", "code", "result", "number", "status", "came", "come", "changed", "change", "mean", "program"];

fn is_number(w: &str) -> bool {
    !w.is_empty() && w.chars().all(|c| c.is_ascii_digit())
}

/// The dates in a question, each in the ways a text may write it.
fn dates_in(q: &str) -> Vec<Vec<String>> {
    let words: Vec<String> = q.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    let month = |w: &str| (w.len() >= 3).then(|| MONTHS.iter().position(|m| *m == w || m[..3] == *w || (w == "sept" && *m == "september"))).flatten().map(|m| m + 1);
    let day = |w: &str| {
        let w = ["st", "nd", "rd", "th"].iter().find_map(|e| w.strip_suffix(e)).unwrap_or(w);
        w.parse::<usize>().ok().filter(|d| is_number(w) && (1..=31).contains(d))
    };
    let year = |w: &str| w.parse::<usize>().ok().filter(|y| w.len() == 4 && is_number(w) && *y >= 1000);
    let iso_month = |w: &str| w.parse::<usize>().ok().filter(|m| w.len() == 2 && (1..=12).contains(m));
    words
        .windows(3)
        .filter_map(|w| {
            let (d, m, y) = if let (Some(d), Some(m), Some(y)) = (day(&w[0]), month(&w[1]), year(&w[2])) {
                (d, m, y)
            } else if let (Some(m), Some(d), Some(y)) = (month(&w[0]), day(&w[1]), year(&w[2])) {
                (d, m, y)
            } else {
                (day(&w[2])?, iso_month(&w[1])?, year(&w[0])?)
            };
            let long = MONTHS[m - 1];
            let mut forms = vec![format!("{y}-{m:02}-{d:02}")];
            for name in [long, &long[..3]] {
                forms.extend([format!("{d} {name} {y}"), format!("{name} {d}, {y}"), format!("{name} {d} {y}")]);
            }
            Some(forms)
        })
        .collect()
}

impl Whole {
    pub fn new(q: &str) -> Whole {
        let mut all: Vec<Exact> = Vec::new();
        let mut add = |kind: Kind, forms: Vec<String>, said: &str| {
            if !all.iter().any(|e| e.forms == forms) {
                let mut parts: Vec<String> = index_words(said).collect();
                parts.extend(index_words(&forms[0]));
                all.push(Exact { kind, forms, parts });
            }
        };
        for forms in dates_in(q) {
            let said = forms.join(" ");
            add(Kind::Date, forms, &said);
        }
        let mut before = "";
        for raw in q.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.')) {
            let w = raw.trim_matches('.');
            if w.is_empty() {
                continue;
            }
            let (low, named) = (w.to_lowercase(), before.to_lowercase());
            let digits = |p: &str| p.chars().next().is_some_and(|c| c.is_ascii_digit());
            if w.contains('_') && w.chars().filter(|c| c.is_alphanumeric()).count() >= 3 {
                add(Kind::Code, vec![low], w);
            } else if w.contains('.') && w.split('.').skip(1).all(digits) {
                // "2.5 atm" is an amount. A number with one dot is a version after the name of what has versions
                // ("Python 3.14", "version 3.14", "gpt-4.1") or joined to it ("qwen3.5", "v3.14").
                let of = ["version", "release", "v"].contains(&named.as_str()) || (before.starts_with(|c: char| c.is_ascii_uppercase()) && !is_asking(&named) && !crate::knowledge::words(&named).is_empty());
                let joined = q[..raw.as_ptr() as usize - q.as_ptr() as usize].ends_with('-') && !before.is_empty();
                if !digits(w) || w.split('.').count() > 2 || of || joined {
                    add(Kind::Version, vec![low.strip_prefix('v').filter(|v| digits(v)).unwrap_or(&low).to_string()], w);
                }
            } else if is_number(w) && NUMBERED.contains(&named.as_str()) {
                add(Kind::Number, NUMBERED.iter().map(|n| format!("{n} {w}")).chain([format!("({w})")]).collect(), w);
            }
            before = w;
        }
        Whole(all)
    }

    /// How many of them a passage holds, one in its title counting twice.
    pub fn held(&self, title: &str, text: &str) -> usize {
        self.holds(title, text).iter().sum()
    }

    /// For each: 2 when the title has it, 1 when the text does.
    fn holds(&self, title: &str, text: &str) -> Vec<usize> {
        if self.0.is_empty() {
            return Vec::new();
        }
        let (title, text) = (title.to_lowercase(), text.to_lowercase());
        let within = |t: &str, e: &Exact| e.forms.iter().any(|f| holds_whole(t, f));
        self.0.iter().map(|e| if within(&title, e) { 2 } else { usize::from(within(&text, e)) }).collect()
    }

    /// Whether a passage is titled with another of the kind asked about, and holds none that was asked for: 3.32.1 when
    /// the question says 3.32.0. It is about something else, however much of the rest matches.
    fn another(&self, title: &str, text: &str) -> bool {
        if self.0.is_empty() {
            return false;
        }
        let holds = self.holds(title, text);
        let has = |k: Kind| self.0.iter().zip(&holds).any(|(e, h)| e.kind == k && *h > 0);
        Whole::new(title).0.iter().any(|t| self.0.iter().any(|e| e.kind == t.kind) && !has(t.kind))
    }

    /// The passages that hold them first, among those the ones that define a code name, the order otherwise kept.
    pub fn first(&self, hits: &mut [Hit]) {
        hits.sort_by_cached_key(|h| {
            let text = h.fact.text.to_lowercase();
            let defines = self.codes().any(|c| holds_whole(&text, &format!("define {c}")));
            std::cmp::Reverse((self.held(&h.fact.title, &h.fact.text), defines))
        });
    }

    /// The code names, lower case.
    pub fn codes(&self) -> impl Iterator<Item = &String> {
        self.0.iter().filter(|e| e.kind == Kind::Code).map(|e| &e.forms[0])
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Where in a text the first of them stands, in bytes.
    pub fn at(&self, text: &str) -> Option<usize> {
        let low = text.to_lowercase();
        // Lower case can be longer or shorter than the text it came from.
        let found = self.0.iter().flat_map(|e| &e.forms).filter(|f| holds_whole(&low, f)).filter_map(|f| low.find(f.as_str())).min();
        found.filter(|_| low.len() == text.len())
    }
}

/// The name of what a passage is on, out of its title: "Thodaen Museum" for "Thodaen Museum (Survey report)", SQLITE_BUSY
/// for "SQLite: SQLITE_BUSY (result code 5)".
pub fn own_name(title: &str) -> &str {
    let t = title.rsplit_once(" (").filter(|(_, k)| k.ends_with(')')).map_or(title, |(t, _)| t);
    t.rsplit_once(": ").map_or(t, |(_, n)| n).trim()
}

/// What a passage is on, for a link to it: `own_name`, or its article's name when it is one of an article's numbered
/// passages. "Asymmetry: In physics" is on Asymmetry, and "in physics" in another article doesn't name it. A code in a
/// heading (SQLITE_BUSY) still names its passage.
fn linked_name<'a>(id: &str, title: &'a str) -> &'a str {
    let own = own_name(title);
    let last = title.rsplit(" > ").next().unwrap_or(title);
    let numbered = id.rsplit_once('-').is_some_and(|(a, n)| !a.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    match last.split_once(": ") {
        Some((article, _)) if numbered && !own.contains('_') => own_name(article),
        _ => own,
    }
}

/// The names in a text that some passage is titled with, as `linked_name` has them, in the text's order: runs of up to
/// `TITLE_WORDS` words from one with a capital, the longest at each. The library's own titles say where a name ends, since
/// a capital doesn't ("Stizinda cureskii", "Cepar team").
pub fn titles_in(lib: &Path, cfg: &Value, text: &str) -> Vec<String> {
    const TITLE_WORDS: usize = 5;
    const PLACES: usize = 60;
    let packs = open_on(lib, cfg);
    // Whether a title has the word: most runs are done with at their second word.
    let seen = std::cell::RefCell::new(HashMap::<String, bool>::new());
    let in_title = |w: &str| {
        *seen.borrow_mut().entry(w.to_string()).or_insert_with(|| packs.iter().any(|(_, o, s)| fields_of(&o.index.schema()).is_some_and(|f| s.doc_freq(&tantivy::Term::from_field_text(f.title, w)).unwrap_or(0) > 0)))
    };
    let at: Vec<(usize, &str)> = text.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.is_empty()).map(|w| (w.as_ptr() as usize - text.as_ptr() as usize, w)).collect();
    let mut out: Vec<String> = Vec::new();
    let mut after = 0;
    for (i, (from, _)) in at.iter().enumerate().filter(|(_, (_, w))| w.starts_with(char::is_uppercase) && !w.contains('_')).take(PLACES) {
        if i < after {
            continue;
        }
        // One sentence's words only.
        let run = at[i..].iter().take(TITLE_WORDS).take_while(|(b, w)| !text[*from..*b].contains(['\n', ';', '|']) && !text[*from..*b].match_indices('.').any(|(d, _)| !crate::lightwell::shortens(text, from + d)) && w.to_lowercase().split('_').all(&in_title)).count();
        for n in (1..=run).rev() {
            let (b, last) = at[i + n - 1];
            let name = &text[*from..b + last.len()];
            if n == 1 && (name.len() < 3 || is_asking(&name.to_lowercase()) || crate::knowledge::words(name).is_empty()) {
                continue;
            }
            if out.iter().any(|o| o == name) {
                after = i + n;
                break;
            }
            if !on_names(lib, cfg, &[name.to_string()]).is_empty() {
                out.push(name.to_string());
                after = i + n;
                break;
            }
        }
    }
    out
}

/// The passages on these things, by their whole names (`linked_name`), at most one each, in the names' order: an article's
/// opening rather than one of its sections.
pub fn on_names(lib: &Path, cfg: &Value, names: &[String]) -> Vec<Hit> {
    let packs = open_on(lib, cfg);
    let same = |a: &str, b: &str| index_words(a).eq(index_words(b));
    let find = |name: &String| {
        packs.iter().find_map(|(p, o, searcher)| {
            let f = fields_of(&o.index.schema())?;
            let (q, _) = QueryParser::for_index(&o.index, vec![f.title]).parse_query_lenient(&format!("\"{}\"", plain_query(name)));
            let top = searcher.search(&q, &TopDocs::with_limit(10).order_by_score()).ok()?;
            let ids = top.into_iter().filter_map(|(s, a)| Some((searcher.doc::<TantivyDocument>(a).ok()?.get_first(f.id)?.as_str()?.to_string(), s))).collect::<Vec<_>>();
            let on = |h: &Hit| same(linked_name(&h.fact.id, &h.fact.title), name);
            hits_by_id(lib, p, &ids).into_iter().filter(on).min_by_key(|h| !same(own_name(&h.fact.title), name))
        })
    };
    names.iter().filter_map(find).collect()
}

/// Whether `w` stands in `text` whole: 3.45.0 isn't in "3.45.0.1" or "13.45.0", and is in "v3.45.0" and "3.45.0.".
fn holds_whole(text: &str, w: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(w).any(|(i, _)| {
        let (a, z) = (&text[..i], &text[i + w.len()..]);
        let a = a.strip_suffix('v').filter(|b| w.starts_with(|c: char| c.is_ascii_digit()) && !b.ends_with(part)).unwrap_or(a);
        let mut z = z.chars();
        let ends = match z.next() {
            Some('.') => !z.next().is_some_and(part) || !w.contains('.'),
            c => !c.is_some_and(part),
        };
        ends && !a.ends_with(part) && !(w.contains('.') && a.ends_with('.'))
    })
}

/// Words as the index has them (letters and digits, lower case), each in the singular.
fn index_words(t: &str) -> impl Iterator<Item = String> + '_ {
    t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(|w| crate::knowledge::singular(&w.to_lowercase()))
}

/// Words said of the same thing in different kinds of word, the first standing for all: "how high" is answered by a height.
const SAME: &[&[&str]] = &[
    &["high", "height", "tall"],
    &["long", "length"],
    &["deep", "depth"],
    &["wide", "width"],
    &["heavy", "weight", "weigh"],
    &["old", "age"],
    &["fast", "speed"],
    &["build", "built", "builder"],
    &["born", "birth"],
    &["die", "death", "dead"],
];

/// A word without its ending, so that "open", "opened" and "opening" are one, and `SAME` words too.
fn root(w: &str) -> String {
    let same = |w: &str| SAME.iter().find(|s| s.contains(&w)).map(|s| s[0].to_string());
    if let Some(s) = same(w) {
        return s;
    }
    if w.len() < 5 || !w.chars().all(|c| c.is_ascii_lowercase()) {
        return w.to_string();
    }
    let cut = w.strip_suffix("ing").or_else(|| w.strip_suffix("ed")).filter(|c| c.len() >= 3 && c.contains(['a', 'e', 'i', 'o', 'u', 'y']));
    let mut c = cut.unwrap_or(w).to_string();
    let b = c.as_bytes();
    if cut.is_some() && b[b.len() - 1] == b[b.len() - 2] && !c.ends_with(['l', 's', 'e', 'o']) {
        c.pop();
    }
    let c = c.strip_suffix('e').unwrap_or(&c).to_string();
    same(&c).unwrap_or(c)
}

/// Each word of a text with the number that comes right after it, a version whole: ("sogith", "60"), ("python", "3.14").
/// The word is as written.
fn before_numbers(t: &str) -> Vec<(&str, &str)> {
    let words: Vec<&str> = t.split(|c: char| !(c.is_alphanumeric() || c == '.')).map(|w| w.trim_matches('.')).filter(|w| !w.is_empty()).collect();
    let number = |w: &str| w.split('.').all(is_number);
    words.windows(2).filter(|w| number(w[1]) && !number(w[0])).map(|w| (w[0], w[1])).collect()
}

/// Whether two numbers can be one thing's: the same, or one says it more closely (3 and 3.14).
fn same_number(a: &str, b: &str) -> bool {
    a.split('.').zip(b.split('.')).all(|(a, b)| a.trim_start_matches('0') == b.trim_start_matches('0'))
}

impl Asked {
    fn new(q: &str, counts: &AllPacks) -> Asked {
        use tantivy::query::Bm25StatisticsProvider as _;
        let all = counts.total_num_docs().unwrap_or(0) as f32;
        let mut words: Vec<String> = Vec::new();
        let plain = |w: &str| !crate::knowledge::words(w).is_empty() && !ASKING.contains(&w);
        for w in q.split(|c: char| !c.is_alphanumeric()).map(str::to_lowercase).filter(|w| plain(w)).map(|w| crate::knowledge::singular(&w)) {
            if !words.contains(&w) {
                words.push(w);
            }
        }
        let rarity = |have: f32| (1.0 + (all - have + 0.5) / (have + 0.5)).ln();
        let rare = |w: &String| {
            let forms = std::iter::once(w.clone()).chain(crate::knowledge::other_numbers(w));
            let of = |form: &str| {
                let Some((_, o, _)) = counts.0.first() else { return 0 };
                let Some(f) = fields_of(&o.index.schema()) else { return 0 };
                [f.title, f.text, f.topic].iter().filter_map(|f| counts.doc_freq(&tantivy::Term::from_field_text(*f, form)).ok()).max().unwrap_or(0)
            };
            let have = (forms.map(|x| of(&x)).sum::<u64>() as f32).min(all);
            rarity(have)
        };
        let code = |w: &str| {
            let has = |f: fn(char) -> bool| w.chars().any(f);
            w.len() >= 3 && has(|c| c.is_ascii_uppercase()) && !has(|c| c.is_ascii_lowercase()) && (has(|c| c.is_ascii_digit()) || q.chars().any(|c| c.is_ascii_lowercase()))
        };
        let how = q.to_lowercase().split_whitespace().collect::<Vec<_>>().windows(2).filter(|w| w[0] == "how").map(|w| w[1].to_string()).find(|w| SAME.iter().any(|s| s[0] == w));
        let codes = q.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| !w.contains('_')).filter(|w| code(w)).map(|w| crate::knowledge::singular(&w.to_lowercase())).collect();
        let words: Vec<(String, f32)> = words.into_iter().map(|w| { let r = rare(&w); (w, r) }).collect();
        let unheard = rarity(FEW.min(all / 4.0));
        let known = |n: &[String]| n.iter().any(|w| words.iter().any(|(a, r)| a == w && *r >= unheard));
        let names = crate::lightwell::capitalised(q).iter().map(|n| index_words(n).collect::<Vec<_>>()).filter(|n| known(n)).collect();
        let rare_word = |w: &str| words.iter().any(|(a, r)| *a == crate::knowledge::singular(w) && *r >= unheard);
        // "Print 5 rows" has no name in it: a capital counts past a sentence's first word, and a rare word anywhere.
        let starts = |w: &str| q[..w.as_ptr() as usize - q.as_ptr() as usize].trim_end().chars().next_back().is_none_or(|c| matches!(c, '.' | '?' | '!' | ':'));
        let pairs = before_numbers(q);
        let numbered = pairs.iter().filter(|(w, _)| (w.starts_with(char::is_uppercase) && !starts(w)) || rare_word(&w.to_lowercase())).map(|(w, n)| (w.to_lowercase(), n.to_string())).collect();
        let numbers = q.split(|c: char| !(c.is_alphanumeric() || c == '.')).map(|w| w.trim_matches('.')).filter(|w| !w.is_empty() && w.split('.').all(is_number)).map(str::to_string).collect();
        Asked { words, codes, whole: Whole::new(q), unheard, how, names, numbered, numbers, said: index_words(q).collect() }
    }

    /// Whether a passage is on another of the family asked about: Sogith 62 when the question says Sogith 60. What it
    /// says is true of the wrong one, which is worse than nothing. Not when it has the one asked about too, or when the
    /// question has its number as well ("Windows 10 or 11").
    fn twin(&self, title: &str, text: &str) -> bool {
        if self.numbered.is_empty() {
            return false;
        }
        let title = title.rsplit_once(" (").filter(|(_, k)| k.ends_with(')')).map_or(title, |(t, _)| t);
        let on: Vec<(String, &str)> = before_numbers(title).into_iter().map(|(w, n)| (w.to_lowercase(), n)).collect();
        self.numbered.iter().any(|(w, n)| {
            let asked = |a: &str, m: &str| a.eq_ignore_ascii_case(w) && same_number(n, m);
            on.iter().any(|(a, m)| a == w && !self.numbers.iter().any(|k| same_number(k, m)))
                && !on.iter().any(|(a, m)| asked(a, m))
                && !before_numbers(text).iter().any(|(a, m)| asked(a, m))
        })
    }

    /// Whether a passage is about the question. A search always has a best passage; with no pack about the question, the
    /// best one is still about something else. A question that names the pack ("rattle", "docs") wants it.
    fn enough(&self, h: &Hit) -> bool {
        if self.whole.another(&h.fact.title, &h.fact.text) || self.twin(&h.fact.title, &h.fact.text) {
            return false;
        }
        let pack = crate::knowledge::singular(&h.pack);
        let named = self.words.iter().any(|(w, _)| *w == pack);
        named || self.titled(&h.fact.title) || self.on_rare_name(&h.fact.title, &h.fact.text) || self.fits(&format!("{} {}", h.fact.title, h.fact.topic), &h.fact.text) || self.fits_past_its_source(h)
    }

    /// Whether a passage is about the question once the words that only say where to look are set aside: "thermostat
    /// rating temperature Army automotive manual" is about the thermostat fact from "Army TM 9-8000, Principles of
    /// Automotive Vehicles". Two words of the question must still be the passage's own.
    fn fits_past_its_source(&self, h: &Hit) -> bool {
        let words = |t: &str| index_words(t).map(|w| root(&w)).collect::<std::collections::HashSet<_>>();
        let from = words(&format!("{} {}", h.fact.source, h.pack_name));
        let own = words(&format!("{} {} {}", h.fact.title, h.fact.topic, h.fact.text));
        let left: Vec<(String, f32)> = self.words.iter().filter(|(w, _)| own.contains(&root(w)) || !from.contains(&root(w))).cloned().collect();
        if left.len() == self.words.len() || left.iter().filter(|(w, _)| own.contains(&root(w))).nth(1).is_none() {
            return false;
        }
        Asked { words: left, ..self.clone() }.fits(&format!("{} {}", h.fact.title, h.fact.topic), &h.fact.text)
    }

    /// Whether the question has a passage's name word for word, four words or more: "Who wrote I Do Not Come to You By
    /// Chance" is about it, common as its words are.
    pub fn quoted(&self, title: &str) -> bool {
        let all: Vec<String> = index_words(own_name(title)).collect();
        all.len() >= 4 && self.said.windows(all.len()).any(|w| w == all)
    }

    /// Whether the question holds a passage's whole title, and is about it: "what is the boiling point of
    /// tervane" wants the passage titled Tervane, which says "it boils at".
    fn titled(&self, title: &str) -> bool {
        let own = own_name(title);
        self.quoted(title) || self.unheard_of(own) || (index_words(own).nth(1).is_some() && self.titled_whole(own)) || self.titled_whole(title)
    }

    /// Whether the question names the thing a passage is on, by its whole name.
    pub fn is_on(&self, title: &str) -> bool {
        if self.twin(title, "") {
            return false;
        }
        let whole = Whole::new(own_name(title));
        if !whole.is_empty() {
            return self.whole.held(own_name(title), "") > 0;
        }
        self.unheard_of(own_name(title)) || (index_words(own_name(title)).nth(1).is_some() && self.titled_whole(own_name(title)))
    }

    /// Whether a one-word name is spelled like a program's (stechordb, LagrothStore), the question has it, and next to
    /// nothing in the library does: then it is what a long question is about, however small a part of it. A heading such
    /// as "Install" is a plain word with a capital.
    fn unheard_of(&self, name: &str) -> bool {
        let mut own = index_words(name);
        let (Some(w), None) = (own.next(), own.next()) else { return false };
        let spelled = name.starts_with(char::is_lowercase) || name.chars().skip(1).any(char::is_uppercase);
        (spelled || self.names.iter().any(|n| n[..] == [w.clone()])) && w.len() >= 5 && self.words.iter().any(|(a, r)| *a == w && *r >= self.unheard)
    }

    /// Whether a passage's title has the name the question is about, one next to nothing in the library has: "what is
    /// the opening date of the old Cepar Lodge by the river" is answered by "Cepar Lodge: doors", whatever other words it
    /// uses. One word alone must be how the title starts ("who wrote Hamlet" isn't about the gene "Transcription factor
    /// hamlet"), and without a capital ("the solvent tervane used in paint") the whole title, of a passage that shares
    /// something else with the question.
    fn on_rare_name(&self, title: &str, text: &str) -> bool {
        let own: Vec<String> = index_words(title).collect();
        let has = |n: &[String]| if n.len() == 1 { own.first() == n.first() } else { own.windows(n.len()).any(|w| w == n) };
        if self.names.iter().any(|n| has(n)) {
            return true;
        }
        let one: Vec<String> = index_words(own_name(title)).collect();
        let shares = || {
            let text: std::collections::HashSet<String> = index_words(text).map(|w| root(&w)).collect();
            self.words.iter().any(|(w, _)| *w != one[0] && text.contains(&root(w)))
        };
        one.len() == 1 && self.words.iter().any(|(a, r)| *a == one[0] && *r >= self.unheard) && shares()
    }

    /// Whether a second passage has a word of the question that the first hasn't.
    pub fn adds(&self, first: &Hit, second: &Hit) -> bool {
        let words = |h: &Hit| index_words(&format!("{} {}", h.fact.title, h.fact.text)).map(|w| root(&w)).collect::<std::collections::HashSet<_>>();
        let (first, second) = (words(first), words(second));
        self.words.iter().map(|(w, _)| root(w)).chain(self.how.clone()).any(|w| second.contains(&w) && !first.contains(&w))
    }

    fn titled_whole(&self, title: &str) -> bool {
        let mut own = index_words(title).filter(|w| !crate::knowledge::words(w).is_empty()).peekable();
        own.peek().is_some() && own.all(|w| self.words.iter().any(|(a, _)| *a == w)) && (self.covered(title, "").0 >= TITLED || self.coded(title) || index_words(title).filter(|w| self.words.iter().any(|(a, _)| a == w)).nth(1).is_some())
    }

    /// `enough`, for a text and its title.
    pub fn fits(&self, title: &str, text: &str) -> bool {
        if self.whole.another(title, text) || self.twin(title, text) {
            return false;
        }
        let (share, amount) = self.covered(title, text);
        let holds = self.whole.holds(title, text);
        share >= SHARE || amount >= PLENTY || self.coded(title) || self.wholly(title, text, &holds) || (share >= NAMED && (self.coded(text) || holds.iter().any(|h| *h > 0)))
    }

    /// Whether a passage has the very code name asked about, or its title the version, date or error number. Many
    /// programs have a 1.2.0, so past a code name it must also share a word that says whose it is, if there is one.
    fn wholly(&self, title: &str, text: &str, holds: &[usize]) -> bool {
        let mut held = self.whole.0.iter().zip(holds).filter(|(e, h)| **h == 2 || (**h == 1 && e.kind == Kind::Code)).map(|(e, _)| e).peekable();
        if held.peek().is_none() {
            return false;
        }
        let whose: Vec<&String> = self.words.iter().map(|(w, _)| w).filter(|w| !WHOSE.contains(&String::as_str(w)) && !self.whole.0.iter().any(|e| e.parts.contains(w))).collect();
        held.any(|e| e.kind == Kind::Code) || whose.is_empty() || index_words(title).chain(index_words(text)).any(|w| whose.contains(&&w))
    }

    /// The question's words that a passage has only by accident: parts of a whole name it doesn't hold.
    fn stray(&self, holds: &[usize]) -> Vec<&String> {
        let (held, not): (Vec<_>, Vec<_>) = self.whole.0.iter().zip(holds).partition(|(_, h)| **h > 0);
        not.iter().flat_map(|(e, _)| &e.parts).filter(|p| !held.iter().any(|(e, _)| e.parts.contains(p))).collect()
    }

    /// Whether a text holds one of the question's codes.
    fn coded(&self, name: &str) -> bool {
        index_words(name).any(|w| self.codes.contains(&w))
    }

    /// Whether a name the question holds is what it asks about, so that what is known of it belongs in the answer even
    /// where the other words don't match ("what does haemoglobin attach to"). A name of two words or more is; one word
    /// must be a fair part of the question, or "how do I train my dog to sit" gets facts about Dogs.
    pub fn names(&self, name: &str) -> bool {
        if self.twin(name, "") {
            return false;
        }
        let own: Vec<String> = index_words(name).collect();
        self.words.iter().filter(|(w, _)| own.contains(w)).count() >= 2 || self.covered(name, "").0 >= NAMED || self.coded(name)
    }

    /// How much of the question a passage is about: the share of its words' rarity the passage covers (0 to 1), and the
    /// amount. A word in the title counts whole; one in the text counts more the more often it comes, for the passage's
    /// length, so a long program that has every word somewhere is not about them all.
    fn covered(&self, title: &str, text: &str) -> (f32, f32) {
        let total: f32 = self.words.iter().map(|(_, r)| r).sum();
        if total <= 0.0 {
            return (1.0, 0.0);
        }
        let holds = self.whole.holds(title, text);
        let stray = self.stray(&holds);
        let whole: Vec<&String> = self.whole.0.iter().zip(&holds).filter(|(_, h)| **h > 0).flat_map(|(e, _)| &e.parts).collect();
        let title: std::collections::HashSet<String> = index_words(title).collect();
        // A question asks for what a fact states: "how are cocoa beans best stored" is covered by "Storing cocoa
        // beans", so a word counts when its doing form is there instead.
        let forms = |w: &String| {
            let mut f = vec![w.clone()];
            f.extend(crate::lightwell::ing_form(w));
            f
        };
        let (mut n, mut times) = (0u32, HashMap::<String, u32>::new());
        for w in index_words(text) {
            n += 1;
            if let Some((a, _)) = self.words.iter().find(|(a, _)| forms(a).contains(&w)) {
                *times.entry(a.clone()).or_default() += 1;
            }
        }
        let long = 0.5 * (0.25 + 0.75 * n as f32 / USUAL_WORDS);
        let got: f32 = self
            .words
            .iter()
            .filter(|(w, _)| !stray.contains(&w))
            .map(|(w, r)| if whole.contains(&w) || forms(w).iter().any(|f| title.contains(f)) { *r } else { let t = times.get(w).copied().unwrap_or(0) as f32; r * t / (t + long) })
            .sum();
        (got / total, got)
    }
}

/// The best `n` pieces of each pack for the words `q`, unsorted.
fn words_in(packs: &[(Pack, Arc<Open>, tantivy::Searcher)], counts: &AllPacks, q: &str, whole: &Whole, n: usize) -> Vec<Hit> {
    let mut hits = Vec::new();
    for (p, o, searcher) in packs {
        let Some(f) = fields_of(&o.index.schema()) else { continue };
        let mut qp = QueryParser::for_index(&o.index, vec![f.title, f.topic, f.text]);
        qp.set_field_boost(f.title, 2.0);
        let (query, _) = qp.parse_query_lenient(q);
        let Ok(mut top) = searcher.search_with_statistics_provider(&query, &TopDocs::with_limit(n).order_by_score(), counts) else { continue };
        // Passages with a whole name's parts in a row, which the pack's best `n` by parts alone may leave out.
        // "sqlite delete" in a row is often prose, so a code name's definition is looked for by itself.
        let defined = whole.codes().map(|c| format!("define {c}"));
        for w in whole.0.iter().flat_map(|e| e.forms.clone()).chain(defined) {
            let (phrase, _) = qp.parse_query_lenient(&format!("\"{}\"", plain_query(&w)));
            let phrase = Box::new(tantivy::query::ConstScoreQuery::new(phrase, 0.0));
            let both = tantivy::query::BooleanQuery::new(vec![(tantivy::query::Occur::Must, phrase), (tantivy::query::Occur::Must, query.box_clone())]);
            let Ok(more) = searcher.search_with_statistics_provider(&both, &TopDocs::with_limit(4 * n).order_by_score(), counts) else { continue };
            for m in more {
                if !top.iter().any(|(_, a)| *a == m.1) {
                    top.push(m);
                }
            }
        }
        for (score, addr) in top {
            let Ok(d) = searcher.doc::<TantivyDocument>(addr) else { continue };
            hits.push(Hit {
                fact: piece_of(&f, &p.id, &d),
                pack: p.id.clone(),
                pack_name: p.name.clone(),
                kind: p.kind.clone(),
                score,
            });
        }
    }
    hits
}

/// The best `n` pieces of the one pack `id` for `query`, best first, its words weighed over this pack and all that are
/// on: what looked_up.rs searches its own pack with, and judges itself.
pub fn search_one(lib: &Path, cfg: &Value, id: &str, query: &str, n: usize) -> Vec<Hit> {
    let all = plain_query(query);
    let mut packs = opened_of(lib, packs(lib).0.into_iter().filter(|p| p.id == id));
    let own = packs.len();
    packs.extend(open_on(lib, cfg).into_iter().filter(|(p, _, _)| p.id != id));
    let counts = AllPacks(&packs);
    let mut hits = words_in(&packs[..own], &counts, &both_numbers(&all), &Whole::new(query), n);
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.fact.id.cmp(&b.fact.id)));
    hits
}

/// The best `n` pieces across the packs that are on, about the question or not: for a caller that says they are only near.
pub fn search_loose(lib: &Path, cfg: &Value, query: &str, n: usize) -> Vec<Hit> {
    let packs = open_on(lib, cfg);
    let mut hits = words_in(&packs, &AllPacks(&packs), &both_numbers(&plain_query(query)), &Whole::new(query), n);
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.pack.cmp(&b.pack)).then(a.fact.id.cmp(&b.fact.id)));
    hits
}

/// `search_loose`, with the pieces that hold a word next to nothing in the library has (`FEW`) first, those with the most
/// such words leading: of "Vexley kettle error" the one page on a Vexley tells more than many on kettles and errors.
pub fn search_near(lib: &Path, cfg: &Value, query: &str, n: usize) -> Vec<Hit> {
    let packs = open_on(lib, cfg);
    let counts = AllPacks(&packs);
    let asked = Asked::new(&plain_query(query), &counts);
    let rare: Vec<&(String, f32)> = asked.words.iter().filter(|(w, r)| *r >= asked.unheard && w.len() >= 3 && !is_number(w)).collect();
    let mut hits: Vec<Hit> = rare.iter().flat_map(|(w, _)| words_in(&packs, &counts, &both_numbers(w), &Whole::default(), n)).collect();
    let holds = |h: &Hit| {
        let has: std::collections::HashSet<String> = index_words(&format!("{} {}", h.fact.title, h.fact.text)).collect();
        rare.iter().filter(|(w, _)| has.contains(w)).map(|(_, r)| *r).sum::<f32>()
    };
    let by = |a: &Hit, b: &Hit| holds(b).total_cmp(&holds(a)).then(b.score.total_cmp(&a.score)).then(a.pack.cmp(&b.pack)).then(a.fact.id.cmp(&b.fact.id));
    hits.sort_by(by);
    hits.extend(search_loose(lib, cfg, query, n));
    let mut seen = std::collections::HashSet::new();
    hits.retain(|h| !asked.twin(&h.fact.title, &h.fact.text) && seen.insert((h.pack.clone(), h.fact.id.clone())));
    hits.truncate(n);
    hits
}

/// The best `n` pieces for `query` across the packs that are on, best first. For a question of three words or more, a
/// piece that shares only one of them is left out while another shares two. Nothing about the question gives nothing
/// (`Asked::enough`).
pub fn search(lib: &Path, cfg: &Value, query: &str, n: usize) -> Vec<Hit> {
    search_about(lib, cfg, query, query, n)
}

/// The same, where `query` is the words to match on and `about` is the question they came from. A caller that adds
/// word forms of its own ("storing" for "stored") matches on those, while the fit check stays on what was asked.
pub fn search_about(lib: &Path, cfg: &Value, query: &str, about: &str, n: usize) -> Vec<Hit> {
    // "in", "a" and "how" find a pig in a blanket when the question is about a banana: they count only when a
    // question has nothing else.
    let all = plain_query(query);
    let asked_about = plain_query(about);
    let whole = Whole::new(about);
    let content = all.split(' ').filter(|w| !crate::knowledge::words(w).is_empty()).collect::<Vec<_>>().join(" ");
    let q = both_numbers(if content.is_empty() { &all } else { &content });
    if q.is_empty() || n == 0 {
        return Vec::new();
    }
    let open_packs = open_on(lib, cfg);
    let counts = AllPacks(&open_packs);
    let fits = Asked::new(&about.split_whitespace().take(32).collect::<Vec<_>>().join(" "), &counts);
    let mut hits = words_in(&open_packs, &counts, &q, &whole, n);
    hits.retain(|h| fits.enough(h));
    let asked = crate::lightwell::word_set(&asked_about);
    if asked.len() >= 3 {
        let two = |h: &Hit| crate::lightwell::word_set(&format!("{} {} {}", h.fact.title, h.fact.topic, h.fact.text)).intersection(&asked).nth(1).is_some();
        let good: Vec<Hit> = hits.iter().filter(|h| two(h)).cloned().collect();
        if !good.is_empty() {
            hits = good;
        }
    }
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.pack.cmp(&b.pack)).then(a.fact.id.cmp(&b.fact.id)));
    whole.first(&mut hits);
    hits.truncate(n);
    hits
}

/// Every piece of the pack at `pack_dir` as (id, title, text), in index order: what meaning search embeds.
pub fn pieces(pack_dir: &Path) -> Result<Vec<(String, String, String)>, String> {
    let o = open(pack_dir)?;
    let f = fields_of(&o.index.schema()).ok_or("the pack's index is from another version")?;
    let searcher = o.reader.searcher();
    let mut out = Vec::new();
    for seg in searcher.segment_readers() {
        let store = seg.get_store_reader(64).map_err(|e| e.to_string())?;
        for doc in seg.doc_ids_alive() {
            let Ok(d) = store.get::<TantivyDocument>(doc) else { continue };
            let g = |x: Field| d.get_first(x).and_then(|v| v.as_str()).unwrap_or("").to_string();
            out.push((g(f.id), g(f.title), g(f.text)));
        }
    }
    Ok(out)
}

/// Each piece's id, topic and title, in index order, without keeping their text: what the tree is made of.
pub fn each_title(pack_dir: &Path, f: &mut dyn FnMut(&str, &str, &str)) {
    let Ok(o) = open(pack_dir) else { return };
    let Some(at) = fields_of(&o.index.schema()) else { return };
    for seg in o.reader.searcher().segment_readers() {
        let Ok(store) = seg.get_store_reader(64) else { continue };
        for doc in seg.doc_ids_alive() {
            let Ok(d) = store.get::<TantivyDocument>(doc) else { continue };
            let g = |x: Field| d.get_first(x).and_then(|v| v.as_str()).unwrap_or("");
            f(g(at.id), g(at.topic), g(at.title));
        }
    }
}

/// The pieces of one pack with these ids, in the order given, each scored as given (meaning search's results).
pub fn hits_by_id(lib: &Path, p: &Pack, ids: &[(String, f32)]) -> Vec<Hit> {
    let Ok(o) = open(&lib.join(&p.id)) else { return Vec::new() };
    let Some(f) = fields_of(&o.index.schema()) else { return Vec::new() };
    let searcher = o.reader.searcher();
    let mut out = Vec::new();
    for (id, score) in ids {
        let q = tantivy::query::TermQuery::new(tantivy::Term::from_field_text(f.id, id), tantivy::schema::IndexRecordOption::Basic);
        let Ok(top) = searcher.search(&q, &TopDocs::with_limit(1).order_by_score()) else { continue };
        let Some((_, addr)) = top.into_iter().next() else { continue };
        let Ok(d) = searcher.doc::<TantivyDocument>(addr) else { continue };
        out.push(Hit {
            fact: piece_of(&f, &p.id, &d),
            pack: p.id.clone(),
            pack_name: p.name.clone(),
            kind: p.kind.clone(),
            score: *score,
        });
    }
    out
}

/// Whether any pack is installed and on (the lookup tool is offered for the library only then).
pub fn any_on(lib: &Path, cfg: &Value) -> bool {
    packs(lib).0.iter().any(|p| pack_on(cfg, &p.id))
}

/// The names of the packs that are on, for the tool's description.
pub fn names_on(lib: &Path, cfg: &Value) -> Vec<String> {
    packs(lib).0.into_iter().filter(|p| pack_on(cfg, &p.id)).map(|p| p.name).collect()
}

// ---------------------------------------------------------------- routes (group "knowledge")

pub(crate) fn today() -> String {
    crate::agent::run_tools::ymd(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0))
}

/// GET /api/knowledge/packs: the installed packs, each with whether it is on, the switch, and what could not be read.
pub fn get_packs(b: &crate::Brain, _c: &crate::Call) -> crate::Reply {
    let cfg = b.cfg();
    let lib = dir(&b.home);
    let (list, problems) = packs(&lib);
    let jobs = crate::library_get::jobs().lock().unwrap_or_else(|e| e.into_inner()).clone();
    let model = crate::library_embed::model_of(&cfg);
    let rows: Vec<Value> = list
        .iter()
        .map(|p| {
            let mut v = p.to_json();
            v["on"] = json!(pack_on(&cfg, &p.id));
            v["stale"] = json!(stale(&lib, p));
            v["holdsFacts"] = json!(holds_facts(&lib, &p.id));
            v["meaning"] = crate::library_embed::about(&lib.join(&p.id));
            // Under the name Settings has for it, which is what the panel compares.
            if let Some(m) = model.as_deref().filter(|m| v["meaning"]["model"].as_str().is_some_and(|x| crate::library_embed::same_model(x, m))) {
                v["meaning"]["model"] = json!(m);
            }
            v["meaningStopped"] = crate::library_embed::stopped_at(&lib.join(&p.id));
            v["job"] = jobs.get(&p.id).cloned().unwrap_or(Value::Null);
            v
        })
        .collect();
    crate::Reply::ok(json!({ "packs": rows, "lookup": crate::knowledge::tool_on(&cfg), "embedModel": model, "rented": crate::serverless::job_view(b), "brains": crate::library_facts::brains_here(&cfg, &b.machine), "folder": lib.to_string_lossy(), "problems": problems }))
}

/// POST /api/knowledge/packs/import {id, name, kind, licence, source, file}: builds a pack from a fact file (JSON
/// lines) on this computer. Local callers only.
pub fn post_import(b: &crate::Brain, c: &crate::Call) -> crate::Reply {
    if !c.local {
        return crate::Reply::err(403, "Only this computer can add knowledge packs.");
    }
    let body = c.body.clone().unwrap_or(Value::Null);
    let Some(meta) = Pack::from_json(&body) else { return crate::Reply::err(400, "a pack id is 1 to 64 lower-case letters, digits and dashes") };
    let file = body.get("file").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let raw = match std::fs::File::open(&file) {
        Ok(f) => f,
        Err(e) => return crate::Reply::err(400, &format!("can't read the fact file: {e}")),
    };
    use std::io::BufRead;
    let lines = std::io::BufReader::new(raw).lines().map_while(Result::ok);
    match build(&dir(&b.home), &meta, lines, &today()) {
        Ok(done) => crate::Reply::ok(json!({ "ok": true, "id": meta.id, "facts": done.facts, "skipped": done.skipped, "problems": done.problems })),
        Err(e) => crate::Reply::err(400, &e),
    }
}

/// Ticks pack `id` on or off in the "knowledgePacks" setting; a benchmark pack takes the facts read from it along.
fn switched(lib: &Path, map: &mut serde_json::Map<String, Value>, id: &str, on: bool) {
    let mut ids = vec![id.to_string()];
    if about(lib, id).is_some_and(|v| v["kind"] == "benchmark") {
        ids.extend(["facts", "trial-facts"].map(|x| format!("{id}-{x}")).into_iter().filter(|x| lib.join(x).is_dir()));
    }
    for id in ids {
        if on {
            map.remove(&id);
        } else {
            map.insert(id, Value::Bool(false));
        }
    }
}

/// POST /api/knowledge/packs/switch {id, on}: ticks one pack on or off (settings.json "knowledgePacks"). A benchmark
/// pack takes the facts read from it along, so a run with it off really is without its answers.
pub fn post_switch(b: &crate::Brain, c: &crate::Call) -> crate::Reply {
    let body = c.body.clone().unwrap_or(Value::Null);
    let id = body.get("id").and_then(Value::as_str).unwrap_or("");
    if !valid_id(id) {
        return crate::Reply::err(400, "no such pack");
    }
    let on = body.get("on") == Some(&Value::Bool(true));
    let mut map = b.cfg().get("knowledgePacks").and_then(Value::as_object).cloned().unwrap_or_default();
    switched(&dir(&b.home), &mut map, id, on);
    match crate::config::Settings::open(&b.home, &b.machine).replace(&json!({ "knowledgePacks": map })) {
        Ok(()) => crate::Reply::ok(json!({ "ok": true, "id": id, "on": on })),
        Err(e) => crate::Reply::err(500, &e.to_string()),
    }
}

/// POST /api/knowledge/packs/remove {id}: deletes an installed pack from the library folder. Local callers only.
pub fn post_remove(b: &crate::Brain, c: &crate::Call) -> crate::Reply {
    if !c.local {
        return crate::Reply::err(403, "Only this computer can remove knowledge packs.");
    }
    let id = c.body.as_ref().and_then(|v| v.get("id")).and_then(Value::as_str).unwrap_or("").to_string();
    match remove(&dir(&b.home), &id) {
        Ok(()) => crate::Reply::ok(json!({ "ok": true, "id": id })),
        Err(e) => crate::Reply::err(400, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lightsmith-library-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn meta(id: &str, kind: &str) -> Pack {
        Pack { id: id.into(), name: format!("{id} pack"), kind: kind.into(), licence: "CC BY 4.0".into(), source: "test".into(), facts: 0, built: String::new() }
    }

    fn line(id: &str, title: &str, text: &str) -> String {
        json!({ "id": id, "title": title, "text": text, "topic": "physics" }).to_string()
    }

    #[test]
    fn a_long_program_goes_in_and_comes_back_whole() {
        let lib = tmp("whole");
        let program = format!("fn main() {{\n{}}}", "    let total = add(total, 1);\n".repeat(300));
        let line = json!({ "id": "p", "title": "Rattle program: adder", "text": program }).to_string();
        let meta = Pack::from_json(&json!({ "id": "rattle", "name": "Rattle", "kind": "reference" })).unwrap();
        build(&lib, &meta, [line].into_iter(), "2026-12-23").unwrap();
        let found = crate::lightwell::search(&lib, &json!({}), "rattle adder program", 5);
        assert_eq!(found[0].fact.text, program);
        let none = crate::knowledge::Shelf::default();
        assert!(crate::knowledge::tool_answer(&none, &none, &found, "rattle adder program").contains(&program));
        let _ = std::fs::remove_dir_all(&lib);
    }

    /// Two packs of ten passages each, so everyday words are common and names are rare.
    fn two_packs(lib: &Path) {
        let ship = |i: u32| line(&format!("s{i}"), &format!("Harbour {i}"), &format!("Ships wait at quay {i} while the crew loads cargo and the captain signs papers."));
        let long = format!("{} person moon first walk {}", "let x = step(x); ".repeat(400), "let y = step(y); ".repeat(400));
        build(lib, &meta("ships", "reference"), (0..9).map(ship).chain([line("p", "Program", &long)]), "2026-12-23").unwrap();
        let body = |i: u32| line(&format!("b{i}"), &format!("Organ {i}"), &format!("Organ {i} is part of the body and does its work with blood from the heart."));
        let gene = line("g", "Cell guardian protein", "The gene TP53 makes this protein, found in the nucleus of the cell.");
        build(lib, &meta("bodies", "reference"), (0..9).map(body).chain([gene]), "2026-12-23").unwrap();
    }

    #[test]
    fn a_word_only_one_passage_has_leads_what_is_near() {
        let lib = tmp("near");
        two_packs(&lib);
        let near = search_near(&lib, &json!({}), "which organ and blood and heart has the nucleus", 2);
        assert_eq!(near[0].fact.id, "g", "one passage has a nucleus, nine have blood");
        assert_eq!(near.len(), 2, "and what is loosely near follows");
        assert!(search_near(&lib, &json!({}), "zebra crossing", 2).is_empty());
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_passage_titled_with_the_thing_asked_about_is_found() {
        let lib = tmp("titled");
        let mut lines: Vec<String> = (0..200).map(|i| line(&format!("p{i}"), &format!("Topic {i}"), ["The boiling water reached the point.", "A cat slept by the door."][i % 2])).collect();
        lines.push(line("t", "Tervane", "It boils at 131.4 degrees."));
        lines.push(line("l", "Selvar Lodge: doors", "It first opened on 3 May 1911."));
        lines.push(line("h", "Transcription factor hamlet", "A gene of the fruit fly."));
        lines.push(line("i", "Install", "Run the file and follow the steps."));
        build(&lib, &meta("a", "reference"), lines.into_iter(), "2026-12-24").unwrap();
        let first = |q: &str| search(&lib, &json!({}), q, 3).first().map(|h| h.fact.id.clone());
        assert_eq!(first("What is the boiling point of tervane?").as_deref(), Some("t"));
        assert_eq!(first("What is the boiling point of the solvent tervane used in paint?").as_deref(), Some("t"), "boils");
        assert_eq!(first("how do I train my hamster and install a big wooden wheel for tervane").as_deref(), None, "one word of many");
        assert_eq!(first("What is the opening date of the old Selvar Lodge by the river that my aunt likes?").as_deref(), Some("l"));
        assert_eq!(first("who wrote Hamlet and when was the play printed for the crowd").as_deref(), None);
        let _ = std::fs::remove_dir_all(&lib);
        let same = |a: &str, b: &str| root(a) == root(b);
        assert!(same("open", "opened") && same("opening", "open") && same("stopped", "stop") && same("high", "height") && same("store", "storing") && same("weighed", "weight"));
        assert!(!same("bed", "bee") && !same("ring", "red") && !same("string", "stred") && !same("built", "bolt"));
    }

    #[test]
    fn a_question_about_nothing_in_the_packs_gets_nothing() {
        let lib = tmp("nothing");
        two_packs(&lib);
        let ids = |q: &str| search(&lib, &json!({}), q, 5).into_iter().map(|h| h.fact.id).collect::<Vec<_>>();
        for q in ["how do I train my dog to do its work", "recommend a good book about the Roman Empire", "who was the first person to walk on the moon"] {
            assert_eq!(ids(q), Vec::<String>::new(), "{q}");
        }
        assert_eq!(ids("what does the captain sign").len(), 5);
        assert_eq!(ids("cargo").len(), 5);
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_code_or_the_packs_own_name_is_enough() {
        let lib = tmp("codes");
        two_packs(&lib);
        let ids = |q: &str| search(&lib, &json!({}), q, 5).into_iter().map(|h| h.fact.id).collect::<Vec<_>>();
        assert_eq!(ids("what illnesses does TP53 cause"), ["g"]);
        assert_eq!(ids("tell me about wooden sailing cargo boats"), Vec::<String>::new());
        assert_eq!(ids("tell me about wooden sailing cargo ships").len(), 5);
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn another_of_the_family_is_not_the_one_asked_about() {
        let lib = tmp("twins");
        let alloys = [58, 62, 64].map(|n| line(&format!("a{n}"), &format!("Sogith {n}"), &format!("Sogith {n} is an alloy with a density of 7.{n} grams per cubic centimetre.")));
        let probes = [8, 9].map(|n| line(&format!("p{n}"), &format!("Breistev {n} probe"), &format!("The Breistev {n} probe was launched on {n} May 1971.")));
        let more = [
            line("next", "Sogith 70", "Sogith 70 took the place of Sogith 60, and has twice its density."),
            line("py", "Python 3.14", "Python 3.14 has template strings."),
            line("book", "I Do Not Come to You By Chance", "A novel by Adaobi Tricia Nwaubani."),
        ];
        let filler = (0..40).map(|i| line(&format!("f{i}"), &format!("Meadow {i}a"), "Grass, clover and a stream, in print."));
        build(&lib, &meta("things", "reference"), alloys.into_iter().chain(probes).chain(more).chain(filler), "2026-12-24").unwrap();
        let ids = |q: &str| {
            let mut v: Vec<String> = search(&lib, &json!({}), q, 5).into_iter().map(|h| h.fact.id).collect();
            v.sort();
            v
        };
        assert_eq!(ids("What is the density of the alloy Sogith 60?"), ["next"], "one that speaks of the one asked about stays");
        assert_eq!(ids("When was the Breistev 5 probe launched?"), Vec::<String>::new());
        assert_eq!(ids("when was the breistev 5 probe launched"), Vec::<String>::new());
        assert_eq!(ids("When was the Breistev 8 probe launched?"), ["p8"]);
        assert_eq!(ids("Which is denser, Sogith 58 or 62?"), ["a58", "a62"]);
        assert_eq!(ids("What is the density of Sogith alloys?").len(), 4, "the family itself");
        assert_eq!(ids("What are the template strings in Python 3?"), ["py"]);
        assert!(!asked(&lib, &json!({}), "Print 5 rows of a table").twin("Print 10 rows", ""), "no name ends in this number");
        assert_eq!(ids("Who wrote I Do Not Come to You By Chance?"), ["book"]);
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn code_names_and_versions_are_whole() {
        let of = |q: &str| Whole::new(q).0.into_iter().map(|mut e| e.forms.remove(0)).collect::<Vec<_>>();
        assert_eq!(of("What is SQLITE_MAX_COLUMN, and sqlite3_get_table()?"), ["sqlite_max_column", "sqlite3_get_table"]);
        assert_eq!(of("When was SQLite 3.45.0 released? And v3.46, Python 3.14, gpt-4.1 or qwen3.5?"), ["3.45.0", "3.46", "3.14", "4.1", "qwen3.5"]);
        assert_eq!(of("What came out on 15 April 2024, May 1st, 2023 and 2022-01-09? I got error 517, not 12 apples."), ["2024-04-15", "2023-05-01", "2022-01-09", "error 517"]);
        for text in ["released 2024-04-15", "on 15 April 2024.", "Apr 15, 2024"] {
            assert_eq!(Whole::new("out on April 15, 2024").held("", text), 1, "{text}");
        }
        assert_eq!(of("At 2.5 atm, how much is 3.7 grams of node.js, e.g. TP53 or x_1?"), Vec::<String>::new());
        for (text, w, yes) in [("the sqlite_max_column limit", "sqlite_max_column", true), ("sqlite_max_columns", "sqlite_max_column", false), ("version 3.45.0.", "3.45.0", true), ("v3.45.0", "3.45.0", true), ("3.45.0.1", "3.45.0", false), ("13.45.0", "3.45.0", false), ("1.3.45.0", "3.45.0", false), ("dev3.45.0", "3.45.0", false), ("use sqlite_max_column.x", "sqlite_max_column", true)] {
            assert_eq!(holds_whole(text, w), yes, "{w} in {text}");
        }
    }

    #[test]
    fn a_whole_code_name_or_version_comes_first() {
        let lib = tmp("whole");
        let release = |i: u32| line(&format!("r{i}"), &format!("Tervane version 3.45.{i}, released 2024-01-{:02}", i + 10), &format!("Tervane release notes. Tervane 3.45.{i} was released with fixes to the 3.45 series, version 3."));
        let near = |i: u32| line(&format!("n{i}"), "Max and min of a column", &format!("The max() of a column, tervane's column max: the max column value {i}."));
        let limit = line("limit", "Limits", "The default is 2000 columns. TERVANE_MAX_COLUMN can be lowered when it is built, and many other limits are set in the same way, each with its own name and its own default.");
        build(&lib, &meta("manual", "reference"), (0..12).map(release).chain((0..12).map(near)).chain([limit]), "2026-12-24").unwrap();
        let ids = |q: &str| search(&lib, &json!({}), q, 5).into_iter().map(|h| h.fact.id).collect::<Vec<_>>();
        for i in 0..12 {
            assert_eq!(ids(&format!("When was Tervane 3.45.{i} released?"))[0], format!("r{i}"));
        }
        assert_eq!(ids("What is TERVANE_MAX_COLUMN?")[0], "limit");
        assert_eq!(ids("tervane_max_column")[0], "limit");
        assert_eq!(ids("Which Tervane version came out on 15 January 2024?"), ["r5"]);
        assert!(ids("When was Tervane 3.99.0 released?").is_empty(), "another release is no answer");
        assert!(ids("What is TERVANE_MAX_DEPTH?").is_empty());
        assert!(ids("How is butter 3.45.1 churned on a farm in winter?").is_empty());
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn error_numbers_and_two_sources_on_one_thing_are_found() {
        let lib = tmp("numbers");
        let code = |i: u32| line(&format!("c{i}"), &format!("Tervane: TERVANE_FAULT_{i} (result code {})", 500 + i), &format!("An extended code for a fault of kind {i}."));
        let two = ["Reader's guide", "Survey report"].map(|s| line(&s[..1].to_lowercase(), &format!("Thodaen Museum ({s})"), "It was opened to the public on 3 May 1911 by the town."));
        build(&lib, &meta("manual", "reference"), (0..12).map(code).chain(two), "2026-12-24").unwrap();
        let ids = |q: &str| search(&lib, &json!({}), q, 5).into_iter().map(|h| h.fact.id).collect::<Vec<_>>();
        assert_eq!(ids("My program got error 507 from Tervane"), ["c7"]);
        assert!(ids("My program got error 599 from Tervane").is_empty());
        assert!(ids("My program got error 507 from Postgres").is_empty(), "another program's 507");
        let mut both = ids("On what date did the Thodaen Museum open?");
        both.sort();
        assert_eq!(both, ["r", "s"]);
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn ids_are_plain() {
        assert!(valid_id("openstax-physics"));
        assert!(!valid_id(""));
        assert!(!valid_id("-x"));
        assert!(!valid_id("../x"));
        assert!(!valid_id("Big"));
        assert!(!valid_id(&"a".repeat(65)));
    }

    #[test]
    fn a_pack_is_built_searched_switched_off_and_removed() {
        let lib = tmp("build");
        let lines = vec![
            line("planck", "Planck constant", "The Planck constant h is exactly 6.62607015e-34 joule seconds."),
            line("boltzmann", "Boltzmann constant", "The Boltzmann constant k is exactly 1.380649e-23 joules per kelvin."),
            "not json".to_string(),
            line("avogadro", "Avogadro constant", "The Avogadro constant is exactly 6.02214076e23 per mole."),
        ];
        let done = build(&lib, &meta("constants", "reference"), lines.into_iter(), "2026-12-07").unwrap();
        assert_eq!((done.facts, done.skipped), (3, 1));
        assert_eq!(done.problems[0], "line 3: not JSON (expected ident at line 1 column 2)");
        let (list, problems) = packs(&lib);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(list.len(), 1);
        assert_eq!((list[0].facts, list[0].built.as_str()), (3, "2026-12-07"));

        let cfg = json!({});
        let hits = search(&lib, &cfg, "what is Boltzmann's constant?", 5);
        assert_eq!(hits[0].fact.id, "boltzmann");
        assert_eq!(hits[0].kind, "reference");
        assert_eq!(plain_query("\"Boltzmann (k): +-"), "Boltzmann k");
        assert_eq!(search(&lib, &cfg, "\"Boltzmann (k): +-", 5)[0].fact.id, "boltzmann", "query syntax is never read as syntax");
        assert!(search(&lib, &cfg, "", 5).is_empty());

        let off = json!({ "knowledgePacks": { "constants": false } });
        assert!(search(&lib, &off, "Boltzmann", 5).is_empty());
        assert!(!any_on(&lib, &off));
        assert!(any_on(&lib, &cfg));

        remove(&lib, "constants").unwrap();
        assert!(packs(&lib).0.is_empty());
        assert!(remove(&lib, "constants").is_err());
        assert!(remove(&lib, "../etc").is_err());
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn packs_from_an_older_reader_are_marked_and_a_benchmarks_facts_switch_with_it() {
        let lib = tmp("stale");
        let make = |id: &str, kind: &str, source: &str| build(&lib, &Pack { source: source.into(), ..meta(id, kind) }, vec![line("a", "A", "about argon")].into_iter(), "d").unwrap();
        make("your-books", "yours", "books");
        make("your-books-facts", "yours", "Facts read from Your books by a brain");
        make("made-facts", "reference", "by hand");
        make("lines", "reference", "a fact file");
        make("sets", "benchmark", "sets");
        make("sets-facts", "benchmark", "Facts read from sets by a brain");
        let marked = || packs(&lib).0.iter().filter(|p| stale(&lib, p)).map(|p| p.id.clone()).collect::<Vec<_>>();
        assert!(marked().is_empty(), "built now");
        // As packs from before the reader had a version.
        for p in packs(&lib).0 {
            std::fs::write(lib.join(&p.id).join("pack.json"), p.to_json().to_string()).unwrap();
        }
        assert_eq!(marked(), ["your-books", "your-books-facts"]);
        // Facts read now from a pack read then are no better than it.
        make("your-books-facts", "yours", "Facts read from Your books by a brain");
        copy_reader(&lib, "your-books", "your-books-facts");
        assert_eq!(marked(), ["your-books", "your-books-facts"]);
        let mut m = serde_json::Map::new();
        switched(&lib, &mut m, "sets", false);
        switched(&lib, &mut m, "your-books", false);
        assert_eq!(m.keys().collect::<Vec<_>>(), ["sets", "sets-facts", "your-books"]);
        switched(&lib, &mut m, "sets", true);
        assert_eq!(m.keys().collect::<Vec<_>>(), ["your-books"]);
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn plurals_are_searched_too() {
        let lib = tmp("plural");
        build(&lib, &meta("p", "reference"), vec![line("a", "Neutron", "The neutron has a mass of 939.565 MeV.")].into_iter(), "d").unwrap();
        assert_eq!(search(&lib, &json!({ "knowledgeLookup": true }), "neutrons", 5).len(), 1);
        for (many, one) in [("masses", "mass"), ("bodies", "body"), ("boxes", "box"), ("gas", "gas"), ("axis", "axis"), ("status", "status"), ("neutrons", "neutron")] {
            assert_eq!(crate::knowledge::singular(many), one);
        }
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_rebuild_replaces_the_pack_and_an_empty_file_keeps_the_old_one() {
        let lib = tmp("rebuild");
        build(&lib, &meta("p", "reference"), vec![line("a", "Old fact", "argon is a noble gas")].into_iter(), "d1").unwrap();
        assert_eq!(search(&lib, &json!({}), "argon", 3).len(), 1);
        assert!(build(&lib, &meta("p", "reference"), vec!["{}".to_string()].into_iter(), "d2").is_err());
        assert_eq!(search(&lib, &json!({}), "argon", 3).len(), 1, "a failed build leaves the old pack");
        build(&lib, &meta("p", "reference"), vec![line("b", "New fact", "xenon is a noble gas")].into_iter(), "d3").unwrap();
        assert!(search(&lib, &json!({}), "argon", 3).is_empty());
        assert_eq!(search(&lib, &json!({}), "xenon", 3)[0].fact.id, "b");
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_piece_goes_in_changes_and_comes_out_without_a_rebuild() {
        let lib = tmp("change");
        let m = meta("p", "reference");
        let fact = |id: &str, text: &str, date: &str| Fact { id: id.into(), title: format!("Gas {id}"), text: text.into(), date: date.into(), status: "confirmed".into(), check_again: "2027-01-01".into(), ..Fact::default() };
        build(&lib, &m, vec![line("a", "Argon", "argon is a noble gas"), line("b", "Xenon", "xenon is a noble gas")].into_iter(), "d1").unwrap();
        std::fs::write(lib.join("p/facts.jsonl"), "kept").unwrap();
        let of = |q: &str| search(&lib, &json!({}), q, 5).into_iter().map(|h| h.fact).collect::<Vec<_>>();
        assert_eq!(of("argon").len(), 1);
        change(&lib, &m, &["a".into()], &[fact("c", "krypton glows white", "2026-12-23")], "d2").unwrap();
        assert!(of("argon").is_empty());
        assert_eq!(of("xenon").len(), 1);
        let k = &of("krypton")[0];
        assert_eq!((k.date.as_str(), k.status.as_str(), k.check_again.as_str()), ("2026-12-23", "confirmed", "2027-01-01"));
        assert_eq!(k.to_json(1.0)["checkAgain"], "2027-01-01");
        change(&lib, &m, &[], &[fact("c", "krypton glows green", "2026-12-24")], "d3").unwrap();
        assert_eq!(of("krypton").iter().map(|f| f.text.as_str()).collect::<Vec<_>>(), ["krypton glows green"], "the same id takes its place");
        let p = &packs(&lib).0[0];
        assert_eq!((p.facts, p.built.as_str()), (2, "d3"));
        assert!(lib.join("p/facts.jsonl").is_file());
        // A pack that isn't there yet is made.
        change(&lib, &meta("q", "reference"), &[], &[fact("z", "radon is heavy", "")], "d").unwrap();
        assert_eq!(of("radon").len(), 1);
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn hits_from_several_packs_merge_and_say_their_kind() {
        let lib = tmp("merge");
        build(&lib, &meta("books", "reference"), vec![line("e", "Entropy", "Entropy of an isolated system never decreases.")].into_iter(), "d").unwrap();
        build(&lib, &meta("bench", "benchmark"), vec![line("q1", "Question 1", "Entropy question. Answer: B")].into_iter(), "d").unwrap();
        let hits = search(&lib, &json!({}), "entropy", 5);
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().any(|h| h.kind == "benchmark" && h.pack == "bench"));
        let books_only = search(&lib, &json!({ "knowledgePacks": { "bench": false } }), "entropy", 5);
        assert_eq!(books_only.len(), 1);
        assert_eq!(names_on(&lib, &json!({})), vec!["bench pack".to_string(), "books pack".to_string()]);
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_word_rare_in_one_pack_does_not_outscore_the_pack_about_the_question() {
        let lib = tmp("pooled");
        // As with a pack of theorems beside a few papers: "cut" is rare among the theorems and common in the papers.
        let mut maths: Vec<String> = (0..400).map(|i| line(&format!("t{i}"), &format!("Theorem {i}"), "Every bounded linear map between normed spaces is continuous.")).collect();
        maths.push(line("cut1", "Dedekind cut", "A cut."));
        maths.push(line("cut2", "Cut elimination", "The cut rule."));
        build(&lib, &meta("maths", "reference"), maths.into_iter(), "d").unwrap();
        let papers = (0..6).map(|i| line(&format!("e{i}"), &format!("Paper {i}"), "To cut experts from a mixture model, rank the experts by how often the router picks them and cut the least used, then measure what the smaller model lost."));
        build(&lib, &meta("papers", "reference"), papers, "d").unwrap();
        let of = |q: &str| search(&lib, &json!({}), q, 5).into_iter().map(|h| h.pack).collect::<Vec<_>>();
        assert_eq!(of("how do I cut experts from a model"), ["papers"; 5]);
        // The theorems about cuts are still there for a question about them. One shared word of three isn't enough.
        assert_eq!(of("dedekind cut")[0], "maths");
        assert_eq!(of("cut elimination")[0], "maths");
        assert_eq!(of("elimination of ordinary quantifiers"), Vec::<String>::new());
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_folder_without_a_good_pack_json_is_reported_not_searched() {
        let lib = tmp("bad");
        std::fs::create_dir_all(lib.join("junk")).unwrap();
        std::fs::create_dir_all(lib.join("half.building")).unwrap();
        let (list, problems) = packs(&lib);
        assert!(list.is_empty());
        assert_eq!(problems, vec!["junk: no readable pack.json".to_string()]);
        let _ = std::fs::remove_dir_all(&lib);
    }
}
