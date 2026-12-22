// Lab 2c, the lesson builder's survey (stage A of the preview): the owner's files read in place and counted, with no
// teacher. Ports lab-build-read.js (the readers: text, Markdown, web pages, chat logs, and documents through
// LibreOffice), lab-build-scan.js (the held-back net, the fingerprint, the survey and the plain-words box) and
// lab-lesson-jobs.js surveyBuild, with office.js officeJob for the documents.
//
// POST /api/lab/build/survey, group "lab-jobs", on this computer only. Files are read and never copied or written;
// nothing here touches the network. LibreOffice reads through `Outside::start`, running Bob's own office-uno.py
// (Lightsmith doesn't ship one) with LibreOffice's Python, one document at a time, as Node does.
//
// The JavaScript patterns are Bob's, run through agent/jsre.rs, with `\s` spelled out as JavaScript's own set of
// spaces (`js_s`), so they match what his match.

use crate::agent::jsre;
use crate::js::{self, get, truthy};
use crate::lab_plans::{clean_build, form_of, CleanBuild};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const TEXT_EXT: [&str; 5] = ["txt", "md", "markdown", "html", "htm"];
pub const OFFICE_EXT: [&str; 6] = ["docx", "doc", "odt", "rtf", "epub", "pdf"];
pub const CHAT_EXT: [&str; 2] = ["json", "jsonl"];
const SHEETS: [&str; 6] = ["xls", "xlsx", "xlsm", "ods", "csv", "tsv"];
const CODE: [&str; 16] = ["js", "mjs", "ts", "py", "c", "cpp", "h", "hpp", "rs", "kt", "java", "cs", "go", "sh", "ps1", "bat"];
const PICTURES: [&str; 8] = ["png", "jpg", "jpeg", "bmp", "gif", "tif", "tiff", "webp"];
const SOUND: [&str; 15] = ["mp3", "wav", "ogg", "flac", "m4a", "aac", "opus", "wma", "mp4", "mkv", "webm", "mov", "avi", "wmv", "m4v"];
pub const MAX_FILES: usize = 5000;
/// One file bigger than this is skipped, not read.
pub const MAX_BYTES: u64 = 50 * 1024 * 1024;
const WORDS_MIN: usize = 300;
const WORDS_MAX: usize = 600;
/// A passage under this many words is too thin to learn from.
const WORDS_LEAST: usize = 40;
const SKIP_DIRS: [&str; 8] = ["node_modules", ".git", ".svn", "__pycache__", "$recycle.bin", "system volume information", "appdata", ".cache"];
/// Documents read through LibreOffice in one survey; the rest are counted by size.
const OFFICE_READ_MAX: usize = 40;

/// KIND_WORDS: what the survey calls each kind.
fn kind_words(k: &str) -> Option<&'static str> {
    Some(match k {
        "text" => "text document",
        "office" => "document",
        "chat" => "chat log",
        "sheets" => "spreadsheet (later)",
        "code" => "code (later)",
        "pictures" => "picture (later)",
        "sound" => "sound or video (later)",
        "other" => "other",
        _ => return None,
    })
}

/// JavaScript's `\s`: its spaces and line ends (U+FEFF in, U+0085 out), which Rust's `\s` doesn't quite share.
const JS_SPACE: &str = r"\t\n\u000b\f\r \u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000\ufeff";

/// A JS pattern source with `\s` (and `[\s\S]`) spelled out, for jsre.
fn js_s(src: &str) -> String {
    src.replace(r"[\s\S]", r"[\u0000-\u{10ffff}]").replace(r"\s", &format!("[{JS_SPACE}]"))
}

fn re_replace(src: &str, flags: &str, text: &str, with: &str) -> String {
    jsre::replace(&js_s(src), flags, text, with)
}

/// office.js extOf: path.extname without its dot, in lower case.
pub fn ext_of(p: &str) -> String {
    let name = crate::lab_plans::basename(p);
    match name.rfind('.') {
        Some(i) if i > 0 => name[i + 1..].to_lowercase(),
        _ => String::new(),
    }
}

/// classify: 'text', 'office', 'chat', a later kind, or 'other'.
pub fn classify(file: &str) -> &'static str {
    let ext = ext_of(file);
    let e = ext.as_str();
    if TEXT_EXT.contains(&e) {
        "text"
    } else if OFFICE_EXT.contains(&e) {
        "office"
    } else if CHAT_EXT.contains(&e) {
        "chat"
    } else if SHEETS.contains(&e) {
        "sheets"
    } else if CODE.contains(&e) {
        "code"
    } else if PICTURES.contains(&e) {
        "pictures"
    } else if SOUND.contains(&e) {
        "sound"
    } else {
        "other"
    }
}

// ---------------------------------------------------------------- the files

/// One file the survey found.
pub struct Found {
    pub path: PathBuf,
    pub name: String,
    pub kind: &'static str,
    pub bytes: u64,
    pub skill: String,
}

/// listFiles: every file under the picked files and folders. Hidden, Office lock (~$) and system folders are skipped,
/// twelve folders deep at most, MAX_FILES in all (`over` says more were there). A folder's entries are taken in name
/// order off Windows, as libuv's scandir sorts them, and in the order Windows gives them there.
pub fn list_files(roots: &[String]) -> (Vec<Found>, bool) {
    struct St {
        out: Vec<Found>,
        seen: HashSet<String>,
        over: bool,
    }
    fn add(st: &mut St, file: PathBuf) {
        if st.out.len() >= MAX_FILES {
            st.over = true;
            return;
        }
        let key = js::ps(&file).to_lowercase();
        if !st.seen.insert(key) {
            return;
        }
        let Ok(meta) = std::fs::metadata(&file) else { return };
        if !meta.is_file() {
            return;
        }
        let shown = js::ps(&file);
        st.out.push(Found { name: crate::lab_plans::basename(&shown), kind: classify(&shown), bytes: meta.len(), path: file, skill: String::new() });
    }
    fn walk(st: &mut St, dir: &Path, depth: u32) {
        if depth > 12 || st.out.len() >= MAX_FILES {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        #[allow(unused_mut)]
        let mut ents: Vec<_> = rd.flatten().collect();
        #[cfg(not(windows))]
        ents.sort_by_key(|e| e.file_name());
        for e in ents {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || name.starts_with("~$") {
                continue;
            }
            let p = dir.join(&name);
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if !SKIP_DIRS.contains(&name.to_lowercase().as_str()) {
                    walk(st, &p, depth + 1);
                }
            } else if ft.is_file() {
                add(st, p);
            }
        }
    }
    let mut st = St { out: vec![], seen: HashSet::new(), over: false };
    for r in roots {
        let Ok(meta) = std::fs::metadata(r) else { continue };
        if meta.is_dir() {
            walk(&mut st, Path::new(r), 0);
        } else {
            add(&mut st, PathBuf::from(r));
        }
    }
    (st.out, st.over)
}

