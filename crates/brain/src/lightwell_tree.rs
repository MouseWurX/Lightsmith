//! Lightwell's tree: every pack as branches and items, so a model can go through the library like folders on a computer
//! (owner, 26 Dec 2026: "he needs to be able to see the whole tree of knowledge and access anything he wants too").
//! lightwell_browse.rs shows it; this file builds it and finds places in it.
//!
//! An item is one thing of a facts pack or one article of a pack of passages. Its address is its readable path,
//! `Pack > Branch > ... > Item`, the same in Bob. A pack's branches come from its `tree.jsonl` when it has one:
//!
//! ```text
//! {"path": "Elements > Metals", "about": "metals and alloys", "order": 1}
//! {"thing": "Iron", "id": "wp-14734", "path": "Elements > Metals", "also": ["Materials"], "summary": "a common metal"}
//! ```
//!
//! (`about`, `order`, `id`, `also` and `summary` may be left out; `id` is the article whose passages are `<id>-0`,
//! `<id>-1`..., and `"passages": [ids]` lists them where their ids don't say so). What that file doesn't place goes under `Other`. Without one, a facts pack has the places its facts carry
//! (`lightwell::tree_path`), and a pack of passages their topic and the "Book > Chapter" of their titles.
//!
//! The tree is in `<library>/lightwell-tree.db`, a file of its own so that building it never holds up a lookup. It is
//! built beside the program, a pack at a time, when a pack is new or changed, and safe to delete.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::lightwell::key_of;

pub const FILE: &str = "lightwell-tree.db";
/// A pack's own branches, beside its pack.json.
pub const TREE_FILE: &str = "tree.jsonl";
/// Between the parts of a path. Inside a name it is written with `INSIDE`.
pub const SEP: &str = " > ";
const INSIDE: &str = " \u{203a} ";
/// Levels of branches under a pack.
const DEPTH: usize = 5;
const OTHER: &str = "Other";
/// Changed when the tables or how packs are read change: every pack is then read again.
const VERSION: &str = "3";
/// A pack with more subjects than this at its top has no one place among them.
const SUBJECTS: usize = 3;

pub fn clean(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").replace(SEP, INSIDE)
}

/// A name as looked up: `key_of`, or, for one of only signs, the name.
fn key(name: &str) -> String {
    let k = key_of(name);
    if k.is_empty() { name.trim().to_lowercase() } else { k }
}

fn err(e: rusqlite::Error) -> String {
    e.to_string()
}

