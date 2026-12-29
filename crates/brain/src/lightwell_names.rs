//! Lightwell's other names: "Mucoviscidosis" opens the entry Cystic Fibrosis.
//!
//! Packs list a thing's other names as a fact ("Cystic Fibrosis: other names = Mucoviscidosis"), and lookup by table
//! goes by a thing's own name, so a question that used another name got that one line and none of the answer. Each
//! other name is a row in `names` here, made from the facts whenever a pack changes. A thing's own name always wins:
//! an other name is only tried where nothing in the packs that are on is called that, and only where it says which
//! thing is meant (`things_called`).
//!
//! The numbers sources go by are kept the same way: a model that saw "UniProt P06865" asks for P06865, which only the
//! facts' sources hold (`things_numbered`).

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, Transaction};

use crate::lightwell::{key_of, texts};

/// The properties that list a thing's other names, as keys.
const LISTS: &[&str] = &["other names", "other name", "also called", "also known as", "common names", "common name", "synonyms", "alias", "aliases"];
/// Counts up when the rows would come out different from the same facts, so that they are made again.
const MADE_BY: &str = "2";
/// Most things one other name opens, one in each pack.
const MOST: usize = 3;
/// Most things one number opens: a protein, its gene and the illnesses it is behind.
const NUMBERED: usize = 6;
/// A name written this short all in capitals ("CAT", "REST") is only meant when written that way.
const SHORT: usize = 5;

/// Whether a property (as a key) lists a thing's other names.
pub(crate) fn lists(prop_key: &str) -> bool {
    LISTS.contains(&prop_key)
}

/// Makes the tables where they aren't there yet.
pub(crate) fn tables(c: &Connection) -> Result<(), String> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS names (key TEXT NOT NULL, name TEXT NOT NULL, thing_key TEXT NOT NULL, pack TEXT NOT NULL);
         CREATE INDEX IF NOT EXISTS names_key ON names(key);
         CREATE INDEX IF NOT EXISTS names_pack ON names(pack);
         CREATE TABLE IF NOT EXISTS numbers (key TEXT NOT NULL, thing_key TEXT NOT NULL, pack TEXT NOT NULL);
         CREATE INDEX IF NOT EXISTS numbers_key ON numbers(key);
         CREATE INDEX IF NOT EXISTS numbers_pack ON numbers(pack);",
    )
    .map_err(|e| e.to_string())
}

/// Whether every pack's names were made, by these rules. A database from before them has none until `fill`.
pub(crate) fn made(c: &Connection) -> bool {
    c.query_row("SELECT v FROM meta WHERE k = 'names'", [], |r| r.get::<_, String>(0)).is_ok_and(|v| v == MADE_BY)
}

/// Makes every pack's again. It takes seconds with a million facts, so not while a lookup waits.
pub(crate) fn fill(c: &mut Connection) -> Result<(), String> {
    let err = |e: rusqlite::Error| e.to_string();
    let packs: Vec<String> = c.prepare("SELECT id FROM packs").and_then(|mut q| q.query_map([], |r| r.get(0)).map(|r| r.flatten().collect())).map_err(err)?;
    let tx = c.transaction().map_err(err)?;
    for p in &packs {
        put(&tx, p)?;
    }
    mark(&tx)?;
    tx.commit().map_err(err)
}

/// Notes that every pack's are made.
pub(crate) fn mark(c: &Connection) -> Result<(), String> {
    c.execute("INSERT OR REPLACE INTO meta (k, v) VALUES ('names', ?1)", params![MADE_BY]).map(|_| ()).map_err(|e| e.to_string())
}

