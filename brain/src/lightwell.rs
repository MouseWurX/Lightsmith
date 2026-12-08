//! Lightwell, the knowledge database: every fact pulled out of the library's packs (library_facts.rs) in one SQLite
//! file, `<library>/lightwell.db`, so lookup can go by table instead of by words.
//!
//! - **Facts:** thing, property, value, unit, the pack and passage they came from, and whether sources disagree.
//! - **Tree:** each fact's place, Topic > Category > Subcategory > Section > Subsection, taken from its pack and the
//!   folders and file of its source ("Techniques papers > moe-cut > 2510.13999").
//! - **Links:** stored by name. A fact whose value names another thing links to that thing's facts; the link exists
//!   only while both things are in the database, so removing a pack drops its links with it (the owner's rule).
//!
//! Lookup order (owner and coordinator, 8 Dec 2026): exact table hits first (a thing named in the question, its
//! properties that match first), then links, one hop by default and two at most, each hop's fact still matching the
//! question or dropped, at most `MAX_FACTS` lines; then word and meaning search over the packs fills the rest.
//!
//! The database is rebuilt from each `<pack>-facts/facts.jsonl` whenever that file changes, so the jsonl files stay
//! the plain, portable record and the database is only an index over them.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use rusqlite::{params, Connection};
use serde_json::Value;

use crate::knowledge::Fact;
use crate::library::Hit;
use crate::library_facts::Entry;

/// The database file inside the library folder.
pub const FILE: &str = "lightwell.db";
/// Most fact lines one question gets (the owner's design: about 5 to 10).
pub const MAX_FACTS: usize = 8;
/// Link hops followed by default, and the most ever followed (six hops reach any topic at all).
pub const HOPS: usize = 1;
pub const MAX_HOPS: usize = 2;
/// Longest thing name, in words, looked for in a question.
const MAX_NAME_WORDS: usize = 6;
/// Levels of the topic tree.
const TREE_DEPTH: usize = 5;