fn open(lib: &Path) -> Result<Connection, String> {
    let c = Connection::open(lib.join(FILE)).map_err(err)?;
    c.busy_timeout(Duration::from_secs(5)).map_err(err)?;
    // Readers go on while a pack is written.
    let _ = c.pragma_update(None, "journal_mode", "WAL");
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS pack (id TEXT PRIMARY KEY, stamp TEXT NOT NULL, name TEXT NOT NULL, facts INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS branch (b INTEGER PRIMARY KEY, pack TEXT NOT NULL, parent INTEGER NOT NULL, name TEXT NOT NULL,
             key TEXT NOT NULL, about TEXT NOT NULL, ord INTEGER NOT NULL, n INTEGER NOT NULL, branches INTEGER NOT NULL, items INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS branch_parent ON branch(parent, ord);
         CREATE INDEX IF NOT EXISTS branch_key ON branch(key);
         CREATE INDEX IF NOT EXISTS branch_pack ON branch(pack);
         CREATE TABLE IF NOT EXISTS item (i INTEGER PRIMARY KEY, pack TEXT NOT NULL, id TEXT NOT NULL, name TEXT NOT NULL,
             key TEXT NOT NULL, summary TEXT NOT NULL, home INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS item_key ON item(key);
         CREATE INDEX IF NOT EXISTS item_id ON item(pack, id);
         CREATE TABLE IF NOT EXISTS place (b INTEGER NOT NULL, ord INTEGER NOT NULL, i INTEGER NOT NULL, PRIMARY KEY (b, ord)) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS place_item ON place(i);
         CREATE TABLE IF NOT EXISTS part (pack TEXT NOT NULL, pid TEXT NOT NULL, i INTEGER NOT NULL, n INTEGER NOT NULL, PRIMARY KEY (pack, pid)) WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS part_item ON part(i, n);
         CREATE TABLE IF NOT EXISTS subject (pack TEXT NOT NULL, name TEXT NOT NULL, n INTEGER NOT NULL, b INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS link (pack TEXT NOT NULL, a TEXT NOT NULL, b TEXT NOT NULL, a_name TEXT NOT NULL,
             b_name TEXT NOT NULL, why TEXT NOT NULL);
         CREATE INDEX IF NOT EXISTS link_a ON link(a);
         CREATE INDEX IF NOT EXISTS link_b ON link(b);",
    )
    .map_err(err)?;
    Ok(c)
}

/// One item as a pack's files give it, before it is in the table.
#[derive(Debug, Default)]
struct Found {
    id: String,
    name: String,
    summary: String,
    /// Its branches, the main one first; each a path without the pack's name, [] for the pack itself.
    places: Vec<Vec<String>>,
    /// Its passages, where their ids don't follow from its own.
    parts: Vec<String>,
    /// What it is filed under before anything else ("Medicine"), "" when nothing says.
    subject: String,
}

struct Source {
    id: String,
    stamp: String,
    name: String,
    facts: bool,
}

/// Every pack there is to browse, with a stamp that changes when its tree would. Looked-up pages are read by lookup only.
fn sources(lib: &Path, c: &Connection) -> Result<Vec<Source>, String> {
    let st = |f: PathBuf| crate::lightwell::stamp(&f).unwrap_or_default();
    let mut out: Vec<Source> = Vec::new();
    let mut q = c.prepare("SELECT id, stamp, topic FROM packs").map_err(err)?;
    for (id, s, name) in q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).map_err(err)?.flatten() {
        out.push(Source { stamp: format!("{VERSION}+{s}+{}", st(lib.join(&id).join(TREE_FILE))), id, name, facts: true });
    }
    for p in crate::library::packs(lib).0 {
        if p.kind != crate::looked_up::KIND && !out.iter().any(|s| s.id == p.id) {
            out.push(Source { stamp: format!("{VERSION}+{}+{}+{}", st(lib.join(&p.id).join("pack.json")), st(lib.join(&p.id).join(TREE_FILE)), st(lib.join(&p.id).join(crate::lightwell::LINKS_FILE))), id: p.id, name: p.name, facts: false });
        }
    }
    out.retain(|s| s.id != crate::looked_up::KIND);
    Ok(out)
}

fn split(path: &str) -> Vec<String> {
    let mut v: Vec<String> = path.split('>').map(|p| p.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|p| !p.is_empty()).collect();
    v.truncate(DEPTH);
    v
}

/// The pack's own tree.jsonl: its branches with their "about" and order, and the items it places.
type Given = (Vec<(Vec<String>, String, Option<i64>)>, Vec<Found>);
fn given(lib: &Path, id: &str) -> Option<Given> {
    let text = std::fs::read_to_string(lib.join(id).join(TREE_FILE)).ok()?;
    let (mut branches, mut items) = (Vec::new(), Vec::new());
    for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim_start_matches('\u{feff}')).ok()) {
        let s = |k: &str| v[k].as_str().unwrap_or("").trim().to_string();
        let path = split(&s("path"));
        if s("thing").is_empty() {
            branches.push((path, s("about"), v["order"].as_i64()));
        } else {
            let mut places = vec![path];
            places.extend(v["also"].as_array().into_iter().flatten().filter_map(Value::as_str).map(split));
            items.push(Found { id: s("id"), name: s("thing"), summary: s("summary"), places, subject: String::new(), parts: v["passages"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect() });
        }
    }
    Some((branches, items))
}

/// The things of a facts pack, with the places its facts carry.
fn things(c: &Connection, pack: &str) -> Result<Vec<Found>, String> {
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Found> = Vec::new();
    let mut q = c.prepare("SELECT thing, thing_key, path FROM facts WHERE pack = ?1 ORDER BY rowid").map_err(err)?;
    for (thing, k, path) in q.query_map(params![pack], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).map_err(err)?.flatten() {
        let i = *at.entry(k.clone()).or_insert_with(|| {
            out.push(Found { id: k, name: thing, subject: split(&path).into_iter().next().unwrap_or_default(), ..Found::default() });
            out.len() - 1
        });
        let place = split(&path);
        if !out[i].places.contains(&place) {
            out[i].places.push(place);
        }
    }
    Ok(out)
}

/// A passage's id without its number: "wp-19447" of "wp-19447-3".
fn entry_id(pid: &str) -> &str {
    pid.rsplit_once('-').filter(|(a, n)| !a.is_empty() && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())).map_or(pid, |(a, _)| a)
}

/// The articles of a pack of passages: passages numbered under one id with one name before ": " in their titles.
fn articles(lib: &Path, id: &str) -> Vec<Found> {
    let mut at: HashMap<(String, String), usize> = HashMap::new();
    let mut out: Vec<Found> = Vec::new();
    let mut nums: Vec<Vec<(u64, String)>> = Vec::new();
    crate::library::each_title(&lib.join(id), &mut |pid, topic, title| {
        let mut within: Vec<&str> = title.split(SEP).collect();
        let last = within.pop().unwrap_or("");
        // A passage with no number is an article by itself, named by its whole title ("Shell command: tar").
        let name = if entry_id(pid) == pid { last } else { last.split(": ").next().unwrap_or(last) }.trim();
        let i = *at.entry((entry_id(pid).to_string(), title.strip_suffix(last).unwrap_or("").to_string() + name)).or_insert_with(|| {
            let mut place = split(topic);
            let subject = place.first().cloned().unwrap_or_default();
            place.extend(within.iter().flat_map(|w| split(w)));
            place.truncate(DEPTH);
            out.push(Found { id: entry_id(pid).to_string(), name: name.to_string(), places: vec![place], subject, ..Found::default() });
            nums.push(Vec::new());
            out.len() - 1
        });
        nums[i].push((pid.rsplit('-').next().and_then(|n| n.parse().ok()).unwrap_or(0), pid.to_string()));
    });
    for (f, mut n) in out.iter_mut().zip(nums) {
        n.sort();
        f.parts = n.into_iter().map(|(_, p)| p).collect();
    }
    // The index gives passages in an order that changes from build to build, and "Ostmor (2)" must stay the same Ostmor.
    out.sort_by(|a, b| (&a.id, &a.name).cmp(&(&b.id, &b.name)));
    out
}