/// Whether `item` holds `file`: part by part, in lower case. (Node tests the lower-case text's start, so a folder
/// "notes" would also hold "notes2/x"; every file comes from an item that holds it and is longer, so the skill
/// picked is the same.)
fn holds(item: &str, file: &Path) -> bool {
    let parts = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>();
    let (a, b) = (parts(Path::new(item)), parts(file));
    a.len() <= b.len() && a.iter().zip(&b).all(|(x, y)| x == y)
}

/// expandItems: the picked items opened up, each file carrying the skill of the longest item that holds it.
pub fn expand_items(items: &[(String, String)]) -> (Vec<Found>, bool) {
    let roots: Vec<String> = items.iter().map(|(p, _)| p.clone()).collect();
    let (mut files, over) = list_files(&roots);
    for f in &mut files {
        let mut best: Option<&(String, String)> = None;
        for i in items.iter().filter(|i| holds(&i.0, &f.path)) {
            if best.is_none_or(|b| js::len16(&i.0) > js::len16(&b.0)) {
                best = Some(i);
            }
        }
        f.skill = best.map(|b| b.1.clone()).unwrap_or_else(|| "My files".into());
    }
    (files, over)
}

// ---------------------------------------------------------------- passages

/// `String(s).trim().split(/\s+/).filter(Boolean).length`.
pub fn words(s: &str) -> usize {
    s.split(js::is_js_space).filter(|w| !w.is_empty()).count()
}

/// stripHtml: a web page's words, paragraph breaks kept.
pub fn strip_html(html: &str) -> String {
    let mut s = re_replace(r"<(script|style)[\s\S]*?<\/\1>", "gi", html, " ");
    s = re_replace(r"<br\s*\/?>|<\/(p|div|h\d|li|tr|section|article)>", "gi", &s, "\n\n");
    s = re_replace(r"<[^>]+>", "g", &s, " ");
    for (from, to) in [("&nbsp;", " "), ("&amp;", "&"), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'")] {
        s = s.replace(from, to);
    }
    s = re_replace(r"[ \t]+", "g", &s, " ");
    s = re_replace(r"\n[ \t]+", "g", &s, "\n");
    s = re_replace(r"\n{3,}", "g", &s, "\n\n");
    js::trim(&s).to_string()
}

/// stripMarkdown: badges, link targets and HTML comments taken out; the words stay.
pub fn strip_markdown(md: &str) -> String {
    let mut s = re_replace(r"<!--[\s\S]*?-->", "g", md, "");
    s = re_replace(r"!\[[^\]]*\]\([^)]*\)", "g", &s, "");
    s = jsre::replace_js(&js_s(r"\[([^\]]+)\]\([^)]*\)"), "g", &s, "$1");
    s = re_replace(r"^#{1,6}\s+", "gm", &s, "");
    s = re_replace(r"[*_`]{1,3}", "g", &s, "");
    js::trim(&s).to_string()
}

/// isProse: at least six of every ten tokens are plain words (a log, a table or a dump of numbers isn't).
pub fn is_prose(text: &str) -> bool {
    let toks: Vec<&str> = text.split(js::is_js_space).filter(|w| !w.is_empty()).collect();
    if toks.len() < 8 {
        return false;
    }
    let src = "^[\\p{L}'\\u2019-]+[.,;:!?)\"\\u201d]*$|^[(\"\\u201c]?[\\p{L}'\\u2019-]+$";
    let wordy = toks.iter().filter(|t| jsre::test(src, "u", t)).count();
    wordy as f64 / toks.len() as f64 >= 0.6
}

/// A passage: its text, the paragraph it starts at, its words, and whether it is prose (None for a passage only
/// estimated from a document's size, which Node leaves undefined).
#[derive(Clone, Debug, PartialEq)]
pub struct Passage {
    pub text: String,
    pub at: usize,
    pub words: usize,
    pub prose: Option<bool>,
}

/// `text.split(re)` for a pattern that never matches empty.
fn split_re(src: &str, text: &str) -> Vec<String> {
    let re = jsre::js(&js_s(src), "");
    let mut out = vec![];
    let mut last = 0;
    for m in re.find_iter(text).flatten() {
        out.push(text[last..m.start()].to_string());
        last = m.end();
    }
    out.push(text[last..].to_string());
    out
}

/// chunk: passages of WORDS_MIN to WORDS_MAX words, cut at paragraph breaks (then at sentences when one paragraph
/// is too long). Node's quirks kept: after a paragraph is added, the "full" test adds that paragraph's words a second
/// time, and a thin tail joins the passage before it.
pub fn chunk(text: &str) -> Vec<Passage> {
    let (min, max, least) = (WORDS_MIN, WORDS_MAX, WORDS_LEAST);
    let paras: Vec<String> = split_re(r"\n\s*\n", &text.replace("\r\n", "\n")).iter().map(|p| js::trim(&js::squash_space(p)).to_string()).filter(|p| !p.is_empty()).collect();
    let mut out: Vec<Passage> = vec![];
    let mut cur: Vec<String> = vec![];
    let (mut n, mut at, mut start_at) = (0usize, 1usize, 1usize);
    let flush = |out: &mut Vec<Passage>, cur: &mut Vec<String>, n: &mut usize, start_at: &mut usize, at: usize| {
        if *n >= least {
            out.push(Passage { text: cur.join("\n\n"), at: *start_at, words: *n, prose: None });
        }
        cur.clear();
        *n = 0;
        *start_at = at;
    };
    for p in &paras {
        let w = words(p);
        if w > max {
            if n > 0 {
                flush(&mut out, &mut cur, &mut n, &mut start_at, at);
            }
            let found = jsre::all(&js_s(r#"[^.!?]+[.!?]+["')\]]*\s*|[^.!?]+$"#), "g", p);
            let sents: Vec<String> = if found.is_empty() { vec![p.clone()] } else { found.into_iter().filter_map(|m| m[0].as_ref().map(|x| x.1.clone())).collect() };
            let mut piece: Vec<String> = vec![];
            let mut pn = 0usize;
            for s in sents {
                let sw = words(&s);
                if pn + sw > max && pn >= least {
                    out.push(Passage { text: js::trim(&piece.join("")).to_string(), at, words: pn, prose: None });
                    piece.clear();
                    pn = 0;
                }
                piece.push(s);
                pn += sw;
            }
            if pn >= least || (pn > 0 && out.is_empty()) {
                out.push(Passage { text: js::trim(&piece.join("")).to_string(), at, words: pn, prose: None });
            }
            at += 1;
            start_at = at;
            continue;
        }
        if n + w > max && n >= min {
            flush(&mut out, &mut cur, &mut n, &mut start_at, at);
        }
        cur.push(p.clone());
        n += w;
        at += 1;
        if n >= min && n + w > max {
            flush(&mut out, &mut cur, &mut n, &mut start_at, at);
        }
    }
    if n > 0 {
        if n >= least {
            flush(&mut out, &mut cur, &mut n, &mut start_at, at);
        } else if let Some(last) = out.last_mut() {
            last.text += &format!("\n\n{}", cur.join("\n\n"));
            last.words += n;
        } else if n >= 15 {
            out.push(Passage { text: cur.join("\n\n"), at: start_at, words: n, prose: None });
        }
    }
    for o in &mut out {
        o.prose = Some(is_prose(&o.text));
    }
    out
}

// ---------------------------------------------------------------- chat logs

/// An exchange: what the person said and what came back.
#[derive(Clone, Debug, PartialEq)]
pub struct Exchange {
    pub user: String,
    pub assistant: String,
    /// The answer was marked good (a thumbs-up in Bob's own chats); the lesson builder takes these first.
    pub up: bool,
    /// Where it came from: "bob" (Bob's own chats) or "other".
    pub who: &'static str,
}

pub(crate) struct Turn {
    pub(crate) role: String,
    pub(crate) text: String,
    pub(crate) up: bool,
    /// The turn's time as the export wrote it (seconds, milliseconds or a date), for Bring in chats (chat_memory).
    pub(crate) at: Value,
}

/// `String(s ?? '').replace(/\r\n/g, '\n').trim()`.
pub(crate) fn clean(v: Option<&Value>) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        x => js::string(x),
    };
    js::trim(&s.replace("\r\n", "\n")).to_string()
}

