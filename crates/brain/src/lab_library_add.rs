// The lesson library's Add a set (lab-forge-jobs.js addLibrarySet; lab-library.js convertRow, rowsOf, addLessonSet
// and downloadHfLessons): a .jsonl or .json lesson file on this computer, or one file of a Hugging Face dataset, turned
// into a lesson set of the Lab's own shape in <lab>/lessons/added-<name>/ (lessons.jsonl, toolsets.json, added.json),
// then broken into parts (lab_library.rs, parts.json).
//
// Group "lab-jobs", cut-over with the Lab's other jobs (POST /api/lab/library/add, this computer only). A Hugging
// Face file is downloaded through the brain's Fetch into <lab>/downloads and removed after; tests pass a fake.

use crate::agent::jsre;
use crate::hash::sha256_hex;
use crate::js::{self, get, truthy};
use crate::lab::lab_dir;
use crate::lab_hf::{encode_uri_component, get_follow, hf_lookup, key_value, parse_hf_ref};
use crate::lab_jobs::{body, not_local};
use crate::lab_library::{analyze, clean, part_id};
use crate::outside::Cut;
use crate::saving::{compact, spaced};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// lab-library.js ADD_MAX_BYTES, JSON_MAX_BYTES and ADD_MAX_LESSONS.
const ADD_MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const JSON_MAX_BYTES: u64 = 400 * 1024 * 1024;
const ADD_MAX_LESSONS: usize = 200_000;

/// `crypto.createHash('sha256').update(s).digest('hex').slice(0, n)`.
fn hash(s: &str, n: usize) -> String {
    sha256_hex(s.as_bytes())[..n].to_string()
}

/// clean() for any value: `String(s ?? '')`, control runs as one space, trimmed, cut.
fn clean_v(v: Option<&Value>, max: usize) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(x) => clean(&js::string(Some(x)), max),
    }
}

/// `a ?? b ?? ...`: the first that is neither undefined nor null.
fn first_of<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| get(v, k).filter(|x| !x.is_null()))
}

/// The first of these that is truthy (`a || b || ...`).
fn first_truthy<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| get(v, k).filter(|x| truthy(Some(x))))
}

/// lab-library.js text: a message's content as words (a list of parts joined, null as nothing, anything else as JSON).
fn text(c: Option<&Value>) -> String {
    match c {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a
            .iter()
            .map(|p| match p {
                Value::String(s) => s.clone(),
                _ if get(p, "type") == Some(&json!("text")) || get(p, "text").is_some_and(Value::is_string) => match get(p, "text").filter(|t| truthy(Some(t))) {
                    Some(t) => js::string(Some(t)),
                    None => String::new(),
                },
                _ => String::new(),
            })
            .collect(),
        Some(x) => compact(x),
    }
}

/// lab-library.js ROLE: who a row's message is from. Lower-cased names only; "constructor" and "__proto__" are what
/// every JavaScript object has (a function, which JSON leaves out, and an empty object).
fn role_of(m: &Value) -> Option<Value> {
    let r = first_truthy(m, &["role", "from"]).map(|v| js::string(Some(v))).unwrap_or_default().to_lowercase();
    Some(match r.as_str() {
        "human" | "user" => json!("user"),
        "gpt" | "assistant" | "model" | "bot" => json!("assistant"),
        "system" => json!("system"),
        "tool" | "function" | "function_response" | "observation" | "ipython" => json!("tool"),
        "constructor" => Value::Null,
        "__proto__" => json!({}),
        _ => return None,
    })
}

/// toolCalls: each call as { type, function: { name, arguments }, id }, the ones with no name left out.
fn tool_calls(calls: Option<&Value>) -> Vec<Value> {
    let Some(Value::Array(a)) = calls else { return vec![] };
    a.iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let f = [get(c, "function"), Some(c)].into_iter().flatten().find(|x| truthy(Some(x))).cloned().unwrap_or(json!({}));
            let name = clean_v(get(&f, "name"), 80);
            if name.is_empty() {
                return None;
            }
            let args = match get(&f, "arguments") {
                Some(Value::String(s)) => s.clone(),
                _ => compact(first_of(&f, &["arguments", "parameters"]).unwrap_or(&json!({}))),
            };
            let id = clean_v(get(c, "id"), 80);
            Some(json!({ "type": "function", "function": { "name": name, "arguments": args }, "id": if id.is_empty() { format!("call-{i}") } else { id } }))
        })
        .collect()
}