/// Levels at the top that every item shares say nothing ("Biology > Proteins" in a pack of proteins).
fn drop_shared_top(items: &mut [Found]) {
    let Some(first) = items.first().and_then(|f| f.places.first()).cloned() else { return };
    let same = (0..first.len()).take_while(|&n| items.iter().all(|f| f.places.iter().all(|p| p.get(n) == first.get(n)))).count();
    for p in items.iter_mut().flat_map(|f| f.places.iter_mut()) {
        p.drain(..same);
    }
}

/// The subjects a pack is about, with how many of its things each has, the fullest first. None when it has too many, or
/// when the only one is the pack's own name. Several count only where they are its top branches, which `split` says.
fn subjects(items: &[Found], pack: &str, split: bool) -> Vec<(String, i64)> {
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<(String, i64)> = Vec::new();
    for f in items.iter().filter(|f| !f.subject.is_empty()) {
        let i = *at.entry(key(&f.subject)).or_insert_with(|| {
            out.push((clean(&f.subject), 0));
            out.len() - 1
        });
        out[i].1 += 1;
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.1));
    if out.len() > SUBJECTS || (out.len() == 1 && key(&out[0].0) == key(pack)) {
        return Vec::new();
    }
    if !split {
        out.truncate(1);
    }
    out
}

type Read = (Given, Vec<(String, i64)>);
fn read_pack(lib: &Path, facts: &Connection, s: &Source) -> Result<Read, String> {
    let own = given(lib, &s.id);
    let whole = own.as_ref().is_some_and(|(_, items)| !s.facts && !items.is_empty() && items.iter().all(|f| !f.id.is_empty() || !f.parts.is_empty()));
    // A tree that names every article by its id needs no look at a pack of millions of passages.
    let mut all = if whole { Vec::new() } else if s.facts { things(facts, &s.id)? } else { articles(lib, &s.id) };
    let about = subjects(&all, &s.name, own.is_none());
    let Some((branches, placed)) = own else {
        drop_shared_top(&mut all);
        all.sort_by_cached_key(|f| f.name.to_lowercase());
        return Ok(((Vec::new(), all), about));
    };
    let mut by_id: HashMap<String, usize> = HashMap::new();
    let mut by_name: HashMap<String, usize> = HashMap::new();
    let mut by_key: HashMap<String, usize> = HashMap::new();
    let mut by_part: HashMap<String, usize> = HashMap::new();
    // "Radius" and "RADIUS" are two articles, so a name is matched with its capitals first.
    let plain = |n: &str| clean(&n.replace('_', " "));
    for (i, f) in all.iter().enumerate() {
        by_id.entry(f.id.clone()).or_insert(i);
        by_name.entry(plain(&f.name)).or_insert(i);
        by_key.entry(key(&f.name)).or_insert(i);
        by_part.extend(f.parts.iter().map(|p| (p.clone(), i)));
    }
    let mut took = HashSet::new();
    let mut items = Vec::new();
    for mut p in placed {
        if !p.parts.is_empty() {
            // Its own list of passages says what it is.
            took.extend(p.parts.iter().filter_map(|p| by_part.get(p)));
            if p.id.is_empty() {
                p.id = p.parts[0].clone();
            }
        } else if !whole {
            // A line for a thing the pack doesn't have would be a door to an empty room.
            let id = by_id.get(&p.id).filter(|_| !p.id.is_empty());
            let Some(&i) = id.or_else(|| by_name.get(&plain(&p.name))).or_else(|| by_key.get(&key(&p.name))) else { continue };
            if !took.insert(i) {
                continue;
            }
            p.id = all[i].id.clone();
            p.name = all[i].name.clone();
            p.parts = std::mem::take(&mut all[i].parts);
        }
        items.push(p);
    }
    for (_, mut f) in all.into_iter().enumerate().filter(|(i, _)| !took.contains(i)) {
        f.places = vec![vec![OTHER.to_string()]];
        items.push(f);
    }
    Ok(((branches, items), about))
}