/// `a || b || ''` on values.
fn or_empty<'a>(a: Option<&'a Value>, b: Option<&'a Value>) -> Value {
    if truthy(a) {
        a.cloned().unwrap_or(Value::Null)
    } else if truthy(b) {
        b.cloned().unwrap_or(Value::Null)
    } else {
        json!("")
    }
}

/// textOf: a message's content as text (a string, a list of parts, or an object with text or content).
pub(crate) fn text_of(c: Option<&Value>) -> Value {
    match c {
        Some(Value::String(s)) => json!(s),
        Some(Value::Array(a)) => json!(a
            .iter()
            .map(|x| match x {
                Value::String(s) => s.clone(),
                _ => js::string(Some(&or_empty(get(x, "text"), get(x, "content")))),
            })
            .collect::<Vec<_>>()
            .join("\n")),
        Some(x) => or_empty(get(x, "text"), get(x, "content")),
        None => json!(""),
    }
}

/// `obj[key]`: an object's member, or an array's element by its index.
fn member<'a>(v: &'a Value, key: &Value) -> Option<&'a Value> {
    let k = js::string(Some(key));
    match v {
        Value::Object(o) => o.get(&k),
        Value::Array(a) => {
            let idx = (!k.is_empty() && (k == "0" || !k.starts_with('0')) && k.bytes().all(|b| b.is_ascii_digit())).then(|| k.parse::<usize>().ok()).flatten();
            idx.and_then(|i| a.get(i))
        }
        _ => None,
    }
}

/// `x.role === 'user' || x.role === 'assistant'`.
fn role_of(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).filter(|r| *r == "user" || *r == "assistant").map(str::to_string)
}

/// Walks `start` back through each node's `up` member to the top, the top first (a branch the export last saw).
fn branch<'a>(nodes: &'a Value, start: &Value, up: &str) -> Vec<&'a Value> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<&Value> = vec![];
    let mut id = start.clone();
    while truthy(Some(&id)) {
        let Some(node) = member(nodes, &id).filter(|n| truthy(Some(n))) else { break };
        if !seen.insert(id.to_string()) {
            break;
        }
        out.insert(0, node);
        id = get(node, up).cloned().unwrap_or(Value::Null);
    }
    out
}

/// Object.values, in JavaScript's key order (keys that are numbers first).
fn values_of(v: &Value) -> Vec<Value> {
    match v {
        Value::Object(_) => {
            let mut c = v.clone();
            js::normalize(&mut c);
            c.as_object().map(|o| o.values().cloned().collect()).unwrap_or_default()
        }
        Value::Array(a) => a.clone(),
        _ => vec![],
    }
}

/// chatGptTurns: ChatGPT's export, one conversation's mapping tree.
pub(crate) fn chatgpt_turns(c: &Value) -> Vec<Turn> {
    let Some(mapping) = get(c, "mapping").filter(|m| truthy(Some(m))) else { return vec![] };
    let cn = get(c, "current_node").cloned().unwrap_or(Value::Null);
    let nodes: Vec<Value> = if truthy(Some(&cn)) && truthy(member(mapping, &cn)) {
        branch(mapping, &cn, "parent").into_iter().cloned().collect()
    } else {
        let mut v = values_of(mapping);
        let t = |n: &Value| {
            let x = js::at(n, &["message", "create_time"]);
            if truthy(x) {
                js::number(x)
            } else {
                0.0
            }
        };
        v.sort_by(|a, b| (t(a) - t(b)).partial_cmp(&0.0).unwrap_or(std::cmp::Ordering::Equal));
        v
    };
    nodes
        .iter()
        .filter(|n| truthy(js::at(n, &["message", "author", "role"])) && truthy(js::at(n, &["message", "content"])) && !truthy(js::at(n, &["message", "metadata", "is_visually_hidden_from_conversation"])))
        .filter_map(|n| {
            let content = js::at(n, &["message", "content"]).unwrap_or(&Value::Null);
            let parts = match get(content, "parts") {
                Some(Value::Array(a)) => a.iter().map(|p| if let Value::String(s) = p { s.clone() } else { js::string(Some(&or_empty(get(p, "text"), None))) }).collect::<Vec<_>>().join("\n"),
                _ => String::new(),
            };
            let text = if !parts.is_empty() { clean(Some(&json!(parts))) } else { clean(Some(&or_empty(get(content, "text"), None))) };
            let role = role_of(js::at(n, &["message", "author", "role"]))?;
            let at = js::at(n, &["message", "create_time"]).cloned().unwrap_or(Value::Null);
            (!text.is_empty()).then_some(Turn { role, text, up: false, at })
        })
        .collect()
}

