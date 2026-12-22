// The lesson library (lab-library.js): each lesson set broken into parts by category, source and way of thinking
// (analyzeSet, readParts, partsView), and the picked copy of a set with parts ticked off (pickLessons). The Forge tab
// shows the parts and the Forge plan takes the picked copy.
//
// Node's analyzeSet writes parts.json beside lessons.jsonl whenever it reads a set afresh, even for a GET; `parts_of`
// takes `write` so a read route works the same parts out in memory and only the write routes leave the file.

use crate::js::{self, get};
use crate::saving;
use regex::Regex;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// lab-library.js clean: control runs become one space, trimmed, cut to `max` UTF-16 units.
pub fn clean(s: &str, max: usize) -> String {
    let mut out = String::with_capacity(s.len());
    let mut run = false;
    for c in s.chars() {
        if matches!(c, '\r' | '\n' | '\t' | '\0') {
            if !run {
                out.push(' ');
            }
            run = true;
        } else {
            out.push(c);
            run = false;
        }
    }
    js::slice(js::trim(&out), max)
}

/// lab-library.js partId.
pub fn part_id(s: &str) -> String {
    let low = clean(s, 60).to_lowercase();
    let mut out = String::new();
    let mut dash = false;
    for c in low.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' {
            out.push(c);
            dash = false;
        } else if !dash {
            out.push('-');
            dash = true;
        }
    }
    let t = out.trim_matches('-').to_string();
    if t.is_empty() {
        "other".into()
    } else {
        t
    }
}

/// lab-library.js label: dashes and underscores as spaces, the first letter in capitals.
fn label(s: &str) -> String {
    let c = clean(s, 60);
    let mut spaced = String::new();
    let mut run = false;
    for ch in c.chars() {
        if ch == '_' || ch == '-' {
            if !run {
                spaced.push(' ');
            }
            run = true;
        } else {
            spaced.push(ch);
            run = false;
        }
    }
    let t = js::trim(&js::squash_space(&spaced)).to_string();
    let mut it = t.chars();
    match it.next() {
        None => "Other".into(),
        Some(f) if (f as u32) < 0x10000 => f.to_uppercase().collect::<String>() + it.as_str(),
        Some(_) => t,
    }
}

/// The error Node throws reading a property of a lesson that is null.
fn null_lesson(prop: &str) -> String {
    format!("Cannot read properties of null (reading '{prop}')")
}

fn messages(lesson: &Value) -> Vec<Value> {
    get(lesson, "messages").and_then(Value::as_array).cloned().unwrap_or_default()
}

/// lab-library.js categoryOf.
pub fn category_of(lesson: &Value) -> Result<String, String> {
    if lesson.is_null() {
        return Err(null_lesson("category"));
    }
    let own = [get(lesson, "category"), get(lesson, "domain"), js::at(lesson, &["meta", "category"]), get(lesson, "job")].into_iter().find(|v| js::truthy(*v)).flatten();
    if let Some(Value::String(s)) = own {
        return Ok(part_id(s.strip_prefix("ext-").unwrap_or(s)));
    }
    let msgs = messages(lesson);
    if msgs.iter().any(|m| get(m, "tool_calls").and_then(Value::as_array).is_some_and(|a| !a.is_empty())) {
        return Ok("tools".into());
    }
    let text = msgs.iter().map(|m| get(m, "content").and_then(Value::as_str).unwrap_or("")).collect::<Vec<_>>().join("\n");
    static CODE: OnceLock<Regex> = OnceLock::new();
    static MATHS: OnceLock<Regex> = OnceLock::new();
    let code = CODE.get_or_init(|| Regex::new(r"```|(?-u:\b)def |(?-u:\b)function(?-u:\b)|#include|(?-u:\b)class [A-Za-z0-9_]+").unwrap());
    let maths = MATHS.get_or_init(|| Regex::new(r"(?i)\\frac|\\sum|(?-u:\b)equation(?-u:\b)|(?-u:\b)solve(?-u:\b)|[0-9]+\s*[x×*/^]\s*[0-9]+").unwrap());
    Ok(if code.is_match(&text) {
        "coding".into()
    } else if maths.is_match(&text) {
        "maths".into()
    } else {
        "chat".into()
    })
}

