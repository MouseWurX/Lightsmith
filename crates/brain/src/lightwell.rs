//! Lightwell, the knowledge database: every fact pulled out of the library's packs (library_facts.rs) in one SQLite
//! file, `<library>/lightwell.db`, so lookup can go by table instead of by words.
//!
//! - **Facts:** thing, property, value, unit, the pack and passage they came from, and whether sources disagree.
//! - **Tree:** each fact's place, Topic > Category > Subcategory > Section > Subsection, taken from its pack and the
//!   folders and file of its source ("Techniques papers > moe-cut > 2510.13999").
//! - **Links:** a table of links between things, by name, rebuilt whenever a pack changes (`relink`): a fact whose
//!   value is another thing's name, a fact whose value mentions one, and links a pack lists in its own `links.jsonl`.
//!   A link only wakes while a pack holding each end is installed and switched on, so removing a pack drops its
//!   cross-links with it (the owner's rule).
//!
//! Lookup order (owner and coordinator, 8 Dec 2026), at most `MAX_FACTS` lines (`facts_for`): exact table hits
//! (a thing the question names, with a property it asks about), then facts that word and meaning search found, then
//! links, one hop by default and two at most, each hop's fact still matching the question or dropped; the named
//! things' other facts come last. Passages from the other packs follow the fact lines.
//!
//! The database is rebuilt from each pack's facts.jsonl whenever that file changes, so the jsonl files stay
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
/// A facts pack's own links, beside its facts.jsonl: `{"from", "to", "why"}` a line (see `relink`).
pub const LINKS_FILE: &str = "links.jsonl";
/// Lines kept for the named things' other facts.
const NAMED_LINES: usize = 3;
/// The same when the question is a thing's name and nothing more.
const NAMED_ALONE: usize = 5;
/// Most facts taken because they are near the question by meaning.
const MEANT_LINES: usize = 3;
/// A name more facts than this use is a hub: what only mentions it isn't linked to it.
const HUB: usize = 300;
/// The kind of a link to a name that more than `HUB` facts have as their whole value.
pub(crate) const BUSY: &str = "busy";
/// Changed when what is linked changes: the links are then made again.
const LINKS_VERSION: &str = "2";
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
    // Lookups go on reading while the links are made again beside them.
    let _ = c.pragma_update(None, "journal_mode", "WAL");
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS packs (id TEXT PRIMARY KEY, stamp TEXT NOT NULL, topic TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS facts (
             pack TEXT NOT NULL, thing TEXT NOT NULL, thing_key TEXT NOT NULL, property TEXT NOT NULL,
             prop_key TEXT NOT NULL, value TEXT NOT NULL, value_key TEXT NOT NULL, unit TEXT NOT NULL,
             path TEXT NOT NULL, source TEXT NOT NULL, piece TEXT NOT NULL, disputed INTEGER NOT NULL,
             scope TEXT NOT NULL DEFAULT '', quality REAL NOT NULL DEFAULT 1.0);
         CREATE INDEX IF NOT EXISTS facts_thing ON facts(thing_key);
         CREATE INDEX IF NOT EXISTS facts_value ON facts(value_key);
         CREATE INDEX IF NOT EXISTS facts_pack ON facts(pack);
         CREATE TABLE IF NOT EXISTS links (
             from_id INTEGER, from_key TEXT NOT NULL, to_key TEXT NOT NULL, kind TEXT NOT NULL, pack TEXT NOT NULL,
             why TEXT NOT NULL);
         CREATE INDEX IF NOT EXISTS links_from_id ON links(from_id);
         CREATE INDEX IF NOT EXISTS links_from_key ON links(from_key);
         CREATE INDEX IF NOT EXISTS links_to ON links(to_key);
         CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);",
    )
    .map_err(|e| e.to_string())?;
    // A database made before scope and quality gets the columns; its old rows read as always true, full quality.
    for col in ["scope TEXT NOT NULL DEFAULT ''", "quality REAL NOT NULL DEFAULT 1.0"] {
        let name = col.split(' ').next().unwrap_or("");
        let has = c.prepare("SELECT 1 FROM pragma_table_info('facts') WHERE name = ?1").and_then(|mut q| q.exists(params![name])).unwrap_or(true);
        if !has {
            c.execute_batch(&format!("ALTER TABLE facts ADD COLUMN {col}")).map_err(|e| e.to_string())?;
        }
    }
    crate::lightwell_names::tables(&c)?;
    Ok(c)
}

pub(crate) fn stamp(file: &Path) -> Option<String> {
    let m = std::fs::metadata(file).ok()?;
    let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
    Some(format!("{}:{t}", m.len()))
}

pub fn entry_of(v: &Value) -> Option<Entry> {
    let e = Entry::from_json(v);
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
            .prepare("INSERT INTO facts (pack, thing, thing_key, property, prop_key, value, value_key, unit, path, source, piece, disputed, scope, quality) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)")
            .map_err(|e| e.to_string())?;
        for (i, e) in entries.iter().enumerate() {
            let d = disputed.contains(&crate::library_facts::key(e));
            let path = paths.get(i).map(|p| p.trim()).filter(|p| !p.is_empty()).map(str::to_string).unwrap_or_else(|| tree_path(topic, &e.source));
            ins.execute(params![pack, e.thing.trim(), key_of(&e.thing), e.property.trim(), key_of(&e.property), e.value.trim(), key_of(&e.value), e.unit.trim(), path, e.source, e.piece, d, e.scope.trim(), e.quality])
                .map_err(|e| e.to_string())?;
        }
    }
    crate::lightwell_names::put(&tx, pack)?;
    tx.execute("INSERT OR REPLACE INTO packs (id, stamp, topic) VALUES (?1, ?2, ?3)", params![pack, stamp, topic]).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

/// Brings the database in line with the library: each pack's facts.jsonl that changed is read again, packs
/// that are gone are dropped. One at a time across the program. When only the rules for links or other names changed,
/// with an update, they are made again in the background and lookups use the old ones until then.
pub fn sync(lib: &Path) -> Result<Connection, String> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut c = open(lib)?;
    let have: HashMap<String, String> = {
        let mut q = c.prepare("SELECT id, stamp FROM packs").map_err(|e| e.to_string())?;
        let rows = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(|e| e.to_string())?;
        rows.flatten().collect()
    };
    for p in crate::facts_import::index_new(lib, &crate::library::today()) {
        eprintln!("[lightwell] {p}");
    }
    let (packs, _) = crate::library::packs(lib);
    let mut seen = HashSet::new();
    // Taken before the first change, so a pack's rows don't move under links that are being made in the background.
    let mut writing = None;
    for p in &packs {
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
        writing.get_or_insert_with(write_lock);
        put(&mut c, &p.id, &topic, &st, &entries, &paths)?;
    }
    // Installed plugins' own facts (TACCO's ships) as table rows too, so a lookup hits "Avenger Titan: cargo" exactly.
    if let Some(dir) = lib.parent().map(|a| a.join("plugins")) {
        let shelf = crate::knowledge::shelf(&dir);
        let mut by: std::collections::BTreeMap<String, Vec<&crate::knowledge::Fact>> = Default::default();
        for f in &shelf.facts {
            by.entry(f.plugin.clone()).or_default().push(f);
        }
        for (plugin, facts) in by {
            let id = format!("plugin-{plugin}");
            let st = {
                use std::hash::{Hash, Hasher};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                for f in &facts {
                    (&f.id, &f.title, &f.text, &f.patch, &f.source, &f.date).hash(&mut h);
                }
                format!("plugin:{:x}", h.finish())
            };
            seen.insert(id.clone());
            if have.get(&id) == Some(&st) {
                continue;
            }
            let name = shelf.plugins.iter().find(|p| p.0 == plugin).map(|p| p.1.clone()).unwrap_or_else(|| plugin.clone());
            let mut entries = Vec::new();
            let mut paths = Vec::new();
            for f in facts {
                for e in plugin_entries(f, &id) {
                    let mut ch = f.topic.chars();
                    let topic = ch.next().map(|c| format!(" > {}{}", c.to_uppercase(), ch.as_str())).unwrap_or_default();
                    paths.push(format!("{name}{topic}"));
                    entries.push(e);
                }
            }
            writing.get_or_insert_with(write_lock);
            put(&mut c, &id, &name, &st, &entries, &paths)?;
        }
    }
    for gone in have.keys().filter(|id| !seen.contains(*id)) {
        writing.get_or_insert_with(write_lock);
        c.execute("DELETE FROM facts WHERE pack = ?1", params![gone]).map_err(|e| e.to_string())?;
        crate::lightwell_names::drop(&c, gone)?;
        c.execute("DELETE FROM packs WHERE id = ?1", params![gone]).map_err(|e| e.to_string())?;
    }
    // Links reach across packs, so any change to any pack (or its links.jsonl) rebuilds them all.
    let (built, now) = (links_built(&c), link_stamp(&c, lib));
    if built != now {
        if writing.is_none() && same_packs(&built, &now) {
            remake_beside(lib);
        } else {
            writing.get_or_insert_with(write_lock);
            relink(&mut c, lib)?;
        }
    }
    if !crate::lightwell_names::made(&c) {
        if have.is_empty() {
            // Every pack was read just now, and its names with it.
            crate::lightwell_names::mark(&c)?;
        } else {
            remake_beside(lib);
        }
    }
    Ok(c)
}

/// Held by whoever changes a database: `sync`, or the links being made in the background. `sync` takes its own lock
/// first and this one second; nothing that holds this one may call `sync`.
fn write_lock() -> std::sync::MutexGuard<'static, ()> {
    static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    WRITE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The stamp the links in the database were made with, "" for none.
fn links_built(c: &Connection) -> String {
    c.query_row("SELECT v FROM meta WHERE k = 'links'", [], |r| r.get(0)).unwrap_or_default()
}

/// Whether two link stamps are of the same packs, made by different rules. The first stamps had no version in front.
fn same_packs(built: &str, now: &str) -> bool {
    let Some((_, packs)) = now.split_once(';') else { return false };
    !packs.is_empty() && (built == packs || built.split_once(';').is_some_and(|(_, p)| p == packs))
}

/// Makes a library's other names and links again in the background where they are out of date, once at a time for each
/// library.
fn remake_beside(lib: &Path) {
    static NOW: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());
    let now = || NOW.lock().unwrap_or_else(|e| e.into_inner());
    {
        let mut n = now();
        if n.iter().any(|x| x == lib) {
            return;
        }
        n.push(lib.to_path_buf());
    }
    let lib = lib.to_path_buf();
    std::thread::spawn(move || {
        struct Done(std::path::PathBuf);
        impl Drop for Done {
            fn drop(&mut self) {
                NOW.lock().unwrap_or_else(|e| e.into_inner()).retain(|x| *x != self.0);
            }
        }
        let done = Done(lib);
        let _writing = write_lock();
        // A pack may have changed while this waited, and then its links were made with it.
        let made = open(&done.0).and_then(|mut c| {
            if !crate::lightwell_names::made(&c) {
                crate::lightwell_names::fill(&mut c)?;
            }
            if links_built(&c) == link_stamp(&c, &done.0) { Ok(0) } else { relink(&mut c, &done.0) }
        });
        if let Err(e) = made {
            eprintln!("[lightwell] the other names and links couldn't be made again: {e}");
        }
    });
}

/// A plugin fact as table rows. Its text is written as sentences, most of them "Property: value." ("Cargo: 8 SCU.");
/// each of those is a row. The first sentence is the description, the maker in the title's brackets is "made by",
/// and other sentences ride on the row before them ("Full crew: 1. A single pilot can fly it." stays one row). The
/// thing is the title without its brackets, so "Avenger Titan" is an exact hit. A patch goes in the scope.
pub fn plugin_entries(f: &crate::knowledge::Fact, pack: &str) -> Vec<Entry> {
    let (thing, maker) = plugin_thing(&f.title);
    if thing.is_empty() {
        return Vec::new();
    }
    plugin_rows(f, pack, thing, maker)
}

/// A plugin fact's thing and maker from its title: "Avenger Titan (Aegis Dynamics)" is the Avenger Titan, made by
/// Aegis Dynamics.
pub fn plugin_thing(title: &str) -> (String, String) {
    // The last bracket, so an item whose name holds brackets keeps its maker split right.
    match (title.rfind(" ("), title.ends_with(')')) {
        (Some(i), true) => (title[..i].trim().to_string(), title[i + 2..title.len() - 1].trim().to_string()),
        _ => (title.trim().to_string(), String::new()),
    }
}

fn plugin_rows(f: &crate::knowledge::Fact, pack: &str, thing: String, maker: String) -> Vec<Entry> {
    let scope = if f.patch.is_empty() { String::new() } else { format!("patch {}", f.patch) };
    let row = |property: &str, value: &str| Entry { thing: thing.clone(), property: property.into(), value: value.into(), scope: scope.clone(), pack: pack.into(), piece: f.id.clone(), source: if f.date.is_empty() { f.source.clone() } else { format!("{}, read {}", f.source, f.date) }, ..Entry::default() };
    // Sentences: a full stop then a space and a capital letter (so "0.6 SCU" and "1,425 m/s" stay whole).
    let t: Vec<char> = f.text.chars().collect();
    let mut sentences = Vec::new();
    let mut start = 0;
    for i in 0..t.len() {
        if t[i] == '.' && i + 2 < t.len() && t[i + 1] == ' ' && t[i + 2].is_uppercase() {
            sentences.push(t[start..i].iter().collect::<String>());
            start = i + 2;
        }
    }
    sentences.push(t[start..].iter().collect::<String>().trim_end_matches('.').to_string());
    let mut out: Vec<Entry> = Vec::new();
    if !maker.is_empty() {
        out.push(row("made by", &maker));
    }
    for (n, s) in sentences.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).enumerate() {
        match s.split_once(": ") {
            Some((p, v)) if !p.is_empty() && p.len() <= 60 && !v.trim().is_empty() => out.push(row(p.trim(), v.trim())),
            _ if n == 0 => out.push(row("description", s)),
            _ => match out.last_mut() {
                Some(last) if last.property != "made by" => last.value = format!("{}. {s}", last.value),
                _ => out.push(row("note", s)),
            },
        }
    }
    out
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