/// claudeTurns: Claude's export, one conversation's chat_messages.
pub(crate) fn claude_turns(c: &Value) -> Vec<Turn> {
    let Some(Value::Array(list)) = get(c, "chat_messages") else { return vec![] };
    list.iter()
        .filter_map(|m| {
            let role = match get(m, "sender").and_then(Value::as_str) {
                Some("human") => "user",
                Some("assistant") => "assistant",
                _ => return None,
            };
            let text = if truthy(get(m, "text")) {
                clean(get(m, "text"))
            } else {
                match get(m, "content") {
                    Some(Value::Array(a)) => {
                        let kept: Vec<Value> = a.iter().filter(|x| !truthy(get(x, "type")) || get(x, "type") == Some(&json!("text"))).cloned().collect();
                        clean(Some(&text_of(Some(&Value::Array(kept)))))
                    }
                    Some(x) if truthy(Some(x)) => clean(Some(&text_of(Some(x)))),
                    _ => String::new(),
                }
            };
            (!text.is_empty()).then(|| Turn { role: role.into(), text, up: false, at: get(m, "created_at").cloned().unwrap_or(Value::Null) })
        })
        .collect()
}

/// owChat: an Open WebUI conversation's chat (or the conversation itself).
pub(crate) fn ow_chat(c: &Value) -> &Value {
    match get(c, "chat") {
        Some(x @ (Value::Object(_) | Value::Array(_))) => x,
        _ => c,
    }
}

pub(crate) fn is_open_webui(c: &Value) -> bool {
    let x = ow_chat(c);
    truthy(Some(x)) && (truthy(js::at(x, &["history", "messages"])) || (truthy(get(c, "chat")) && matches!(get(x, "messages"), Some(Value::Array(_)))))
}

/// openWebUiTurns: Open WebUI's export, one conversation.
pub(crate) fn open_webui_turns(c: &Value) -> Vec<Turn> {
    let x = ow_chat(c);
    let h = get(x, "history");
    let msgs = h.and_then(|h| get(h, "messages"));
    let cur = h.and_then(|h| get(h, "currentId"));
    let list: Vec<Value> = match (msgs, cur) {
        (Some(ms), Some(id)) if truthy(Some(ms)) && truthy(Some(id)) && truthy(member(ms, id)) => branch(ms, id, "parentId").into_iter().cloned().collect(),
        _ => match get(x, "messages") {
            Some(Value::Array(a)) => a.clone(),
            _ => vec![],
        },
    };
    list.iter()
        .filter_map(|m| {
            let role = role_of(get(m, "role"))?;
            let text = clean(Some(&text_of(get(m, "content"))));
            (!text.is_empty()).then_some(Turn { role, text, up: false, at: get(m, "timestamp").cloned().unwrap_or(Value::Null) })
        })
        .collect()
}

/// user, assistant, user, assistant ... into exchanges. A run of the same role is joined.
fn pair_up(turns: Vec<Turn>, who: &'static str) -> Vec<Exchange> {
    let mut out = vec![];
    let mut user: Option<String> = None;
    for t in turns {
        if t.text.is_empty() {
            continue;
        }
        if t.role == "user" {
            user = Some(match user {
                Some(u) => format!("{u}\n{}", t.text),
                None => t.text,
            });
        } else if let Some(u) = user.take() {
            out.push(Exchange { user: u, assistant: t.text, up: t.up, who });
        }
    }
    out.into_iter().filter(|x| words(&x.user) >= 1 && words(&x.assistant) >= 3).collect()
}

fn as_list(json: &Value, has: &str) -> Option<Vec<Value>> {
    match json {
        Value::Array(a) => Some(a.clone()),
        j if truthy(get(j, has)) => Some(vec![j.clone()]),
        _ => None,
    }
}

fn parse_chatgpt(json: &Value) -> Option<Vec<Exchange>> {
    let convs = as_list(json, "mapping")?;
    if !convs.iter().any(|c| truthy(get(c, "mapping"))) {
        return None;
    }
    Some(convs.iter().flat_map(|c| pair_up(chatgpt_turns(c), "other")).collect())
}

fn parse_claude(json: &Value) -> Option<Vec<Exchange>> {
    let convs = as_list(json, "chat_messages")?;
    if !convs.iter().any(|c| matches!(get(c, "chat_messages"), Some(Value::Array(_)))) {
        return None;
    }
    Some(convs.iter().flat_map(|c| pair_up(claude_turns(c), "other")).collect())
}

fn parse_open_webui(json: &Value) -> Option<Vec<Exchange>> {
    let convs = match json {
        Value::Array(a) => a.clone(),
        Value::Object(_) => vec![json.clone()],
        _ => return None,
    };
    if !convs.iter().any(is_open_webui) {
        return None;
    }
    Some(convs.iter().filter(|c| is_open_webui(c)).flat_map(|c| pair_up(open_webui_turns(c), "other")).collect())
}

/// parseBob: Bob's own session file (a list of messages, or {messages}); tool turns are skipped.
fn parse_bob(json: &Value) -> Option<Vec<Exchange>> {
    let msgs = match json {
        Value::Array(a) => a,
        j => match get(j, "messages") {
            Some(Value::Array(a)) => a,
            _ => return None,
        },
    };
    if !msgs.iter().any(|m| truthy(Some(m)) && role_of(get(m, "role")).is_some()) {
        return None;
    }
    let turns = msgs
        .iter()
        .filter(|m| truthy(Some(m)) && !truthy(get(m, "tool_calls")))
        .filter_map(|m| {
            let role = role_of(get(m, "role"))?;
            let text = match get(m, "text") {
                Some(t) if role == "user" && !t.is_null() => clean(Some(t)),
                _ => clean(Some(&text_of(get(m, "content")))),
            };
            let up = get(m, "rating") == Some(&json!("up")) || get(m, "thumbs") == Some(&json!("up")) || get(m, "good") == Some(&json!(true));
            Some(Turn { role, text, up, at: Value::Null })
        })
        .collect();
    Some(pair_up(turns, "bob"))
}

fn parse_json_chat(j: &Value) -> Option<Vec<Exchange>> {
    parse_chatgpt(j).or_else(|| parse_claude(j)).or_else(|| parse_open_webui(j)).or_else(|| parse_bob(j))
}