/// A pack's own links.jsonl: from, to and why.
fn links(lib: &Path, id: &str) -> Vec<(String, String, String)> {
    let text = std::fs::read_to_string(lib.join(id).join(crate::lightwell::LINKS_FILE)).unwrap_or_default();
    let of = |v: Value| Some((v["from"].as_str()?.to_string(), v["to"].as_str()?.to_string(), v["why"].as_str().unwrap_or("linked").to_string()));
    text.lines().filter_map(|l| of(serde_json::from_str(l.trim_start_matches('\u{feff}')).ok()?)).collect()
}

fn write_pack(c: &mut Connection, s: &Source, ((given, items), about): Read, links: Vec<(String, String, String)>) -> Result<(), String> {
    struct Branch {
        parent: usize,
        name: String,
        about: String,
        order: i64,
        n: i64,
        branches: i64,
        items: Vec<usize>,
    }
    let new = |parent, name: &str| Branch { parent, name: clean(name), about: String::new(), order: i64::MAX - 1, n: 0, branches: 0, items: Vec::new() };
    let mut all: Vec<Branch> = vec![new(0, &s.name)];
    let mut at: HashMap<(usize, String), usize> = HashMap::new();
    let mut find = |all: &mut Vec<Branch>, path: &[String]| {
        path.iter().fold(0, |b, name| {
            *at.entry((b, key(name))).or_insert_with(|| {
                all.push(new(b, name));
                all.len() - 1
            })
        })
    };
    for (path, about, order) in given {
        let b = find(&mut all, &path);
        all[b].about = about;
        if let Some(o) = order {
            all[b].order = o;
        }
    }
    let mut homes = Vec::new();
    for (i, f) in items.iter().enumerate() {
        let mut above = HashSet::new();
        for (k, p) in f.places.iter().enumerate() {
            let b = find(&mut all, p);
            if k == 0 {
                homes.push(b);
            }
            if all[b].items.last() != Some(&i) {
                all[b].items.push(i);
            }
            let mut up = b;
            while above.insert(up) && up != 0 {
                up = all[up].parent;
            }
        }
        for b in above {
            all[b].n += 1;
        }
    }
    let mut kids: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (b, x) in all.iter().enumerate().skip(1).filter(|(_, x)| x.n > 0) {
        kids.entry(x.parent).or_default().push(b);
    }
    let mut ord = vec![0i64; all.len()];
    for (p, v) in &mut kids {
        // The pack's own order, else the fullest first; what nobody placed is last.
        v.sort_by_key(|&b| (all[b].name == OTHER, all[b].order, -all[b].n, all[b].name.to_lowercase()));
        for (o, b) in v.iter().enumerate() {
            ord[*b] = o as i64;
        }
        all[*p].branches = v.len() as i64;
    }
    let tx = c.transaction().map_err(err)?;
    remove(&tx, &s.id)?;
    let from: i64 = tx.query_row("SELECT COALESCE(MAX(b), 0) + 1 FROM branch", [], |r| r.get(0)).map_err(err)?;
    let first: i64 = tx.query_row("SELECT COALESCE(MAX(i), 0) + 1 FROM item", [], |r| r.get(0)).map_err(err)?;
    {
        let mut ins = tx.prepare("INSERT INTO branch VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)").map_err(err)?;
        let mut place = tx.prepare("INSERT INTO place VALUES (?1, ?2, ?3)").map_err(err)?;
        for (b, x) in all.iter().enumerate().filter(|(b, x)| *b == 0 || x.n > 0) {
            let parent = if b == 0 { 0 } else { from + x.parent as i64 };
            ins.execute(params![from + b as i64, s.id, parent, x.name, key(&x.name), x.about, ord[b], x.n, x.branches, x.items.len() as i64]).map_err(err)?;
            for (o, i) in x.items.iter().enumerate() {
                place.execute(params![from + b as i64, o as i64, first + *i as i64]).map_err(err)?;
            }
        }
        // Two items with one name are told apart: "Mercury", "Mercury (2)".
        let mut same: HashMap<String, usize> = HashMap::new();
        let mut item = tx.prepare("INSERT INTO item VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)").map_err(err)?;
        let mut part = tx.prepare("INSERT OR IGNORE INTO part VALUES (?1, ?2, ?3, ?4)").map_err(err)?;
        for (i, f) in items.iter().enumerate() {
            let mut name = clean(&f.name);
            let n = same.entry(name.clone()).or_default();
            *n += 1;
            if *n > 1 {
                name = format!("{name} ({n})");
            }
            let row = first + i as i64;
            item.execute(params![row, s.id, f.id, name, key(&name), f.summary, from + homes[i] as i64]).map_err(err)?;
            for (n, pid) in f.parts.iter().enumerate() {
                part.execute(params![s.id, pid, row, n as i64]).map_err(err)?;
            }
        }
    }
    for (name, n) in &about {
        // Several subjects are the pack's own top branches; a single one is the whole pack.
        let b = if about.len() == 1 { 0 } else { at.get(&(0, key(name))).copied().unwrap_or(0) };
        tx.execute("INSERT INTO subject VALUES (?1, ?2, ?3, ?4)", params![s.id, name, n, from + b as i64]).map_err(err)?;
    }
    if !s.facts {
        // A facts pack's links are in lightwell.db.
        let mut ins = tx.prepare("INSERT INTO link VALUES (?1, ?2, ?3, ?4, ?5, ?6)").map_err(err)?;
        for l in links {
            ins.execute(params![s.id, key(&l.0), key(&l.1), clean(&l.0), clean(&l.1), l.2]).map_err(err)?;
        }
    }
    tx.execute("INSERT INTO pack VALUES (?1, ?2, ?3, ?4)", params![s.id, s.stamp, clean(&s.name), s.facts]).map_err(err)?;
    tx.commit().map_err(err)
}

