//! Facts packs made outside the app: a `<id>-facts/` folder with facts.jsonl and pack.json but no search index, as
//! Bob's digest and tools/knowledge-bases write them. They are indexed when the library is next read.

use crate::knowledge::Fact;
use crate::library::Pack;
use serde_json::Value;
use std::path::Path;

/// Beside an index made here: the size and time of the facts.jsonl it was made from.
const MADE_FROM: &str = "made-from.txt";

/// Whether a pack's index is missing, or was made here from another facts.jsonl: a newer pack unpacked over the old
/// folder brings new facts and leaves the old index, which would go on finding the old ones. An index the app's own
/// digest made has no note of what it was made from and is left alone.
fn needs_index(d: &Path) -> bool {
    let Some(facts) = crate::lightwell::stamp(&d.join("facts.jsonl")) else { return false };
    let index = d.join("index");
    !index.join("meta.json").is_file() || std::fs::read_to_string(index.join(MADE_FROM)).is_ok_and(|was| was != facts)
}

/// Indexes facts packs that came without an index (`<id>-facts/` with facts.jsonl and pack.json, as Bob's digest and
/// tools/knowledge-bases write them), once for each facts.jsonl: until then neither search nor Lightwell sees them. The facts are
/// streamed, so a pack of several hundred thousand never sits in memory. Gives back what could not be indexed.
pub fn index_new(lib: &Path, today: &str) -> Vec<String> {
    use std::io::BufRead;
    let mut problems = Vec::new();
    for d in std::fs::read_dir(lib).into_iter().flatten().flatten().map(|e| e.path()) {
        let id = d.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if !id.ends_with("-facts") || !crate::library::valid_id(&id) || !needs_index(&d) {
            continue;
        }
        let Some(meta) = std::fs::read_to_string(d.join("pack.json")).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok()).and_then(|v| Pack::from_json(&v)).filter(|p| p.id == id) else { continue };
        let done = crate::library::build_keeping(lib, &meta, today, true, &mut |add| {
            let f = std::fs::File::open(d.join("facts.jsonl")).map_err(|e| e.to_string())?;
            for (n, line) in std::io::BufReader::new(f).lines().enumerate() {
                let line = line.map_err(|e| e.to_string())?;
                let Some(v) = serde_json::from_str::<Value>(&line).ok() else { continue };
                let Some(e) = crate::lightwell::entry_of(&v) else { continue };
                let topic = v["path"].as_str().filter(|p| !p.is_empty()).unwrap_or(&e.thing).to_string();
                add(Fact { plugin: id.clone(), id: format!("f{n}"), topic, title: e.thing.clone(), text: e.line(), patch: String::new(), source: e.source.clone(), date: String::new(), licence: meta.licence.clone() });
            }
            Ok(())
        });
        let noted = done.and_then(|_| {
            let from = crate::lightwell::stamp(&d.join("facts.jsonl")).unwrap_or_default();
            std::fs::write(d.join("index").join(MADE_FROM), from).map_err(|e| e.to_string())
        });
        if let Err(e) = noted {
            problems.push(format!("{id}: {e}"));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_facts_pack_without_an_index_is_indexed_when_first_seen() {
        let lib = std::env::temp_dir().join(format!("ls-newfacts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        let d = lib.join("chebi-facts");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("pack.json"), r#"{"id":"chebi-facts","name":"Chemicals: facts","licence":"CC BY 4.0","source":"ChEBI"}"#).unwrap();
        std::fs::write(d.join("facts.jsonl"), "{\"thing\":\"caffeine\",\"property\":\"formula\",\"value\":\"C8H10N4O2\",\"path\":\"Chemistry > Chemicals\",\"source\":\"CHEBI:27732\"}\nnot json\n").unwrap();
        std::fs::write(d.join("links.jsonl"), "{\"from\":\"caffeine\",\"to\":\"tea\"}\n").unwrap();
        let before = std::fs::read(d.join("facts.jsonl")).unwrap();
        let hits = crate::lightwell::search(&lib, &json!({}), "caffeine formula", 5);
        assert_eq!(hits[0].fact.text, "caffeine: formula = C8H10N4O2");
        assert!(hits[0].fact.source.contains("Chemistry > Chemicals"));
        assert_eq!(std::fs::read(d.join("facts.jsonl")).unwrap(), before, "the facts are untouched");
        assert!(d.join("links.jsonl").is_file() && d.join("index").join("meta.json").is_file());
        assert_eq!(crate::library::packs(&lib).0[0].facts, 1);
        assert!(index_new(&lib, "2026-12-23").is_empty(), "once each");
        // A newer version unpacked over it is indexed again.
        std::fs::write(d.join("facts.jsonl"), "{\"thing\":\"theobromine\",\"property\":\"formula\",\"value\":\"C7H8N4O2\"}\n{\"thing\":\"Storing cocoa beans\",\"property\":\"method\",\"value\":\"dry and dark\"}\n").unwrap();
        // The very first question finds a fact only search can find (its name is not in the question).
        let hits = crate::lightwell::search(&lib, &json!({}), "how are cocoa beans best stored", 5);
        assert_eq!(hits.first().map(|h| h.fact.text.as_str()), Some("Storing cocoa beans: method = dry and dark"));
        let hits = crate::lightwell::search(&lib, &json!({}), "theobromine formula", 5);
        assert_eq!(hits[0].fact.text, "theobromine: formula = C7H8N4O2");
        assert!(crate::library_embed::search(&lib, &json!({}), "caffeine", 5).is_empty(), "the old facts are gone from the index");
        let _ = std::fs::remove_dir_all(&lib);
    }
}