/// Forgets one pack's.
pub(crate) fn drop(c: &Connection, pack: &str) -> Result<(), String> {
    for table in ["names", "numbers"] {
        c.execute(&format!("DELETE FROM {table} WHERE pack = ?1"), params![pack]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Makes one pack's other names and numbers again from its facts as they stand in the database.
pub(crate) fn put(tx: &Transaction, pack: &str) -> Result<(), String> {
    let err = |e: rusqlite::Error| e.to_string();
    drop(tx, pack)?;
    let lists: Vec<(String, String)> = tx
        .prepare(&format!("SELECT thing_key, value FROM facts WHERE pack = ?1 AND prop_key IN ('{}')", LISTS.join("','")))
        .and_then(|mut q| q.query_map(params![pack], |r| Ok((r.get(0)?, r.get(1)?))).map(|r| r.flatten().collect()))
        .map_err(err)?;
    let commas = by_commas(lists.iter().map(|(_, v)| v.as_str()));
    let mut ins = tx.prepare("INSERT INTO names (key, name, thing_key, pack) VALUES (?1, ?2, ?3, ?4)").map_err(err)?;
    let mut had = HashSet::new();
    for (thing, list) in &lists {
        for name in split(list, commas) {
            let key = key_of(name);
            // One letter or a number alone names nothing.
            if key != *thing && key.chars().count() >= 2 && key.chars().any(char::is_alphabetic) && had.insert((key.clone(), thing)) {
                ins.execute(params![key, name, thing, pack]).map_err(err)?;
            }
        }
    }
    let mut ins = tx.prepare("INSERT INTO numbers (key, thing_key, pack) VALUES (?1, ?2, ?3)").map_err(err)?;
    let mut q = tx.prepare("SELECT source, thing_key FROM facts WHERE pack = ?1 ORDER BY rowid").map_err(err)?;
    let mut rows = q.query(params![pack]).map_err(err)?;
    // A thing's facts stand together, so only the last few pairs need remembering.
    let mut last: std::collections::VecDeque<(String, String)> = Default::default();
    while let Some(r) = rows.next().map_err(err)? {
        let (source, thing): (String, String) = (r.get(0).map_err(err)?, r.get(1).map_err(err)?);
        for n in numbers_in(&source) {
            let pair = (key_of(n), thing.clone());
            if !last.contains(&pair) {
                ins.execute(params![pair.0, pair.1, pack]).map_err(err)?;
                last.push_back(pair);
                while last.len() > 16 {
                    last.pop_front();
                }
            }
        }
    }
    Ok(())
}

/// The numbers in a source that name one entry of it: P06865, CHEBI:59560, D000596. They have a capital and at least
/// two digits, and are not part of a longer one with a dash or a dot in it ("PC-3" is a cell, "v2.10" a version).
fn numbers_in(source: &str) -> impl Iterator<Item = &str> {
    source.split(|c: char| c.is_whitespace() || ",;()".contains(c)).filter(|w| {
        let digits = w.chars().filter(char::is_ascii_digit).count();
        w.len() >= 6 && digits >= 2 && w.chars().any(|c| c.is_ascii_uppercase()) && w.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == ':')
    })
}

/// The things whose facts have one of `names` (keys) as their source's number, in the pack's order, each with the number.
pub(crate) fn things_numbered(c: &Connection, on: &dyn Fn(&str) -> bool, names: impl IntoIterator<Item = String>) -> Result<Vec<(String, String)>, String> {
    let mut out: Vec<(String, String)> = Vec::new();
    let names = names.into_iter().filter(|n| n.chars().filter(char::is_ascii_digit).count() >= 2);
    for part in texts(names).chunks(400) {
        let marks = vec!["?"; part.len()].join(",");
        let mut q = c.prepare(&format!("SELECT thing_key, key, pack FROM numbers WHERE key IN ({marks}) ORDER BY rowid LIMIT 200")).map_err(|e| e.to_string())?;
        let rows = q.query_map(rusqlite::params_from_iter(part.iter()), |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get::<_, String>(2)?))).map_err(|e| e.to_string())?;
        for (thing, key, _) in rows.flatten().filter(|(_, _, p)| on(p)) {
            if !out.iter().any(|(t, _)| *t == thing) {
                out.push((thing, key));
            }
        }
    }
    out.truncate(NUMBERED);
    Ok(out)
}

/// Whether a pack sets its lists of names apart with commas ("Ethine, Ethyne") and not semicolons. It is asked of the
/// whole pack, because one name can hold a comma too ("Dysentery, Amebic").
fn by_commas<'a>(lists: impl Iterator<Item = &'a str>) -> bool {
    let (mut commas, mut all) = (0, 0);
    for l in lists {
        all += 1;
        commas += usize::from(!l.contains(';') && l.contains(", "));
    }
    commas * 2 > all
}