/// Every run of 1 to `MAX_NAME_WORDS` words in a text, as keys: the things it could be naming.
fn names_in(text: &str) -> Vec<String> {
    let k = key_of(text);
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

/// A text's words, each in the singular, so "masses" matches "mass".
pub(crate) fn word_set(text: &str) -> HashSet<String> {
    crate::knowledge::words(text).iter().map(|w| crate::knowledge::singular(w)).collect()
}

/// The words a text shares with the question's `word_set`.
fn overlap(text: &str, q: &HashSet<String>) -> usize {
    word_set(text).intersection(q).count()
}

/// A question's words without its one and two digit numbers. "Slope of the line through (2,3) and (7,6)" is about slope
/// and lines, and in a maths pack hundreds of worked examples hold a 2 or a 3. Longer numbers (404, 1738) name things.
fn without_small_numbers(q: &HashSet<String>) -> HashSet<String> {
    q.iter().filter(|w| w.len() > 2 || !w.chars().all(|c| c.is_ascii_digit())).cloned().collect()
}

/// The words for what a question writes in symbols: "2/3 + 1/4" is about adding fractions, "x^5" about powers, "3 + 2i"
/// about complex numbers. Facts name the rule in words, so without these a question all in symbols finds nothing.
fn symbol_words(question: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let digits = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let mut higher = false;
    for t in question.split(|c: char| c.is_whitespace() || "()[]{},;?!=+*".contains(c)) {
        let t = t.trim_matches(|c: char| ".:-\u{2212}".contains(c));
        // One slash between two numbers; "12/23/2026" is a date.
        if t.split_once('/').is_some_and(|(a, b)| digits(a) && digits(b)) {
            out.push("fraction");
        }
        if t.contains('\u{221a}') || t.contains("sqrt") {
            out.push("square root");
        }
        if t.ends_with('%') {
            out.push("percent");
        }
        if t.strip_suffix('i').is_some_and(digits) {
            out.push("complex number");
        }
        if ["ln", "log", "logs"].contains(&t) || t.starts_with("log_") {
            out.push("logarithm");
        }
    }
    // Two bars around something: |x - 3|. "a || b" and a single bar are not.
    if question.split('|').count() == 3 && !question.contains("||") {
        out.push("absolute value");
    }
    if question.split_whitespace().any(|w| ["<", ">", "<=", ">=", "\u{2264}", "\u{2265}"].contains(&w)) {
        out.push("inequality");
    }
    if question.contains(")(") {
        out.push("product");
    }
    // y' = ..., y'' + ... = 0 and dy/dx = ...: a differential equation; f'(x) a derivative. The letter stands alone, so
    // "it's", "students'" and a quoted 'a' are not.
    let c: Vec<char> = question.chars().collect();
    let mark = |i: usize| c.get(i).is_some_and(|c| ['\'', '\u{2019}', '\u{2032}'].contains(c));
    let primed: Vec<char> = (1..c.len())
        .filter(|&i| {
            let alone = i < 2 || !c[i - 2].is_alphanumeric() && !mark(i - 2);
            mark(i) && c[i - 1].is_ascii_alphabetic() && alone && !c.get(i + 1).is_some_and(|c| c.is_alphanumeric())
        })
        .map(|i| c[i - 1])
        .collect();
    let differential = question.contains('=') && (primed.contains(&'y') || question.contains("dy/dx"));
    if differential {
        out.push("differential equation");
    } else if !primed.is_empty() || question.contains("dy/dx") {
        out.push("derivative");
    }
    let signs = [('\u{222b}', "integral"), ('\u{2218}', "composition"), ('\u{2229}', "intersection"), ('\u{222a}', "union")];
    out.extend(signs.iter().filter(|(c, _)| question.contains(*c)).map(|(_, w)| *w));
    if question.contains("det(") {
        out.push("determinant");
    }
    let low = question.to_lowercase();
    if low.contains("if ") && low.contains(" then ") {
        out.push("implication");
    }
    // What stands after each "^": 2 alone is about squares, anything higher (or a letter) about powers.
    // "A^T" is a transpose, and "1^3 + 2^3 + ... + 9^3" a sum of cubes: neither asks about the rules for powers.
    let whole = |after: &str, exp: &str| after.strip_prefix(exp).is_some_and(|r| !r.starts_with(|c: char| c.is_alphanumeric()));
    let mut transposed = false;
    let series = question.contains("... +") || question.contains("\u{2026} +");
    let every = |exp: &str| question.split('^').skip(1).all(|after| whole(after, exp));
    let summed = if series && every("3") { Some("sum cubes") } else if series && every("2") { Some("sum squares") } else { None };
    for after in question.split('^').skip(1) {
        if whole(after, "T") || whole(after, "{T}") {
            transposed = true;
            continue;
        }
        let two = after.strip_prefix("{2}").or_else(|| after.strip_prefix('2')).is_some_and(|r| !r.starts_with(|c: char| c.is_ascii_digit()));
        higher |= !two;
    }
    if transposed {
        out.push("transpose");
    }
    if let Some(words) = summed.filter(|_| question.contains('^')) {
        out.push(words);
    } else if question.contains('^') && (higher || !transposed) {
        out.push(if higher { "power exponent" } else { "square" });
        if question.contains("^-") || question.contains("^{-") {
            out.push("negative");
        }
    } else if !differential && !out.contains(&"complex number") {
        // "5/8 minus 1/6": a word or a sign standing alone before a number. In a formula with powers or i, "-" is part of the formula.
        let t: Vec<&str> = question.split_whitespace().collect();
        for w in t.windows(2).filter(|w| w[1].contains(|c: char| c.is_ascii_digit())) {
            match w[0].to_lowercase().as_str() {
                "plus" | "+" => out.push("adding"),
                "minus" | "-" | "\u{2212}" => out.push("subtracting"),
                "times" | "*" | "\u{d7}" => out.push("multiplying"),
                "\u{f7}" => out.push("dividing"),
                _ => {}
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out.join(" ")
}

/// The "-ing" form of each word a question may use as a verb: facts are named for what is done ("Dividing fractions"),
/// questions ask to do it ("Divide 4/5 by 2/3"). A form that is no word finds nothing and does no harm.
fn doing_words(question: &str) -> Vec<(String, String)> {
    crate::knowledge::words(question)
        .into_iter()
        .filter_map(|w| ing_form(&w).map(|ing| (w, ing)))
        .collect()
}

/// The "-ing" form of a word that could be a doing word, so that "stored" also looks for "Storing": "stopped" for
/// Stopping (the doubled consonant is already there), "divide" for Dividing. None for a word that is one already, or
/// a plural. A form that is no word finds nothing and does no harm.
pub fn ing_form(w: &str) -> Option<String> {
    if w.len() < 3 || !w.chars().all(|c| c.is_ascii_lowercase()) || w.ends_with("ing") || w.ends_with('s') {
        return None;
    }
    let stem = if w.ends_with("ed") && w.len() > 4 {
        &w[..w.len() - 2]
    } else if w.ends_with('e') && !w.ends_with("ee") {
        &w[..w.len() - 1]
    } else {
        w
    };
    Some(format!("{stem}ing"))
}

/// How well a fact matches the question: its property and value words that the question also uses (the name that
/// found it doesn't count, so a thing's unrelated facts score 0).
fn asked(r: &Row, q: &HashSet<String>) -> usize {
    overlap(&r.property, q) + overlap(&r.value, q)
}

// ---------------------------------------------------------------- links

/// Whether a name is worth linking on: at least three characters, not only digits, and not only stop words. "1",
/// "C" or "the" would link everything to everything.
fn linkable(name: &str) -> bool {
    name.chars().count() >= 3 && !name.chars().all(|c| c.is_ascii_digit() || c == ' ') && !crate::knowledge::words(name).is_empty()
}

/// What the links were last built from: every pack's stamp and its links.jsonl's. Links are rebuilt when it changes.
fn link_stamp(c: &Connection, lib: &Path) -> String {
    let ids: Vec<(String, String)> = c
        .prepare("SELECT id, stamp FROM packs ORDER BY id")
        .and_then(|mut q| q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map(|rows| rows.flatten().collect()))
        .unwrap_or_default();
    let packs = ids.iter().map(|(id, st)| format!("{id}={st}+{}", stamp(&lib.join(id).join(LINKS_FILE)).unwrap_or_default())).collect::<Vec<_>>().join(";");
    format!("{LINKS_VERSION};{packs}")
}

/// Rebuilds the links table from the facts as they stand, in four kinds:
///
/// - **names**: a fact's whole value is another thing's name ("Gladius: manufacturer = Aegis Dynamics").
/// - **mentions**: a fact's value names another thing inside longer words ("built by Aegis Dynamics in 2945").
///   Not made to a name more than `HUB` facts use.
/// - **busy**: like names, to a name that is the whole value of more than `HUB` facts. The app never follows these.
/// - **given**: a pack's own `links.jsonl`, one `{"from", "to", "why"}` a line, for links a person or the Sort step
///   chose. Kept even when the far end isn't installed; it only wakes once a pack holding that thing is.
///
/// Links are between things by name, so a link from one pack into another exists only while both are installed, and
/// lookup also skips either end when its pack is switched off. That is the owner's rule for cross-links.
fn relink(c: &mut Connection, lib: &Path) -> Result<usize, String> {
    let things: HashSet<String> = {
        let mut q = c.prepare("SELECT DISTINCT thing_key FROM facts").map_err(|e| e.to_string())?;
        let rows = q.query_map([], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?;
        rows.flatten().filter(|k| linkable(k)).collect()
    };
    let facts: Vec<(i64, String, String, String)> = {
        let mut q = c.prepare("SELECT rowid, pack, thing_key, value_key FROM facts").map_err(|e| e.to_string())?;
        let rows = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(|e| e.to_string())?;
        rows.flatten().collect()
    };
    let packs: Vec<String> = {
        let mut q = c.prepare("SELECT id FROM packs").map_err(|e| e.to_string())?;
        let rows = q.query_map([], |r| r.get::<_, String>(0)).map_err(|e| e.to_string())?;
        rows.flatten().collect()
    };
    let stamp_now = link_stamp(c, lib);
    let tx = c.transaction().map_err(|e| e.to_string())?;
    tx.execute("DELETE FROM links", []).map_err(|e| e.to_string())?;
    let mut made = 0;
    {
        let mut ins = tx.prepare("INSERT INTO links (from_id, from_key, to_key, kind, pack, why) VALUES (?1, ?2, ?3, ?4, ?5, ?6)").map_err(|e| e.to_string())?;
        // A name that hundreds of facts use ("protein", "metabolite") says nothing about any of them, and following it
        // reads thousands of rows for one question. So what only mentions such a name isn't linked to it. A fact whose
        // whole value is the name is, since "derived from: cholesterol" is meant, however many foods list cholesterol
        // among what is in them. When the meant ones are hundreds too ("where it works: cytoplasm"), they are `BUSY`:
        // counted and listed for a model that asks, and never followed by the app itself.
        let mut meant: HashMap<&str, usize> = HashMap::new();
        let mut used: HashMap<&str, usize> = HashMap::new();
        for (_, _, thing, value) in &facts {
            if let Some(t) = things.get(value).filter(|_| value != thing) {
                *meant.entry(t).or_default() += 1;
            }
            for name in names_in(value) {
                if &name != thing {
                    if let Some(t) = things.get(&name) {
                        *used.entry(t).or_default() += 1;
                    }
                }
            }
        }
        let many = |of: &HashMap<&str, usize>, name: &str| of.get(name).is_some_and(|n| *n > HUB);
        for (id, pack, thing, value) in &facts {
            if value != thing && things.contains(value) {
                let kind = if many(&meant, value) { BUSY } else { "names" };
                ins.execute(params![id, thing, value, kind, pack, ""]).map_err(|e| e.to_string())?;
                made += 1;
                continue;
            }
            for name in names_in(value) {
                if &name != thing && &name != value && things.contains(&name) && !many(&used, &name) {
                    ins.execute(params![id, thing, name, "mentions", pack, ""]).map_err(|e| e.to_string())?;
                    made += 1;
                }
            }
        }
        for pack in &packs {
            let text = std::fs::read_to_string(lib.join(pack).join(LINKS_FILE)).unwrap_or_default();
            for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim_end_matches('\r')).ok()) {
                let (from, to) = (key_of(v["from"].as_str().unwrap_or("")), key_of(v["to"].as_str().unwrap_or("")));
                if from.is_empty() || to.is_empty() || from == to {
                    continue;
                }
                ins.execute(params![Option::<i64>::None, from, to, "given", pack, v["why"].as_str().unwrap_or("").trim()]).map_err(|e| e.to_string())?;
                made += 1;
            }
        }
    }
    tx.execute("INSERT OR REPLACE INTO meta (k, v) VALUES ('links', ?1)", params![stamp_now]).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(made)
}

/// One link as lookup and the status page show it.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub from: String,
    pub to: String,
    pub kind: String,
    pub why: String,
    pub from_pack: String,
    pub to_packs: Vec<String>,
}

/// The links of one thing, out and in, that wake now: both ends installed and switched on.
pub fn links_of(c: &Connection, on: &dyn Fn(&str) -> bool, thing: &str) -> Vec<Link> {
    let k = key_of(thing);
    let sql = "SELECT l.from_key, l.to_key, l.kind, l.why, l.pack,
                      (SELECT thing FROM facts WHERE thing_key = l.from_key LIMIT 1),
                      (SELECT thing FROM facts WHERE thing_key = l.to_key LIMIT 1),
                      (SELECT group_concat(DISTINCT pack) FROM facts WHERE thing_key = l.to_key)
               FROM links l WHERE (l.from_key = ?1 OR l.to_key = ?1) AND l.kind != 'busy' LIMIT 500";
    let mut out: Vec<Link> = Vec::new();
    let Ok(mut q) = c.prepare(sql) else { return out };
    let rows = q.query_map(params![k], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, Option<String>>(5)?, r.get::<_, Option<String>>(6)?, r.get::<_, Option<String>>(7)?))
    });
    let Ok(rows) = rows else { return out };
    for (fk, tk, kind, why, pack, fname, tname, tpacks) in rows.flatten() {
        let (Some(fname), Some(tname)) = (fname, tname) else { continue };
        let to_packs: Vec<String> = tpacks.unwrap_or_default().split(',').filter(|p| on(p)).map(str::to_string).collect();
        if !on(&pack) || to_packs.is_empty() || fk == tk {
            continue;
        }
        let l = Link { from: fname, to: tname, kind, why, from_pack: pack, to_packs };
        if !out.contains(&l) {
            out.push(l);
        }
    }
    out
}

// ---------------------------------------------------------------- lookup

/// One row as lookup uses it.
#[derive(Debug, Clone, Default)]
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
    /// When the fact holds ("" when always) and its passage's quality, 0 to 1.
    pub scope: String,
    pub quality: f64,
    /// How lookup reached it: "exact", "found" (word or meaning search) or "linked from <thing>".
    pub via: String,
}

impl Row {
    pub fn line(&self) -> String {
        let v = if self.unit.is_empty() { self.value.clone() } else { format!("{} {}", self.value, self.unit) };
        let prop = if self.scope.is_empty() { self.property.clone() } else { format!("{} ({})", self.property, self.scope) };
        let note = if self.disputed { " (sources disagree on this; check the others)" } else { "" };
        format!("{}: {prop} = {v}{}{note}", self.thing, crate::passage_quality::low_note(self.quality))
    }
}

const COLS: &str = "rowid, pack, thing, thing_key, property, prop_key, value, value_key, unit, path, source, piece, disputed, scope, quality";

