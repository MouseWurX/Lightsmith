//! Facts packs made outside the app: a `<id>-facts/` folder with facts.jsonl and pack.json but no search index, as
//! Bob's digest and tools/knowledge-bases write them. They are indexed when the library is next read.

use crate::knowledge::Fact;
use crate::library::Pack;
use serde_json::Value;
use std::path::Path;

/// Indexes facts packs that came without an index (`<id>-facts/` with facts.jsonl and pack.json, as Bob's digest and
/// tools/knowledge-bases write them), once each: until then neither search nor Lightwell sees them. The facts are
/// streamed, so a pack of several hundred thousand never sits in memory. Gives back what could not be indexed.
pub fn index_new(lib: &Path, today: &str) -> Vec<String> {
    use std::io::BufRead;
    let mut problems = Vec::new();
    for d in std::fs::read_dir(lib).into_iter().flatten().flatten().map(|e| e.path()) {
        let id = d.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if !id.ends_with("-facts") || !crate::library::valid_id(&id) || d.join("index").join("meta.json").is_file() || !d.join("facts.jsonl").is_file() {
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
                add(Fact { plugin: id.clone(), id: format!("f{n}"), topic, title: e.thing.clone(), text: e.line(), patch: String::new(), source: e.source.clone(), date: String::new(), licence: meta.licence.clone(), ..Fact::default() });
            }
            Ok(())
        });
        if let Err(e) = done {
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
        let _ = std::fs::remove_dir_all(&lib);
    }
}