/// lab-library.js sourceOf.
pub fn source_of(lesson: &Value, fallback: &str) -> String {
    let own = [get(lesson, "source"), get(lesson, "teacher"), get(lesson, "teacher_model"), js::at(lesson, &["meta", "source"])].into_iter().find(|v| js::truthy(*v)).flatten();
    let s = match own {
        Some(Value::String(s)) => s.split(" | ").next().unwrap_or("").to_string(),
        _ => String::new(),
    };
    let a = clean(&s, 80);
    if !a.is_empty() {
        return a;
    }
    let b = clean(fallback, 80);
    if !b.is_empty() {
        b
    } else {
        "this set".into()
    }
}

/// lab-library.js thinkingOf.
pub fn thinking_of(lesson: &Value) -> String {
    let on = messages(lesson).iter().any(|m| get(m, "role").and_then(Value::as_str) == Some("assistant") && get(m, "reasoning").and_then(Value::as_str).is_some_and(|r| !js::trim(r).is_empty()));
    if !on {
        return "off".into();
    }
    let e = part_id(&js::string_or_empty(get(lesson, "effort")));
    if !e.is_empty() && e != "other" {
        format!("on-{}", js::slice(&e, 20))
    } else {
        "on".into()
    }
}

fn thinking_label(t: &str) -> String {
    match t {
        "off" => "Answers straight away".into(),
        "on" => "Shows its thinking".into(),
        _ => format!("Shows its thinking ({} effort)", t.get(3..).unwrap_or("")),
    }
}

/// lab-library.js stamp: the file's size and its time to the millisecond.
fn stamp(file: &Path) -> Option<(u64, f64)> {
    let m = std::fs::metadata(file).ok()?;
    let at = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some((m.len(), js::round(at.as_nanos() as f64 / 1e6)))
}

/// lab-library.js lines: a text file's lines, a trailing \r dropped from each.
fn lines(file: &Path) -> Vec<String> {
    let Ok(b) = std::fs::read(file) else { return vec![] };
    let t = String::from_utf8_lossy(&b);
    let mut parts: Vec<String> = t.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect();
    if parts.last().is_some_and(String::is_empty) {
        parts.pop();
    }
    parts
}

/// The set's own name for its lessons' source (added.json's source), else the folder's name.
fn fallback_source(dir: &Path) -> String {
    let added = js::read_json_strict(&dir.join("added.json"));
    match added.as_ref().and_then(|a| get(a, "source")).filter(|v| js::truthy(Some(v))) {
        Some(v) => js::string(Some(v)),
        None => dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
    }
}

fn bump(o: &mut Map<String, Value>, k: &str, label: impl FnOnce() -> String) {
    let e = o.entry(k.to_string()).or_insert_with(|| json!({ "label": label(), "count": 0 }));
    e["count"] = json!(e["count"].as_i64().unwrap_or(0) + 1);
}

/// lab-library.js analyzeSet: the set broken into parts, written to parts.json when `write`.
pub fn analyze(dir: &Path, write: bool) -> Result<Option<Value>, String> {
    let file = dir.join("lessons.jsonl");
    let Some((size, mtime)) = stamp(&file) else { return Ok(None) };
    let fb = fallback_source(dir);
    let (mut categories, mut sources, mut thinking, mut cells) = (Map::new(), Map::new(), Map::new(), Map::new());
    let (mut total, mut bad) = (0, 0);
    for l in lines(&file) {
        if js::trim(&l).is_empty() {
            continue;
        }
        let Ok(mut x) = serde_json::from_str::<Value>(&l) else {
            bad += 1;
            continue;
        };
        js::normalize(&mut x);
        let c = category_of(&x)?;
        let s = source_of(&x, &fb);
        let sid = part_id(&s);
        let t = thinking_of(&x);
        bump(&mut categories, &c, || label(&c));
        bump(&mut sources, &sid, || s.clone());
        bump(&mut thinking, &t, || thinking_label(&t));
        let k = format!("{c}\t{sid}\t{t}");
        let n = cells.get(&k).and_then(Value::as_i64).unwrap_or(0);
        cells.insert(k, json!(n + 1));
        total += 1;
    }
    let mut parts = json!({ "version": 2, "size": size, "mtimeMs": js::num(mtime), "total": total, "bad": bad, "categories": categories, "sources": sources, "thinking": thinking, "cells": cells });
    js::normalize(&mut parts);
    if write {
        let _ = std::fs::write(dir.join("parts.json"), saving::compact(&parts));
    }
    Ok(Some(parts))
}