pub(crate) fn rows_where(c: &Connection, col: &str, keys: &[rusqlite::types::Value]) -> Result<Vec<Row>, String> {
    let mut out = Vec::new();
    // SQLite takes at most a few hundred parameters at once comfortably.
    for part in keys.chunks(400) {
        let marks = vec!["?"; part.len()].join(",");
        let mut q = c.prepare(&format!("SELECT {COLS} FROM facts WHERE {col} IN ({marks}) LIMIT 2000")).map_err(|e| e.to_string())?;
        let rows = q
            .query_map(rusqlite::params_from_iter(part.iter()), |r| {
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
                    scope: r.get(13)?,
                    quality: r.get(14)?,
                    via: String::new(),
                })
            })
            .map_err(|e| e.to_string())?;
        out.extend(rows.flatten());
    }
    Ok(out)
}

pub(crate) fn texts(v: impl IntoIterator<Item = String>) -> Vec<rusqlite::types::Value> {
    v.into_iter().collect::<HashSet<_>>().into_iter().map(rusqlite::types::Value::Text).collect()
}

pub(crate) fn ints(v: impl IntoIterator<Item = i64>) -> Vec<rusqlite::types::Value> {
    v.into_iter().collect::<HashSet<_>>().into_iter().map(rusqlite::types::Value::Integer).collect()
}

/// The packs that are rows in the database: every pack that keeps its facts as data (`library::holds_facts`).
fn fact_packs(c: &Connection) -> HashSet<String> {
    c.prepare("SELECT id FROM packs").and_then(|mut q| q.query_map([], |r| r.get(0)).map(|rows| rows.flatten().collect())).unwrap_or_default()
}

/// The facts behind word and meaning search hits from facts packs (their pieces are a fact's line, titled by thing).
/// A fact must share two of the question's words with it when the question has three or more, so that "best ship for
/// cargo" doesn't fetch the protein bestrophin once a big pack is installed. Facts sharing more of the question's words
/// come first ("protein in whole milk" is after "Milk, whole: nutrition: protein", not "Milk Proteins"), and one thing's
/// third fact waits until every other thing has had its two. Small numbers only settle ties, and a fact that shares
/// nothing else with a question in words is dropped.
fn rows_of_hits(c: &Connection, hits: &[Hit], q: &HashSet<String>, whole: &crate::library::Whole, doing: &[(String, String)]) -> Result<Vec<Row>, String> {
    let packs = fact_packs(c);
    let mine: Vec<&Hit> = hits.iter().filter(|h| packs.contains(&h.pack)).collect();
    let rows = rows_where(c, "thing_key", &texts(mine.iter().map(|h| key_of(&h.fact.title))))?;
    let said = without_small_numbers(q);
    // "Dividing" in a fact counts as the question's "divide".
    let as_asked = |text: &str| {
        let mut w = word_set(text);
        w.extend(doing.iter().filter(|(_, ing)| w.contains(ing)).map(|(plain, _)| crate::knowledge::singular(plain)).collect::<Vec<_>>());
        w
    };
    let have: Vec<HashSet<String>> = mine.iter().map(|h| as_asked(&format!("{} {}", h.fact.topic, h.fact.text))).collect();
    // A word few of the hits hold ("contrapositive") says more about the question than one most of them hold ("if").
    let weight: HashMap<&String, f32> = said
        .iter()
        .map(|w| (w, (1.0 + have.len() as f32 / (1.0 + have.iter().filter(|t| t.contains(w)).count() as f32)).ln()))
        .collect();
    let mut got: Vec<(((usize, bool), f32, usize), &Hit)> = mine
        .into_iter()
        .zip(&have)
        .filter_map(|(h, text)| {
            let m = text.intersection(&said).count();
            let small = text.intersection(q).count() - m;
            let title = as_asked(&h.fact.title);
            // The question names the whole thing, its symbols aside ("Contrapositive of P\u{2192}Q", "Vertex (h, k)"): that comes first.
            let mut long = title.iter().filter(|w| w.len() > 2 && w.chars().all(char::is_alphabetic)).peekable();
            let named = long.peek().is_some() && long.all(|w| said.contains(w) || doing.iter().any(|(_, ing)| ing == w));
            // SQLITE_MAX_COLUMN or 3.45.0, as the question has it: before all else.
            let held = whole.held(&h.fact.title, &h.fact.text);
            let fits = held > 0 || if said.len() < 3 { m > 0 || small == 0 || said.is_empty() } else { m >= 2 || named };
            // A word of the thing's name counts half as much again.
            let score: f32 = text.intersection(&said).map(|w| weight[w] * if title.contains(w) { 1.5 } else { 1.0 }).sum();
            fits.then_some((((held, named), score, small), h))
        })
        .collect();
    // "TP53 gene" before "Tp53 gene (mouse)" when the question says nothing of mice.
    let other_kind = |h: &Hit| h.fact.title.rsplit_once(" (").and_then(|(_, k)| k.strip_suffix(')')).is_some_and(|k| overlap(k, q) == 0);
    got.sort_by(|(a, x), (b, y)| b.0.cmp(&a.0).then(b.1.total_cmp(&a.1)).then(other_kind(x).cmp(&other_kind(y))).then(b.2.cmp(&a.2)));
    let (mut out, mut later) = (Vec::new(), Vec::new());
    let mut per: HashMap<&str, usize> = HashMap::new();
    for (_, h) in got {
        for r in rows.iter().filter(|r| r.pack == h.pack && h.fact.text.starts_with(&r.line())) {
            let n = per.entry(&r.thing_key).or_default();
            *n += 1;
            if *n <= 2 { &mut out } else { &mut later }.push(r.clone());
        }
    }
    out.append(&mut later);
    Ok(out)
}

/// The facts behind hits from facts packs, in the hits' order. A piece's text is its fact's line as the pack has it,
/// without what the database adds where sources disagree.
fn rows_meant(c: &Connection, hits: &[Hit]) -> Result<Vec<Row>, String> {
    let rows = rows_where(c, "thing_key", &texts(hits.iter().map(|h| key_of(&h.fact.title))))?;
    let is = |r: &Row, h: &Hit| r.pack == h.pack && h.fact.text.starts_with(&Row { disputed: false, ..r.clone() }.line());
    Ok(hits.iter().filter_map(|h| rows.iter().find(|r| is(r, h)).cloned()).collect())
}

/// Follows links from `seeds`, `hops` hops at most (never more than `MAX_HOPS`), both ways: what a fact names, and
/// facts that name the thing. A reached fact is kept only if it still matches the question beyond the name that
/// linked it, and only if its pack is on; the next hop starts from the kept ones.
fn follow(c: &Connection, on: &dyn Fn(&str) -> bool, q: &HashSet<String>, seeds: &[Row], seen: &mut HashSet<i64>, hops: usize) -> Result<Vec<(Row, f32)>, String> {
    let mut out = Vec::new();
    let mut front: Vec<Row> = seeds.to_vec();
    for hop in 1..=hops.min(MAX_HOPS) {
        if front.is_empty() {
            break;
        }
        let names: HashMap<String, String> = front.iter().map(|r| (r.thing_key.clone(), r.thing.clone())).collect();
        let ids = ints(front.iter().map(|r| r.id));
        let keys = texts(names.keys().cloned());
        // (far thing key, near thing key) for links out of the front, and (far fact id or thing key, near key) in.
        let mut to_things: Vec<(String, String)> = Vec::new();
        let mut from_ids: Vec<(i64, String)> = Vec::new();
        let mut from_things: Vec<(String, String)> = Vec::new();
        for part in ids.chunks(400) {
            let marks = vec!["?"; part.len()].join(",");
            let mut s = c.prepare(&format!("SELECT to_key, from_key FROM links WHERE from_id IN ({marks}) AND kind != '{BUSY}'")).map_err(|e| e.to_string())?;
            to_things.extend(s.query_map(rusqlite::params_from_iter(part.iter()), |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?.flatten());
        }
        for part in keys.chunks(400) {
            let marks = vec!["?"; part.len()].join(",");
            let mut s = c.prepare(&format!("SELECT to_key, from_key FROM links WHERE from_id IS NULL AND from_key IN ({marks})")).map_err(|e| e.to_string())?;
            to_things.extend(s.query_map(rusqlite::params_from_iter(part.iter()), |r| Ok((r.get(0)?, r.get(1)?))).map_err(|e| e.to_string())?.flatten());
            let mut s = c.prepare(&format!("SELECT from_id, from_key, to_key FROM links WHERE to_key IN ({marks}) AND kind != '{BUSY}'")).map_err(|e| e.to_string())?;
            for (id, fk, tk) in s.query_map(rusqlite::params_from_iter(part.iter()), |r| Ok((r.get::<_, Option<i64>>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))).map_err(|e| e.to_string())?.flatten() {
                match id {
                    Some(id) => from_ids.push((id, tk)),
                    None => from_things.push((fk, tk)),
                }
            }
        }
        let near_of_thing: HashMap<String, String> = to_things.iter().map(|(far, near)| (far.clone(), near.clone())).chain(from_things.iter().map(|(far, near)| (far.clone(), near.clone()))).collect();
        let near_of_id: HashMap<i64, String> = from_ids.iter().cloned().collect();
        let mut reached = rows_where(c, "thing_key", &texts(near_of_thing.keys().cloned()))?;
        reached.extend(rows_where(c, "rowid", &ints(near_of_id.keys().copied()))?);
        reached.sort_by_key(|r| r.id);
        let mut next = Vec::new();
        for mut r in reached {
            if !on(&r.pack) || seen.contains(&r.id) {
                continue;
            }
            let m = asked(&r, q);
            if m == 0 {
                continue;
            }
            let near = near_of_id.get(&r.id).or_else(|| near_of_thing.get(&r.thing_key)).cloned().unwrap_or_default();
            r.via = format!("linked from {}", names.get(&near).cloned().unwrap_or(near));
            seen.insert(r.id);
            out.push((r.clone(), 5.0 / hop as f32 + m as f32));
            next.push(r);
        }
        front = next;
    }
    Ok(out)
}

/// The fact lines for a question, at most `n`, in the owner's order (8 Dec 2026):
///
/// 1. exact table hits that match: a thing the question names, with a property or value the question also uses;
/// 2. facts that word and meaning search found (`found`, the hits from facts packs);
/// 3. linked facts, `hops` hops from those (1 by default, `MAX_HOPS` at most), each still matching the question;
/// 4. the named things' other facts, last, so they never push out a fact that answers the question.
pub fn facts_for(c: &Connection, on: &dyn Fn(&str) -> bool, question: &str, found: &[Hit], hops: usize, n: usize) -> Result<Vec<(Row, f32)>, String> {
    facts_that_fit(c, on, question, found, &[], hops, n, None)
}

/// `facts_for`, leaving out what isn't about the question (`fit`): everyday words are names too, and "how do I train my
/// dog to sit" would get what links to Dogs. Found facts were checked by the search. `meant` are hits near enough the
/// question by meaning (`library_embed::meant`): the best few come right after the exact ones, whatever their words.
#[allow(clippy::too_many_arguments)]
fn facts_that_fit(c: &Connection, on: &dyn Fn(&str) -> bool, question: &str, found: &[Hit], meant: &[Hit], hops: usize, n: usize, fit: Option<&crate::library::Asked>) -> Result<Vec<(Row, f32)>, String> {
    let q = word_set(question);
    // The names in the question, and each with its last word in its other number ("neutrons" names the neutron).
    let mut names = names_in(question);
    let more: Vec<String> = names
        .iter()
        .flat_map(|n| {
            let (head, last) = n.rsplit_once(' ').map_or((String::new(), n.as_str()), |(h, l)| (format!("{h} "), l));
            crate::knowledge::other_numbers(last).into_iter().map(move |v| format!("{head}{v}"))
        })
        .collect();
    names.extend(more);
    let mut seen: HashSet<i64> = HashSet::new();
    let mut exact: Vec<(Row, f32)> = Vec::new();
    let mut rest: Vec<(Row, f32)> = Vec::new();
    let mut named: Vec<Row> = rows_where(c, "thing_key", &texts(names.clone()))?.into_iter().filter(|r| on(&r.pack)).collect();
    let mut name_words: HashMap<String, HashSet<String>> = named.iter().map(|r| (r.thing_key.clone(), word_set(&r.thing))).collect();
    // A name that is no thing's own may be another name of one: "mucoviscidosis" asks about Cystic Fibrosis. From here
    // on that thing is the one named, by the words the question used.
    let others: Vec<String> = names.into_iter().filter(|n| !name_words.contains_key(n)).collect();
    let mut called = crate::lightwell_names::things_called(c, on, question, others.clone())?;
    // Or a source's number: "P06865" asks about the protein, its gene and the illness, in the pack's order.
    let numbered = crate::lightwell_names::things_numbered(c, on, others)?;
    called.extend(numbered.iter().cloned());
    called.retain(|thing, _| !name_words.contains_key(thing));
    named.extend(rows_where(c, "thing_key", &texts(called.keys().cloned()))?.into_iter().filter(|r| on(&r.pack)));
    name_words.extend(called.iter().map(|(thing, name)| (thing.clone(), word_set(name))));
    // The longest name is what the question means: "cystic fibrosis" isn't asking about Fibrosis.
    let searched_names = found.iter().map(|h| word_set(&h.fact.title)).filter(|w| w.is_subset(&q));
    let longer: Vec<HashSet<String>> = name_words.values().cloned().chain(searched_names).filter(|w| w.len() >= 2).collect();
    let inside = |own: &HashSet<String>| longer.iter().any(|w| own.len() < w.len() && own.is_subset(w));
    name_words.retain(|_, own| !inside(own));
    named.retain(|r| name_words.contains_key(&r.thing_key));
    // What the question asks beyond a thing's name: "what is X" asks nothing more. For values, a longer name that
    // holds this one counts as the name too, so "myocardial infarction" doesn't match every value with "myocardial".
    let beyond: HashMap<String, (HashSet<String>, HashSet<String>)> = name_words
        .iter()
        .map(|(k, own)| {
            let longer: HashSet<&String> = name_words.values().filter(|w| own.is_subset(w)).flatten().collect();
            (k.clone(), (q.difference(own).cloned().collect(), q.iter().filter(|w| !longer.contains(w)).cloned().collect()))
        })
        .collect();
    for mut r in named {
        if seen.insert(r.id) {
            r.via = "exact".into();
            // Longer names are surer hits; a property the question names counts most.
            let (for_property, for_value) = &beyond[&r.thing_key];
            let what = ["definition", "description", "function"].iter().any(|p| r.prop_key.starts_with(p));
            let says_what = what && for_value.is_empty();
            let m = 4.0 * overlap(&r.property, for_property) as f32 + overlap(&r.value, for_value) as f32 + if says_what { 4.0 } else { 0.0 };
            // The line that gives the name the question used, or the model can't tell that the others answer it.
            let m = if called.get(&r.thing_key).is_some_and(|n| crate::lightwell_names::lists(&r.prop_key) && format!(" {} ", r.value_key).contains(&format!(" {n} "))) { m.max(0.5) } else { m };
            let words = numbered.iter().position(|(t, _)| *t == r.thing_key).map_or(r.thing_key.split(' ').count(), |i| MAX_NAME_WORDS - i.min(MAX_NAME_WORDS));
            let s = 10.0 + words as f32 + m;
            if m > 0.0 {
                exact.push((r, s));
            } else {
                // Of a thing's facts that match nothing, what it is and does say the most.
                // What it is a kind of comes next: it is the way on to more.
                let kind = r.prop_key.starts_with("kind of");
                rest.push((r, if what { s + 0.5 } else if kind { s + 0.25 } else { s }));
            }
        }
    }
    let near = rows_meant(c, meant)?.into_iter().filter(|r| on(&r.pack) && seen.insert(r.id)).take(MEANT_LINES);
    let near: Vec<(Row, f32)> = near.map(|r| (Row { via: "found".into(), ..r }, 9.5)).collect();
    let whole = crate::library::Whole::new(question);
    let mut searched: Vec<(Row, f32)> = Vec::new();
    for (i, mut r) in rows_of_hits(c, found, &word_set(&format!("{question} {}", symbol_words(question))), &whole, &doing_words(question))?.into_iter().enumerate() {
        if on(&r.pack) && !inside(&word_set(&r.thing)) && seen.insert(r.id) {
            r.via = "found".into();
            // A thing the question names in full, though not as one run of words ("Arabidopsis zinc finger protein WIP4
            // length amino acids"), is what it asks about, not the shorter name in it (Amino Acids).
            let own = word_set(&r.thing);
            if own.len() >= 3 && own.is_subset(&q) && !name_words.values().any(|w| w.len() >= own.len()) {
                let beyond: HashSet<String> = q.difference(&own).cloned().collect();
                let m = 4.0 * overlap(&r.property, &beyond) as f32 + overlap(&r.value, &beyond) as f32;
                exact.push((r, 10.0 + own.len() as f32 + m));
                continue;
            }
            searched.push((r, 9.0 - i as f32 * 0.01));
        }
    }
    // A thing the question names in two words or more is what it asks about, even where no other word matches ("what is
    // the quadratic formula" and the fact "Quadratic Formula: x = ..."): its first few facts go before what search found.
    let said: HashSet<String> = exact.iter().map(|(r, _)| r.thing_key.clone()).collect();
    let mut own: Vec<(Row, f32)> = Vec::new();
    rest.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.id.cmp(&b.0.id)));
    rest.retain(|(r, s)| {
        // A question that is the name and nothing more ("sapropterin") wants the thing itself, not what is named after it.
        let all_it_asks = beyond[&r.thing_key].0.is_empty();
        let first = own.len() < if all_it_asks { NAMED_ALONE } else { NAMED_LINES } && (all_it_asks || (name_words[&r.thing_key].len() >= 2 && !said.contains(&r.thing_key)));
        if first {
            own.push((r.clone(), *s));
        }
        !first
    });
    exact.append(&mut own);
    // Links start from everything the question reached directly.
    let seeds: Vec<Row> = exact.iter().chain(&near).chain(&searched).chain(&rest).map(|(r, _)| r.clone()).collect();
    let mut linked = follow(c, on, &without_small_numbers(&q), &seeds, &mut seen, hops)?;
    let by_score = |a: &(Row, f32), b: &(Row, f32)| b.1.total_cmp(&a.1).then(a.0.id.cmp(&b.0.id));
    if let Some(fit) = fit {
        let about = |r: &Row| fit.fits(&r.thing, &r.line());
        let names = |r: &Row| called.get(&r.thing_key).map_or_else(|| fit.names(&r.thing), |n| fit.names_by_other(n));
        exact.retain(|(r, _)| names(r) || about(r));
        rest.retain(|(r, _)| names(r) || about(r));
        linked.retain(|(r, _)| about(r));
    }
    exact.sort_by(by_score);
    linked.sort_by(by_score);
    rest.sort_by(by_score);
    let mut out: Vec<(Row, f32)> = Vec::new();
    // The named things' other facts still come last, but the best few always fit: search hits alone can fill every line.
    let first = n.saturating_sub(rest.len().min(NAMED_LINES));
    // A fact in two packs (one sorted from the other, a trial and the whole run) takes one line, with both sources.
    let mut at: HashMap<((String, String), String), usize> = HashMap::new();
    let answers = exact.into_iter().chain(near).chain(searched).chain(linked).map(|x| (x, first));
    for ((r, s), most) in answers.chain(rest.into_iter().map(|x| (x, n))) {
        let e = entry(&r);
        match at.entry((crate::library_facts::key(&e), crate::library_facts::norm(&e))) {
            std::collections::hash_map::Entry::Occupied(o) => {
                let kept = &mut out[*o.get()].0;
                kept.disputed |= r.disputed;
                kept.quality = kept.quality.max(r.quality);
                if !r.source.is_empty() && !kept.source.split("; ").any(|s| s == r.source) {
                    kept.source = format!("{}; {}", kept.source, r.source).trim_start_matches("; ").to_string();
                }
            }
            std::collections::hash_map::Entry::Vacant(v) if out.len() < most => {
                v.insert(out.len());
                out.push((r, s));
            }
            _ => {}
        }
    }
    // `put` marks what one pack disagrees on; two packs that disagree show up only here.
    let about: Vec<Entry> = rows_where(c, "thing_key", &texts(out.iter().map(|(r, _)| r.thing_key.clone())))?.iter().filter(|r| on(&r.pack)).map(entry).collect();
    let disputed: HashSet<(String, String)> = crate::library_facts::conflicts(&about).iter().filter_map(|g| g.first().map(crate::library_facts::key)).collect();
    let one = one_source(&about);
    for (r, _) in &mut out {
        let key = crate::library_facts::key(&entry(r));
        r.disputed = (r.disputed || disputed.contains(&key)) && !one.contains(&key);
    }
    Ok(out)
}