/// transcriptTurns: most lines look like "Name: words"; the first speaker is the person, the second the assistant.
pub(crate) fn transcript_turns(text: &str) -> Option<Vec<Turn>> {
    let text = text.replace("\r\n", "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    let src = js_s(r"^(?:\[[^\]]{1,40}\]\s*)?([A-Za-z][\w .'-]{0,30}):\s+(.*)$");
    let tag = |l: &str| jsre::first(&src, "", l).map(|g| (g[1].as_ref().map(|x| x.1.clone()).unwrap_or_default(), g[2].as_ref().map(|x| x.1.clone()).unwrap_or_default()));
    let filled: Vec<&&str> = lines.iter().filter(|l| !js::trim(l).is_empty()).collect();
    let tagged = filled.iter().filter(|l| tag(l).is_some()).count();
    if filled.is_empty() || (tagged as f64) < 4f64.max(filled.len() as f64 * 0.6) {
        return None;
    }
    let mut names: Vec<String> = vec![];
    let mut turns: Vec<(String, String)> = vec![];
    for l in &lines {
        if let Some((who, said)) = tag(l) {
            if !names.contains(&who) {
                names.push(who.clone());
            }
            turns.push((who, js::trim(&said).to_string()));
        } else if !js::trim(l).is_empty() {
            if let Some(last) = turns.last_mut() {
                last.1 += &format!("\n{}", js::trim(l));
            }
        }
    }
    if names.len() < 2 {
        return None;
    }
    let (person, assistant) = (&names[0], &names[1]);
    Some(
        turns
            .into_iter()
            .filter(|(w, _)| w == person || w == assistant)
            .map(|(w, t)| Turn { role: if &w == person { "user".into() } else { "assistant".into() }, text: clean(Some(&json!(t))), up: false, at: Value::Null })
            .collect(),
    )
}

/// parseTranscript: a "Name: line" transcript's exchanges (an empty list still says it is one).
pub fn parse_transcript(text: &str) -> Option<Vec<Exchange>> {
    transcript_turns(text).map(|t| pair_up(t, "other"))
}

/// parseChat: a chat log in any of the shapes Bob knows. A .jsonl file holds one chat per line.
pub fn parse_chat(raw: &str, file: &str) -> Option<Vec<Exchange>> {
    if file.to_lowercase().ends_with(".jsonl") {
        let mut out = vec![];
        for line in raw.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)) {
            if js::trim(line).is_empty() {
                continue;
            }
            let Ok(j) = serde_json::from_str::<Value>(line) else { continue };
            if let Some(r) = parse_json_chat(&j) {
                out.extend(r);
            }
        }
        return (!out.is_empty()).then_some(out);
    }
    match serde_json::from_str::<Value>(raw) {
        Ok(j) if truthy(Some(&j)) => parse_json_chat(&j),
        _ => parse_transcript(raw),
    }
}

// ---------------------------------------------------------------- LibreOffice (office.js officeJob)

/// LibreOffice as the survey runs it: its program, its Python and its folder.
pub(crate) struct Office {
    pub soffice: String,
    pub python: String,
    pub name: String,
    pub dir: String,
}

/// office.js findOffice with its python: BOB_OFFICE_PYTHON beside BOB_SOFFICE, else a Python in the program folder,
/// a Mac's Resources/python, or the system's python3.
pub(crate) fn office_for(cfg: &Value, m: &crate::Machine) -> Option<Office> {
    let f = crate::setup::find_office(cfg, m)?;
    let win = m.os() == "win";
    let set = m.env("BOB_SOFFICE").is_some_and(|e| !e.is_empty() && js::exists(Path::new(e)));
    let python = if set {
        m.env("BOB_OFFICE_PYTHON").filter(|p| !p.is_empty()).map(str::to_string).unwrap_or_else(|| if win { "python.exe".into() } else { "python3".into() })
    } else {
        let dir = Path::new(&f.dir);
        let exists = |p: &Path| if f.where_ == "pc" { (m.outside_exists)(p) } else { js::exists(p) };
        let beside = ["python.exe", "python", "python3"].iter().map(|n| dir.join(n)).find(|p| exists(p));
        let mac = dir.parent().map(|c| c.join("Resources").join("python")).filter(|p| dir.ends_with(Path::new("Contents").join("MacOS")) && exists(p));
        match beside.or(mac) {
            Some(p) => js::ps(&p),
            None if win => "python.exe".into(),
            None if (m.outside_exists)(Path::new("/usr/bin/python3")) => "/usr/bin/python3".into(),
            None => "python3".into(),
        }
    };
    Some(Office { soffice: f.exe, python, name: f.name, dir: f.dir })
}

/// How long one document may take.
const OFFICE_TIMEOUT: Duration = Duration::from_secs(180);

/// officeJob: one job for Bob's office-uno.py, run with LibreOffice's Python, one at a time. Ok is its answer.
/// Node starts the helper in LibreOffice's program folder; `Outside::start` starts it in Lightsmith's own (PATH has
/// the program folder first on Windows, as in Node). That this is enough for LibreOffice's Python on Windows is
/// unproven in our lab, as we have yet to test.
pub(crate) fn office_job(b: &Brain, office: &Office, job: &Value) -> Result<Value, String> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let cfg = b.cfg();
    let m = &b.machine;
    let agent = js::string_or_empty(get(&cfg, "agentDir"));
    let profile = if agent.is_empty() { std::env::temp_dir() } else { PathBuf::from(agent) }.join("office-profile");
    crate::no_data_out::office_profile(&profile);
    let mut env: BTreeMap<String, String> = crate::lab_run::child_env(b).into_iter().collect();
    env.insert("BOB_SOFFICE".into(), office.soffice.clone());
    env.insert("BOB_OFFICE_PROFILE".into(), js::ps(&profile));
    env.insert("PYTHONIOENCODING".into(), "utf-8".into());
    env.remove("PYTHONHOME");
    env.remove("PYTHONPATH");
    if m.os() == "win" {
        let old = env.get("PATH").or_else(|| env.get("Path")).cloned().unwrap_or_default();
        env.retain(|k, _| !k.eq_ignore_ascii_case("path"));
        env.insert("PATH".into(), format!("{};{old}", office.dir));
    }
    let script = js::ps(&crate::voice_run::unpacked(m).join("src").join("office-uno.py"));
    let began = Instant::now();
    let ran = b.outside.start(&office.python, &[script], &env, job.to_string().as_bytes(), OFFICE_TIMEOUT).map_err(|e| format!("Couldn't start {}'s helper: {e}", office.name))?;
    if ran.code.is_none() && began.elapsed() >= OFFICE_TIMEOUT {
        return Err("LibreOffice took longer than 3 minutes, so I stopped it.".into());
    }
    let out = String::from_utf8_lossy(&ran.stdout).into_owned();
    let err = String::from_utf8_lossy(&ran.stderr).into_owned();
    let line = js::trim(&out).split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).rfind(|l| l.starts_with('{')).map(str::to_string);
    let ans = line.and_then(|l| serde_json::from_str::<Value>(&l).ok());
    let Some(ans) = ans else {
        if jsre::test("No module named '?uno", "i", &err) {
            return Err(format!("{}'s Python can't find its office bridge (uno). Reinstalling {} usually fixes it.", office.name, office.name));
        }
        let last = js::trim(&err).split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).next_back().unwrap_or("").to_string();
        return Err(js::trim(&format!("{} stopped without an answer. {last}", office.name)).to_string());
    };
    if !truthy(get(&ans, "ok")) {
        return Err(if truthy(get(&ans, "error")) { js::string(get(&ans, "error")) } else { "LibreOffice said no, without a reason.".into() });
    }
    Ok(ans)
}