fn remove(c: &Connection, pack: &str) -> Result<(), String> {
    c.execute("DELETE FROM place WHERE b IN (SELECT b FROM branch WHERE pack = ?1)", params![pack]).map_err(err)?;
    for t in ["branch", "item", "part", "link", "subject"] {
        c.execute(&format!("DELETE FROM {t} WHERE pack = ?1"), params![pack]).map_err(err)?;
    }
    c.execute("DELETE FROM pack WHERE id = ?1", params![pack]).map_err(err)?;
    Ok(())
}

/// What is out of date: packs to read again, and packs that are gone.
fn stale(lib: &Path, facts: &Connection, c: &Connection) -> Result<(Vec<Source>, Vec<String>), String> {
    let have: HashMap<String, String> = c.prepare("SELECT id, stamp FROM pack").and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map(|r| r.flatten().collect())).map_err(err)?;
    let now = sources(lib, facts)?;
    let gone = have.keys().filter(|id| !now.iter().any(|s| s.id == **id)).cloned().collect();
    Ok((now.into_iter().filter(|s| have.get(&s.id) != Some(&s.stamp)).collect(), gone))
}

fn build(lib: &Path) -> Result<(), String> {
    let facts = crate::lightwell::sync(lib)?;
    let mut c = open(lib)?;
    let (new, gone) = stale(lib, &facts, &c)?;
    for id in gone {
        remove(&c, &id)?;
    }
    for s in new {
        let read = read_pack(lib, &facts, &s)?;
        write_pack(&mut c, &s, read, links(lib, &s.id))?;
    }
    Ok(())
}

/// The libraries whose trees are being read now.
static BUSY: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn busy() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
    BUSY.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether packs of this library are still being read.
pub fn building(lib: &Path) -> bool {
    busy().iter().any(|x| x == lib)
}

/// The tree, brought up to date beside the program and waited on for `wait` at most: after that, the packs already read.
/// None when nothing is read yet.
pub fn ready(lib: &Path, wait: Duration) -> Option<Connection> {
    if !lib.is_dir() {
        return None;
    }
    let facts = crate::lightwell::sync(lib).ok()?;
    let c = open(lib).ok()?;
    let until = std::time::Instant::now() + wait;
    let (new, gone) = stale(lib, &facts, &c).ok()?;
    if !new.is_empty() || !gone.is_empty() {
        let mut b = busy();
        if !b.iter().any(|x| x == lib) {
            b.push(lib.to_path_buf());
            let lib = lib.to_path_buf();
            std::thread::spawn(move || {
                struct Done(PathBuf);
                impl Drop for Done {
                    fn drop(&mut self) {
                        busy().retain(|x| *x != self.0);
                    }
                }
                let done = Done(lib);
                if let Err(e) = build(&done.0) {
                    eprintln!("[lightwell] the tree couldn't be built: {e}");
                }
            });
        }
        drop(b);
        while building(lib) && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    // The table of other names is in the facts' database.
    c.execute("ATTACH DATABASE ?1 AS lightwell", params![lib.join(crate::lightwell::FILE).to_string_lossy()]).ok()?;
    let any = c.query_row("SELECT 1 FROM pack LIMIT 1", [], |_| Ok(())).optional().ok()?.is_some();
    any.then_some(c)
}

// ---------------------------------------------------------------- finding places

#[derive(Debug, Clone, PartialEq)]
pub struct Branch {
    pub b: i64,
    pub pack: String,
    pub parent: i64,
    pub name: String,
    pub about: String,
    /// Items below it, each once; branches and items directly in it.
    pub n: i64,
    pub branches: i64,
    pub items: i64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Item {
    pub i: i64,
    pub pack: String,
    pub id: String,
    pub name: String,
    pub summary: String,
    pub home: i64,
    /// Whether it is a thing of a facts pack; else it is an article.
    pub facts: bool,
}

/// The packs, or branches of packs, that one subject has.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shelf {
    /// "" for the packs that no one subject has.
    pub name: String,
    pub places: Vec<Branch>,
}

const BRANCH: &str = "b, pack, parent, name, about, n, branches, items";
const ITEM: &str = "item.i, item.pack, item.id, item.name, item.summary, item.home, (SELECT facts FROM pack WHERE pack.id = item.pack)";

fn branch_of(r: &rusqlite::Row) -> rusqlite::Result<Branch> {
    Ok(Branch { b: r.get(0)?, pack: r.get(1)?, parent: r.get(2)?, name: r.get(3)?, about: r.get(4)?, n: r.get(5)?, branches: r.get(6)?, items: r.get(7)? })
}

fn item_of(r: &rusqlite::Row) -> rusqlite::Result<Item> {
    Ok(Item { i: r.get(0)?, pack: r.get(1)?, id: r.get(2)?, name: r.get(3)?, summary: r.get(4)?, home: r.get(5)?, facts: r.get(6)? })
}

/// The tree with only the packs that are on.
pub struct Tree<'a> {
    pub c: &'a Connection,
    pub on: &'a dyn Fn(&str) -> bool,
}