/// A converted row: the lesson, its system line and its tools.
pub struct Row {
    pub lesson: Map<String, Value>,
    pub system: String,
    pub tools: Value,
}

/// convertRow: one row of someone else's set in the Lab's shape, or None when it has no answer to learn.
pub fn convert_row(row: &Value) -> Option<Row> {
    if !row.is_object() && !row.is_array() {
        return None;
    }
    if let Some(Value::String(inner)) = get(row, "row_json") {
        let mut inner: Value = serde_json::from_str(inner).ok()?;
        js::normalize(&mut inner);
        if inner.is_null() {
            return None; // inner.source throws, and the catch gives null
        }
        let src = first_truthy(&inner, &["source"]).cloned().or_else(|| get(row, "first_source_dataset").cloned());
        let mut o = js::spread(Some(&inner));
        match src {
            Some(s) => o.insert("source".into(), s),
            None => o.remove("source"),
        };
        return convert_row(&Value::Object(o));
    }
    let mut system = String::new();
    let mut msgs: Vec<Map<String, Value>> = vec![];
    let list = first_truthy(row, &["messages", "conversations", "conversation"]);
    if let Some(Value::Array(list)) = list {
        for m in list {
            let Some(role) = role_of(m) else { continue };
            let mut content = text(first_of(m, &["content", "value"]));
            if role == "system" {
                system = if system.is_empty() { content } else { format!("{system}\n\n{content}") };
                continue;
            }
            let mut out = Map::new();
            if !role.is_null() {
                out.insert("role".into(), role.clone());
            }
            out.insert("content".into(), json!(content));
            if role == "assistant" {
                let mut reasoning = text(Some(first_of(m, &["reasoning_content", "reasoning", "thinking"]).unwrap_or(&json!(""))));
                if let Some(t) = jsre::first(r"^\s*<think>([\s\S]*?)<\/think>\s*", "", &content) {
                    if reasoning.is_empty() {
                        reasoning = js::trim(&t[1].as_ref().map(|x| x.1.clone()).unwrap_or_default()).to_string();
                    }
                    let whole = t[0].as_ref().map(|x| x.1.len()).unwrap_or(0);
                    content = content[whole..].to_string();
                    out.insert("content".into(), json!(content));
                }
                if !reasoning.is_empty() {
                    out.insert("reasoning".into(), json!(reasoning));
                }
                let calls = tool_calls(get(m, "tool_calls"));
                if !calls.is_empty() {
                    out.insert("tool_calls".into(), Value::Array(calls));
                }
            }
            if role == "tool" {
                if truthy(get(m, "tool_call_id")) {
                    out.insert("tool_call_id".into(), json!(clean_v(get(m, "tool_call_id"), 80)));
                }
                if truthy(get(m, "name")) {
                    out.insert("name".into(), json!(clean_v(get(m, "name"), 80)));
                }
            }
            msgs.push(out);
        }
    } else {
        let ask = if get(row, "instruction").is_some_and(|v| !v.is_null()) {
            [text(get(row, "instruction")), text(get(row, "input"))].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n")
        } else {
            text(Some(first_of(row, &["prompt", "question", "query"]).unwrap_or(&json!(""))))
        };
        let chosen = match get(row, "chosen") {
            Some(Value::String(s)) => json!(s),
            _ => json!(""),
        };
        let answer = text(Some(first_of(row, &["output", "response", "completion", "answer"]).unwrap_or(&chosen)));
        if !ask.is_empty() && !answer.is_empty() {
            msgs = vec![
                json!({ "role": "user", "content": ask }).as_object().cloned().unwrap_or_default(),
                json!({ "role": "assistant", "content": answer }).as_object().cloned().unwrap_or_default(),
            ];
        }
        if truthy(get(row, "system")) {
            system = text(get(row, "system"));
        }
    }
    let said = |m: &Map<String, Value>| js::trim(m.get("content").and_then(Value::as_str).unwrap_or("")).is_empty();
    if !msgs.iter().any(|m| m.get("role") == Some(&json!("assistant")) && (!said(m) || m.contains_key("tool_calls"))) {
        return None;
    }
    if !msgs.iter().any(|m| m.get("role") == Some(&json!("user"))) {
        return None;
    }
    let tools = match get(row, "tools") {
        Some(Value::String(s)) => serde_json::from_str::<Value>(s).ok().filter(Value::is_array).unwrap_or(json!([])),
        Some(Value::Array(a)) => Value::Array(a.clone()),
        _ => json!([]),
    };
    let mut tools = tools;
    js::normalize(&mut tools);
    let think = msgs.iter().any(|m| m.get("reasoning").is_some_and(|r| truthy(Some(r))));
    let mut lesson = Map::new();
    lesson.insert("messages".into(), Value::Array(msgs.into_iter().map(Value::Object).collect()));
    lesson.insert("think".into(), json!(think));
    if let Some(Value::String(c)) = first_truthy(row, &["category", "domain", "task_category", "job"]) {
        if !js::trim(c).is_empty() {
            lesson.insert("category".into(), json!(clean(c, 60)));
        }
    }
    let effort = first_truthy(row, &["reasoning_effort", "effort"]).or_else(|| js::at(row, &["meta", "reasoning_effort"]).filter(|v| truthy(Some(v))));
    if let Some(Value::String(e)) = effort {
        if !js::trim(e).is_empty() {
            lesson.insert("effort".into(), json!(clean(e, 20)));
        }
    }
    if let Some(Value::String(s)) = first_truthy(row, &["source", "teacher_model", "teacher", "model"]) {
        if !js::trim(s).is_empty() {
            lesson.insert("source".into(), json!(clean(s, 120)));
        }
    }
    Some(Row { lesson, system, tools })
}

