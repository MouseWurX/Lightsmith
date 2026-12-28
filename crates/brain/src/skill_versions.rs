// Saved versions of a skill, with undo. Every text a skill has had from here is kept in <home>/skills/versions/<name>.json:
// { versions: [{ at, why, text }], now }. `text` null is the built-in skill, or no skill of that name for one of your own.
// Changing a skill writes its file in the skills folder (skills.rs reads it at the next message); nothing is lost, so
// any version can be put back. A file edited by hand is kept as a version of its own before it is replaced.

use crate::skills::{self, folder};
use crate::Home;
use serde_json::{json, Value};
use std::path::PathBuf;

fn record(home: &Home, name: &str) -> PathBuf {
    folder(home).join("versions").join(format!("{name}.json"))
}

/// The file in the skills folder that holds `name`, if one does.
fn own_file(home: &Home, name: &str) -> Option<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder(home)).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("md"))).collect();
    // The last one in name order is the one skills::all uses.
    files.sort();
    files.into_iter().rev().find(|p| std::fs::read_to_string(p).ok().and_then(|t| skills::parse(&t)).is_some_and(|s| s.name == name))
}

/// The skill's own text in the skills folder; None while the built-in one is used.
pub fn own_text(home: &Home, name: &str) -> Option<String> {
    std::fs::read_to_string(own_file(home, name)?).ok()
}

/// The versions of a skill, oldest first, and which is in use: { versions, now }. One, the present one, before any change.
pub fn list(home: &Home, name: &str) -> Value {
    let mut v = crate::js::read_json(&record(home, name)).filter(|v| v["versions"].as_array().is_some_and(|l| !l.is_empty())).unwrap_or(Value::Null);
    let text = json!(own_text(home, name));
    if v.is_null() {
        let why = if text.is_null() { "Built in" } else { "Your own" };
        return json!({ "versions": [{ "at": 0, "why": why, "text": text }], "now": 0 });
    }
    let now = v["now"].as_u64().unwrap_or(0) as usize;
    if v["versions"][now]["text"] != text {
        let l = v["versions"].as_array_mut().expect("checked above");
        l.push(json!({ "at": 0, "why": "Edited by hand", "text": text }));
        v["now"] = json!(l.len() - 1);
    }
    v
}

fn put(home: &Home, name: &str, text: Option<&str>) -> Result<(), String> {
    let err = |e: std::io::Error| format!("The skill couldn't be saved: {e}");
    let old = own_file(home, name);
    match text {
        Some(t) => {
            std::fs::create_dir_all(folder(home)).map_err(err)?;
            let f = old.unwrap_or_else(|| folder(home).join(format!("{name}.md")));
            let part = f.with_extension("part");
            std::fs::write(&part, t).and_then(|_| std::fs::rename(&part, &f)).map_err(err)
        }
        // Its text is in the versions file, saved before this.
        None => old.map_or(Ok(()), |f| std::fs::remove_file(f).map_err(err)),
    }
}

fn save(home: &Home, name: &str, v: &Value) -> Result<(), String> {
    let f = record(home, name);
    std::fs::create_dir_all(f.parent().expect("has a folder")).and_then(|_| crate::saving::save_json(&f, v, 2)).map_err(|e| format!("The skill's versions couldn't be saved: {e}"))
}

/// Puts a new text in use, the one before it kept. The text must be a skill file of that name.
pub fn install(home: &Home, name: &str, text: &str, why: &str, at: i64) -> Result<(), String> {
    install_edit(home, name, None, text, why, at)
}

/// The same for one edit, `from` the text it was made on, so that it can be undone alone later.
pub fn install_edit(home: &Home, name: &str, from: Option<&str>, text: &str, why: &str, at: i64) -> Result<(), String> {
    if !skills::parse(text).is_some_and(|s| s.name == name) {
        return Err(format!("That isn't a skill file for {name}."));
    }
    crate::saving::one_writer(&record(home, name), || {
        let mut v = list(home, name);
        let l = v["versions"].as_array_mut().expect("a list");
        l.push(json!({ "at": at, "why": why, "text": text }));
        if let (Some(f), Some(x)) = (from, l.last_mut()) {
            x["from"] = json!(f);
        }
        v["now"] = json!(l.len() - 1);
        save(home, name, &v)?;
        put(home, name, Some(text))
    })
}