/// lab-library.js readParts: parts.json while lessons.jsonl is as it was when it was written.
pub fn read_parts(dir: &Path) -> Option<Value> {
    let p = js::read_json_strict(&dir.join("parts.json"))?;
    let (size, mtime) = stamp(&dir.join("lessons.jsonl"))?;
    (js::truthy(Some(&p)) && p.get("version") == Some(&json!(2)) && js::number(get(&p, "size")) == size as f64 && js::number(get(&p, "mtimeMs")) == mtime).then_some(p)
}

/// lab-library.js partsOf.
pub fn parts_of(dir: &Path, write: bool) -> Result<Option<Value>, String> {
    match read_parts(dir) {
        Some(p) => Ok(Some(p)),
        None => analyze(dir, write),
    }
}

/// lab-plan.js partsView: each part with its count, most first, and every combination's count.
pub fn parts_view(dir: &Path, write: bool) -> Result<Value, String> {
    let Some(p) = parts_of(dir, write)? else { return Ok(Value::Null) };
    let list = |k: &str| {
        let mut rows: Vec<Value> = get(&p, k).and_then(Value::as_object).map(|o| o.iter().map(|(id, v)| json!({ "id": id, "label": v.get("label").cloned().unwrap_or(Value::Null), "count": v.get("count").cloned().unwrap_or(Value::Null) })).collect()).unwrap_or_default();
        // (a, b) => b.count - a.count, a stable sort.
        rows.sort_by(|a, b| {
            let d = js::number(b.get("count")) - js::number(a.get("count"));
            d.partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal)
        });
        Value::Array(rows)
    };
    Ok(json!({ "total": p.get("total").cloned().unwrap_or(Value::Null), "categories": list("categories"), "sources": list("sources"), "thinking": list("thinking"), "cells": p.get("cells").cloned().unwrap_or(Value::Null) }))
}

/// lab-library.js pickedCount.
fn picked_count(parts: &Value, oc: &[String], os: &[String], ot: &[String]) -> i64 {
    let mut n = 0;
    for (k, v) in get(parts, "cells").and_then(Value::as_object).into_iter().flatten() {
        let mut it = k.split('\t');
        let (c, s, t) = (it.next().unwrap_or(""), it.next().unwrap_or(""), it.next().unwrap_or(""));
        if !oc.iter().any(|x| x == c) && !os.iter().any(|x| x == s) && !ot.iter().any(|x| x == t) {
            n += v.as_i64().unwrap_or(0);
        }
    }
    n
}

/// lab-library.js cleanPathName.
pub fn clean_path_name(s: &str) -> String {
    js::trim(&clean(s, 40).chars().filter(|c| js::word(*c) || matches!(c, ' ' | '.' | '\'' | '-')).collect::<String>()).to_string()
}