/// lab-library.js lines: a text file's lines, a trailing \r dropped from each.
fn lines(file: &Path) -> Result<Vec<String>, String> {
    let b = std::fs::read(file).map_err(|e| e.to_string())?;
    let t = String::from_utf8_lossy(&b);
    let mut parts: Vec<String> = t.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect();
    if parts.last().is_some_and(String::is_empty) {
        parts.pop();
    }
    Ok(parts)
}

/// rowsOf: a .json file's list (itself, its data, its rows' row), or a .jsonl file's lines (a line that isn't JSON
/// is a row of null).
fn rows_of(file: &Path) -> Result<Vec<Value>, String> {
    let name = file.to_string_lossy().to_lowercase();
    if name.ends_with(".json") {
        if std::fs::metadata(file).map(|m| m.len()).unwrap_or(0) > JSON_MAX_BYTES {
            return Err("That .json file is too big to read in one go. Save it as .jsonl (one lesson a line) and add that.".into());
        }
        let b = std::fs::read(file).map_err(|e| e.to_string())?;
        let t = String::from_utf8_lossy(&b);
        // JSON.parse's SyntaxError: V8's words for a file that ends too soon; other faults in Rust's words.
        let mut all: Value = serde_json::from_str(t.strip_prefix('\u{feff}').unwrap_or(&t)).map_err(|e| if e.is_eof() { "Unexpected end of JSON input".to_string() } else { format!("Unexpected token in JSON ({e})") })?;
        js::normalize(&mut all);
        return Ok(match &all {
            Value::Array(a) => a.clone(),
            _ => match (get(&all, "data"), get(&all, "rows")) {
                (Some(Value::Array(d)), _) => d.clone(),
                (_, Some(Value::Array(r))) => r.iter().map(|x| get(x, "row").filter(|v| truthy(Some(v))).cloned().unwrap_or_else(|| x.clone())).collect(),
                _ => vec![all.clone()],
            },
        });
    }
    let mut out = vec![];
    for l in lines(file)? {
        if js::trim(&l).is_empty() {
            continue;
        }
        let l = l.strip_prefix('\u{feff}').unwrap_or(&l);
        out.push(serde_json::from_str::<Value>(l).map(|mut v| {
            js::normalize(&mut v);
            v
        }).unwrap_or(Value::Null));
    }
    Ok(out)
}

/// What a new set came out as.
pub struct Added {
    pub id: String,
    pub dir: PathBuf,
    pub name: String,
    pub count: usize,
    pub skipped: usize,
}