impl Tree<'_> {
    fn branches_where(&self, sql: &str, p: impl rusqlite::Params) -> Vec<Branch> {
        let Ok(mut q) = self.c.prepare_cached(&format!("SELECT {BRANCH} FROM branch WHERE {sql}")) else { return Vec::new() };
        q.query_map(p, branch_of).map(|r| r.flatten().filter(|b| (self.on)(&b.pack)).collect()).unwrap_or_default()
    }

    fn items_where(&self, sql: &str, p: impl rusqlite::Params) -> Vec<Item> {
        let Ok(mut q) = self.c.prepare_cached(&format!("SELECT {ITEM} FROM item {sql}")) else { return Vec::new() };
        q.query_map(p, item_of).map(|r| r.flatten().filter(|i| (self.on)(&i.pack)).collect()).unwrap_or_default()
    }

    /// Each pack's own branch, the fullest first. Two packs with one name are told apart by their ids.
    pub fn packs(&self) -> Vec<Branch> {
        let mut v = self.branches_where("parent = 0 AND n > 0 ORDER BY n DESC, name", []);
        let mut names: HashMap<String, usize> = HashMap::new();
        for b in &v {
            *names.entry(key(&b.name)).or_default() += 1;
        }
        for b in &mut v {
            if names[&key(&b.name)] > 1 {
                b.name = format!("{} ({})", b.name, b.pack);
            }
        }
        v
    }

    /// The packs by subject, the fullest subject first, and last, with no name, the packs no one subject has. A pack of
    /// two or three subjects is in each by its branch of that name. Empty when there are fewer than two subjects, which
    /// would say nothing.
    pub fn shelves(&self) -> Vec<Shelf> {
        let packs = self.packs();
        let rows: Vec<(String, String, i64)> = self
            .c
            .prepare_cached("SELECT pack, name, b FROM subject ORDER BY rowid")
            .and_then(|mut q| q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|r| r.flatten().collect()))
            .unwrap_or_default();
        let mut out: Vec<Shelf> = Vec::new();
        let mut rest = Shelf::default();
        for p in packs {
            let mine: Vec<_> = rows.iter().filter(|r| r.0 == p.pack).collect();
            if mine.is_empty() {
                rest.places.push(p);
                continue;
            }
            for (_, name, b) in mine {
                let Some(place) = (if *b == p.b { Some(p.clone()) } else { self.branch(*b) }) else { continue };
                match out.iter_mut().find(|s| key(&s.name) == key(name)) {
                    Some(s) => s.places.push(place),
                    None => {
                        let mut c = name.chars();
                        let name = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
                        out.push(Shelf { name, places: vec![place] });
                    }
                }
            }
        }
        if out.len() < 2 {
            return Vec::new();
        }
        for s in &mut out {
            s.places.sort_by_key(|p| std::cmp::Reverse(p.n));
        }
        out.sort_by_key(|s| std::cmp::Reverse(s.places.iter().map(|p| p.n).sum::<i64>()));
        if !rest.places.is_empty() {
            out.push(rest);
        }
        out
    }

    /// The subject a path is or starts with, and what is left of the path. A pack of that name comes first.
    pub fn shelf(&self, path: &str) -> Option<(Shelf, String)> {
        let (first, left) = path.split_once(SEP).unwrap_or((path, ""));
        let k = key(first);
        if k.is_empty() || self.packs().iter().any(|p| key(&p.name) == k || p.pack == first.trim()) {
            return None;
        }
        self.shelves().into_iter().find(|s| key(&s.name) == k).map(|s| (s, left.trim().to_string()))
    }

    pub fn branch(&self, b: i64) -> Option<Branch> {
        self.branches_where("b = ?1", [b]).pop()
    }

    pub fn branches_in(&self, b: i64, from: usize, n: usize) -> Vec<Branch> {
        self.branches_where("parent = ?1 AND n > 0 ORDER BY ord LIMIT ?2 OFFSET ?3", params![b, n as i64, from as i64])
    }

    pub fn items_in(&self, b: i64, from: usize, n: usize) -> Vec<Item> {
        self.items_where("JOIN place ON place.i = item.i WHERE place.b = ?1 ORDER BY place.ord LIMIT ?2 OFFSET ?3", params![b, n as i64, from as i64])
    }

    /// Where an item stands in a branch.
    pub fn place(&self, b: i64, i: i64) -> Option<usize> {
        self.c.query_row("SELECT ord FROM place WHERE i = ?1 AND b = ?2", [i, b], |r| r.get::<_, i64>(0)).ok().map(|o| o as usize)
    }

    pub fn path(&self, b: i64) -> String {
        let mut parts = Vec::new();
        let mut at = b;
        while let Some(x) = self.branch(at) {
            if x.parent == 0 {
                parts.push(self.packs().into_iter().find(|p| p.b == x.b).map_or(x.name, |p| p.name));
                break;
            }
            parts.push(x.name);
            at = x.parent;
        }
        parts.reverse();
        parts.join(SEP)
    }

    pub fn item_path(&self, i: &Item) -> String {
        format!("{}{SEP}{}", self.path(i.home), i.name)
    }

    /// The items of one name, whatever pack they are in.
    pub fn named(&self, name: &str) -> Vec<Item> {
        exact(self.items_where("WHERE item.key = ?1 LIMIT 50", [key(name)]), name)
    }

    /// The items that `name` is another name of, or their source's number (lightwell_names.rs). Only for when nothing has the name itself.
    pub fn known_as(&self, name: &str) -> Vec<Item> {
        let things = crate::lightwell_names::things_called(self.c, self.on, name, [key(name)]).unwrap_or_default();
        if things.is_empty() {
            let numbered = crate::lightwell_names::things_numbered(self.c, self.on, [key(name)]).unwrap_or_default();
            return numbered.iter().flat_map(|(k, _)| self.items_where("WHERE item.pack IN (SELECT id FROM pack) AND item.id = ?1 LIMIT 50", [k])).filter(|i| i.facts).collect();
        }
        let mut out: Vec<Item> = things.keys().flat_map(|k| self.items_where("WHERE item.pack IN (SELECT id FROM pack) AND item.id = ?1 LIMIT 50", [k])).filter(|i| i.facts).collect();
        out.sort_by_key(|i| i.i);
        out
    }

    /// The links.jsonl of packs of articles, for one item: the other end, why, and whether the link comes in.
    pub fn links(&self, i: &Item) -> Vec<(Item, String, bool)> {
        let mut out = Vec::new();
        let there = |name: &str| exact(self.items_where("WHERE item.key = ?1 LIMIT 50", [key(name)]), name);
        for (sql, comes_in) in [("SELECT a_name, b_name, why, pack FROM link WHERE a = ?1 LIMIT 100", false), ("SELECT b_name, a_name, why, pack FROM link WHERE b = ?1 LIMIT 100", true)] {
            let Ok(mut q) = self.c.prepare_cached(sql) else { continue };
            let text = |r: &rusqlite::Row, n| r.get::<_, String>(n);
            let ends = q.query_map([key(&i.name)], |r| Ok((text(r, 0)?, text(r, 1)?, text(r, 2)?, text(r, 3)?))).map(|r| r.flatten().collect::<Vec<_>>()).unwrap_or_default();
            for (own, other, why, pack) in ends.into_iter().filter(|e| (self.on)(&e.3)) {
                // "Radius" isn't linked to what "RADIUS" is.
                if own != i.name && !there(&own).iter().any(|o| o.i == i.i) {
                    continue;
                }
                let ends = there(&other);
                if let Some(to) = ends.iter().find(|t| t.pack == pack).or(ends.first()) {
                    out.push((to.clone(), why, comes_in));
                }
            }
        }
        out
    }

    /// What to call an item so that `open` finds it: its name where no other has it, else its path.
    pub fn short(&self, i: &Item) -> String {
        if self.named(&i.name).len() == 1 { i.name.clone() } else { self.item_path(i) }
    }

    pub fn by_id(&self, pack: &str, id: &str) -> Option<Item> {
        self.items_where("WHERE item.pack = ?1 AND item.id = ?2 LIMIT 1", [pack, id]).pop()
    }

    /// The item a passage belongs to.
    pub fn of_passage(&self, pack: &str, pid: &str) -> Option<Item> {
        self.items_where("JOIN part ON part.i = item.i WHERE part.pack = ?1 AND part.pid = ?2", [pack, pid]).pop().or_else(|| self.by_id(pack, entry_id(pid))).or_else(|| self.by_id(pack, pid))
    }

    /// The ids of an article's passages, in order; None when they follow from its own id (`<id>-0`, `<id>-1`...).
    pub fn parts(&self, i: &Item) -> Option<Vec<String>> {
        let v: Vec<String> = self.c.prepare_cached("SELECT pid FROM part WHERE i = ?1 ORDER BY n").and_then(|mut q| q.query_map([i.i], |r| r.get(0)).map(|r| r.flatten().collect())).unwrap_or_default();
        (!v.is_empty()).then_some(v)
    }

    /// Whether an item is in a branch, however far down.
    pub fn is_in(&self, i: i64, b: i64) -> bool {
        self.c
            .prepare_cached("WITH RECURSIVE up(b) AS (SELECT b FROM place WHERE i = ?1 UNION SELECT parent FROM branch JOIN up ON branch.b = up.b) SELECT 1 FROM up WHERE b = ?2")
            .and_then(|mut q| q.exists([i, b]))
            .unwrap_or(false)
    }

    /// The branches an item is directly in, its main one first.
    pub fn branches_of(&self, i: i64) -> Vec<i64> {
        self.c
            .prepare_cached("SELECT place.b FROM place JOIN item ON item.i = place.i WHERE place.i = ?1 ORDER BY place.b != item.home, place.b")
            .and_then(|mut q| q.query_map([i], |r| r.get(0)).map(|r| r.flatten().collect()))
            .unwrap_or_default()
    }

    /// The items below a branch, `most` at most.
    pub fn below(&self, b: i64, most: usize) -> Vec<Item> {
        self.items_where("WHERE item.i IN (WITH RECURSIVE down(b) AS (SELECT ?1 UNION SELECT branch.b FROM branch JOIN down ON branch.parent = down.b) SELECT place.i FROM place JOIN down ON place.b = down.b) LIMIT ?2", params![b, most as i64])
    }

    /// What a path as a model writes it leads to. Where a branch and an item have one path, `item` says which is meant.
    pub fn find(&self, path: &str, item: bool) -> At {
        let parts: Vec<&str> = path.split(SEP).map(str::trim).filter(|p| !p.is_empty()).collect();
        let Some(last) = parts.last() else { return At::Nothing(None) };
        let packs = self.packs();
        let top = packs.iter().find(|p| p.name.eq_ignore_ascii_case(parts[0]) || p.pack == parts[0]).or_else(|| packs.iter().find(|p| key(&p.name) == key(parts[0])));
        let mut near = None;
        if let Some(top) = top {
            let mut at = top.clone();
            for (n, part) in parts.iter().enumerate().skip(1) {
                near = Some(at.clone());
                let inside = exact(self.branches_where("parent = ?1 AND key = ?2 AND n > 0", params![at.b, key(part)]), part);
                let last_one = n + 1 == parts.len();
                if let Some(b) = inside.into_iter().next().filter(|_| !(item && last_one && !self.items_where("JOIN place ON place.i = item.i WHERE place.b = ?1 AND item.key = ?2", params![at.b, key(part)]).is_empty())) {
                    at = b;
                    continue;
                }
                let here = exact(self.items_where("JOIN place ON place.i = item.i WHERE place.b = ?1 AND item.key = ?2", params![at.b, key(part)]), part);
                if let (Some(i), true) = (here.into_iter().next(), last_one) {
                    return At::Item(i, at);
                }
                // A place the model put together itself: the pack's one thing of that name, wherever it is.
                let mut other: Vec<Item> = self.named(last).into_iter().filter(|i| i.pack == top.pack).collect();
                if let (Some(i), true) = (other.pop(), other.is_empty()) {
                    return self.at_home(i);
                }
                return At::Nothing(near);
            }
            return At::Branch(at);
        }
        let mut items = self.named(last);
        if items.len() == 1 {
            return self.at_home(items.remove(0));
        }
        // "Biology > Proteins > Human", as the sources of facts have it.
        let mut b = exact(self.branches_where("key = ?1 AND n > 0 LIMIT 50", [key(last)]), last);
        if items.is_empty() && b.len() == 1 {
            return At::Branch(b.remove(0));
        }
        // "Mucoviscidosis" is Cystic Fibrosis, where nothing is called that itself.
        if items.is_empty() {
            items = self.known_as(last);
            if items.len() == 1 {
                return self.at_home(items.remove(0));
            }
        }
        if items.is_empty() { At::Nothing(near) } else { At::Several(items) }
    }

    fn at_home(&self, i: Item) -> At {
        match self.branch(i.home) {
            Some(b) => At::Item(i, b),
            None => At::Nothing(None),
        }
    }
}

/// Where a path leads.
#[derive(Debug, PartialEq)]
pub enum At {
    Branch(Branch),
    /// An item, and the branch it was reached in.
    Item(Item, Branch),
    /// A bare name that several items have.
    Several(Vec<Item>),
    /// Nowhere; the last branch on the way that is there.
    Nothing(Option<Branch>),
}

trait Named {
    fn name(&self) -> &str;
}
impl Named for Branch {
    fn name(&self) -> &str {
        &self.name
    }
}
impl Named for Item {
    fn name(&self) -> &str {
        &self.name
    }
}

/// Of things whose names are the same but for signs and capitals ("C", "C++"), the ones written just so, if any are, else
/// the ones that differ only in capitals.
fn exact<T: Named>(v: Vec<T>, name: &str) -> Vec<T> {
    let name = name.trim();
    if v.iter().any(|x| x.name() == name) {
        return v.into_iter().filter(|x| x.name() == name).collect();
    }
    let same = |x: &T| x.name().to_lowercase() == name.to_lowercase();
    if v.iter().any(same) { v.into_iter().filter(same).collect() } else { v }
}