/// The properties of things whose every value comes from one named source. Two values there are a list, or two of its
/// passages: it doesn't disagree with another source.
pub(crate) fn one_source(of: &[Entry]) -> HashSet<(String, String)> {
    let mut by: HashMap<(String, String), HashSet<&str>> = HashMap::new();
    for e in of {
        by.entry(crate::library_facts::key(e)).or_default().insert(e.source.trim());
    }
    by.into_iter().filter(|(_, s)| s.len() == 1 && !s.contains("")).map(|(k, _)| k).collect()
}

pub(crate) fn entry(r: &Row) -> Entry {
    Entry { thing: r.thing.clone(), property: r.property.clone(), value: r.value.clone(), unit: r.unit.clone(), pack: r.pack.clone(), piece: r.piece.clone(), source: r.source.clone(), scope: r.scope.clone(), quality: r.quality }
}

/// The facts for a question from the table alone (no word search): exact hits and their links.
pub fn lookup(c: &Connection, on: &dyn Fn(&str) -> bool, question: &str, hops: usize, n: usize) -> Result<Vec<(Row, f32)>, String> {
    facts_for(c, on, question, &[], hops, n)
}

fn hit_of(r: &Row, score: f32) -> Hit {
    let topic = r.path.split(" > ").next().unwrap_or("").to_string();
    Hit {
        fact: Fact { plugin: r.pack.clone(), id: format!("lw{}", r.id), topic: r.via.clone(), title: r.thing.clone(), text: r.line(), patch: String::new(), source: format!("{} ({})", r.source, r.path), date: String::new(), licence: String::new(), ..Fact::default() },
        pack: r.pack.clone(),
        pack_name: format!("Lightwell: {topic}"),
        kind: "reference".into(),
        score,
    }
}

/// Whether a hit is one of Lightwell's fact lines (as `search` gives them) rather than a passage.
pub fn is_fact(h: &Hit) -> bool {
    h.fact.id.starts_with("lw") && h.pack_name.starts_with("Lightwell: ")
}

/// What lookup gives the model: Lightwell's fact lines first (at most `MAX_FACTS`, in `facts_for`'s order), then up
/// to `n` passages from word and meaning search over the other packs. Facts packs' own search hits are served as
/// fact lines, never twice.
pub fn search(lib: &Path, cfg: &Value, query: &str, n: usize) -> Vec<Hit> {
    // No library folder: nothing to look up, and no database file is made.
    if !lib.is_dir() {
        return crate::library_embed::search(lib, cfg, query, n);
    }
    // First, so that a pack just put in the library has its index before it is searched.
    let db = sync(lib);
    // Enough search hits that facts packs and passages both get their share.
    let words = crate::library_embed::search(lib, cfg, &with_symbols(query), n + 4 * MAX_FACTS);
    // The model is up by now if it can be, since the search above waited for it.
    let meant = crate::library_embed::meant_within(lib, cfg, query, NEAREST, std::time::Duration::from_secs(5));
    serve(lib, cfg, query, db, words, &meant, n)
}

/// A question with its symbols also in words.
fn with_symbols(query: &str) -> String {
    format!("{query} {}", symbol_words(query)).trim_end().to_string()
}

fn serve(lib: &Path, cfg: &Value, query: &str, db: Result<Connection, String>, words: Vec<Hit>, meant: &[Hit], n: usize) -> Vec<Hit> {
    let packs = db.as_ref().map(fact_packs).unwrap_or_default();
    // Facts are also searched for without the small numbers and by what is done: "11/12 minus 3/8" otherwise finds only
    // worked examples that hold an 11, a 12, a 3 or an 8.
    let doing: Vec<String> = doing_words(query).into_iter().map(|(_, ing)| ing).collect();
    let about = with_symbols(query);
    let plain: Vec<String> = crate::knowledge::words(&about).into_iter().filter(|w| w.len() > 2 || !w.chars().all(|c| c.is_ascii_digit())).chain(doing).collect();
    let mut found = words.clone();
    // The made-up word forms are matched on but kept out of the fit check: "cocoaing" is in no fact and would count
    // against every one of them.
    for h in crate::library::search_about(lib, cfg, &plain.join(" "), &about, 4 * MAX_FACTS) {
        if packs.contains(&h.pack) && !found.iter().any(|f| f.pack == h.pack && f.fact.id == h.fact.id) {
            found.push(h);
        }
    }
    let facts = match db {
        Ok(c) => facts_that_fit(&c, &|p| crate::library::pack_on(cfg, p), query, &found, meant, HOPS, MAX_FACTS, Some(&crate::library::asked(lib, cfg, query))),
        Err(e) => Err(e),
    };
    // A fact read from a benchmark pack says so, like that pack's own passages.
    let kinds: HashMap<String, String> = crate::library::packs(lib).0.into_iter().map(|p| (p.id, p.kind)).collect();
    let fact = |r: &Row, s: f32| {
        let mut h = hit_of(r, s);
        if let Some(k) = kinds.get(&r.pack) {
            h.kind = k.clone();
        }
        h
    };
    let mut out: Vec<Hit> = match facts {
        Ok(f) => f.iter().map(|(r, s)| fact(r, *s)).chain(words.into_iter().filter(|h| !packs.contains(&h.pack)).take(n)).collect(),
        // The database can't be read: search alone still answers.
        Err(_) => words.into_iter().take(n).collect(),
    };
    // The passage on SQLITE_MAX_COLUMN goes before facts about SQLite.
    crate::library::Whole::new(query).first(&mut out);
    out
}

/// Words of small talk: a message of nothing else ("thanks, that worked", "what time is it") asks for no fact.
const SMALL_TALK: &[&str] = &[
    "afternoon", "again", "alright", "back", "bye", "chat", "check", "continue", "cool", "correct", "date", "day", "done", "evening", "everything",
    "fine", "go", "great", "hey", "job", "later", "message", "moment", "morning", "name", "next", "nice", "night", "nothing", "ok", "okay",
    "problem", "question", "ready", "really", "right", "sorry", "start", "stop", "sure", "thank", "time", "today", "tomorrow", "tonight", "try",
    "wait", "week", "well", "worked", "working", "wow", "wrong", "yesterday",
];
/// Passages given with a message nobody asked to look up, and each one's most characters. `lookup` gives them whole.
const GIVEN_PASSAGES: usize = 2;
/// The most when the message names more things ("compare A, B and C"), or one passage leads to the next.
const GIVEN_MOST: usize = 4;
/// Names in a passage that are looked at for the next one.
const NEXT_NAMES: usize = 24;
const GIVEN_CHARS: usize = 1500;
/// How long a message waits for its search by meaning, all its questions together, and how many pieces that looks at.
const MEANT_WAIT: std::time::Duration = std::time::Duration::from_millis(1500);
const NEAREST: usize = 24;
/// Words that point back to what an earlier sentence named.
const BACK: &[&str] = &["it", "its", "they", "them", "their", "he", "him", "his", "she", "her", "this", "these", "those"];
/// Words before a "that" which points back too.
const BEFORE_THAT: &[&str] = &["is", "was", "are", "were", "does", "did", "do", "can", "has", "had", "in", "on", "at", "for", "of", "about", "with", "by", "from", "to", "than", "and", "fix", "use", "mean"];
/// Questions of one message that are looked up.
const QUESTIONS: usize = 3;

/// Whether the full stop at byte `dot` shortens a word and ends no sentence: "Eduard A. Kuraev", "Dr. Woolley", "Drewry
/// Car Co. founded".
pub(crate) fn shortens(text: &str, dot: usize) -> bool {
    let next = text[dot + 1..].trim_start_matches(' ').chars().next();
    let mut before = text[..dot].rsplit(|c: char| c.is_whitespace());
    let word = before.next().unwrap_or("").trim_start_matches(|c: char| !c.is_alphanumeric());
    let capital = |c: Option<char>| c.is_some_and(char::is_uppercase);
    match word {
        "Dr" | "Mr" | "Mrs" | "Ms" | "St" | "Prof" | "vs" => next.is_some_and(char::is_alphanumeric),
        "Co" | "Inc" | "Ltd" | "Corp" | "Jr" | "Sr" => next.is_some_and(char::is_lowercase),
        // A name is on both sides: not "vitamin A. Then".
        _ => word.chars().count() == 1 && capital(word.chars().next()) && capital(next) && capital(before.next().and_then(|w| w.chars().next())),
    }
}

/// What of a message is looked up: its questions (`QUESTIONS` at most), or, with none, a short message whole and the
/// first and last sentence of a long one. Code is left out.
pub(crate) fn questions_in(text: &str) -> Vec<String> {
    let prose: String = text.split("```").step_by(2).collect::<Vec<_>>().join("\n");
    let mut parts: Vec<String> = Vec::new();
    let mut now = String::new();
    let mut chars = prose.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        now.push(c);
        if c == '\n' || (matches!(c, '.' | '?' | '!') && chars.peek().is_none_or(|(_, n)| n.is_whitespace()) && !(c == '.' && shortens(&prose, i))) {
            parts.push(std::mem::take(&mut now));
        }
    }
    parts.push(now);
    let mut parts: Vec<String> = parts.iter().map(|p| p.trim().chars().take(400).collect::<String>()).filter(|p| !p.is_empty()).collect();
    // "SQLITE_BUSY is a result code. What does it mean?": what a question points back to is in the sentence before.
    let points = |p: &str| {
        let words: Vec<String> = p.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
        // "What is that code called", but not "a function that sorts".
        let that = words.windows(2).any(|w| w[1] == "that" && BEFORE_THAT.contains(&w[0].as_str())) || words.first().is_some_and(|w| w == "that");
        that || words.iter().any(|w| BACK.contains(&w.as_str()))
    };
    let asks: Vec<String> = (0..parts.len())
        .filter(|&i| parts[i].ends_with('?'))
        .map(|i| {
            let back = if i == 0 || !points(&parts[i]) { 0 } else if points(&parts[i - 1]) { 2 } else { 1 };
            // The question first: a search reads so many words.
            parts[i.saturating_sub(back)..=i].iter().rev().cloned().collect::<Vec<_>>().join(" ")
        })
        .take(QUESTIONS)
        .collect();
    if !asks.is_empty() {
        parts = asks;
    } else if parts.len() > 2 {
        let last = parts.pop().unwrap_or_default();
        parts = vec![parts.swap_remove(0), last];
    }
    let chat = |p: &str| crate::knowledge::words(p).iter().all(|w| crate::library::is_asking(w) || SMALL_TALK.contains(&w.as_str()));
    parts.retain(|p| !chat(p));
    parts
}