/// addLessonSet: a file made into a new set folder (lessons.jsonl, toolsets.json, added.json, then parts.json). Rows
/// that are an earlier step of a longer conversation in the same file are dropped.
pub fn add_lesson_set(root: &Path, from: &str, name: &str, source: &str, license: &str, link: &str, now: f64) -> Result<Added, String> {
    let fp = PathBuf::from(from);
    if from.is_empty() || !js::exists(&fp) {
        return Err("That lesson file isn't there.".into());
    }
    let low = from.to_lowercase();
    if !(low.ends_with(".jsonl") || low.ends_with(".json")) {
        return Err("The Lab reads .jsonl and .json lesson files. Save a .parquet or .csv set as .jsonl first.".into());
    }
    if std::fs::metadata(&fp).map(|m| m.len()).unwrap_or(0) > ADD_MAX_BYTES {
        return Err("That lesson file is bigger than 2 GB.".into());
    }
    let base = fp.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = match base.rfind('.') {
        Some(i) => base[..i].to_string(),
        None => base.clone(),
    };
    let nm = [clean(name, 60), clean(&stem, 60)].into_iter().find(|s| !s.is_empty()).unwrap_or_else(|| "Added lessons".into());
    let pid = part_id(&nm);
    let mut slug = format!("added-{}", js::slice(&pid, 40));
    let mut i = 2;
    while root.join(&slug).exists() {
        slug = format!("added-{}-{i}", js::slice(&pid, 36));
        i += 1;
    }
    let src = Some(clean(source, 120)).filter(|s| !s.is_empty()).unwrap_or_else(|| nm.clone());
    let mut sets = Map::new();
    let mut best: Vec<Map<String, Value>> = vec![];
    let mut at: HashMap<String, usize> = HashMap::new();
    let (mut rows, mut skipped) = (0usize, 0usize);
    for row in rows_of(&fp)? {
        rows += 1;
        if rows > ADD_MAX_LESSONS * 4 {
            break;
        }
        let Some(mut c) = convert_row(&row) else {
            skipped += 1;
            continue;
        };
        let key = format!("{slug}-{}", hash(&format!("{}\0{}", c.system, compact(&c.tools)), 10));
        sets.entry(key.clone()).or_insert_with(|| json!({ "system": c.system, "tools": c.tools }));
        let mut msgs = c.lesson.get("messages").and_then(Value::as_array).cloned().unwrap_or_default();
        for m in msgs.iter_mut() {
            if m["role"] == "assistant" {
                m["set"] = json!(key);
            }
        }
        let n = msgs.len();
        let first_user = msgs.iter().find(|m| m["role"] == "user").map(|m| js::string_or_empty(m.get("content"))).unwrap_or_default();
        let first_answer = msgs.iter().find(|m| m["role"] == "assistant").cloned();
        let fa_content = first_answer.as_ref().map(|a| js::string_or_empty(a.get("content"))).unwrap_or_default();
        let fa_calls = first_answer.as_ref().and_then(|a| a.get("tool_calls")).filter(|v| truthy(Some(v))).cloned().unwrap_or(json!([]));
        c.lesson.insert("messages".into(), Value::Array(msgs));
        let k = hash(&format!("{key}\0{first_user}\0{fa_content}\0{}", compact(&fa_calls)), 16);
        match at.get(&k) {
            None => {
                at.insert(k, best.len());
                best.push(c.lesson);
            }
            Some(&i) => {
                let prev_n = best[i].get("messages").and_then(Value::as_array).map_or(0, Vec::len);
                skipped += 1;
                if n > prev_n {
                    best[i] = c.lesson; // Map.set keeps the key where it first came
                }
            }
        }
        if best.len() >= ADD_MAX_LESSONS {
            break;
        }
    }
    if best.is_empty() {
        return Err("No lessons in that file could be read: it needs a question and an answer in each row (chat messages, instruction and output, prompt and response, or question and answer).".into());
    }
    let dir = root.join(&slug);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out: Vec<String> = best
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let mut o = Map::new();
            o.insert("idea".into(), json!(format!("{slug}-{i}")));
            for k in ["category", "effort"] {
                if let Some(v) = l.get(k).filter(|v| truthy(Some(v))) {
                    o.insert(k.into(), v.clone());
                }
            }
            o.insert("source".into(), l.get("source").filter(|v| truthy(Some(v))).cloned().unwrap_or_else(|| json!(src)));
            o.insert("think".into(), l.get("think").cloned().unwrap_or(Value::Null));
            o.insert("messages".into(), l.get("messages").cloned().unwrap_or(Value::Null));
            compact(&Value::Object(o))
        })
        .collect();
    std::fs::write(dir.join("lessons.jsonl"), format!("{}\n", out.join("\n"))).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("toolsets.json"), compact(&Value::Object(sets))).map_err(|e| e.to_string())?;
    let lic = clean(license, 60);
    let added = json!({ "name": nm, "source": src, "license": lic, "link": clean(link, 400), "at": js::iso_time(now), "count": best.len(), "skipped": skipped, "privateOnly": lic.is_empty() });
    std::fs::write(dir.join("added.json"), spaced(&added, 1)).map_err(|e| e.to_string())?;
    analyze(&dir, true)?;
    Ok(Added { id: slug, dir, name: nm, count: best.len(), skipped })
}