// ---------------------------------------------------------------- reading one file

/// readFile's answer: the file's name and kind, its passages or exchanges, or why it was skipped.
pub struct Read {
    pub name: String,
    pub kind: String,
    pub passages: Vec<Passage>,
    pub exchanges: Vec<Exchange>,
    pub skipped: Option<String>,
}

impl Read {
    fn of(file: &Path) -> Read {
        let shown = js::ps(file);
        Read { name: crate::lab_plans::basename(&shown), kind: classify(&shown).into(), passages: vec![], exchanges: vec![], skipped: None }
    }
    fn skip(mut self, why: &str) -> Read {
        self.skipped = Some(why.into());
        self
    }
}

/// readFile: one file's passages or exchanges. `office` is None when LibreOffice isn't here.
pub(crate) fn read_file(b: &Brain, file: &Path, office: Option<&Office>) -> Read {
    let base = Read::of(file);
    let Ok(meta) = std::fs::metadata(file) else { return base.skip("not found") };
    if meta.len() > MAX_BYTES {
        return base.skip("too big (over 50 MB)");
    }
    let shown = js::ps(file);
    let read_text = || std::fs::read(file).map(|v| String::from_utf8_lossy(&v).into_owned());
    match base.kind.as_str() {
        "text" => {
            let Ok(raw) = read_text() else { return base.skip("could not be read") };
            let ext = ext_of(&shown);
            if ext == "txt" {
                if let Some(ex) = parse_transcript(&raw) {
                    return Read { kind: "chat".into(), exchanges: ex, ..base };
                }
            }
            let text = match ext.as_str() {
                "html" | "htm" => strip_html(&raw),
                "txt" => raw,
                _ => strip_markdown(&raw),
            };
            let passages = chunk(&text);
            if passages.is_empty() {
                base.skip("too short (under 40 words)")
            } else {
                Read { passages, ..base }
            }
        }
        "chat" => {
            let Ok(raw) = read_text() else { return base.skip("could not be read") };
            match parse_chat(&raw, &shown) {
                Some(ex) if !ex.is_empty() => Read { exchanges: ex, ..base },
                _ => Read { kind: "other".into(), ..base }.skip("not a chat log Bob knows (ChatGPT, Claude or Open WebUI export, Bob session, or Name: lines)"),
            }
        }
        "office" => {
            let Some(off) = office else { return base.skip("needs LibreOffice to read (Settings, Engines)") };
            match office_job(b, off, &json!({ "op": "read", "src": shown, "max": 2_000_000 })) {
                Ok(r) => {
                    let kind = get(&r, "kind");
                    if truthy(kind) && kind != Some(&json!("writer")) {
                        let what = if kind == Some(&json!("calc")) { "spreadsheet" } else { "presentation" };
                        return base.skip(&format!("a {what} (later)"));
                    }
                    let text = get(&r, "text");
                    let passages = chunk(&js::string_or_empty(text));
                    if !passages.is_empty() {
                        Read { passages, ..base }
                    } else if truthy(text) {
                        base.skip("too short (under 40 words)")
                    } else {
                        base.skip("no words in it (a scanned PDF needs OCR)")
                    }
                }
                Err(e) => base.skip(&js::slice(&e, 120)),
            }
        }
        k => {
            let why = format!("{} can't be used yet", kind_words(k).unwrap_or("this kind of file"));
            base.skip(&why)
        }
    }
}

// ---------------------------------------------------------------- the held-back net (lab-build-scan.js)

/// A card number must also pass Luhn, or every long number (a serial, a phone) would be held back.
fn luhn(s: &str) -> bool {
    let d: Vec<u32> = s.chars().filter_map(|c| c.to_digit(10)).collect();
    let mut sum = 0;
    let mut alt = false;
    for &x in d.iter().rev() {
        let mut n = x;
        if alt {
            n *= 2;
            if n > 9 {
                n -= 9;
            }
        }
        sum += n;
        alt = !alt;
    }
    d.len() >= 13 && sum % 10 == 0
}

/// heldBack: why a passage is held back (keys, passwords, card numbers, home-network and Tailscale addresses, e-mail
/// addresses, the owner's user folder), or '' when it may go to the teacher. A net, not a guarantee.
pub fn held_back(text: &str, user: &str) -> String {
    let lan = format!(r"\b(?:{}|10\.\d{{1,3}}|172\.(?:1[6-9]|2\d|3[01])|100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7]))\.\d{{1,3}}\.\d{{1,3}}\b", ["192", "168"].join(r"\."));
    let rules: [(&str, String, &str); 5] = [
        ("looks like a key or token", r"\b(?:sk|hf|ghp|gho|github_pat|xox[abp]|AKIA|AIza|rpa)_?[A-Za-z0-9_-]{16,}\b|\bBearer\s+[A-Za-z0-9._-]{20,}|-----BEGIN [A-Z ]*PRIVATE KEY-----".into(), ""),
        ("looks like a password", r"\b(?:password|passwd|pwd|passphrase|secret|api[_ -]?key|token)\s*[:=]\s*\S{4,}".into(), "i"),
        ("looks like a card number", r"\b(?:\d[ -]?){13,16}\b".into(), ""),
        ("has a home-network or Tailscale address", lan, ""),
        ("has an e-mail address", r"\b[\w.+-]+@[\w-]+\.[\w.-]+\b".into(), ""),
    ];
    for (why, src, flags) in &rules {
        let src = js_s(src).replace(r"\S", &format!("[^{JS_SPACE}]"));
        let Some(m) = jsre::first(&src, flags, text) else { continue };
        if *why == "looks like a card number" && !luhn(&m[0].as_ref().map(|x| x.1.clone()).unwrap_or_default()) {
            continue;
        }
        return (*why).into();
    }
    if js::len16(user) > 2 && jsre::test(&format!(r"(?:Users|home)[\\/]{}\b", crate::lab_export::esc(user)), "i", text) {
        return "has your user folder in it".into();
    }
    String::new()
}

/// fingerprint: the first 16 hex of the SHA-1 of the text in lower case with its spaces squashed.
pub fn fingerprint(text: &str) -> String {
    let t = js::squash_space(&text.to_lowercase());
    crate::hash::sha1_hex(js::trim(&t).as_bytes())[..16].to_string()
}