/// A passage's text as given with a message: its start, or, where the code name asked about stands further on, the part
/// around it.
fn cut(text: &str, whole: &crate::library::Whole) -> String {
    let long = text.chars().count();
    if long <= GIVEN_CHARS {
        return text.to_string();
    }
    let at = whole.at(text).map_or(0, |b| text[..b].chars().count());
    let from = if at + 200 > GIVEN_CHARS { (at - GIVEN_CHARS / 2).min(long - GIVEN_CHARS) } else { 0 };
    let part: String = text.chars().skip(from).take(GIVEN_CHARS).collect();
    format!("{}{part} ... (cut here; lookup gives the rest)", if from > 0 { "... " } else { "" })
}

/// The passages that those found lead to: "in which county is the town that runs the Thodaen Museum" finds the museum,
/// whose passage names the town, and the town's own passage has the county. One step, from passages on what the question
/// names, to a passage titled with a name in them that has a word of the question the first hasn't. A single code name
/// in it is followed anyway: an extended result code leads to its primary one.
fn next_passages(lib: &Path, cfg: &Value, q: &str, asked: &crate::library::Asked, found: &[Hit]) -> Vec<Hit> {
    let said = word_set(q);
    let whole = crate::library::Whole::new(q);
    let asks: Vec<&String> = whole.codes().collect();
    let mut out: Vec<Hit> = Vec::new();
    for h in found.iter().filter(|h| asked.is_on(&h.fact.title)).take(GIVEN_PASSAGES) {
        let new = |n: &String| !word_set(n).is_subset(&said);
        let codes: Vec<String> = crate::library::Whole::new(&h.fact.text).codes().filter(|c| !asks.contains(c)).cloned().collect();
        let names: Vec<String> = codes.iter().cloned().chain(crate::library::titles_in(lib, cfg, &h.fact.text).into_iter().filter(new)).take(NEXT_NAMES).collect();
        for next in crate::library::on_names(lib, cfg, &names) {
            let one = codes.len() == 1 && next.fact.title.to_lowercase().contains(&codes[0]);
            let known = found.iter().chain(&out).any(|k| k.pack == next.pack && k.fact.id == next.fact.id);
            if !known && (one || asked.adds(h, &next)) {
                out.push(next);
            }
        }
    }
    out.truncate(GIVEN_PASSAGES);
    out
}

/// Runs of capitalised words, four at most ("Ostmor", "Thodaen Museum"), each once, in order; what only asks or joins
/// ("The") names nothing, and one word alone at a sentence's start may be any word.
pub(crate) fn capitalised(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut run: Vec<&str> = Vec::new();
    let (mut starts, mut first) = (true, false);
    for raw in text.split(char::is_whitespace).chain([""]) {
        let w = raw.trim_matches(|c: char| !c.is_alphanumeric());
        let names = w.starts_with(char::is_uppercase) && !w.contains('_') && !crate::knowledge::words(w).is_empty() && !crate::library::is_asking(&w.to_lowercase());
        if names {
            first |= run.is_empty() && starts;
            run.push(w);
        }
        starts = raw.ends_with(['.', '?', '!', ':']);
        if !names || raw.ends_with(|c: char| !c.is_alphanumeric()) {
            let name = run.join(" ");
            if (1..=4).contains(&run.len()) && !(first && run.len() == 1) && name.len() >= 3 && !out.contains(&name) {
                out.push(name);
            }
            run.clear();
            first = false;
        }
    }
    out
}

/// Whether a message is small talk alone, which asks for no fact.
pub fn small_talk(text: &str) -> bool {
    questions_in(text).is_empty()
}

/// What the library knows about a message, found without the model asking for it (owner, 23 Dec 2026: he shouldn't have
/// to say "look it up"). By words, and by meaning where that is set up and what it finds is near enough
/// (`library_embed::meant`): something is always nearest, about the question or not.
pub fn about_message(lib: &Path, cfg: &Value, text: &str) -> Vec<Hit> {
    about_message_with(lib, cfg, text, &crate::library_embed::Within { lib, cfg, n: NEAREST, until: std::time::Instant::now() + MEANT_WAIT })
}

/// `about_message` with what goes by meaning given.
pub fn about_message_with(lib: &Path, cfg: &Value, text: &str, near: &dyn crate::library_embed::Near) -> Vec<Hit> {
    if !lib.is_dir() {
        return Vec::new();
    }
    let mut seen = HashSet::new();
    let (mut facts, mut passages) = (Vec::new(), Vec::new());
    // Passages near the message by meaning, which facts that only share its words don't push out.
    let mut about: HashSet<(String, String)> = HashSet::new();
    for q in questions_in(text) {
        let db = sync(lib);
        let words = crate::library::search(lib, cfg, &with_symbols(&q), GIVEN_MOST + 4 * MAX_FACTS);
        let meant = near.meant(&q);
        let (mut own, mut found): (Vec<Hit>, Vec<Hit>) = serve(lib, cfg, &q, db, words, &meant, GIVEN_MOST).into_iter().partition(is_fact);
        // Facts that share the message's words and none of its meaning: "return a parcel" and the largest parcel by post.
        // A question with a number in it goes by its words, since codes and sums mean little to the model.
        if !own.is_empty() && !q.contains(|c: char| c.is_ascii_digit()) && !near.likely(&q, &own) {
            own.clear();
        }
        facts.extend(own.into_iter().filter(|h| seen.insert((h.pack.clone(), h.fact.id.clone()))));
        // The best two, and any more on a thing the question names.
        let asked = crate::library::asked(lib, cfg, &q);
        let mut n = 0;
        found.retain(|h| {
            n += 1;
            n <= GIVEN_PASSAGES || asked.is_on(&h.fact.title)
        });
        // A passage that shares only "evening" or "twice" with the message is about something else. The next page is not
        // held to it: it shares nothing with the message, and the passage that leads to it does.
        found.retain(|h| crate::library::holds_facts(lib, &h.pack) || asked.quoted(&h.fact.title) || crate::looked_up::shares_a_thing(text, &h.fact.title, &h.fact.text));
        // Near by meaning: after a passage on the very thing named, before those that only share words.
        let near: Vec<Hit> = meant.iter().filter(|h| !crate::library::holds_facts(lib, &h.pack)).take(GIVEN_PASSAGES).cloned().collect();
        if !near.is_empty() {
            let same = |a: &Hit, b: &Hit| a.pack == b.pack && a.fact.id == b.fact.id;
            let (on_it, others): (Vec<Hit>, Vec<Hit>) = found.into_iter().partition(|h| asked.is_on(&h.fact.title));
            let more = near.iter().filter(|h| !on_it.iter().any(|o| same(o, h))).cloned().collect::<Vec<_>>();
            let room = GIVEN_PASSAGES.saturating_sub(more.len());
            let others = others.into_iter().filter(|h| !near.iter().any(|o| same(o, h))).take(room).collect::<Vec<_>>();
            found = on_it.into_iter().chain(more).chain(others).collect();
            about.extend(near.into_iter().map(|h| (h.pack, h.fact.id)));
        }
        let next = next_passages(lib, cfg, &q, &asked, &found);
        passages.extend(found.into_iter().chain(next).filter(|h| seen.insert((h.pack.clone(), h.fact.id.clone()))));
    }
    facts.truncate(MAX_FACTS);
    // Facts answer it: then a passage comes along only from a pack the message names ("in Rattle"), or the quadratic
    // formula brings two whole programs with it. One that has the code name or version asked about always comes.
    let whole = crate::library::Whole::new(text);
    if facts.len() >= NAMED_LINES {
        let said = word_set(text);
        passages.retain(|h| about.contains(&(h.pack.clone(), h.fact.id.clone())) || whole.held(&h.fact.title, &h.fact.text) > 0 || !word_set(&format!("{} {}", h.pack, h.pack_name)).is_disjoint(&said));
    }
    passages.truncate(GIVEN_MOST);
    for h in &mut passages {
        h.fact.text = cut(&h.fact.text, &whole);
    }
    facts.append(&mut passages);
    whole.first(&mut facts);
    facts
}

/// Links that wake now (both ends' packs installed and on), how many of them cross from one pack into another, and the
/// busiest links between topic tree nodes (two levels deep) that differ, most first: the tree's cross-links. A link
/// counts once, by the first fact of each end that is on (a thing can sit in several packs). The facts and the links
/// are each read once: joined in SQL, the outside knowledge bases (1.15 million facts, 0.7 million links) took minutes.
pub fn link_counts(c: &Connection, on: &dyn Fn(&str) -> bool) -> (i64, i64, Vec<((String, String), i64)>) {
    use std::hash::{Hash, Hasher};
    let hash = |s: &str| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        s.hash(&mut h);
        h.finish()
    };
    // Each fact that is on, by its id, and the first of each thing: its pack and its place, as numbers.
    let mut names: Vec<String> = Vec::new();
    let mut numbers: HashMap<String, u32> = HashMap::new();
    let mut packs: HashMap<String, Option<u32>> = HashMap::new();
    let mut by_id: Vec<(i64, (u32, u32))> = Vec::new();
    let mut by_thing: HashMap<u64, (u32, u32)> = HashMap::new();
    let mut read = || -> rusqlite::Result<(i64, i64, HashMap<(u32, u32), i64>)> {
        let mut number = |s: &str| match numbers.get(s) {
            Some(n) => *n,
            None => {
                names.push(s.to_string());
                numbers.insert(s.to_string(), names.len() as u32 - 1);
                names.len() as u32 - 1
            }
        };
        let mut q = c.prepare("SELECT rowid, pack, path, thing_key FROM facts ORDER BY rowid")?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let pack = r.get_ref(1)?.as_str()?;
            let p = match packs.get(pack) {
                Some(p) => *p,
                None => {
                    let p = on(pack).then(|| number(pack));
                    packs.insert(pack.to_string(), p);
                    p
                }
            };
            let Some(p) = p else { continue };
            let end = (p, number(top(r.get_ref(2)?.as_str()?)));
            by_id.push((r.get(0)?, end));
            by_thing.entry(hash(r.get_ref(3)?.as_str()?)).or_insert(end);
        }
        let (mut links, mut across) = (0i64, 0i64);
        let mut nodes: HashMap<(u32, u32), i64> = HashMap::new();
        let mut q = c.prepare(&format!("SELECT from_id, from_key, to_key FROM links WHERE kind != '{BUSY}'"))?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let from = match r.get::<_, Option<i64>>(0)? {
                Some(id) => by_id.binary_search_by_key(&id, |x| x.0).ok().map(|i| by_id[i].1),
                None => by_thing.get(&hash(r.get_ref(1)?.as_str()?)).copied(),
            };
            let (Some(f), Some(t)) = (from, by_thing.get(&hash(r.get_ref(2)?.as_str()?)).copied()) else { continue };
            links += 1;
            across += i64::from(f.0 != t.0);
            if f.1 != t.1 {
                *nodes.entry((f.1, t.1)).or_default() += 1;
            }
        }
        Ok((links, across, nodes))
    };
    let (links, across, nodes) = read().unwrap_or_default();
    let mut nodes: Vec<((String, String), i64)> = nodes.into_iter().map(|((a, z), n)| ((names[a as usize].clone(), names[z as usize].clone()), n)).collect();
    nodes.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
    nodes.truncate(20);
    (links, across, nodes)
}

/// The first two levels of a place in the tree.
fn top(path: &str) -> &str {
    path.match_indices(" > ").nth(1).map_or(path, |(i, _)| &path[..i])
}

/// What GET /api/knowledge/lightwell says of the whole database. Kept until a pack changes or is switched, since it
/// reads every fact and link.
fn overview(lib: &Path, cfg: &Value, c: &Connection) -> Value {
    static KEPT: std::sync::Mutex<Option<(String, Value)>> = std::sync::Mutex::new(None);
    let ids: Vec<String> = c.prepare("SELECT id FROM packs ORDER BY id").and_then(|mut q| q.query_map([], |r| r.get(0)).map(|rows| rows.flatten().collect())).unwrap_or_default();
    let off: Vec<&str> = ids.iter().map(String::as_str).filter(|p| !crate::library::pack_on(cfg, p)).collect();
    let key = format!("{}|{}|{}", lib.display(), links_built(c), off.join(","));
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, v)) = kept.as_ref().filter(|(k, _)| *k == key) {
        return v.clone();
    }
    let packs: Vec<Value> = c
        .prepare("SELECT p.id, p.topic, COUNT(f.rowid), COUNT(DISTINCT f.thing_key) FROM packs p LEFT JOIN facts f ON f.pack = p.id GROUP BY p.id ORDER BY p.id")
        .and_then(|mut q| q.query_map([], |r| Ok(serde_json::json!({ "id": r.get::<_, String>(0)?, "topic": r.get::<_, String>(1)?, "facts": r.get::<_, i64>(2)?, "things": r.get::<_, i64>(3)? }))).map(|rows| rows.flatten().collect()))
        .unwrap_or_default();
    let (links, across, nodes) = link_counts(c, &|p| !off.contains(&p));
    let nodes: Vec<Value> = nodes.into_iter().map(|((a, z), n)| serde_json::json!({ "from": a, "to": z, "links": n })).collect();
    let mut tree: std::collections::BTreeMap<String, i64> = Default::default();
    if let Ok(mut q) = c.prepare("SELECT path, COUNT(*) FROM facts GROUP BY path") {
        if let Ok(rows) = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))) {
            for (p, n) in rows.flatten() {
                *tree.entry(top(&p).to_string()).or_default() += n;
            }
        }
    }
    let tree: Vec<Value> = tree.into_iter().map(|(k, v)| serde_json::json!({ "path": k, "facts": v })).collect();
    let v = serde_json::json!({ "packs": packs, "links": links, "crossPack": across, "nodeLinks": nodes, "tree": tree });
    *kept = Some((key, v.clone()));
    v
}

