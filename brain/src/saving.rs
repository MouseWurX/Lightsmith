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
/// never leaves half a file.
pub fn save_file(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = file.with_file_name(format!("{name}.{}-ls.bob-tmp", std::process::id()));
    std::fs::write(&tmp, text)?;
    // Windows may hold the old file a moment (a virus scanner, the search indexer): copy over it then.
    if let Err(e) = std::fs::rename(&tmp, file) {
        let copied = std::fs::copy(&tmp, file).map(|_| ());
        let _ = std::fs::remove_file(&tmp);
        copied.map_err(|_| e)?;
    }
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
}