// ---------------------------------------------------------------- the survey

/// Lessons a passage can supply: for "working with my material", and for "writing in my voice".
const PER_PASSAGE_MATERIAL: u64 = 2;
const PER_PASSAGE_VOICE: u64 = 1;

#[derive(Default)]
struct PerSkill {
    passages: u64,
    exchanges: u64,
    words: u64,
    held: u64,
    files: u64,
}

/// survey: counts by kind, what's skipped, duplicates, held-back passages, and how many lessons the files can supply
/// per lesson kind. `items` are (skill, what readFile read). A skill named like something every JavaScript object has
/// (constructor, toString) gets no row of its own, as in Node, where the name finds the object's own member.
pub fn survey(items: &mut [(String, Read)], user: &str) -> Map<String, Value> {
    let mut by_kind: Map<String, Value> = Map::new();
    let (mut skipped, mut held, mut samples) = (vec![], vec![], vec![]);
    let mut per_skill: Vec<(String, PerSkill)> = vec![];
    let mut seen: HashSet<String> = HashSet::new();
    let (mut files, mut words_total, mut passages, mut exchanges, mut dupes, mut not_prose) = (0u64, 0u64, 0u64, 0u64, 0u64, 0u64);
    let mut other_people = false;
    let (mut material, mut voice, mut chats) = (0u64, 0u64, 0u64);
    for (skill, r) in items.iter_mut() {
        files += 1;
        let n = by_kind.get(&r.kind).and_then(Value::as_u64).unwrap_or(0);
        by_kind.insert(r.kind.clone(), json!(n + 1));
        if let Some(why) = &r.skipped {
            skipped.push(json!({ "name": r.name, "why": why }));
            continue;
        }
        let sk = if skill.is_empty() { "my files".to_string() } else { skill.clone() };
        let own = !crate::lab_plans::proto_name(&sk);
        if own && !per_skill.iter().any(|(k, _)| *k == sk) {
            per_skill.push((sk.clone(), PerSkill::default()));
        }
        let mut bump = |f: &dyn Fn(&mut PerSkill)| {
            if let Some((_, p)) = per_skill.iter_mut().find(|(k, _)| *k == sk) {
                f(p);
            }
        };
        bump(&|p| p.files += 1);
        for p in &r.passages {
            let fp = fingerprint(&p.text);
            if !seen.insert(fp) {
                dupes += 1;
                continue;
            }
            let why = held_back(&p.text, user);
            if !why.is_empty() {
                held.push(json!({ "name": r.name, "at": p.at, "why": why, "peek": js::slice(&p.text, 80) }));
                bump(&|s| s.held += 1);
                continue;
            }
            let w = if p.words > 0 { p.words } else { words(&p.text) } as u64;
            passages += 1;
            words_total += w;
            bump(&|s| {
                s.passages += 1;
                s.words += w;
            });
            material += PER_PASSAGE_MATERIAL;
            if p.prose == Some(false) {
                not_prose += 1;
            } else {
                voice += PER_PASSAGE_VOICE;
            }
            if samples.len() < 10 && passages % 7 == 1 {
                samples.push(json!({ "name": r.name, "at": p.at, "text": js::slice(&p.text, 400) }));
            }
        }
        for e in &r.exchanges {
            other_people = true;
            let both = format!("{}\n{}", e.user, e.assistant);
            if !seen.insert(fingerprint(&both)) {
                dupes += 1;
                continue;
            }
            let why = held_back(&both, user);
            if !why.is_empty() {
                held.push(json!({ "name": r.name, "at": 0, "why": why, "peek": js::slice(&e.user, 80) }));
                bump(&|s| s.held += 1);
                continue;
            }
            exchanges += 1;
            bump(&|s| s.exchanges += 1);
            words_total += (words(&e.user) + words(&e.assistant)) as u64;
            chats += 1;
        }
    }
    let mut ps = Map::new();
    for (k, p) in per_skill {
        ps.insert(k, json!({ "passages": p.passages, "exchanges": p.exchanges, "words": p.words, "held": p.held, "files": p.files }));
    }
    let mut ps = Value::Object(ps);
    js::normalize(&mut ps);
    let mut out = Map::new();
    out.insert("files".into(), json!(files));
    out.insert("byKind".into(), Value::Object(by_kind));
    out.insert("skipped".into(), json!(skipped));
    out.insert("words".into(), json!(words_total));
    out.insert("passages".into(), json!(passages));
    out.insert("exchanges".into(), json!(exchanges));
    out.insert("dupes".into(), json!(dupes));
    out.insert("notProse".into(), json!(not_prose));
    out.insert("held".into(), json!(held));
    out.insert("perSkill".into(), ps);
    out.insert("supply".into(), json!({ "material": material, "voice": voice, "chats": chats }));
    out.insert("otherPeople".into(), json!(other_people));
    out.insert("samples".into(), json!(samples));
    out
}