/// downloadHfLessons: one .jsonl or .json file of a dataset, into `to`, 2 GB at most.
fn download_hf_lessons(b: &Brain, repo: &str, file: &str, revision: &str, to: &Path, token: &str) -> Result<u64, String> {
    if !(file.to_lowercase().ends_with(".jsonl") || file.to_lowercase().ends_with(".json")) {
        return Err("Name one .jsonl or .json file in the set, like owner/name:data/train.jsonl. Sets kept only as .parquet can be named in a Forge plan instead; they're brought in when the run starts.".into());
    }
    let rev = if revision.is_empty() { "main" } else { revision };
    let url = format!("https://huggingface.co/datasets/{repo}/resolve/{}/{}", encode_uri_component(rev), file.split('/').map(encode_uri_component).collect::<Vec<_>>().join("/"));
    let mut res = get_follow(b.fetch.as_ref(), &url, token, &Cut::new())?;
    if !(200..300).contains(&res.status) {
        return Err(match res.status {
            401 | 403 => "That set is private or gated. Accept its terms on Hugging Face, and put your HF_TOKEN in Bob's environment.".into(),
            404 => "That file isn't in the set. Check its name on the set's Files page.".into(),
            s => format!("Hugging Face said {s}."),
        });
    }
    if let Some(d) = to.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let mut f = std::fs::File::create(to).map_err(|e| e.to_string())?;
    let mut got = 0u64;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = res.body.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        got += n as u64;
        if got > ADD_MAX_BYTES {
            return Err("That lesson file is bigger than 2 GB.".into());
        }
        f.write_all(&buf[..n]).map_err(|e| e.to_string())?;
    }
    Ok(got)
}

/// addLibrarySet: a full path here, or a Hugging Face set and file. A set from Hugging Face keeps its card's licence.
pub fn add_library_set(b: &Brain, from: &str, name: &str) -> Result<Value, String> {
    let cfg = b.cfg();
    let root = lab_dir(&cfg).join("lessons");
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let t = js::trim(from);
    let t = t.strip_prefix('"').unwrap_or(t);
    let t = t.strip_suffix('"').unwrap_or(t);
    let mut r = js::slice(t, 400);
    if r.starts_with("~/") || r.starts_with("~\\") {
        r = js::ps(&js::join(&b.machine.home_dir, &[&r[2..]]));
    }
    if r.is_empty() {
        return Err("Say where the lessons are: a full path to a .jsonl or .json file, or a Hugging Face set and file.".into());
    }
    let drive = r.len() >= 3 && r.as_bytes()[0].is_ascii_alphabetic() && r.as_bytes()[1] == b':' && matches!(r.as_bytes()[2], b'/' | b'\\');
    let now = js::now_ms().floor();
    if js::is_abs(&r) || drive {
        let p = Path::new(&r);
        let base = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let stem = match base.rfind('.') {
            Some(i) => base[..i].to_string(),
            None => base,
        };
        let a = add_lesson_set(&root, &r, name, &stem, "", "", now)?;
        return Ok(json!({ "id": a.id, "name": a.name, "count": a.count, "skipped": a.skipped, "license": "" }));
    }
    let low = r.to_lowercase();
    let asked = if low.starts_with("hf:") || low.starts_with("http:") || low.starts_with("https:") || low.starts_with("datasets/") { r.clone() } else { format!("hf:datasets/{r}") };
    let hf = parse_hf_ref(&asked, "dataset")?.filter(|h| h["kind"] == "dataset").ok_or("That isn't a full path or a Hugging Face set. A set looks like owner/name:file.jsonl, or a huggingface.co link to the file.")?;
    let token = key_value(b, &cfg, "HF_TOKEN");
    let card = hf_lookup(b.fetch.as_ref(), &hf, &token);
    if card.get("ok") == Some(&json!(false)) {
        let e = js::string_or_empty(card.get("error"));
        return Err(if e.is_empty() { "Hugging Face couldn't find that set.".into() } else { e });
    }
    let file = js::string(hf.get("file"));
    let repo = js::string(hf.get("repo"));
    let ext = {
        let f = if file.is_empty() { ".jsonl".to_string() } else { file.clone() };
        let base = f.rsplit('/').next().unwrap_or("").to_string();
        match base.rfind('.') {
            Some(i) if i > 0 => base[i..].to_string(),
            _ => String::new(),
        }
    };
    let tmp = lab_dir(&cfg).join("downloads").join(format!("lessons-{}{ext}", js::now_ms().floor() as u64));
    let res = (|| {
        download_hf_lessons(b, &repo, &file, &js::string_or_empty(hf.get("revision")), &tmp, &token)?;
        let lic: String = js::string_or_empty(card.get("license")).chars().filter(|c| js::word(*c) || matches!(c, '.' | '+' | '-')).collect();
        let lic = js::slice(&lic, 60);
        let nm = if name.is_empty() { repo.split('/').nth(1).unwrap_or("").to_string() } else { name.to_string() };
        let a = add_lesson_set(&root, &js::ps(&tmp), &nm, &repo, &lic, &format!("https://huggingface.co/datasets/{repo}"), now)?;
        Ok(json!({ "id": a.id, "name": a.name, "count": a.count, "skipped": a.skipped, "license": lic }))
    })();
    let _ = std::fs::remove_file(&tmp);
    res
}

