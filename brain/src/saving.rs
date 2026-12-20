// Writing Bob's files the way his Node brain writes them (saving.js saveFile, util.js writeJsonAtomic, the plain
// writeFileSync + rename some modules use), for the write routes that switch over at the cut-over.
//
// The text is what JSON.stringify gives: compact, or spaced with 1 or 2 spaces. Whole numbers carry no fraction, as
// JavaScript has one kind of number (js::normalize does that when Bob's files are read).

use serde_json::Value;
use std::path::Path;

/// JSON.stringify(v): no spaces.
pub fn compact(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// JSON.stringify(v, null, n).
pub fn spaced(v: &Value, n: usize) -> String {
    crate::agent::file_tools::json_spaced(v, n)
}

/// saving.js saveFile: the words go to a temp file beside the real one, then take its name in one step, so a crash
/// never leaves half a file. Node saves from one thread; here threads save at once (two routine runs ending
/// together), so each save has a temp file of its own (the process id and a count), never one shared by the process.
pub fn save_file(file: &Path, text: &str) -> std::io::Result<()> {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = file.with_file_name(format!("{name}.{}-{n}-ls.bob-tmp", std::process::id()));
    // turn-changes.js watchSaves: every save inside a chat turn is one of the turn's changes, so Undo can take it back.
    crate::agent::turn_changes::before_change(file);
    std::fs::write(&tmp, text)?;
    // Windows may hold the old file a moment (a virus scanner, the search indexer): copy over it then.
    if let Err(e) = std::fs::rename(&tmp, file) {
        let copied = std::fs::copy(&tmp, file).map(|_| ());
        let _ = std::fs::remove_file(&tmp);
        copied.map_err(|_| e)?;
    }
    crate::agent::turn_changes::after_change(file);
    Ok(())
}

/// A JSON file written whole (writeJsonAtomic and the module writers alike).
pub fn save_json(file: &Path, v: &Value, spaces: usize) -> std::io::Result<()> {
    save_file(file, &if spaces == 0 { compact(v) } else { spaced(v, spaces) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn text_is_json_stringify() {
        let v = json!({ "a": [1, { "b": "x\ny" }], "c": {}, "d": [] });
        assert_eq!(compact(&v), r#"{"a":[1,{"b":"x\ny"}],"c":{},"d":[]}"#);
        assert_eq!(spaced(&v, 2), "{\n  \"a\": [\n    1,\n    {\n      \"b\": \"x\\ny\"\n    }\n  ],\n  \"c\": {},\n  \"d\": []\n}");
    }

    #[test]
    fn a_save_replaces_the_file_whole() {
        let d = std::env::temp_dir().join(format!("ls-saving-{}", std::process::id()));
        let f = d.join("x").join("a.json");
        save_json(&f, &json!({ "n": 1 }), 1).unwrap();
        save_json(&f, &json!({ "n": 2 }), 1).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{\n \"n\": 2\n}");
        assert_eq!(std::fs::read_dir(f.parent().unwrap()).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Threads of one brain saving the same file at once (two routine runs ending together) each use a temp file of
    /// their own, so a reader always finds one whole save and no save fails.
    #[test]
    fn saves_from_several_threads_never_mix() {
        let d = std::env::temp_dir().join(format!("ls-saving-race-{}", std::process::id()));
        let f = d.join("state.json");
        save_json(&f, &json!({ "n": 0, "pad": "x".repeat(4000) }), 1).unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let reader = {
            let (f, stop) = (f.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut bad = 0;
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    if let Ok(t) = std::fs::read_to_string(&f) {
                        if serde_json::from_str::<Value>(&t).is_err() {
                            bad += 1;
                        }
                    }
                }
                bad
            })
        };
        let writers: Vec<_> = (0..8)
            .map(|i| {
                let f = f.clone();
                std::thread::spawn(move || (0..200).filter(|j| save_json(&f, &json!({ "n": i * 1000 + j, "pad": "x".repeat(4000) }), 1).is_err()).count())
            })
            .collect();
        let failed: usize = writers.into_iter().map(|w| w.join().unwrap()).sum();
        stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let bad = reader.join().unwrap();
        assert_eq!((failed, bad), (0, 0), "saves failed, and reads found half a file");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1, "no temp file left");
        let _ = std::fs::remove_dir_all(&d);
    }
}