/// The names in a list, without "(12 of 40 shown)" at its end, or a note on the form a name is for: "Glacial acetic
/// acid (pure compound)".
fn split(list: &str, commas: bool) -> Vec<&str> {
    let list = match list.rsplit_once(" (") {
        Some((l, end)) if end.ends_with(" shown)") => l,
        _ => list,
    };
    let parts: Vec<&str> = if list.contains(';') || !commas { list.split(';').collect() } else { list.split(", ").collect() };
    parts.into_iter().map(|p| p.trim()).map(|p| p.rsplit_once(" (").filter(|(n, e)| e.ends_with(')') && !n.is_empty()).map_or(p, |(n, _)| n)).filter(|p| !p.is_empty()).collect()
}

/// The things that `names` (keys, out of `question`) are other names of: each thing's key with the name it was called.
/// Left out are names a pack gives to two things of its own ("protease"), since they don't say which one is meant.
pub(crate) fn things_called(c: &Connection, on: &dyn Fn(&str) -> bool, question: &str, names: impl IntoIterator<Item = String>) -> Result<HashMap<String, String>, String> {
    let written: HashSet<&str> = question.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let mut by: HashMap<String, Vec<(String, String, String)>> = HashMap::new();
    for part in texts(names).chunks(400) {
        let marks = vec!["?"; part.len()].join(",");
        let mut q = c.prepare(&format!("SELECT key, name, thing_key, pack FROM names WHERE key IN ({marks}) ORDER BY rowid LIMIT 2000")).map_err(|e| e.to_string())?;
        let rows = q.query_map(rusqlite::params_from_iter(part.iter()), |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(|e| e.to_string())?;
        for (key, name, thing, pack) in rows.flatten() {
            by.entry(key).or_default().push((name, thing, pack));
        }
    }
    let mut out = HashMap::new();
    for (key, mut found) in by {
        found.retain(|(_, _, pack)| on(pack));
        let things: HashSet<&String> = found.iter().map(|f| &f.1).collect();
        let packs: HashSet<&String> = found.iter().map(|f| &f.2).collect();
        let unsure = things.len() > MOST || packs.iter().any(|p| found.iter().filter(|f| f.2 == **p).map(|f| &f.1).collect::<HashSet<_>>().len() > 1);
        let shouted = |n: &str| n.chars().count() <= SHORT && n.chars().any(char::is_alphabetic) && !n.chars().any(char::is_lowercase);
        if unsure || found.iter().all(|(n, _, _)| shouted(n) && !written.contains(n.as_str())) {
            continue;
        }
        for (_, thing, _) in found {
            // The longer name says more: "carbonic acid gas" over "gas".
            let said = out.entry(thing).or_insert_with(|| key.clone());
            if key.len() > said.len() {
                *said = key.clone();
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sources_number_is_told_from_its_other_words() {
        let of = |s| numbers_in(s).collect::<Vec<_>>();
        assert_eq!(of("UniProt P06865, OMIM 272800"), ["P06865"]);
        assert_eq!((of("CHEBI:59560"), of("MeSH 2026, D000596")), (vec!["CHEBI:59560"], vec!["D000596"]));
        assert!(of("Army TM 9-8000, PDF page p33; MIT 6.042J, SQLite 3.45.0").is_empty());
    }

    #[test]
    fn a_list_is_split_the_way_its_pack_writes_lists() {
        assert_eq!(split("Heart Attack; Cardiac Stroke (2 of 9 shown)", false), ["Heart Attack", "Cardiac Stroke"]);
        assert_eq!(split("Glacial acetic acid (pure compound), Ethanoic acid", true), ["Glacial acetic acid", "Ethanoic acid"]);
        assert_eq!(split("1,1-Dichloroethane, Ethylidene chloride", true), ["1,1-Dichloroethane", "Ethylidene chloride"]);
        // One name with a comma in it, in a pack that uses semicolons.
        assert!(!by_commas(["Dysentery, Amebic", "Adenine; Vitamin B 4", "Mucoviscidosis"].into_iter()));
        assert!(by_commas(["Ethine, Ethyne", "Ketone propane, 2-Propanone", "Guthion; Methyl azinphos"].into_iter()));
    }
}