/// GET /api/knowledge/lightwell[?thing=...]: what the database holds, per pack (facts, things), its links (all that
/// wake now, those across packs, the busiest between tree nodes), the topic tree's top two levels with fact counts,
/// and with `thing`, that thing's facts and links.
pub fn get_status(b: &crate::Brain, call: &crate::Call) -> crate::Reply {
    let lib = crate::library::dir(&b.home);
    let c = match sync(&lib) {
        Ok(c) => c,
        Err(e) => return crate::Reply::ok(serde_json::json!({ "ok": false, "problems": [e] })),
    };
    // The settings are read once: asked for each fact, they were read from disk millions of times.
    let cfg = b.cfg();
    let on = |p: &str| crate::library::pack_on(&cfg, p);
    let mut v = overview(&lib, &cfg, &c);
    // ?thing=...: that thing's facts and the links that wake for it now.
    let thing = call.q("thing").unwrap_or("").trim().to_string();
    v["about"] = if thing.is_empty() {
        Value::Null
    } else {
        let facts: Vec<String> = rows_where(&c, "thing_key", &texts([key_of(&thing)])).unwrap_or_default().iter().filter(|r| on(&r.pack)).map(Row::line).collect();
        let links: Vec<Value> = links_of(&c, &on, &thing).iter().map(|l| serde_json::json!({ "from": l.from, "to": l.to, "kind": l.kind, "why": l.why, "fromPack": l.from_pack, "toPacks": l.to_packs })).collect();
        serde_json::json!({ "thing": thing, "facts": facts, "links": links })
    };
    v["ok"] = Value::Bool(true);
    v["file"] = lib.join(FILE).to_string_lossy().into();
    crate::Reply::ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_thing_is_always_fits_and_one_shared_word_is_not_enough() {
        let mut v = vec![e("Infarct", "medical definition", "death of tissue for want of blood", "", "s")];
        v.extend((0..12).map(|i| e(&format!("Study {i}"), "about", "infarct size and outcome", "", "s")));
        let found: Vec<Hit> = (0..12).map(|i| hit("m-facts", &format!("Study {i}"), &format!("Study {i}: about = infarct size and outcome"))).collect();
        let c = db(&[("m-facts", v)]);
        let r = facts_for(&c, &all, "what is an infarct", &found, HOPS, MAX_FACTS).unwrap();
        assert_eq!((r.len(), r[0].0.property.as_str()), (MAX_FACTS, "medical definition"));
        let r = facts_for(&c, &all, "best ship by size", &found, HOPS, MAX_FACTS).unwrap();
        assert!(r.is_empty(), "one word of three: {:?}", lines(&r));
        // More shared words first, and two facts of one thing before a third.
        let v: Vec<Entry> = ["a", "b", "c"].iter().map(|p| e("Milk Proteins", p, "milk protein", "", "s")).chain([e("Milk, whole", "nutrition", "protein 3 g", "", "s"), e("Oat milk", "nutrition", "protein 1 g", "", "s")]).collect();
        let found: Vec<Hit> = v.iter().map(|x| hit("f-facts", &x.thing, &x.line())).collect();
        let r = facts_for(&db(&[("f-facts", v)]), &all, "protein in whole milk", &found, 0, MAX_FACTS).unwrap();
        assert_eq!(r.iter().map(|(x, _)| x.thing.as_str()).collect::<Vec<_>>(), ["Milk, whole", "Milk Proteins", "Milk Proteins", "Oat milk", "Milk Proteins"]);
        let c = db(&[("m-facts", vec![e("Study 0", "about", "infarct size and outcome", "", "s")])]);
        let found = [hit("m-facts", "Study 0", "Study 0: about = infarct size and outcome")];
        assert!(!facts_for(&c, &all, "best outcome by size", &found, HOPS, MAX_FACTS).unwrap().is_empty());
    }

    #[test]
    fn another_name_opens_the_entry_unless_it_is_a_things_own_or_could_be_two() {
        let v = vec![
            e("Cystic Fibrosis", "other names", "Mucoviscidosis; CF; Lung Trouble", "", "m"),
            e("Cystic Fibrosis", "definition", "an inherited disease", "", "m"),
            e("Cystic Fibrosis", "found in", "children", "", "m"),
            e("Asthma", "other names", "Lung Trouble", "", "m"),
            e("Asthma", "definition", "narrow airways", "", "m"),
            e("Osk", "other names", "Asthma", "", "m"),
        ];
        let lib = dir();
        let c = db_in(&lib, &[("m-facts", v)]);
        let ask = |c: &Connection, q: &str| lines(&lookup(c, &all, q, 0, MAX_FACTS).unwrap());
        let got = ask(&c, "what is mucoviscidosis");
        assert_eq!(got[0], "Cystic Fibrosis: definition = an inherited disease");
        assert!(got[1].contains("other names = Mucoviscidosis"), "the line that says why comes with it: {got:?}");
        assert_eq!(ask(&c, "who is mucoviscidosis found in")[0], "Cystic Fibrosis: found in = children");
        assert_eq!(ask(&c, "asthma"), ["Asthma: definition = narrow airways", "Asthma: other names = Lung Trouble"], "not Osk");
        assert!(ask(&c, "what is lung trouble").is_empty(), "it could be either");
        assert!(ask(&c, "what is cf").is_empty() && !ask(&c, "what is CF").is_empty(), "short capitals only as written");
        assert!(lookup(&c, &|_| false, "mucoviscidosis", 0, MAX_FACTS).unwrap().is_empty(), "the pack is off");
    }

    #[test]
    fn a_database_from_before_other_names_gets_them_without_holding_up_a_lookup() {
        let lib = dir();
        let pack = lib.join("p");
        std::fs::create_dir_all(&pack).unwrap();
        std::fs::write(pack.join("pack.json"), r#"{"id":"p","name":"P","kind":"reference","built":"2026-12-28"}"#).unwrap();
        let facts = [e("Cystic Fibrosis", "other names", "Mucoviscidosis; CF", "", "s"), e("Cystic Fibrosis", "definition", "an inherited disease", "", "s")];
        std::fs::write(pack.join("facts.jsonl"), facts.iter().map(|f| f.to_json().to_string() + "\n").collect::<String>()).unwrap();
        let first = |c: &Connection, q: &str| lines(&lookup(c, &all, q, 0, MAX_FACTS).unwrap()).first().cloned();
        let opened = Some("Cystic Fibrosis: definition = an inherited disease".to_string());
        let c = sync(&lib).unwrap();
        assert!(crate::lightwell_names::made(&c), "a new library's are there at once");
        assert_eq!(first(&c, "mucoviscidosis"), opened);
        // As an earlier version left it, while another writer has the database.
        c.execute_batch("DROP TABLE names; DROP TABLE numbers; DELETE FROM meta WHERE k = 'names'").unwrap();
        crate::lightwell_names::tables(&c).unwrap();
        c.execute_batch("BEGIN IMMEDIATE").unwrap();
        let now = sync(&lib).unwrap();
        assert_ne!(first(&now, "mucoviscidosis"), opened);
        assert_eq!(first(&now, "cystic fibrosis"), opened, "its own name goes on working");
        assert!(!crate::lightwell_names::made(&now));
        c.execute_batch("COMMIT").unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !crate::lightwell_names::made(&c) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
            sync(&lib).unwrap();
        }
        assert_eq!(first(&c, "mucoviscidosis"), opened);
        drop((c, now));
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_sources_number_opens_all_it_is_the_source_of_in_the_packs_order() {
        let v = vec![e("Osk subunit", "length", "529", "aa", "UniProt P06865"), e("A very long illness name", "gene", "OSK", "", "UniProt P06865, OMIM 272800"), e("Tervane", "formula", "C9", "", "CHEBI:59560")];
        let c = db(&[("m-facts", v)]);
        let ask = |q: &str| lookup(&c, &all, q, 0, MAX_FACTS).unwrap().iter().map(|(r, _)| r.thing.clone()).collect::<Vec<_>>();
        assert_eq!(ask("P06865"), ["Osk subunit", "A very long illness name"]);
        assert_eq!(ask("which gene is P06865 for")[0], "A very long illness name");
        assert_eq!((ask("CHEBI:59560"), ask("59560")), (vec!["Tervane".to_string()], vec![]));
    }

    #[test]
    fn a_fact_near_by_meaning_comes_after_the_named_thing_and_before_shared_words() {
        let v = vec![e("Turbocharger", "working", "exhaust drives a second impeller", "", "s"), e("Air pump", "note", "an engine can push more air", "", "s"), e("Osk engine", "power", "9", "kW", "s")];
        let c = db(&[("m-facts", v.clone())]);
        let of = |x: &Entry| hit("m-facts", &x.thing, &x.line());
        let r = facts_that_fit(&c, &all, "how does an engine push more air", &[of(&v[1])], &[of(&v[0])], 0, MAX_FACTS, None).unwrap();
        assert_eq!(r.iter().map(|(r, _)| r.thing.as_str()).collect::<Vec<_>>(), ["Turbocharger", "Air pump"]);
        let r = facts_that_fit(&c, &all, "power of the Osk engine", &[], &[of(&v[0])], 0, MAX_FACTS, None).unwrap();
        assert_eq!(r[0].0.thing, "Osk engine");
        assert!(facts_that_fit(&c, &|_| false, "engine", &[], &[of(&v[0])], 0, MAX_FACTS, None).unwrap().is_empty());
    }

    #[test]
    fn a_passage_near_by_meaning_comes_with_the_facts_that_share_words() {
        let lib = dir();
        let build = |id: &str, lines: Vec<Value>| {
            let meta = crate::library::Pack::from_json(&serde_json::json!({ "id": id, "name": id, "kind": "yours" })).unwrap();
            crate::library::build(&lib, &meta, lines.iter().map(Value::to_string), "2026-12-27").unwrap();
        };
        std::fs::create_dir_all(&lib).unwrap();
        let facts: Vec<Entry> = ["length", "crew", "mass", "maker"].iter().map(|p| e("Osk barge", p, "9 of them", "", "s")).collect();
        build("ship-facts", facts.iter().enumerate().map(|(i, f)| serde_json::json!({ "id": format!("f{i}"), "title": f.thing, "text": f.line() })).collect());
        std::fs::write(lib.join("ship-facts").join("facts.jsonl"), facts.iter().map(|f| serde_json::json!({ "thing": f.thing, "property": f.property, "value": f.value, "source": "s" }).to_string() + "\n").collect::<String>()).unwrap();
        build("pages", vec![serde_json::json!({ "id": "p", "title": "River freight", "text": "Goods went by water." })]);
        let page = crate::library::search(&lib, &serde_json::json!({}), "river freight goods water", 1);
        assert_eq!(page.len(), 1);
        struct Given(Vec<Hit>, bool);
        impl crate::library_embed::Near for Given {
            fn meant(&self, _: &str) -> Vec<Hit> {
                self.0.clone()
            }
            fn likely(&self, _: &str, _: &[Hit]) -> bool {
                self.1
            }
        }
        let about = |q: &str, near: &[Hit], likely| about_message_with(&lib, &serde_json::json!({}), q, &Given(near.to_vec(), likely)).into_iter().map(|h| h.fact.title).collect::<Vec<_>>();
        let ask = |near: &[Hit]| about("What did the Osk barge carry?", near, true);
        assert!(about("What did the Osk barge carry?", &[], false).is_empty(), "the words are there and the meaning isn't");
        assert!(!about("What did the Osk barge carry in 2026?", &[], false).is_empty(), "a number goes by its words");
        assert!(!ask(&[]).is_empty() && !ask(&[]).contains(&"River freight".to_string()));
        assert_eq!(ask(&page).last().map(String::as_str), Some("River freight"));
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_thing_named_in_full_in_another_order_comes_before_a_shorter_name() {
        let mut v = vec![e("Zinc finger protein WIP4 (Arabidopsis)", "gene", "WIP4", "", "s"), e("Zinc finger protein WIP4 (Arabidopsis)", "length", "412 amino acids", "", "s")];
        v.extend((0..9).map(|i| e("Amino Acids", &format!("note {i}"), "found in protein", "", "s")));
        let found: Vec<Hit> = v.iter().map(|x| hit("p-facts", &x.thing, &x.line())).collect();
        let c = db(&[("p-facts", v)]);
        let r = facts_for(&c, &all, "Arabidopsis zinc finger protein WIP4 length amino acids", &found, HOPS, MAX_FACTS).unwrap();
        assert_eq!((r[0].0.property.as_str(), r[1].0.property.as_str()), ("length", "gene"), "{:?}", lines(&r));
        // Another protein's name isn't all in the question, so it gains nothing.
        let r = facts_for(&c, &all, "Arabidopsis zinc finger protein WIP5 length amino acids", &found, HOPS, MAX_FACTS).unwrap();
        assert_eq!(r[0].0.thing, "Amino Acids", "{:?}", lines(&r));
    }

    #[test]
    fn a_pack_of_passages_named_facts_is_searched() {
        let lib = std::env::temp_dir().join(format!("ls-named-facts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        std::fs::create_dir_all(&lib).unwrap();
        let meta = crate::library::Pack::from_json(&serde_json::json!({ "id": "dog-facts", "name": "Dog facts", "kind": "yours" })).unwrap();
        let line = serde_json::json!({ "id": "a", "title": "Osk hound", "text": "The Osk hound weighs 31 kg.", "source": "notes" }).to_string();
        crate::library::build(&lib, &meta, [line].into_iter(), "2026-12-23").unwrap();
        let found = search(&lib, &serde_json::json!({}), "Osk hound weighs", 5);
        assert_eq!(found.iter().map(|h| h.fact.title.as_str()).collect::<Vec<_>>(), ["Osk hound"]);
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn the_thing_asked_about_comes_first_and_other_kinds_last() {
        let v = vec![
            e("Tp53 gene (mouse)", "protein it makes", "p53", "", "m"),
            e("TP53-target gene 5", "other names", "TP53 gene 5", "", "t"),
            e("Tp53 gene (rat)", "protein it makes", "p53", "", "r"),
            e("TP53 gene", "protein it makes", "p53", "", "h"),
            e("Injections", "definition", "putting substances into the body with a needle", "", "x"),
            e("prompt injection", "main defence", "treat fetched text as data", "", "x"),
        ];
        let found: Vec<Hit> = v[..3].iter().map(|x| hit("a-facts", &x.thing, &x.line())).collect();
        let c = db(&[("a-facts", v)]);
        let things = |q: &str, found: &[Hit]| facts_for(&c, &all, q, found, 0, MAX_FACTS).unwrap().iter().map(|(r, _)| r.thing.clone()).collect::<Vec<_>>();
        assert_eq!(things("TP53 gene", &found), ["TP53 gene", "TP53-target gene 5", "Tp53 gene (mouse)", "Tp53 gene (rat)"]);
        assert_eq!(things("what does the TP53 gene do in the rat", &found)[0], "Tp53 gene (rat)");
        assert_eq!(things("prompt injection", &[]), ["prompt injection"], "not Injections");
        let needles = [hit("a-facts", "Injections", "Injections: definition = putting substances into the body with a needle")];
        assert_eq!(things("prompt injection", &needles), ["prompt injection"], "not when the search finds it either");
        assert_eq!(things("what are injections", &[]), ["Injections"]);
    }

    #[test]
    fn a_message_gets_every_thing_it_compares_the_next_page_and_the_part_with_the_name() {
        let lib = std::env::temp_dir().join(format!("lw-given-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        let line = |id: &str, title: &str, text: &str| serde_json::json!({"id": id, "title": title, "text": text}).to_string();
        let mut lines: Vec<String> = Vec::new();
        for (i, (m, t)) in [("Thodaen", "Ostmor"), ("Varsil", "Fenlor"), ("Kelgul", "Brimor"), ("Rendae", "Thosil")].into_iter().enumerate() {
            lines.push(line(&format!("m{i}"), &format!("{m} Museum"), &format!("The {m} Museum opened in 19{i}1. It is run by the town of {t}.")));
            lines.push(line(&format!("t{i}"), t, &format!("A town in the county of Lorgul{i} with {i}200 people.")));
        }
        let flags: String = (0..60).map(|i| format!("#define TERVANE_FLAG_{i} {i} /* one of the flags */\n")).collect();
        lines.push(line("book", "What We Do in the Time We Have", "A novel by Fen Lorgul."));
        lines.push(line("r", "Selvar reserve", "The Selvar reserve is known for Stizinda cureskii."));
        lines.push(line("s", "Stizinda cureskii", "Stizinda cureskii stands with a height of 340 metres."));
        lines.push(line("db", "stechordb", "stechordb is built on LagrothStore."));
        lines.push(line("store", "LagrothStore", "The default cache of LagrothStore is 3,170 MB."));
        lines.push(line("flags", "Tervane: Constants", &flags));
        lines.push(line("prose", "Tervane: flag 55", "A Tervane flag 55 is spoken of here, and Tervane flag 55 again. TERVANE_FLAG_55 is one."));
        let meta = crate::library::Pack::from_json(&serde_json::json!({"id": "pack", "name": "Pack", "kind": "reference", "built": "2026-12-24"})).unwrap();
        crate::library::build(&lib, &meta, lines.into_iter(), "2026-12-24").unwrap();
        let given = |q: &str| about_message(&lib, &serde_json::json!({}), q);
        let ids = |q: &str| {
            let mut v: Vec<String> = given(q).into_iter().map(|h| h.fact.id).collect();
            v.sort();
            v
        };
        assert_eq!(ids("Which opened first, the Thodaen Museum, the Varsil Museum or the Kelgul Museum?"), ["m0", "m1", "m2"]);
        assert_eq!(ids("In which county is the town that runs the Thodaen Museum?")[..2], ["m0", "t0"]);
        assert!(!ids("When did the Thodaen Museum open?").contains(&"t0".to_string()), "the town has nothing to add");
        assert_eq!(ids("What is the default cache size of the storage engine that the software library stechordb is built on?"), ["db", "store"]);
        assert_eq!(ids("How high is what the Selvar reserve is known for?"), ["r", "s"], "a name goes on past its capital");
        assert_eq!(ids("Who wrote What We Do in the Time We Have?"), ["book"]);
        let list = given("What is the value of TERVANE_FLAG_55?").into_iter().find(|h| h.fact.id == "flags").unwrap().fact.text;
        assert!(list.contains("TERVANE_FLAG_55 55") && list.starts_with("... ") && list.len() < GIVEN_CHARS + 60, "{list}");
        // The note itself has both pages. Another test's lookup may
        // hold the packs for a moment.
        let note = |q: &str| (0..200).find_map(|_| {
            let n = crate::knowledge::given(&lib, &serde_json::json!({}), q, "2026-12-24", std::time::Duration::from_secs(30));
            if n.is_none() {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            n
        });
        let got = note("In which county is the town that runs the Thodaen Museum?").unwrap();
        let (both, n) = (got.full(), got.count());
        // On the next question what an earlier note still shows is named and not repeated; a part that isn't there is.
        let (_, shows) = got.note(&Default::default());
        let keys: std::collections::HashSet<String> = shows.iter().map(|s| s[0].as_str().unwrap().to_string()).collect();
        assert_eq!(keys.len(), n);
        let (again, none) = got.note(&keys);
        assert!(none.is_empty() && again.contains("\nAlready shown above: ") && !again.contains("run by the town of Ostmor"), "{again}");
        let one = std::collections::HashSet::from([shows[0][0].as_str().unwrap().to_string()]);
        let (part, rest) = got.note(&one);
        assert!(rest.len() == n - 1 && part.contains("Already shown above: ") && part.contains("From "), "{part}");
        assert!(n >= 2 && both.contains("run by the town of Ostmor") && both.contains("county of Lorgul0"), "{both}");
        assert_eq!(capitalised("The town of Ostmor Vale, near Fenlor. Trade is good."), ["Ostmor Vale", "Fenlor"]);
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_messages_questions_are_looked_up_and_small_talk_is_not() {
        assert_eq!(questions_in("Hi there. What is a pulsar? I read about it.\nHow fast does it spin?"), ["What is a pulsar?", "How fast does it spin? I read about it. What is a pulsar?"]);
        assert_eq!(questions_in("I like tea. SQLITE_BUSY is a code. What does it mean?"), ["What does it mean? SQLITE_BUSY is a code."]);
        assert_eq!(questions_in("I got error 517 from it. What is that code called?"), ["What is that code called? I got error 517 from it."]);
        for q in ["When did Eduard A. Kuraev die?", "When was Drewry Car Co. founded?", "Where did Dr. Woolley work?"] {
            assert_eq!(questions_in(q), [q]);
        }
        assert_eq!(questions_in("I take vitamin A. What does zinc do?"), ["What does zinc do?"]);
        assert_eq!(questions_in("I like tea. Is there a function that sorts?"), ["Is there a function that sorts?"]);
        assert_eq!(questions_in("Convert 3.5 miles to km"), ["Convert 3.5 miles to km"]);
        assert_eq!(questions_in("Fix this:\n```\nlet pulsar = 1;\n```\nIt fails to build."), ["Fix this:", "It fails to build."]);
        assert_eq!(questions_in("Thanks, that worked! What time is it?"), Vec::<String>::new());
        assert_eq!(questions_in(""), Vec::<String>::new());
    }

    #[test]
    fn the_overview_counts_only_packs_that_are_on() {
        let lib = dir();
        for (id, thing, value) in [("ships-facts", "Gladius", "Aegis Dynamics"), ("firms", "Aegis Dynamics", "Terra")] {
            std::fs::create_dir_all(lib.join(id)).unwrap();
            std::fs::write(lib.join(id).join("pack.json"), serde_json::json!({ "id": id, "name": id, "licence": "x", "source": "x" }).to_string()).unwrap();
            std::fs::write(lib.join(id).join("facts.jsonl"), serde_json::json!({ "thing": thing, "property": "of", "value": value, "path": format!("Space > {id} > More"), "source": "s" }).to_string()).unwrap();
        }
        let c = sync(&lib).unwrap();
        let v = overview(&lib, &serde_json::json!({}), &c);
        assert_eq!((v["links"].as_i64(), v["crossPack"].as_i64(), v["packs"].as_array().unwrap().len()), (Some(1), Some(1), 2), "{v}");
        assert_eq!(v["nodeLinks"], serde_json::json!([{ "from": "Space > ships-facts", "to": "Space > firms", "links": 1 }]));
        assert_eq!(v["tree"][0], serde_json::json!({ "path": "Space > firms", "facts": 1 }));
        // Another setting is not answered from what was kept.
        assert_eq!(overview(&lib, &serde_json::json!({ "knowledgePacks": { "firms": false } }), &c)["links"], 0);
        assert_eq!(overview(&lib, &serde_json::json!({}), &c), v);
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn small_numbers_in_a_question_do_not_choose_its_facts() {
        let v = vec![
            e("Factors of 24", "list", "1, 2, 3, 4, 6, 8, 12, 24", "", "s"),
            e("Divisible by 6", "test", "divisible by both 2 and 3, as 7 is not", "", "s"),
            e("Slope between two points", "formula", "rise over run of the line", "", "s"),
            e("HTTP 404", "meaning", "the page is not found", "", "s"),
        ];
        let found: Vec<Hit> = v.iter().map(|x| hit("m-facts", &x.thing, &x.line())).collect();
        let c = db(&[("m-facts", v)]);
        let things = |q: &str| facts_for(&c, &all, q, &found, 0, MAX_FACTS).unwrap().into_iter().map(|(r, _)| r.thing).collect::<Vec<_>>();
        assert_eq!(things("slope of the line through (2,3) and (7,6)"), ["Slope between two points"]);
        // A short question keeps what search found by meaning, behind the fact that shares its word; the list of factors,
        // which shares only the numbers, goes.
        let got = things("is 24 divisible by 3");
        assert_eq!(got[0], "Divisible by 6");
        assert!(!got.contains(&"Factors of 24".to_string()), "{got:?}");
        assert_eq!(things("why does my server page say 404"), ["HTTP 404"]);
    }

    #[test]
    fn a_question_in_symbols_is_looked_up_in_words() {
        assert_eq!(symbol_words("How do you add 2/3 and 1/4?"), "fraction");
        assert_eq!(symbol_words("divide (3 + 2i) by (4 - 5i)"), "complex number");
        assert_eq!(symbol_words("simplify x^5 times x^3, then 20% of \u{221a}9"), "percent power exponent square root");
        assert_eq!(symbol_words("the vertex of y = 3x^2 - 6x + 1"), "square");
        assert_eq!(symbol_words("2^{20} or 2^20"), "power exponent");
        assert_eq!(symbol_words("solve y'' - 4y' = 0"), "differential equation");
        assert_eq!(symbol_words("solve dy/dx = y"), "differential equation");
        assert_eq!(symbol_words("where is f'(x) = 0"), "derivative");
        assert_eq!(symbol_words("it's in the students' book, letter 'a' = first"), "");
        assert_eq!(symbol_words("is f(A \u{2229} B) equal to (g\u{2218}f)(A \u{222a} B)?"), "composition intersection product union");
        assert_eq!(symbol_words("det(AB) and (AB)^T"), "determinant transpose");
        assert_eq!(symbol_words("1^3 + 2^3 + ... + 9^3"), "sum cubes");
        assert_eq!(symbol_words("1^2 + 2^2 + ... + 9^2"), "sum squares");
        assert_eq!(symbol_words("2^Table"), "power exponent");
        assert_eq!(symbol_words("10^{-4}"), "negative power exponent");
        assert_eq!(symbol_words("solve |x + 4| = 9"), "absolute value adding");
        assert_eq!(symbol_words("where is |x| > 6"), "absolute value inequality");
        assert_eq!(symbol_words("(3a)(4b)"), "product");
        assert_eq!(symbol_words("negate: if it is a cat then it purrs"), "implication");
        let doing: Vec<String> = doing_words("Divide 8 by 2, then add and simplify the roots").into_iter().map(|(_, d)| d).collect();
        assert!(["dividing", "adding", "simplifying"].iter().all(|w| doing.iter().any(|d| d == w)), "{doing:?}");
        assert_eq!(symbol_words("a || b, or a | b"), "");
        assert_eq!(symbol_words("What is 3/4 minus 1/3?"), "fraction subtracting");
        assert_eq!(symbol_words("split ln(ab)"), "logarithm");
        assert_eq!(symbol_words("minus the noise, how many times did it rain?"), "");
        assert_eq!(symbol_words("what happened on 12/23/2026 in src/main.rs with wifi and/or i?"), "");
        let v = vec![e("Different denominators", "method for adding fractions", "use the common denominator", "", "s"), e("Adding a pack", "how", "add the folder", "", "s")];
        let found: Vec<Hit> = v.iter().map(|x| hit("m-facts", &x.thing, &x.line())).collect();
        let c = db(&[("m-facts", v)]);
        assert_eq!(facts_for(&c, &all, "5/8 + 1/6", &found, 0, MAX_FACTS).unwrap()[0].0.thing, "Different denominators");
    }

    #[test]
    fn a_name_hundreds_of_facts_use_is_linked_only_where_it_is_meant() {
        let mut v: Vec<Entry> = (0..=HUB).map(|i| e(&format!("Enzyme {i}"), "kind of", "protein", "", "s")).collect();
        v.extend((0..=HUB).map(|i| e(&format!("Cheese {i}"), "nutrition", &format!("fat {i} g, cholesterol {i} mg"), "", "s")));
        v.push(e("protein", "definition", "a chain of amino acids", "", "s"));
        v.push(e("cholesterol", "definition", "a sterol", "", "s"));
        v.push(e("Ergane", "derived from", "cholesterol", "", "s"));
        v.push(e("Enzyme 1", "found in", "liver", "", "s"));
        v.push(e("liver", "definition", "an organ", "", "s"));
        let c = db(&[("x-facts", v)]);
        let to = |kind: &str| c.query_row("SELECT group_concat(DISTINCT to_key) FROM links WHERE kind = ?1", [kind], |r| r.get::<_, Option<String>>(0)).unwrap().unwrap_or_default();
        assert_eq!((to("names").as_str(), to("mentions").as_str(), to(BUSY).as_str()), ("cholesterol,liver", "", "protein"));
        // The app's own lookup never goes along the busy ones.
        assert!(links_of(&c, &all, "protein").is_empty());
        let got = facts_for(&c, &all, "What is protein, a chain of what?", &[], 1, 50).unwrap();
        assert!(!got.iter().any(|(r, _)| r.thing.starts_with("Enzyme")), "{:?}", got.iter().map(|r| r.0.line()).collect::<Vec<_>>());
    }

    #[test]
    fn plugin_facts_become_rows_with_the_crew_rule_kept_whole() {
        let f = crate::knowledge::Fact { plugin: "star-citizen".into(), id: "ship-aegs-avenger-titan".into(), topic: "ships".into(), title: "Avenger Titan (Aegis Dynamics)".into(), text: "The Avenger Titan is a small light freight ship made by Aegis Dynamics. Career: Transporter. Full crew: 1. A single pilot can fly it. Cargo: 8 SCU. Quantum fuel: 0.6 SCU. Speed: 262 m/s in SCM, 1,425 m/s at most.".into(), patch: "4.10.3".into(), source: "https://api.star-citizen.wiki".into(), date: String::new(), licence: String::new(), ..Fact::default() };
        let rows = plugin_entries(&f, "plugin-star-citizen");
        let line = |p: &str| rows.iter().find(|e| e.property == p).map(|e| e.value.clone()).unwrap_or_default();
        assert!(rows.iter().all(|e| e.thing == "Avenger Titan" && e.scope == "patch 4.10.3"));
        assert_eq!(line("made by"), "Aegis Dynamics");
        assert_eq!(line("Full crew"), "1. A single pilot can fly it");
        assert_eq!(line("Cargo"), "8 SCU");
        assert_eq!(line("Quantum fuel"), "0.6 SCU");
        assert_eq!(line("Speed"), "262 m/s in SCM, 1,425 m/s at most");
        assert!(line("description").starts_with("The Avenger Titan is"));
    }

    #[test]
    fn installed_plugin_facts_land_in_the_table() {
        let home = std::env::temp_dir().join(format!("lw-plugin-{}-{}", std::process::id(), line!()));
        let _ = std::fs::remove_dir_all(&home);
        let sc = home.join("plugins").join("star-citizen");
        std::fs::create_dir_all(sc.join("knowledge")).unwrap();
        std::fs::write(sc.join("plugin.json"), serde_json::json!({ "id": "star-citizen", "name": "TACCO for Star Citizen", "version": "1.0.0", "permissions": [], "pages": [], "knowledge": ["knowledge/ships.jsonl"] }).to_string()).unwrap();
        std::fs::write(sc.join("knowledge/ships.jsonl"), r#"{"id":"c2","topic":"ships","title":"C2 Hercules (Crusader Industries)","text":"The C2 Hercules is a large freight ship. Cargo: 696 SCU.","patch":"4.10.3","source":"wiki"}"#).unwrap();
        let lib = home.join("knowledge");
        std::fs::create_dir_all(&lib).unwrap();
        let c = sync(&lib).unwrap();
        let hits = lookup(&c, &|_| true, "C2 Hercules cargo", 1, 8).unwrap();
        assert_eq!(hits.first().map(|h| h.0.line()), Some("C2 Hercules: Cargo (patch 4.10.3) = 696 SCU".to_string()));
        assert_eq!(hits[0].0.path, "TACCO for Star Citizen > Ships");
        drop(c);
        // The lookup tool gives the ship once: as Lightwell's lines, not again from the plugin shelf.
        let shelf = crate::knowledge::shelf(&home.join("plugins"));
        let found = search(&lib, &serde_json::json!({}), "C2 Hercules cargo", 5);
        let a = crate::knowledge::tool_answer(&shelf, &crate::knowledge::Shelf::default(), &found, "C2 Hercules cargo");
        assert!(a.starts_with("From Lightwell (facts, best first):\n1. C2 Hercules: Cargo (patch 4.10.3) = 696 SCU."), "{a}");
        assert!(!a.contains("From installed knowledge"), "{a}");
        let _ = std::fs::remove_dir_all(&home);
    }

    fn e(thing: &str, property: &str, value: &str, unit: &str, source: &str) -> Entry {
        Entry { thing: thing.into(), property: property.into(), value: value.into(), unit: unit.into(), pack: "p".into(), piece: "p-1".into(), source: source.into(), ..Entry::default() }
    }

    fn dir() -> std::path::PathBuf {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("lightwell-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// A database holding these packs (each under topic = its id), with links built, and its folder.
    fn db_in(dir: &Path, packs: &[(&str, Vec<Entry>)]) -> Connection {
        let mut c = open(dir).unwrap();
        for (id, entries) in packs {
            put(&mut c, id, id, "1", entries, &[]).unwrap();
        }
        relink(&mut c, dir).unwrap();
        c
    }

    fn db(packs: &[(&str, Vec<Entry>)]) -> Connection {
        db_in(&dir(), packs)
    }

    fn hit(pack: &str, thing: &str, text: &str) -> Hit {
        Hit { fact: Fact { plugin: pack.into(), id: "f1".into(), topic: thing.into(), title: thing.into(), text: text.into(), patch: String::new(), source: String::new(), date: String::new(), licence: String::new(), ..Fact::default() }, pack: pack.into(), pack_name: pack.into(), kind: "reference".into(), score: 1.0 }
    }

    fn lines(r: &[(Row, f32)]) -> Vec<String> {
        r.iter().map(|(x, _)| x.line()).collect()
    }

    #[test]
    fn new_rules_for_links_dont_hold_up_a_lookup() {
        let lib = dir();
        let pack = lib.join("p");
        std::fs::create_dir_all(&pack).unwrap();
        std::fs::write(pack.join("pack.json"), r#"{"id":"p","name":"P","kind":"reference","built":"2026-12-28"}"#).unwrap();
        let facts = [e("Ostmor Museum", "run by", "Kelgul Town", "", "s"), e("Kelgul Town", "county", "Lorgul", "", "s")];
        std::fs::write(pack.join("facts.jsonl"), facts.iter().map(|f| f.to_json().to_string() + "\n").collect::<String>()).unwrap();
        let c = sync(&lib).unwrap();
        let now = link_stamp(&c, &lib);
        assert_eq!(links_built(&c), now, "a new pack's links are there at once");
        let packs = now.split_once(';').unwrap().1;
        for old in [packs.to_string(), format!("1;{packs}")] {
            // As an earlier version left it, with a link this one wouldn't make.
            c.execute("UPDATE meta SET v = ?1 WHERE k = 'links'", params![old]).unwrap();
            c.execute("UPDATE links SET kind = 'old'", []).unwrap();
            let kind = || c.query_row("SELECT kind FROM links", [], |r| r.get::<_, String>(0)).unwrap();
            // Another writer has the database, so the links can't be made yet.
            c.execute_batch("BEGIN IMMEDIATE").unwrap();
            assert!(sync(&lib).is_ok() && sync(&lib).is_ok(), "answers while the links wait to be made");
            assert_eq!((links_built(&c), kind()), (old, "old".to_string()));
            c.execute_batch("COMMIT").unwrap();
            let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while links_built(&c) != now && std::time::Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(5));
                sync(&lib).unwrap();
            }
            assert_eq!((links_built(&c), kind()), (now.clone(), "names".to_string()));
        }
        assert!(!same_packs("", &now) && !same_packs("1;q=1:1+", &now) && !same_packs("", "2;"));
        drop(c);
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn a_value_that_mentions_a_thing_links_to_it_and_numbers_or_stop_words_never_link() {
        let c = db(&[("ships-facts", vec![e("Gladius", "history", "built by Aegis Dynamics in 2945", "", "s"), e("Aegis Dynamics", "headquarters", "Terra", "", "m"), e("2945", "headquarters", "nowhere", "", "x"), e("the", "headquarters", "nowhere", "", "x")])]);
        let kinds: Vec<(String, String, String)> = c.prepare("SELECT from_key, to_key, kind FROM links").unwrap().query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().flatten().collect();
        assert_eq!(kinds, vec![("gladius".to_string(), "aegis dynamics".to_string(), "mentions".to_string())]);
        let r = lookup(&c, &all, "Gladius history: where is its maker's headquarters?", HOPS, MAX_FACTS).unwrap();
        let l = lines(&r);
        assert!(l.contains(&"Aegis Dynamics: headquarters = Terra".to_string()), "{l:?}");
        assert_eq!(r.iter().find(|(x, _)| x.thing == "Aegis Dynamics").unwrap().0.via, "linked from Gladius");
    }

    #[test]
    fn a_packs_own_links_wake_only_when_the_other_pack_is_installed_and_on() {
        let d = dir();
        std::fs::create_dir_all(d.join("ships-facts")).unwrap();
        std::fs::write(d.join("ships-facts").join(LINKS_FILE), "{\"from\":\"Gladius\",\"to\":\"Squadron 42\",\"why\":\"flown in\"}\r\nnot json\n{\"from\":\"\",\"to\":\"x\"}\n").unwrap();
        let ships = vec![e("Gladius", "role", "light fighter", "", "s")];
        let story = vec![e("Squadron 42", "release year", "2026", "", "st"), e("Squadron 42", "genre", "space shooter", "", "st")];
        let q = "Gladius: which story game and release year?";
        // Only the ships pack: the link is kept but sleeps.
        let c = db_in(&d, &[("ships-facts", ships.clone())]);
        assert_eq!(c.query_row("SELECT COUNT(*) FROM links WHERE kind = 'given'", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
        assert!(lookup(&c, &all, q, HOPS, MAX_FACTS).unwrap().iter().all(|(x, _)| x.pack == "ships-facts"));
        assert!(links_of(&c, &all, "Gladius").is_empty());
        drop(c);
        // Both packs: it wakes, and a hop's fact must still match the question (genre doesn't).
        let c = db_in(&d, &[("ships-facts", ships), ("story-facts", story)]);
        let l = lines(&lookup(&c, &all, q, HOPS, MAX_FACTS).unwrap());
        assert!(l.contains(&"Squadron 42: release year = 2026".to_string()), "{l:?}");
        assert!(!l.iter().any(|x| x.contains("genre")), "{l:?}");
        let links = links_of(&c, &all, "gladius");
        assert_eq!(links.len(), 1);
        assert_eq!((links[0].kind.as_str(), links[0].why.as_str(), links[0].to_packs.clone()), ("given", "flown in", vec!["story-facts".to_string()]));
        // Either end's pack switched off: asleep again.
        assert!(lookup(&c, &|p| p != "story-facts", q, HOPS, MAX_FACTS).unwrap().iter().all(|(x, _)| x.pack == "ships-facts"));
        assert!(lookup(&c, &|p| p != "ships-facts", q, HOPS, MAX_FACTS).unwrap().iter().all(|(x, _)| x.via == "exact"), "no seed, no hop");
        assert!(links_of(&c, &|p| p != "story-facts", "Gladius").is_empty());
        let (all_links, across, nodes) = link_counts(&c, &all);
        assert_eq!((all_links, across), (1, 1));
        assert_eq!(nodes, vec![(("ships-facts > s".to_string(), "story-facts > st".to_string()), 1)]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn order_is_exact_then_found_then_linked_then_the_named_things_other_facts() {
        let mut gladius: Vec<Entry> = (0..20).map(|i| e("Gladius", &format!("paint {i}"), "grey", "", "s")).collect();
        gladius.push(e("Gladius", "top speed", "1240", "m/s", "s"));
        gladius.push(e("Gladius", "manufacturer", "Aegis Dynamics", "", "s"));
        let makers = vec![e("Aegis Dynamics", "top speed record", "1400", "m/s", "m"), e("Sabre", "top speed", "1300", "m/s", "m")];
        let c = db(&[("ships-facts", gladius), ("makers-facts", makers)]);
        let found = [hit("makers-facts", "Sabre", "Sabre: top speed = 1300 m/s"), hit("other", "Sabre", "Sabre: top speed = 1300 m/s")];
        let r = facts_for(&c, &all, "Gladius top speed compared", &found, HOPS, MAX_FACTS).unwrap();
        let via: Vec<&str> = r.iter().map(|(x, _)| x.via.as_str()).collect();
        assert_eq!(r[0].0.line(), "Gladius: top speed = 1240 m/s");
        assert_eq!(&via[..3], &["exact", "found", "linked from Gladius"], "{:?}", lines(&r));
        assert_eq!(r[2].0.line(), "Aegis Dynamics: top speed record = 1400 m/s");
        assert_eq!(r.len(), MAX_FACTS, "the 20 paint facts fill the rest, never more");
        assert!(r[3..].iter().all(|(x, _)| x.via == "exact" && x.property.starts_with("paint") || x.property == "manufacturer"));
    }

    #[test]
    fn the_tool_answer_lists_fact_lines_first_with_their_links() {
        let c = db(&[("ships-facts", vec![e("Gladius", "manufacturer", "Aegis Dynamics", "", "s")]), ("makers-facts", vec![e("Aegis Dynamics", "headquarters", "Terra", "", "m")])]);
        let hits: Vec<Hit> = lookup(&c, &all, "Gladius manufacturer headquarters", HOPS, MAX_FACTS).unwrap().iter().map(|(r, s)| hit_of(r, *s)).collect();
        assert!(hits.iter().all(is_fact));
        let none = crate::knowledge::Shelf::default();
        let mut all_hits = hits.clone();
        all_hits.push(hit("phys", "Speed", "Speed is distance over time."));
        let a = crate::knowledge::tool_answer(&none, &none, &all_hits, "Gladius manufacturer headquarters");
        assert!(a.starts_with("From Lightwell (facts, best first):\n1. Gladius: manufacturer = Aegis Dynamics. Source: s (ships-facts > s)\n2. Aegis Dynamics: headquarters = Terra (linked from Gladius). Source: m (makers-facts > m)\nFrom the knowledge library:\n1. Speed"), "{a}");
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
    fn plurals_repeats_and_packs_that_disagree() {
        let n = |v: &str, s: &str| e("neutron", "mass", v, "MeV", s);
        let c = db(&[("a-facts", vec![n("939.565", "a"), e("body", "force", "F = ma", "", "a")]), ("b-facts", vec![n("939.5650", "b"), e("Body", "force", "F = ma", "", "b")]), ("c-facts", vec![n("938.272", "c")])]);
        let r = lookup(&c, &|p| p != "c-facts", "masses of neutrons", HOPS, MAX_FACTS).unwrap();
        assert_eq!(lines(&r), ["neutron: mass = 939.565 MeV"], "one line for the two packs that agree");
        assert_eq!(r[0].0.source, "a; b");
        let r = lookup(&c, &all, "masses of neutrons", HOPS, MAX_FACTS).unwrap();
        assert_eq!(r.len(), 2);
        assert!(lines(&r).iter().all(|l| l.contains("sources disagree")), "{:?}", lines(&r));
        assert_eq!(lines(&lookup(&c, &all, "forces on bodies", HOPS, MAX_FACTS).unwrap()), ["body: force = F = ma"]);
    }

    #[test]
    fn what_a_thing_is_leads_with_its_definition() {
        let mut v: Vec<Entry> = (0..12).map(|i| e("Myocardial infarction", "broader term", &format!("Myocardial Ischemia {i}"), "", "m")).collect();
        v.push(e("Myocardial infarction", "definition", "Necrosis of heart muscle after its blood supply is cut off", "", "m"));
        v.push(e("Infarction", "narrower term", "Myocardial something", "", "m"));
        let c = db(&[("m-facts", v)]);
        let r = lookup(&c, &all, "what is myocardial infarction", HOPS, MAX_FACTS).unwrap();
        assert_eq!(r[0].0.property, "definition", "{:?}", lines(&r));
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
        // Two passages of one source are not two sources.
        let two = Entry { piece: "p-2".into(), ..e("RCC", "cure time", "25", "days", "a") };
        let c = db(&[("x-facts", vec![e("RCC", "cure time", "28", "days", "a"), two])]);
        let r = lookup(&c, &all, "RCC cure time", HOPS, MAX_FACTS).unwrap();
        assert!(r.len() == 2 && !r.iter().any(|(x, _)| x.line().contains("disagree")));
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
        // Word search finds it without its name, and it comes back once, as a fact line.
        let hits = search(&lib, &serde_json::json!({}), "How long is the cure time?", 5);
        assert_eq!(hits.len(), 1, "{hits:?}");
        assert!(is_fact(&hits[0]));
        assert_eq!((hits[0].fact.text.as_str(), hits[0].fact.topic.as_str()), ("RCC: cure time = 28 days", "found"));
        drop(c);
        std::fs::remove_dir_all(lib.join("civil-facts")).unwrap();
        let c = sync(&lib).unwrap();
        assert!(lookup(&c, &all, "RCC", HOPS, MAX_FACTS).unwrap().is_empty(), "a removed pack leaves the database");
        let hits = search(&lib, &serde_json::json!({}), "RCC cure time", 5);
        assert!(hits.is_empty());
        let _ = std::fs::remove_dir_all(&lib);
    }
}