/// A name as compared: lower case, letters and digits only, single spaces.
pub fn key_of(s: &str) -> String {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// A fact's place in the tree: the pack's topic, then the folders and file name of its source, at most five levels.
pub fn tree_path(topic: &str, source: &str) -> String {
    let mut parts = vec![topic.trim().to_string()];
    let segs: Vec<&str> = source.split(['/', '\\']).flat_map(|s| s.split(": ")).map(str::trim).filter(|s| !s.is_empty()).collect();
    for (i, s) in segs.iter().enumerate() {
        let s = if i + 1 == segs.len() { s.rsplit_once('.').filter(|(a, b)| !a.is_empty() && b.len() <= 5 && !b.contains(' ')).map(|(a, _)| a).unwrap_or(s) } else { s };
        parts.push(s.to_string());
    }
    parts.retain(|p| !p.is_empty());
    parts.truncate(TREE_DEPTH);
    parts.join(" > ")
}

fn open(lib: &Path) -> Result<Connection, String> {
    std::fs::create_dir_all(lib).map_err(|e| e.to_string())?;
    let c = Connection::open(lib.join(FILE)).map_err(|e| e.to_string())?;
    c.busy_timeout(std::time::Duration::from_secs(5)).map_err(|e| e.to_string())?;
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS packs (id TEXT PRIMARY KEY, stamp TEXT NOT NULL, topic TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS facts (
             pack TEXT NOT NULL, thing TEXT NOT NULL, thing_key TEXT NOT NULL, property TEXT NOT NULL,
             prop_key TEXT NOT NULL, value TEXT NOT NULL, value_key TEXT NOT NULL, unit TEXT NOT NULL,
             path TEXT NOT NULL, source TEXT NOT NULL, piece TEXT NOT NULL, disputed INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS facts_thing ON facts(thing_key);
         CREATE INDEX IF NOT EXISTS facts_value ON facts(value_key);
         CREATE INDEX IF NOT EXISTS facts_pack ON facts(pack);",
    )
    .map_err(|e| e.to_string())?;
    Ok(c)
}

fn stamp(file: &Path) -> Option<String> {
    let m = std::fs::metadata(file).ok()?;
    let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
    Some(format!("{}:{t}", m.len()))
}

pub fn entry_of(v: &Value) -> Option<Entry> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let e = Entry { thing: s("thing"), property: s("property"), value: s("value"), unit: s("unit"), pack: s("pack"), piece: s("piece"), source: s("source") };
    (!e.thing.trim().is_empty() && !e.property.trim().is_empty() && !e.value.trim().is_empty()).then_some(e)
}

/// Puts one facts pack into the database, replacing what it held before.
/// `paths`: each entry's place in the tree when it was sorted (Sort into knowledge); empty or blank: from its source.
pub fn put(c: &mut Connection, pack: &str, topic: &str, stamp: &str, entries: &[Entry], paths: &[String]) -> Result<(), String> {
    let disputed: HashSet<(String, String)> = crate::library_facts::conflicts(entries).iter().filter_map(|g| g.first().map(crate::library_facts::key)).collect();
    let tx = c.transaction().map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM facts WHERE pack = ?1", params![pack]).map_err(|e| e.to_string())?;
    {
        let mut ins = tx
            .prepare("INSERT INTO facts (pack, thing, thing_key, property, prop_key, value, value_key, unit, path, source, piece, disputed) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)")
            .map_err(|e| e.to_string())?;
        for (i, e) in entries.iter().enumerate() {
            let d = disputed.contains(&crate::library_facts::key(e));
            let path = paths.get(i).map(|p| p.trim()).filter(|p| !p.is_empty()).map(str::to_string).unwrap_or_else(|| tree_path(topic, &e.source));
            ins.execute(params![pack, e.thing.trim(), key_of(&e.thing), e.property.trim(), key_of(&e.property), e.value.trim(), key_of(&e.value), e.unit.trim(), path, e.source, e.piece, d])
                .map_err(|e| e.to_string())?;
        }
    }
    tx.execute("INSERT OR REPLACE INTO packs (id, stamp, topic) VALUES (?1, ?2, ?3)", params![pack, stamp, topic]).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

/// Brings the database in line with the library: each `<id>-facts/facts.jsonl` that changed is read again, packs
/// that are gone are dropped. One at a time across the program.
pub fn sync(lib: &Path) -> Result<Connection, String> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut c = open(lib)?;
    let have: HashMap<String, String> = {
        let mut q = c.prepare("SELECT id, stamp FROM packs").map_err(|e| e.to_string())?;
        let rows = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(|e| e.to_string())?;
        rows.flatten().collect()
    };
    let (packs, _) = crate::library::packs(lib);
    let mut seen = HashSet::new();
    for p in packs.iter().filter(|p| p.id.ends_with("-facts")) {
        let file = lib.join(&p.id).join("facts.jsonl");
        let Some(st) = stamp(&file) else { continue };
        seen.insert(p.id.clone());
        if have.get(&p.id) == Some(&st) {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let rows: Vec<(Entry, String)> = text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter_map(|v| entry_of(&v).map(|e| (e, v["path"].as_str().unwrap_or("").to_string()))).collect();
        let (entries, paths): (Vec<Entry>, Vec<String>) = rows.into_iter().unzip();
        let topic = p.name.strip_suffix(": facts").unwrap_or(&p.name).to_string();
        put(&mut c, &p.id, &topic, &st, &entries, &paths)?;
    }
    for gone in have.keys().filter(|id| !seen.contains(*id)) {
        c.execute("DELETE FROM facts WHERE pack = ?1", params![gone]).map_err(|e| e.to_string())?;
        c.execute("DELETE FROM packs WHERE id = ?1", params![gone]).map_err(|e| e.to_string())?;
    }
    Ok(c)
}

/// The tree's nodes as they stand, down to `depth` levels, with how many facts sit under each; most used first.
pub fn nodes(c: &Connection, depth: usize, max: usize) -> Vec<(String, i64)> {
    let mut n: HashMap<String, i64> = HashMap::new();
    if let Ok(mut q) = c.prepare("SELECT path FROM facts") {
        if let Ok(rows) = q.query_map([], |r| r.get::<_, String>(0)) {
            for p in rows.flatten() {
                let parts: Vec<&str> = p.split(" > ").collect();
                for d in 1..=depth.min(parts.len()) {
                    *n.entry(parts[..d].join(" > ")).or_default() += 1;
                }
            }
        }
    }
    let mut v: Vec<(String, i64)> = n.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(max);
    v
}

/// One row as lookup uses it.
#[derive(Debug, Clone)]
pub struct Row {
    pub id: i64,
    pub pack: String,
    pub thing: String,
    pub thing_key: String,
    pub property: String,
    pub prop_key: String,
    pub value: String,
    pub value_key: String,
    pub unit: String,
    pub path: String,
    pub source: String,
    pub piece: String,
    pub disputed: bool,
}

impl Row {
    pub fn line(&self) -> String {
        let v = if self.unit.is_empty() { self.value.clone() } else { format!("{} {}", self.value, self.unit) };
        let note = if self.disputed { " (sources disagree on this; check the others)" } else { "" };
        format!("{}: {} = {v}{note}", self.thing, self.property)
    }
}

const COLS: &str = "rowid, pack, thing, thing_key, property, prop_key, value, value_key, unit, path, source, piece, disputed";

fn rows_where(c: &Connection, col: &str, keys: &[String]) -> Result<Vec<Row>, String> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let marks = vec!["?"; keys.len()].join(",");
    let mut q = c.prepare(&format!("SELECT {COLS} FROM facts WHERE {col} IN ({marks}) LIMIT 2000")).map_err(|e| e.to_string())?;
    let rows = q
        .query_map(rusqlite::params_from_iter(keys.iter()), |r| {
            Ok(Row {
                id: r.get(0)?,
                pack: r.get(1)?,
                thing: r.get(2)?,
                thing_key: r.get(3)?,
                property: r.get(4)?,
                prop_key: r.get(5)?,
                value: r.get(6)?,
                value_key: r.get(7)?,
                unit: r.get(8)?,
                path: r.get(9)?,
                source: r.get(10)?,
                piece: r.get(11)?,
                disputed: r.get::<_, i64>(12)? != 0,
            })
        })
        .map_err(|e| e.to_string())?;
    Ok(rows.flatten().collect())
}

/// Every run of 1 to `MAX_NAME_WORDS` words in the question, as keys: the things it could be naming.
fn names_in(question: &str) -> Vec<String> {
    let k = key_of(question);
    let w: Vec<&str> = k.split(' ').filter(|s| !s.is_empty()).collect();
    let mut out = HashSet::new();
    for n in 1..=MAX_NAME_WORDS.min(w.len()) {
        for s in w.windows(n) {
            let name = s.join(" ");
            // A lone stop word ("the", "of") names nothing.
            if n == 1 && crate::knowledge::words(&name).is_empty() {
                continue;
            }
            out.insert(name);
        }
    }
    let mut v: Vec<String> = out.into_iter().collect();
    v.sort();
    v
}

fn overlap(text: &str, q: &HashSet<String>) -> usize {
    crate::knowledge::words(text).into_iter().collect::<HashSet<_>>().intersection(q).count()
}

/// The facts for a question, best first: exact hits (a thing the question names; its properties that the question
/// also names first), then linked facts up to `hops` hops away that still match the question. At most `n`.
pub fn lookup(c: &Connection, on: &dyn Fn(&str) -> bool, question: &str, hops: usize, n: usize) -> Result<Vec<(Row, f32)>, String> {
    let q: HashSet<String> = crate::knowledge::words(question).into_iter().collect();
    let mut out: Vec<(Row, f32)> = Vec::new();
    let mut seen: HashSet<i64> = HashSet::new();
    for r in rows_where(c, "thing_key", &names_in(question))?.into_iter().filter(|r| on(&r.pack)) {
        if seen.insert(r.id) {
            // Longer names are surer hits; a property the question names counts most.
            let s = 10.0 + r.thing_key.split(' ').count() as f32 + 4.0 * overlap(&r.property, &q) as f32 + overlap(&r.value, &q) as f32;
            out.push((r, s));
        }
    }
    // A thing found only with none of its properties asked about is still an answer, but after those that match.
    let mut front: Vec<Row> = out.iter().map(|(r, _)| r.clone()).collect();
    for hop in 1..=hops.min(MAX_HOPS) {
        if front.is_empty() {
            break;
        }
        // Forward: what this fact's value names. Back: facts whose value names this thing.
        let fwd: Vec<String> = front.iter().map(|r| r.value_key.clone()).filter(|k| !k.is_empty()).collect::<HashSet<_>>().into_iter().collect();
        let back: Vec<String> = front.iter().map(|r| r.thing_key.clone()).collect::<HashSet<_>>().into_iter().collect();
        let mut next = Vec::new();
        for r in rows_where(c, "thing_key", &fwd)?.into_iter().chain(rows_where(c, "value_key", &back)?) {
            if !on(&r.pack) || seen.contains(&r.id) {
                continue;
            }
            // Each hop must still match the question, beyond the name that linked it.
            let m = overlap(&r.property, &q) + overlap(&r.value, &q) + overlap(&r.thing, &q);
            if m == 0 {
                continue;
            }
            seen.insert(r.id);
            out.push((r.clone(), 5.0 / hop as f32 + m as f32));
            next.push(r);
        }
        front = next;
    }
    out.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.id.cmp(&b.0.id)));
    out.truncate(n);
    Ok(out)
}