/// wouldLearn: the plain-words box, built from the counts, never from the teacher's opinion. Numbers are grouped as
/// toLocaleString writes them in English (1,234); Node uses the computer's own language there.
pub fn would_learn(sv: &Map<String, Value>, kinds: &[Value], count: f64, skills: &[String]) -> String {
    let n = |k: &str| sv.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let supply = |k: &str| sv["supply"].get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let has = |k: &str| kinds.contains(&json!(k));
    let total = 1f64.max(["material", "voice", "chats"].iter().filter(|k| has(k)).map(|k| supply(k)).sum());
    let want = count.min(total);
    let names: Vec<String> = sv["perSkill"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    let pct = |k: &str| js::round((100.0 * supply(k).min(want * (supply(k) / total))) / 1f64.max(want));
    let mut parts: Vec<String> = vec![];
    if has("material") && n("passages") > 0.0 {
        parts.push(format!("{}% working with your material ({}): answering questions about what I read in your files, in your words and units", js::num_text(pct("material")), names.join(", ")));
    }
    if has("voice") && n("passages") > 0.0 {
        parts.push(format!("{}% writing in your voice: your passages as the answers, so I pick up how you write", js::num_text(pct("voice"))));
    }
    if has("chats") && n("exchanges") > 0.0 {
        parts.push(format!("{}% your past conversations ({} exchanges), re-said my way", js::num_text(pct("chats")), js::num_text(n("exchanges"))));
    }
    let files = n("files");
    let skipped = sv["skipped"].as_array().map_or(0, Vec::len) as f64;
    let of = if skipped > 0.0 { format!(" of {}", js::num_text(files)) } else { String::new() };
    let s = if files == 1.0 { "" } else { "s" };
    let in_skills = if skills.is_empty() { String::new() } else { format!(" in {} skill{}", skills.len(), if skills.len() == 1 { "" } else { "s" }) };
    let what = if parts.is_empty() { "nothing yet, add files or tick a lesson kind".to_string() } else { parts.join("; ") };
    let head = format!(
        "From {}{of} file{s} (about {} words), about {} lessons{in_skills}: {what}.",
        js::num_text(files - skipped),
        crate::lab_plans::grouped(n("words")),
        crate::lab_plans::grouped(want)
    );
    format!("{head} I would practise habits, vocabulary and voice. I would not learn the facts in these files by heart; my notes and Recall do that.")
}

/// surveyBuild: every picked file read (documents through LibreOffice when it is here, up to 40, the rest counted
/// by size), then surveyed.
pub(crate) fn survey_build(b: &Brain, x: &CleanBuild) -> Value {
    let cfg = b.cfg();
    let office = office_for(&cfg, &b.machine);
    let (files, over) = expand_items(&x.items);
    let mut items: Vec<(String, Read)> = vec![];
    let (mut office_read, mut estimated) = (0usize, 0u64);
    for f in &files {
        if f.kind == "office" {
            if office.is_none() {
                items.push((f.skill.clone(), Read { name: f.name.clone(), kind: f.kind.into(), passages: vec![], exchanges: vec![], skipped: Some("needs LibreOffice to read (Settings, Engines)".into()) }));
                continue;
            }
            if office_read >= OFFICE_READ_MAX {
                // Node's estimate: about 450 words a passage, all of them empty, so after the first they count as
                // duplicates of each other (kept).
                estimated += 1;
                let w = js::round(f.bytes as f64 / 8.0);
                let k = 1f64.max(js::round(w / 450.0)) as usize;
                let passages = (0..k).map(|i| Passage { text: String::new(), at: i + 1, words: 450, prose: None }).collect();
                items.push((f.skill.clone(), Read { name: f.name.clone(), kind: f.kind.into(), passages, exchanges: vec![], skipped: None }));
                continue;
            }
            office_read += 1;
        }
        items.push((f.skill.clone(), read_file(b, &f.path, office.as_ref())));
    }
    let user = crate::lab_export::user_name(&b.machine);
    let mut sv = survey(&mut items, &user);
    let mut by_kind = Map::new();
    for (k, v) in sv["byKind"].as_object().cloned().unwrap_or_default() {
        by_kind.insert(kind_words(&k).map(str::to_string).unwrap_or(k), v);
    }
    sv.insert("byKind".into(), Value::Object(by_kind));
    let skills: Vec<String> = sv["perSkill"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
    let would = would_learn(&sv, &x.kinds, x.count, &skills);
    let supply_total: f64 = x.kinds.iter().filter_map(Value::as_str).map(|k| sv["supply"].get(k).and_then(Value::as_f64).unwrap_or(0.0)).sum();
    sv.insert("over".into(), json!(over));
    sv.insert("maxFiles".into(), json!(MAX_FILES));
    sv.insert("estimated".into(), json!(estimated));
    sv.insert("officeOk".into(), json!(office.is_some()));
    sv.insert("skills".into(), json!(skills));
    sv.insert("wouldLearn".into(), json!(would));
    sv.insert("supplyTotal".into(), js::num(supply_total));
    Value::Object(sv)
}

/// POST /api/lab/build/survey: surveyBuild for the page's build form. This computer only; the Lab may be off (Node
/// doesn't ask).
pub fn build_survey(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return crate::lab_jobs::not_local();
    }
    let bd = crate::lab_jobs::body(c);
    let empty = json!({});
    let x = match form_of(&bd, "build", "items", &empty) {
        Ok(x) => x,
        Err(e) => return Reply::err(400, &e),
    };
    Reply::ok(survey_build(b, &clean_build(x)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_prose() {
        assert_eq!(words("  one two\u{a0}three\n\nfour "), 4);
        assert!(is_prose("The kettle boils sooner on the hill, since the air presses less."));
        assert!(!is_prose("12:01 ok 12:02 ok 12:03 ok 12:04 ok 12:05 ok"));
        assert!(!is_prose("too short to say"));
    }

    #[test]
    fn web_pages_and_markdown() {
        assert_eq!(strip_html("<style>x{}</style><p>One &amp; two</p><br/>Three<script>no()</script>"), "One & two\n\nThree");
        assert_eq!(strip_markdown("<!-- note -->\n# Title\n![badge](b.svg) See [the page](https://example.com) **now**"), "Title\n See the page now");
    }

    #[test]
    fn passages_cut_at_paragraphs() {
        let para = |n: usize| vec!["word"; n].join(" ");
        // Bob's chunk gives the same (checked with lab-build-read.js): a thin tail joins the passage before it.
        let cut = |sizes: &[usize]| chunk(&sizes.iter().map(|n| para(*n)).collect::<Vec<_>>().join("\n\n")).iter().map(|x| (x.at, x.words)).collect::<Vec<_>>();
        assert_eq!(cut(&[200, 200, 200, 30]), vec![(1, 630)]);
        assert_eq!(cut(&[200, 200, 200, 200, 100, 30]), vec![(1, 600), (4, 330)]);
        assert_eq!(chunk(&para(20)).len(), 1, "a short text of 15 words or more is one passage");
        assert!(chunk(&para(10)).is_empty());
    }

    #[test]
    fn transcripts_and_exports() {
        let t = "Asker: hello there\nHelper: hi, how can I help you\nAsker: tell me more\nHelper: here is a longer answer for you\n";
        assert_eq!(parse_transcript(t).unwrap().len(), 2);
        let gpt = json!([{ "mapping": { "a": { "message": { "author": { "role": "user" }, "content": { "parts": ["Why is the sky blue?"] }, "create_time": 1 } }, "b": { "message": { "author": { "role": "assistant" }, "content": { "parts": ["Light scatters more at short wavelengths."] }, "create_time": 2 } } } }]);
        assert_eq!(parse_chat(&gpt.to_string(), "c.json").unwrap(), vec![Exchange { user: "Why is the sky blue?".into(), assistant: "Light scatters more at short wavelengths.".into(), up: false, who: "other" }]);
        assert_eq!(parse_chat("[]", "c.json"), None);
    }

    #[test]
    fn the_held_back_net() {
        assert_eq!(held_back("my password: hunter22", ""), "looks like a password");
        assert_eq!(held_back("card 4111 1111 1111 1111 ok", ""), "looks like a card number");
        assert_eq!(held_back("serial 1234 5678 9012 3456", ""), "");
        assert_eq!(held_back("see /home/owner/notes", "owner"), "has your user folder in it");
        assert_eq!(fingerprint("  Hello   World "), fingerprint("hello world"));
    }
}