/// POST /api/lab/library/add { from, name }.
pub fn library_add(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let from = js::string_or_empty(get(&bd, "from"));
    let name = js::slice(&js::string_or_empty(get(&bd, "name")), 60);
    match add_library_set(b, &from, &name) {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_of_every_shape() {
        let r = convert_row(&json!({ "conversations": [{ "from": "system", "value": "Be kind." }, { "from": "human", "value": "Hi" }, { "from": "gpt", "value": "<think> hm </think>\nHello", "tool_calls": [{ "function": { "name": "f", "arguments": { "a": 1 } } }, { "name": "" }] }], "tools": "[{\"x\":1}]", "category": "Chat\nthings", "teacher": "Big" })).unwrap();
        assert_eq!(r.system, "Be kind.");
        assert_eq!(r.tools, json!([{ "x": 1 }]));
        assert_eq!(Value::Object(r.lesson), json!({ "messages": [{ "role": "user", "content": "Hi" }, { "role": "assistant", "content": "Hello", "reasoning": "hm", "tool_calls": [{ "type": "function", "function": { "name": "f", "arguments": "{\"a\":1}" }, "id": "call-0" }] }], "think": true, "category": "Chat things", "source": "Big" }));
        let r = convert_row(&json!({ "instruction": "Add", "input": "2 and 2", "output": [{ "type": "text", "text": "4" }, "!"], "system": 5 })).unwrap();
        assert_eq!(r.system, "5");
        assert_eq!(r.lesson["messages"], json!([{ "role": "user", "content": "Add\n\n2 and 2" }, { "role": "assistant", "content": "4!" }]));
        assert!(convert_row(&json!({ "prompt": "x", "chosen": ["no"] })).is_none());
        assert!(convert_row(&json!({ "row_json": "null" })).is_none());
        let r = convert_row(&json!({ "row_json": "{\"question\":\"q\",\"answer\":\"a\"}", "first_source_dataset": "set/x" })).unwrap();
        assert_eq!(r.lesson["source"], "set/x");
        let r = convert_row(&json!({ "messages": [{ "role": "constructor", "content": "?" }, { "role": "user", "content": "q" }, { "role": "assistant", "content": "a" }] })).unwrap();
        assert_eq!(r.lesson["messages"][0], json!({ "content": "?" }));
        assert!(convert_row(&json!({ "messages": [{ "role": "user", "content": "q" }, { "role": "assistant", "content": "  " }] })).is_none());
        assert!(convert_row(&json!("text")).is_none());
    }
}