fn hit_of(r: &Row, score: f32) -> Hit {
    let topic = r.path.split(" > ").next().unwrap_or("").to_string();
    Hit {
        fact: Fact { plugin: r.pack.clone(), id: format!("lw{}", r.id), topic: r.thing.clone(), title: r.thing.clone(), text: r.line(), patch: String::new(), source: format!("{} ({})", r.source, r.path), licence: String::new() },
        pack: r.pack.clone(),
        pack_name: format!("Lightwell: {topic}"),
        kind: "reference".into(),
        score,
    }
}

/// What lookup gives the model: Lightwell's facts first (at most `MAX_FACTS`), then word and meaning search over
/// the packs, `n` of those, leaving out passages that only repeat a fact already given.
pub fn search(lib: &Path, cfg: &Value, query: &str, n: usize) -> Vec<Hit> {
    // No library folder: nothing to look up, and no database file is made.
    if !lib.is_dir() {
        return crate::library_embed::search(lib, cfg, query, n);
    }
    let exact: Vec<Hit> = match sync(lib) {
        Ok(c) => lookup(&c, &|p| crate::library::pack_on(cfg, p), query, HOPS, MAX_FACTS).map(|v| v.iter().map(|(r, s)| hit_of(r, *s)).collect()).unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let given: HashSet<String> = exact.iter().map(|h| h.fact.text.clone()).collect();
    let rest = crate::library_embed::search(lib, cfg, query, n);
    exact.into_iter().chain(rest.into_iter().filter(|h| !(h.pack.ends_with("-facts") && given.iter().any(|g| h.fact.text.starts_with(g.as_str()) || g.starts_with(h.fact.text.as_str()))))).collect()
}

/// GET /api/knowledge/lightwell: what the database holds, per pack (facts, things, links) and the topic tree's
/// top two levels with fact counts.
pub fn get_status(b: &crate::Brain, _c: &crate::Call) -> crate::Reply {
    let lib = crate::library::dir(&b.home);
    let c = match sync(&lib) {
        Ok(c) => c,
        Err(e) => return crate::Reply::ok(serde_json::json!({ "ok": false, "problems": [e] })),
    };
    let packs: Vec<Value> = c
        .prepare("SELECT p.id, p.topic, COUNT(f.rowid), COUNT(DISTINCT f.thing_key) FROM packs p LEFT JOIN facts f ON f.pack = p.id GROUP BY p.id ORDER BY p.id")
        .and_then(|mut q| q.query_map([], |r| Ok(serde_json::json!({ "id": r.get::<_, String>(0)?, "topic": r.get::<_, String>(1)?, "facts": r.get::<_, i64>(2)?, "things": r.get::<_, i64>(3)? }))).map(|rows| rows.flatten().collect()))
        .unwrap_or_default();
    let links: i64 = c.query_row("SELECT COUNT(*) FROM facts a JOIN facts b ON a.value_key = b.thing_key AND a.value_key <> ''", [], |r| r.get(0)).unwrap_or(0);
    let mut tree: HashMap<String, i64> = HashMap::new();
    if let Ok(mut q) = c.prepare("SELECT path FROM facts") {
        if let Ok(rows) = q.query_map([], |r| r.get::<_, String>(0)) {
            for p in rows.flatten() {
                let top: Vec<&str> = p.split(" > ").take(2).collect();
                *tree.entry(top.join(" > ")).or_default() += 1;
            }
        }
    }
    let mut tree: Vec<Value> = tree.into_iter().map(|(k, v)| serde_json::json!({ "path": k, "facts": v })).collect();
    tree.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    crate::Reply::ok(serde_json::json!({ "ok": true, "file": lib.join(FILE).to_string_lossy(), "packs": packs, "links": links, "tree": tree }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(thing: &str, property: &str, value: &str, unit: &str, source: &str) -> Entry {
        Entry { thing: thing.into(), property: property.into(), value: value.into(), unit: unit.into(), pack: "p".into(), piece: "p-1".into(), source: source.into() }
    }

    fn db(packs: &[(&str, Vec<Entry>)]) -> Connection {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("lightwell-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut c = open(&dir).unwrap();
        for (id, entries) in packs {
            put(&mut c, id, "Topic", "1", entries, &[]).unwrap();
        }
        c
    }

    fn all(_: &str) -> bool {
        true
    }

    #[test]
    fn names_and_tree_paths() {
        assert_eq!(key_of("  Qwen-4 35B, A3B "), "qwen 4 35b a3b");
        assert_eq!(tree_path("Techniques papers", "papers/moe-cut/2510.13999.pdf"), "Techniques papers > papers > moe-cut > 2510.13999");
        assert_eq!(tree_path("Physics", "a/b/c/d/e/f.txt"), "Physics > a > b > c > d");
        assert_eq!(tree_path("Chemistry", ""), "Chemistry");
        assert_eq!(tree_path("Chemistry", "Wikipedia: Entropy: History"), "Chemistry > Wikipedia > Entropy > History");
    }

    #[test]
    fn exact_table_hits_come_first_and_the_asked_property_leads() {
        let c = db(&[("chem-facts", vec![e("Water", "boiling point", "100", "C", "a.txt"), e("Water", "density", "1", "g/cm3", "a.txt"), e("Ethanol", "boiling point", "78", "C", "b.txt")])]);
        let r = lookup(&c, &all, "What is the boiling point of water?", HOPS, MAX_FACTS).unwrap();
        assert_eq!(r[0].0.line(), "Water: boiling point = 100 C");
        assert!(r.iter().any(|(x, _)| x.property == "density"), "the thing's other facts follow");
        assert!(r.iter().all(|(x, _)| x.thing != "Ethanol"), "a thing the question doesn't name is not an exact hit");
    }

    #[test]
    fn links_follow_one_hop_only_while_they_match_and_only_if_both_ends_exist() {
        let a = vec![e("Gladius", "manufacturer", "Aegis Dynamics", "", "ships.txt"), e("Gladius", "role", "light fighter", "", "ships.txt")];
        let b = vec![e("Aegis Dynamics", "headquarters", "Terra", "", "makers.txt"), e("Aegis Dynamics", "founded", "2720", "", "makers.txt"), e("Terra", "headquarters city", "Prime", "", "places.txt")];
        // Only one pack: the link names a thing that isn't there, so nothing follows.
        let c = db(&[("ships-facts", a.clone())]);
        let r = lookup(&c, &all, "Where is the Gladius manufacturer headquarters?", HOPS, MAX_FACTS).unwrap();
        assert!(r.iter().all(|(x, _)| x.pack == "ships-facts"));
        // Both packs: one hop reaches the maker's headquarters; "founded" doesn't match the question and is dropped.
        let c = db(&[("ships-facts", a), ("makers-facts", b)]);
        let r = lookup(&c, &all, "Where is the Gladius manufacturer headquarters?", HOPS, MAX_FACTS).unwrap();
        let lines: Vec<String> = r.iter().map(|(x, _)| x.line()).collect();
        assert!(lines.contains(&"Aegis Dynamics: headquarters = Terra".to_string()), "{lines:?}");
        assert!(!lines.iter().any(|l| l.contains("founded")), "{lines:?}");
        assert!(!lines.iter().any(|l| l.starts_with("Terra")), "two hops only when asked: {lines:?}");
        let two = lookup(&c, &all, "Where is the Gladius manufacturer headquarters?", 2, MAX_FACTS).unwrap();
        assert!(two.iter().any(|(x, _)| x.thing == "Terra"));
        let many = lookup(&c, &all, "Where is the Gladius manufacturer headquarters?", 9, MAX_FACTS).unwrap();
        assert_eq!(many.len(), two.len(), "never more than {MAX_HOPS} hops");
    }

    #[test]
    fn packs_switched_off_are_left_out_and_the_answer_is_capped() {
        let many: Vec<Entry> = (0..30).map(|i| e("Lamp", &format!("part {i}"), &format!("{i}"), "", "l.txt")).collect();
        let c = db(&[("lamp-facts", many)]);
        assert_eq!(lookup(&c, &all, "lamp", HOPS, MAX_FACTS).unwrap().len(), MAX_FACTS);
        assert!(lookup(&c, &|p| p != "lamp-facts", "lamp", HOPS, MAX_FACTS).unwrap().is_empty());
    }

    #[test]
    fn disagreements_are_marked() {
        let c = db(&[("x-facts", vec![e("RCC", "cure time", "28", "days", "a"), e("RCC", "cure time", "25", "days", "b")])]);
        let r = lookup(&c, &all, "RCC cure time", HOPS, MAX_FACTS).unwrap();
        assert_eq!(r.len(), 2);
        assert!(r.iter().all(|(x, _)| x.line().ends_with("(sources disagree on this; check the others)")));
    }

    #[test]
    fn the_library_syncs_new_changed_and_removed_facts_packs() {
        let lib = std::env::temp_dir().join(format!("lightwell-lib-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        let src = crate::library::Pack { id: "civil".into(), name: "Civil".into(), kind: "yours".into(), licence: "yours".into(), source: "folder".into(), facts: 0, built: String::new() };
        let pieces = vec![("civil-1".to_string(), "Concrete".to_string(), "RCC cures in 28 days.".to_string(), "books/concrete.pdf".to_string())];
        let mut ask = |_: &str| Ok::<_, String>("{\"thing\":\"RCC\",\"property\":\"cure time\",\"value\":\"28\",\"unit\":\"days\"}".to_string());
        crate::library_facts::extract(&lib, &src, "", &pieces, &mut ask, "2026-12-08", &mut |_, _| {}, &|| false).unwrap();
        let c = sync(&lib).unwrap();
        let r = lookup(&c, &all, "How long does RCC take to cure?", HOPS, MAX_FACTS).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0.path, "Civil > books > concrete");
        drop(c);
        std::fs::remove_dir_all(lib.join("civil-facts")).unwrap();
        let c = sync(&lib).unwrap();
        assert!(lookup(&c, &all, "RCC", HOPS, MAX_FACTS).unwrap().is_empty(), "a removed pack leaves the database");
        let hits = search(&lib, &serde_json::json!({}), "RCC cure time", 5);
        assert!(hits.is_empty());
        let _ = std::fs::remove_dir_all(&lib);
    }
}
