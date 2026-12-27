//! Lightwell's other names: "Mucoviscidosis" opens the entry Cystic Fibrosis.
//!
//! Packs list a thing's other names as a fact ("Cystic Fibrosis: other names = Mucoviscidosis"), and lookup by table
//! goes by a thing's own name, so a question that used another name got that one line and none of the answer. Each
//! other name is a row in `names` here, made from the facts whenever a pack changes. A thing's own name always wins:
//! an other name is only tried where nothing in the packs that are on is called that, and only where it says which
//! thing is meant (`things_called`).

use std::collections::{HashMap, HashSet};

use rusqlite::{params, Connection, Transaction};

use crate::lightwell::{key_of, texts};

/// The properties that list a thing's other names, as keys.
const LISTS: &[&str] = &["other names", "other name", "also called", "also known as", "common names", "common name", "synonyms", "alias", "aliases"];
/// Counts up when the rows would come out different from the same facts, so that they are made again.
const MADE_BY: &str = "1";
/// Most things one other name opens, one in each pack.
const MOST: usize = 3;
/// A name written this short all in capitals ("CAT", "REST") is only meant when written that way.
const SHORT: usize = 5;

/// Whether a property (as a key) lists a thing's other names.
pub(crate) fn lists(prop_key: &str) -> bool {
    LISTS.contains(&prop_key)
}

/// Makes the table, and fills it for a database made before it was there.
pub(crate) fn ready(c: &mut Connection) -> Result<(), String> {
    let err = |e: rusqlite::Error| e.to_string();
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS names (key TEXT NOT NULL, name TEXT NOT NULL, thing_key TEXT NOT NULL, pack TEXT NOT NULL);
         CREATE INDEX IF NOT EXISTS names_key ON names(key);
         CREATE INDEX IF NOT EXISTS names_pack ON names(pack);",
    )
    .map_err(err)?;
    let made: String = c.query_row("SELECT v FROM meta WHERE k = 'names'", [], |r| r.get(0)).unwrap_or_default();
    if made == MADE_BY {
        return Ok(());
    }
    let packs: Vec<String> = c.prepare("SELECT id FROM packs").and_then(|mut q| q.query_map([], |r| r.get(0)).map(|r| r.flatten().collect())).map_err(err)?;
    let tx = c.transaction().map_err(err)?;
    for p in &packs {
        put(&tx, p)?;
    }
    tx.execute("INSERT OR REPLACE INTO meta (k, v) VALUES ('names', ?1)", params![MADE_BY]).map_err(err)?;
    tx.commit().map_err(err)
}

/// Makes one pack's other names again from its facts as they stand in the database.
pub(crate) fn put(tx: &Transaction, pack: &str) -> Result<(), String> {
    let err = |e: rusqlite::Error| e.to_string();
    tx.execute("DELETE FROM names WHERE pack = ?1", params![pack]).map_err(err)?;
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
    Ok(())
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
    fn a_list_is_split_the_way_its_pack_writes_lists() {
        assert_eq!(split("Heart Attack; Cardiac Stroke (2 of 9 shown)", false), ["Heart Attack", "Cardiac Stroke"]);
        assert_eq!(split("Glacial acetic acid (pure compound), Ethanoic acid", true), ["Glacial acetic acid", "Ethanoic acid"]);
        assert_eq!(split("1,1-Dichloroethane, Ethylidene chloride", true), ["1,1-Dichloroethane", "Ethylidene chloride"]);
        // One name with a comma in it, in a pack that uses semicolons.
        assert!(!by_commas(["Dysentery, Amebic", "Adenine; Vitamin B 4", "Mucoviscidosis"].into_iter()));
        assert!(by_commas(["Ethine, Ethyne", "Ketone propane, 2-Propanone", "Guthion; Methyl azinphos"].into_iter()));
    }
}