/// Puts version `which` back in use (None: the one before the present one). The others stay.
pub fn go_back(home: &Home, name: &str, which: Option<usize>) -> Result<(), String> {
    crate::saving::one_writer(&record(home, name), || {
        let mut v = list(home, name);
        let now = v["now"].as_u64().unwrap_or(0) as usize;
        let to = which.or(now.checked_sub(1)).ok_or("There is no earlier version of this skill.")?;
        let text = v["versions"].get(to).ok_or("There is no such version of this skill.")?["text"].as_str().map(str::to_string);
        v["now"] = json!(to);
        save(home, name, &v)?;
        put(home, name, text.as_deref())
    })
}

/// Takes back one version's edit and keeps what came after it: a new version. Err when a later one changed the same line.
pub fn undo_only(home: &Home, name: &str, which: usize, now_text: &str, at: i64) -> Result<(), String> {
    let v = list(home, name)["versions"][which].clone();
    let (Some(from), Some(text)) = (v["from"].as_str(), v["text"].as_str()) else { return Err("That version isn't a single edit.".into()) };
    let text = without(now_text, from, text).ok_or("That edit isn't in the present version as it was made, so it can't be undone alone.")?;
    install(home, name, &text, &format!("Undid only version {}. This mix hasn't been tested.", which + 1), at)
}

/// `text` without the change that made `after` of `before`, line by line.
pub(crate) fn without(text: &str, before: &str, after: &str) -> Option<String> {
    let (old, new): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let mut gone = old.iter().filter(|l| !new.contains(l));
    let mut out: Vec<&str> = text.lines().collect();
    for l in new.iter().filter(|l| !old.contains(l)) {
        let at = out.iter().position(|x| x == l)?;
        match gone.next() {
            Some(g) => out[at] = g,
            None => {
                out.remove(at);
            }
        }
    }
    let left: Vec<&str> = gone.copied().collect();
    // Undone once already, or never there.
    if left.iter().any(|l| out.contains(l)) {
        return None;
    }
    out.extend(left);
    let out = format!("{}\n", out.join("\n"));
    (out.trim() != text.trim()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_edit_comes_out_and_the_others_stay() {
        let (a, b, c) = ("- One.\n- Two.\n", "- One.\n- Second.\n- Three.\n", "- One.\n- Second.\n- Three.\n- Four.\n");
        assert_eq!(without(c, a, b).unwrap(), "- One.\n- Two.\n- Four.\n");
        assert_eq!(without(c, b, c).unwrap(), b);
        assert!(without(a, a, b).is_none() && without("- One.\n- Changed.\n- Three.\n", a, b).is_none());
        assert_eq!(without("- One.\n- Four.\n", a, "- One.\n").unwrap(), "- One.\n- Four.\n- Two.\n");
        assert!(without("- One.\n- Two.\n", a, "- One.\n").is_none());
    }

    #[test]
    fn a_change_can_be_undone_and_a_hand_edit_is_never_lost() {
        let d = std::env::temp_dir().join(format!("ls-skill-versions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let h = Home { config_file: d.join("config.json"), agent_dir: d.clone(), inn_dir: d.join("inn"), data_dir: d.join("inn/bob") };
        let body = || skills::find(&skills::all(&h), "chat").unwrap().body.clone();
        let built_in = body();
        let text = |b: &str| format!("---\nname: chat\njob: bob\n---\n{b}\n");
        assert!(go_back(&h, "chat", None).is_err());
        assert!(install(&h, "chat", "---\nname: other\n---\nx", "", 1).is_err());
        install(&h, "chat", &text("one"), "From a run", 1).unwrap();
        assert_eq!(body(), "one");
        // Edited by hand, then changed again: the edit is a version.
        std::fs::write(folder(&h).join("chat.md"), text("by hand")).unwrap();
        install(&h, "chat", &text("two"), "From a run", 2).unwrap();
        assert_eq!(list(&h, "chat")["versions"].as_array().unwrap().len(), 4);
        for want in ["by hand", "one", built_in.as_str()] {
            go_back(&h, "chat", None).unwrap();
            assert_eq!(body(), want);
        }
        assert!(own_text(&h, "chat").is_none() && go_back(&h, "chat", None).is_err());
        go_back(&h, "chat", Some(3)).unwrap();
        assert_eq!(body(), "two");
        let _ = std::fs::remove_dir_all(&d);
    }
}