fn sorted_ids(v: &[String]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for x in v.iter().map(|x| part_id(x)) {
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    out
}

/// lab-library.js pickLessons: only the ticked lessons, in picked-<hash>/ inside the set's folder (lessons.jsonl and
/// toolsets.json), one picked copy per set. Gives the folder ('' when the whole set goes) and how many lessons.
pub fn pick_lessons(dir: &Path, off_categories: &[String], off_sources: &[String], off_thinking: &[String], path_name: &str) -> Result<(Option<PathBuf>, i64), String> {
    let (oc, os, ot) = (sorted_ids(off_categories), sorted_ids(off_sources), sorted_ids(off_thinking));
    let tag = clean_path_name(path_name);
    let Some(parts) = parts_of(dir, true)? else { return Ok((None, 0)) };
    let total = get(&parts, "total").and_then(Value::as_i64).unwrap_or(0);
    if oc.is_empty() && os.is_empty() && ot.is_empty() && tag.is_empty() {
        return Ok((None, total));
    }
    let key = format!("{}:{}:{}|{}|{}|{}", js::string(get(&parts, "size")), js::string(get(&parts, "mtimeMs")), oc.join(","), os.join(","), ot.join(","), tag);
    let out = dir.join(format!("picked-{}", &crate::hash::sha256_hex(key.as_bytes())[..12]));
    let count = picked_count(&parts, &oc, &os, &ot);
    if out.join("lessons.jsonl").exists() {
        return Ok((Some(out), count));
    }
    static OLD: OnceLock<Regex> = OnceLock::new();
    let old = OLD.get_or_init(|| Regex::new("^picked-[0-9a-f]{12}$").unwrap());
    for e in std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
        if old.is_match(&e.file_name().to_string_lossy()) {
            let _ = std::fs::remove_dir_all(e.path()).or_else(|_| std::fs::remove_file(e.path()));
        }
    }
    let fb = fallback_source(dir);
    let sets = js::read_json_strict(&dir.join("toolsets.json")).filter(|v| js::truthy(Some(v))).unwrap_or(json!({}));
    let mut used = Map::new();
    let tag_id = part_id(&tag);
    let tagged = |key: &Value, on: bool, used: &mut Map<String, Value>| -> Value {
        let k = if on { json!(format!("{}~{}", if js::truthy(Some(key)) { js::string(Some(key)) } else { "none".into() }, tag_id)) } else { key.clone() };
        let ks = js::string(Some(&k));
        if js::truthy(Some(&k)) && !js::truthy(used.get(&ks)) {
            let base = sets.get(js::string(Some(key))).filter(|v| js::truthy(Some(v))).cloned().unwrap_or(json!({ "system": "", "tools": [] }));
            let v = if on {
                let mut o = js::spread(Some(&base));
                let sys = if js::truthy(base.get("system")) { format!("{}\n\nThink: {tag}", js::string(base.get("system"))) } else { format!("Think: {tag}") };
                o.insert("system".into(), json!(sys));
                Value::Object(o)
            } else {
                base
            };
            used.insert(ks, v);
        }
        k
    };
    let mut kept: Vec<String> = vec![];
    for l in lines(&dir.join("lessons.jsonl")) {
        if js::trim(&l).is_empty() {
            continue;
        }
        let Ok(mut x) = serde_json::from_str::<Value>(&l) else { continue };
        js::normalize(&mut x);
        let t = thinking_of(&x);
        if oc.contains(&category_of(&x)?) || os.contains(&part_id(&source_of(&x, &fb))) || ot.contains(&t) {
            continue;
        }
        if tag.is_empty() || t == "off" {
            for m in messages(&x) {
                if let Some(s) = get(&m, "set").filter(|v| js::truthy(Some(v))) {
                    tagged(s, false, &mut used);
                }
            }
            kept.push(l);
            continue;
        }
        let first = messages(&x).iter().find(|m| get(m, "role").and_then(Value::as_str) == Some("assistant")).and_then(|m| get(m, "set")).filter(|v| js::truthy(Some(v))).cloned().unwrap_or(json!(""));
        let k = tagged(&first, true, &mut used);
        if let Some(Value::Array(ms)) = x.get_mut("messages") {
            for m in ms.iter_mut() {
                if m.get("role").and_then(Value::as_str) == Some("assistant") {
                    if let Some(o) = m.as_object_mut() {
                        o.insert("set".into(), k.clone());
                    }
                }
            }
        }
        kept.push(saving::compact(&x));
    }
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let mut used = Value::Object(used);
    js::normalize(&mut used);
    std::fs::write(out.join("toolsets.json"), saving::compact(&used)).map_err(|e| e.to_string())?;
    std::fs::write(out.join("lessons.jsonl"), if kept.is_empty() { String::new() } else { format!("{}\n", kept.join("\n")) }).map_err(|e| e.to_string())?;
    Ok((Some(out), kept.len() as i64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_are_named_as_node_names_them() {
        assert_eq!(part_id("  Ext Thing_2!! "), "ext-thing-2");
        assert_eq!(part_id(""), "other");
        assert_eq!(label("tool_calls-and more"), "Tool calls and more");
        assert_eq!(label(""), "Other");
        assert_eq!(category_of(&json!({ "job": "ext-Coding" })).unwrap(), "coding");
        assert_eq!(category_of(&json!({ "messages": [{ "content": "please solve 3 x 4" }] })).unwrap(), "maths");
        assert_eq!(category_of(&json!({ "messages": [{ "content": "def f(): pass" }] })).unwrap(), "coding");
        assert_eq!(category_of(&json!({ "messages": [{ "tool_calls": [1] }] })).unwrap(), "tools");
        assert!(category_of(&Value::Null).is_err());
        assert_eq!(source_of(&json!({ "teacher": "Big | detail" }), "x"), "Big");
        assert_eq!(source_of(&json!({}), ""), "this set");
        assert_eq!(thinking_of(&json!({ "effort": "High", "messages": [{ "role": "assistant", "reasoning": "hm" }] })), "on-high");
        assert_eq!(clean_path_name("  my path! <3 "), "my path 3");
    }
}
