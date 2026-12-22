// Chat extras that change or copy saved chats, ported from Bob's Node brain into the cut-over group "chat-writes"
// (with the other chat writes in chat_writes.rs):
//
//   GET  /api/fade?session=      the fade setting, how many messages of this chat are out of view, cleared at, and
//                                Amnesia mode (fade-routes.js)
//   GET  /api/amnesia            Amnesia mode: on or off, since when, what turning it off would forget (amnesia.js)
//   POST /api/amnesia { on, deleteMade? }  turn it on (copies of what Bob keeps) or off (the copies put back)
//   POST /api/chat/try { sessionId, id }   Try from here: a copy of the chat up to a message (try-from-here.js)
//   POST /api/chat/save-test { sessionId, id, why? }  Save as a test (my-tests.js, replay.js tapeFrom)
//   POST /api/chats/share { id, hide?, last? }  a tidied chat and its page to share (chat-files.js shareChat)
//   POST /api/chats/look         a file's bytes (name in x-file-name): the conversations in it (lookAtFile)
//   POST /api/chats/bring-in { token, picks }  the picked conversations kept as chats (bringIn)
//
// Node reads the chat as it holds it in memory (brain.session); Rust reads the recent part from its file, which is
// the same once no turn runs (PORT.md, "Chats while Node runs").
//
// Node behaviour kept:
// - Try from here names the copy chat-<milliseconds>; Save as a test names the case by the SHA-1 of the question and
//   the time.
// - The file looked at is held for half an hour (one at a time, as Node's chatImport), then has to be picked again.
// - Sharing takes out the owner's names, home folder, the computer's name, keys and addresses (help-bundle.js
//   scrubber, chat-files.js shareScrubber). The computer's name is read from COMPUTERNAME or HOSTNAME in the
//   environment Bob started with (Node asks os.hostname()).
// - Amnesia mode counts and deletes only the files Bob made in the stretch (made.json), never one he changed.

use super::{body, log};
use crate::agent::jsre;
use crate::chats::{self as chats, safe_id, said};
use crate::js::{self, get, truthy};
use crate::lab_survey::{self as survey, Turn};
use crate::{Brain, Call, Machine, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

// ---- Fade and Amnesia mode ----------------------------------------------------------------------------------------

/// fade-chat.js cleanFade(cfg.fadeChat).
fn fade_view(cfg: &Value) -> Value {
    let f = cfg.get("fadeChat").filter(|v| v.is_object() || v.is_array()).cloned().unwrap_or_else(|| json!({}));
    let n = js::round(js::number(f.get("minutes")));
    let minutes = if n.is_finite() { n.clamp(1.0, 60.0 * 24.0 * 365.0) } else { 60.0 };
    json!({ "on": f.get("on") == Some(&json!(true)), "minutes": js::num(minutes), "mode": if f.get("mode") == Some(&json!("delete")) { "delete" } else { "hide" } })
}

fn amnesia_home(cfg: &Value) -> PathBuf {
    Path::new(&js::string_or_empty(get(cfg, "dataDir"))).join("amnesia")
}

/// amnesia.js amnesiaState: (on, since, autoOff).
fn amnesia_state(cfg: &Value) -> Option<(f64, f64)> {
    let s = std::fs::read_to_string(amnesia_home(cfg).join("state.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok())?;
    let since = js::number(s.get("since"));
    if s.get("on") != Some(&json!(true)) || since.is_nan() || since <= 0.0 {
        return None;
    }
    let auto = js::number(s.get("autoOff"));
    Some((since, if auto.is_nan() { 0.0 } else { auto }))
}

/// amnesia.js noteFiles: each file of notes Bob keeps, as [name in the copy, real path].
fn note_files(cfg: &Value) -> Vec<(&'static str, PathBuf)> {
    let p = |k: &str| get(cfg, k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(PathBuf::from);
    let inn = PathBuf::from(js::string_or_empty(get(cfg, "innDir")));
    let data = PathBuf::from(js::string_or_empty(get(cfg, "dataDir")));
    let own = p("profileDir").unwrap_or_else(|| data.clone());
    vec![
        ("bob-memory.md", p("memoryFile").unwrap_or_else(|| inn.join("bob-memory.md"))),
        ("memory-changes.jsonl", inn.join("memory-changes.jsonl")),
        ("howtos.json", data.join("howtos.json")),
        ("about-me.md", data.join("about-me.md")),
        ("quick-notes.md", inn.join("quick-notes.md")),
        ("notice-board.md", p("noticeBoard").unwrap_or_else(|| inn.join("notice-board.md"))),
        ("logbook.md", p("logbook").unwrap_or_else(|| inn.join("logbook.md"))),
        ("topics.json", own.join("topics.json")),
        ("memory-vectors.json", data.join("memory-vectors.json")),
        ("hands-journal.json", data.join("hands-journal.json")),
        ("digest.json", data.join("digest.json")),
    ]
}

fn session_dir(cfg: &Value) -> PathBuf {
    Path::new(&js::string_or_empty(get(cfg, "dataDir"))).join("sessions")
}

/// amnesia.js copyDir: the files (not folders) of one folder into another.
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        if e.path().is_file() {
            std::fs::copy(e.path(), to.join(e.file_name()))?;
        }
    }
    Ok(())
}

fn birth_ms(p: &Path) -> Option<f64> {
    let t = std::fs::metadata(p).ok()?.created().ok()?;
    Some(t.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs_f64() * 1000.0)
}

/// made.js Made.load: made.json as a list.
fn made_list(cfg: &Value) -> Vec<Value> {
    let f = Path::new(&js::string_or_empty(get(cfg, "dataDir"))).join("made.json");
    std::fs::read_to_string(f).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

/// amnesia.js madeSince: files Bob made in the stretch, never one a changing tool touched.
fn made_since(cfg: &Value, since: f64) -> Vec<Value> {
    const CHANGERS: &[&str] = &["edit_file", "office_edit", "strip_metadata"];
    made_list(cfg)
        .into_iter()
        .filter(|x| {
            let at = js::number(x.get("at"));
            let at = if at.is_nan() { 0.0 } else { at };
            let path = x.get("path").filter(|p| truthy(Some(p))).map(|p| js::string(Some(p)));
            at >= since
                && !CHANGERS.contains(&js::string_or_empty(x.get("tool")).as_str())
                && path.is_some_and(|p| {
                    let p = Path::new(&p);
                    p.is_file() && birth_ms(p).is_none_or(|b| b == 0.0 || b >= since - 2000.0)
                })
        })
        .collect()
}

fn read_list(f: &Path) -> Option<Vec<Value>> {
    let v = serde_json::from_str::<Value>(&std::fs::read_to_string(f).ok()?).ok()?;
    Some(v.as_array().cloned().unwrap_or_default())
}

fn lines_in(f: &Path) -> usize {
    std::fs::read_to_string(f).map(|t| t.split('\n').filter(|l| !js::trim(l).is_empty()).count()).unwrap_or(0)
}

fn topic_ids(f: &Path) -> Option<Vec<Value>> {
    let v = serde_json::from_str::<Value>(&std::fs::read_to_string(f).ok()?).ok()?;
    Some(v.get("topics").and_then(Value::as_array).cloned().unwrap_or_default())
}

/// amnesia.js amnesiaCount: what turning it off would forget.
fn amnesia_count(cfg: &Value) -> Value {
    let Some((since, auto)) = amnesia_state(cfg) else { return json!({ "on": false }) };
    let dir = amnesia_home(cfg).join("before");
    let now_dir = session_dir(cfg);
    let (mut chats_n, mut messages) = (0, 0);
    if let Ok(rd) = std::fs::read_dir(&now_dir) {
        let mut stems: Vec<String> = vec![];
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if jsre::test(r"^[a-zA-Z0-9-]+(\.older)?\.json$", "", &n) {
                let stem = n.trim_end_matches(".json").trim_end_matches(".older").to_string();
                if !stems.contains(&stem) {
                    stems.push(stem);
                }
            }
        }
        for stem in stems {
            let get_both = |d: &Path| -> Vec<Value> {
                let mut v = read_list(&d.join(format!("{stem}.json"))).unwrap_or_default();
                v.extend(read_list(&d.join(format!("{stem}.older.json"))).unwrap_or_default());
                v
            };
            let was: Vec<String> = get_both(&dir.join("chats")).iter().filter(|m| truthy(m.get("id"))).map(|m| js::string(m.get("id"))).collect();
            let added = get_both(&now_dir)
                .iter()
                .filter(|m| matches!(m.get("role").and_then(Value::as_str), Some("user" | "assistant")) && !(truthy(m.get("id")) && was.contains(&js::string(m.get("id")))))
                .count();
            if added > 0 {
                messages += added;
                chats_n += 1;
            }
        }
    }
    let real: Vec<(&str, PathBuf)> = note_files(cfg);
    let real_of = |name: &str| real.iter().find(|(n, _)| *n == name).map(|(_, p)| p.clone()).unwrap();
    let grew = |name: &str| lines_in(&real_of(name)).saturating_sub(lines_in(&dir.join("notes").join(name)));
    let topics = match topic_ids(&dir.join("notes/topics.json")) {
        Some(was) => {
            let was: Vec<Value> = was.iter().map(|t| t.get("id").cloned().unwrap_or(Value::Null)).collect();
            topic_ids(&real_of("topics.json")).map(|now| now.iter().filter(|t| !was.contains(&t.get("id").cloned().unwrap_or(Value::Null))).count()).unwrap_or(0)
        }
        None => topic_ids(&real_of("topics.json")).map(|t| t.len()).unwrap_or(0),
    };
    json!({
        "on": true, "since": js::num(since), "autoOff": js::num(auto), "chats": chats_n, "messages": messages,
        "memory": grew("bob-memory.md"), "notes": grew("quick-notes.md") + grew("notice-board.md") + grew("about-me.md"),
        "topics": topics, "made": made_since(cfg, since).len(),
    })
}

fn amnesia_view(cfg: &Value) -> Value {
    let mut o = Map::new();
    o.insert("offered".into(), json!(cfg.get("amnesiaOffer") == Some(&json!(true))));
    o.insert("deleteMade".into(), json!(cfg.get("amnesiaMade") == Some(&json!("delete"))));
    for (k, v) in amnesia_count(cfg).as_object().unwrap() {
        o.insert(k.clone(), v.clone());
    }
    Value::Object(o)
}

/// GET /api/fade?session=.
pub fn get_fade(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    let id = Some(safe_id(c.q("session").filter(|s| !s.is_empty()).unwrap_or("main"))).filter(|s| !s.is_empty()).unwrap_or_else(|| "main".into());
    let mut faded = 0;
    if !chats::is_guest_id(&id) {
        let list = crate::history::history(b, &id);
        let n = list.len();
        faded = n - crate::history::visible_history(b, &id, list, js::now_ms()).len();
    }
    Reply::ok(json!({ "fade": fade_view(&cfg), "faded": faded, "clearedAt": js::num(crate::history::cleared_at(b, &id)), "amnesia": amnesia_view(&cfg) }))
}

/// GET /api/amnesia.
pub fn get_amnesia(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(amnesia_view(&b.cfg()))
}

/// amnesia.js startAmnesia.
fn start_amnesia(cfg: &Value, now: f64) -> std::io::Result<()> {
    if amnesia_state(cfg).is_some() {
        return Ok(());
    }
    let dir = amnesia_home(cfg).join("before");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("notes"))?;
    let mut had = vec![];
    for (name, real) in note_files(cfg) {
        if real.exists() {
            std::fs::copy(&real, dir.join("notes").join(name))?;
            had.push(name);
        }
    }
    let chats_dir = session_dir(cfg);
    if chats_dir.exists() {
        copy_dir(&chats_dir, &dir.join("chats"))?;
    } else {
        std::fs::create_dir_all(dir.join("chats"))?;
    }
    let m = js::number(cfg.get("amnesiaAutoOff"));
    let minutes = if [60.0, 240.0, 1440.0].contains(&m) { m } else { 0.0 };
    let state = json!({ "on": true, "since": js::num(now), "autoOff": js::num(if minutes > 0.0 { now + minutes * 60e3 } else { 0.0 }), "had": had });
    std::fs::write(amnesia_home(cfg).join("state.json"), crate::saving::compact(&state))
}

/// amnesia.js endAmnesia: the copies put back. Err is the refusal Node answers 409 with.
fn end_amnesia(b: &Brain, cfg: &Value, delete_made: bool) -> Result<Value, String> {
    let Some((since, _)) = amnesia_state(cfg) else { return Ok(json!({ "ok": true, "on": false })) };
    if b.agent.get().is_some_and(|d| d.working_now()) {
        return Err("Bob is still working. Let him finish, or press Stop, then turn Amnesia mode off.".into());
    }
    let dir = amnesia_home(cfg).join("before");
    let count = amnesia_count(cfg);
    let io = |e: std::io::Error| format!("Amnesia mode didn't turn off: {e}");
    for (name, real) in note_files(cfg) {
        let copy = dir.join("notes").join(name);
        if copy.exists() {
            if let Some(d) = real.parent() {
                std::fs::create_dir_all(d).map_err(io)?;
            }
            std::fs::copy(&copy, &real).map_err(io)?;
        } else {
            let _ = std::fs::remove_file(&real);
        }
    }
    let chats_dir = session_dir(cfg);
    let was = dir.join("chats");
    std::fs::create_dir_all(&chats_dir).map_err(io)?;
    let keep: Vec<std::ffi::OsString> = std::fs::read_dir(&was).map(|r| r.flatten().map(|e| e.file_name()).collect()).unwrap_or_default();
    for e in std::fs::read_dir(&chats_dir).map_err(io)?.flatten() {
        if !keep.contains(&e.file_name()) && e.path().is_file() {
            let _ = std::fs::remove_file(e.path());
        }
    }
    if was.exists() {
        copy_dir(&was, &chats_dir).map_err(io)?;
    }
    let mut made_gone = 0;
    if delete_made {
        let gone = made_since(cfg, since);
        for x in &gone {
            if std::fs::remove_file(js::string(x.get("path"))).is_ok() {
                made_gone += 1;
            }
        }
        let paths: Vec<Value> = gone.iter().map(|x| x.get("path").cloned().unwrap_or(Value::Null)).collect();
        let rest: Vec<Value> = made_list(cfg).into_iter().filter(|x| !paths.contains(&x.get("path").cloned().unwrap_or(Value::Null))).collect();
        let f = Path::new(&js::string_or_empty(get(cfg, "dataDir"))).join("made.json");
        let _ = crate::saving::save_json(&f, &Value::Array(rest.into_iter().take(500).collect()), 1);
    }
    if let Some(d) = b.agent.get() {
        d.forget_mem_projects();
    }
    let _ = std::fs::remove_dir_all(amnesia_home(cfg));
    let mut forgot = count.as_object().cloned().unwrap_or_default();
    forgot.insert("madeGone".into(), json!(made_gone));
    Ok(json!({ "ok": true, "on": false, "forgot": forgot }))
}

/// POST /api/amnesia { on, deleteMade }.
pub fn post_amnesia(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Only on this replicant matrix itself.");
    }
    let bd = body(c);
    let cfg = b.cfg();
    match bd.get("on") {
        Some(Value::Bool(true)) => {
            if cfg.get("amnesiaOffer") != Some(&json!(true)) {
                return Reply::err(409, "Amnesia mode is off in Settings. Turn on \"Amnesia mode\" in How Bob works, Chat extras.");
            }
            if let Err(e) = start_amnesia(&cfg, js::now_ms()) {
                return Reply::err(500, &format!("Amnesia mode didn't start: {e}"));
            }
            log(b, "chat", "Amnesia mode on (your click)");
            crate::chat_writes::broadcast(b, json!({ "type": "amnesia-on" }));
            Reply::ok(amnesia_view(&cfg))
        }
        Some(Value::Bool(false)) => {
            let delete_made = match bd.get("deleteMade") {
                Some(Value::Bool(x)) => *x,
                _ => cfg.get("amnesiaMade") == Some(&json!("delete")),
            };
            match end_amnesia(b, &cfg, delete_made) {
                Ok(r) => {
                    log(b, "chat", "Amnesia mode off: that stretch is forgotten (your click)");
                    crate::chat_writes::broadcast(b, json!({ "type": "amnesia-off" }));
                    let mut o = amnesia_view(&b.cfg()).as_object().cloned().unwrap_or_default();
                    o.insert("forgot".into(), r.get("forgot").cloned().unwrap_or(Value::Null));
                    Reply::ok(Value::Object(o))
                }
                Err(e) => Reply::err(409, &e),
            }
        }
        _ => Reply::err(400, "On or off?"),
    }
}

// ---- Try from here (try-from-here.js) -----------------------------------------------------------------------------

fn write_chat_json(f: &Path, v: &Value) {
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = crate::saving::save_file(f, &crate::saving::compact(v));
}

fn sessions(b: &Brain) -> PathBuf {
    chats::session_dir(b)
}

fn read_pins(b: &Brain, id: &str) -> Vec<Value> {
    chats::read_json_bom(&sessions(b).join(format!("{}.pins.json", safe_id(id)))).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

/// pins.js writePins: none left removes the file.
fn write_pins(b: &Brain, id: &str, list: &[Value]) {
    let f = sessions(b).join(format!("{}.pins.json", safe_id(id)));
    if list.is_empty() {
        let _ = std::fs::remove_file(&f);
        return;
    }
    let _ = std::fs::create_dir_all(sessions(b));
    let tmp = PathBuf::from(format!("{}.tmp", f.display()));
    if std::fs::write(&tmp, crate::saving::spaced(&Value::Array(list.to_vec()), 1)).is_ok() {
        let _ = std::fs::rename(&tmp, &f);
    }
}

fn session_now(b: &Brain, id: &str) -> Vec<Value> {
    crate::chat_writes::read_session(b, id)
}

/// try-from-here.js tryFromHere at `now`.
pub fn try_from_here(b: &Brain, from: &str, msg_id: &str, now: f64) -> Result<Value, String> {
    let list = session_now(b, from);
    let list = if list.is_empty() { chats::read_chat(b, from).unwrap_or_default() } else { list };
    let at = list
        .iter()
        .position(|m| truthy(Some(m)) && m.get("id").and_then(Value::as_str) == Some(msg_id) && matches!(m.get("role").and_then(Value::as_str), Some("user" | "assistant")))
        .ok_or("That message isn't in this chat's saved part any more.")?;
    let mine = list[at].get("role").and_then(Value::as_str) == Some("user");
    let mut cut: Vec<Value> = list[..if mine { at } else { at + 1 }].to_vec();
    for m in cut.iter_mut() {
        if let Some(o) = m.as_object_mut() {
            o.remove("versions");
            o.remove("images");
        }
    }
    let id = format!("chat-{}", js::num_text(now));
    let older = chats::read_older(b, from).unwrap_or_default();
    let both: Vec<&Value> = older.iter().chain(list.iter()).collect();
    let title = chats::chat_title(&both);
    if !cut.is_empty() && !cut.iter().any(|m| truthy(m.get("chatTitle"))) {
        let i = cut.iter().position(|m| m.get("role").and_then(Value::as_str) == Some("user")).unwrap_or(0);
        if let Some(o) = cut[i].as_object_mut() {
            o.insert("chatTitle".into(), json!(format!("{} (tried from here)", js::slice(&title, 60))));
        }
    }
    let dir = sessions(b);
    if !older.is_empty() {
        write_chat_json(&dir.join(format!("{id}.older.json")), &Value::Array(older.clone()));
    }
    let sum = chats::read_summary(b, from).unwrap_or(Value::Null);
    if truthy(Some(&sum)) {
        write_chat_json(&dir.join(format!("{id}.summary.json")), &sum);
    }
    if !cut.is_empty() {
        write_chat_json(&dir.join(format!("{id}.json")), &Value::Array(cut.clone()));
    }
    let kept: Vec<Value> = older.iter().chain(cut.iter()).filter_map(|m| m.get("id").filter(|v| truthy(Some(v))).cloned()).collect();
    let pins = read_pins(b, from);
    if !pins.is_empty() {
        let keep: Vec<Value> = pins.into_iter().filter(|p| kept.contains(&p.get("id").cloned().unwrap_or(Value::Null))).collect();
        write_pins(b, &id, &keep);
    }
    Ok(json!({ "id": id, "text": if mine { said(&list[at]) } else { String::new() }, "empty": cut.is_empty() && older.is_empty() }))
}

/// POST /api/chat/try.
pub fn post_try(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    if cfg.get("tryFromHere") != Some(&json!(true)) {
        return Reply::err(409, "Try from here is off. Switch it on in Settings, How Bob works, 💬 Chat extras.");
    }
    let bd = body(c);
    let from = safe_id(&js::string_or_empty(bd.get("sessionId")));
    if from.is_empty() || chats::is_guest_id(&from) {
        return Reply::err(400, "A guest chat isn't saved, so it can't be copied.");
    }
    let msg = if truthy(bd.get("id")) { js::string(bd.get("id")) } else { String::new() };
    match try_from_here(b, &from, &msg, js::now_ms()) {
        Ok(r) => {
            log(b, "chats", "tried a chat from a message (a copy; the original is kept)");
            Reply::ok(r)
        }
        Err(e) => Reply::err(400, &e),
    }
}

// ---- Save as a test (my-tests.js, replay.js) ----------------------------------------------------------------------

const TAPE_RESULT_MAX: usize = 2000;
const TAPE_MAX_REPLIES: usize = 40;
const MAX_TESTS: usize = 500;

/// `String(m?.text ?? m?.content ?? '')`.
fn said_of(m: &Value) -> String {
    match m.get("text").filter(|v| !v.is_null()).or_else(|| m.get("content").filter(|v| !v.is_null())) {
        Some(v) => js::string(Some(v)),
        None => String::new(),
    }
}

fn role(m: &Value) -> &str {
    m.get("role").and_then(Value::as_str).unwrap_or("")
}

/// `String(x ?? '')`.
fn str_nullish(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        v => js::string(v),
    }
}

/// replay.js argsOf.
fn args_of(a: Option<&Value>) -> Value {
    match a {
        Some(v @ (Value::Object(_) | Value::Array(_))) => v.clone(),
        _ => {
            let s = str_nullish(a);
            let s2 = if s.is_empty() { "{}".to_string() } else { s.clone() };
            serde_json::from_str::<Value>(&s2).unwrap_or(json!(s))
        }
    }
}

/// The question before Bob's answer at `at`, if it has words.
fn question_before(list: &[Value], at: usize) -> Option<usize> {
    let q = list[..at].iter().rposition(|m| role(m) == "user")?;
    (!js::trim(&said_of(&list[q])).is_empty()).then_some(q)
}

/// replay.js tapeFrom for the answer with this id.
fn tape_from(list: &[Value], id: &str) -> Option<Value> {
    let at = list.iter().position(|m| m.get("id").and_then(Value::as_str) == Some(id) && role(m) == "assistant")?;
    let q = question_before(list, at)?;
    let mut replies = vec![];
    let mut results = vec![];
    for m in list[q + 1..=at].iter().filter(|m| !truthy(m.get("hidden")) && role(m) != "system") {
        if role(m) == "assistant" {
            let calls: Vec<Value> = m.get("tool_calls").and_then(Value::as_array).map(|a| a.iter().map(|c| json!({ "name": str_or_empty(js::at(c, &["function", "name"])), "args": args_of(js::at(c, &["function", "arguments"])) })).collect()).unwrap_or_default();
            replies.push(json!({ "content": str_or_empty(m.get("content")), "calls": calls }));
        } else if role(m) == "tool" {
            let name = if truthy(m.get("tool_name")) { js::string(m.get("tool_name")) } else { str_or_empty(m.get("name")) };
            results.push(json!({ "name": name, "text": js::slice(&str_nullish(m.get("content")), TAPE_RESULT_MAX) }));
        }
    }
    if replies.is_empty() {
        return None;
    }
    replies.truncate(TAPE_MAX_REPLIES);
    Some(json!({ "ask": js::slice(&said_of(&list[q]), 4000), "replies": replies, "results": results, "answer": js::slice(&said_of(&list[at]), 1500) }))
}

/// `String(x || '')`.
fn str_or_empty(v: Option<&Value>) -> String {
    if truthy(v) {
        js::string(v)
    } else {
        String::new()
    }
}

/// Names once each, in the order first seen.
fn unique(list: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for x in list {
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

/// my-tests.js caseFor at `now`.
pub fn case_for(list: &[Value], id: &str, why: &str, now: f64) -> Option<Value> {
    let at = list.iter().position(|m| m.get("id").and_then(Value::as_str) == Some(id) && role(m) == "assistant")?;
    let q = question_before(list, at)?;
    let used: Vec<String> = unique(list[q + 1..=at].iter().flat_map(|m| m.get("tool_calls").and_then(Value::as_array).cloned().unwrap_or_default()).filter_map(|c| js::at(&c, &["function", "name"]).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v)))).collect());
    let steps: Vec<Value> = list[at].get("steps").and_then(Value::as_array).cloned().unwrap_or_default();
    let tool = |s: &Value| js::string(s.get("tool"));
    let worked = if steps.is_empty() { used.clone() } else { unique(steps.iter().filter(|s| truthy(s.get("ok"))).map(tool).collect()) };
    let used_out: Vec<String> = if steps.is_empty() { used } else { steps.iter().map(tool).collect() };
    let ask = said_of(&list[q]);
    let mut o = Map::new();
    o.insert("job".into(), json!("mine"));
    o.insert("id".into(), json!(crate::hash::sha1_hex(format!("{ask}\n{}", js::num_text(now)).as_bytes())[..12].to_string()));
    o.insert("at".into(), js::num(now));
    o.insert("text".into(), json!(js::slice(&ask, 4000)));
    o.insert("need".into(), json!(worked));
    o.insert("used".into(), json!(used_out));
    o.insert("answer".into(), json!(js::slice(&said_of(&list[at]), 1500)));
    o.insert("why".into(), json!(js::slice(why, 500)));
    if let Some(t) = tape_from(list, id) {
        o.insert("tape".into(), t);
    }
    Some(Value::Object(o))
}

/// The objects of a file with one on each line; lines that aren't one are left out.
pub(super) fn read_lines(f: &Path) -> Vec<Value> {
    let text = std::fs::read_to_string(f).unwrap_or_default();
    text.lines().filter_map(|l| serde_json::from_str::<Value>(l.trim()).ok()).filter(|x| truthy(Some(x))).collect()
}

fn tests_file(cfg: &Value) -> PathBuf {
    Path::new(get(cfg, "dataDir").and_then(Value::as_str).filter(|s| !s.is_empty()).unwrap_or(".")).join("my-tests.jsonl")
}

/// my-tests.js readTests: the tests saved from the chat.
pub(super) fn saved_tests(cfg: &Value) -> Vec<Value> {
    read_lines(&tests_file(cfg)).into_iter().filter(|x| truthy(x.get("text"))).collect()
}

/// my-tests.js saveTest: the case added (the oldest go past 500). How many there are now.
pub(crate) fn save_test(cfg: &Value, c: &Value) -> usize {
    let f = tests_file(cfg);
    let mut all: Vec<Value> = saved_tests(cfg).into_iter().filter(|x| x.get("id") != c.get("id")).collect();
    all.push(c.clone());
    let all: Vec<Value> = all[all.len().saturating_sub(MAX_TESTS)..].to_vec();
    let _ = f.parent().map(std::fs::create_dir_all);
    let text = all.iter().map(crate::saving::compact).collect::<Vec<_>>().join("\n") + "\n";
    let tmp = PathBuf::from(format!("{}.tmp", f.display()));
    if std::fs::write(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, &f);
    }
    all.len()
}

/// POST /api/chat/save-test.
pub fn post_save_test(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Tests can only be saved on this replicant matrix itself.");
    }
    let bd = body(c);
    let sid = if truthy(bd.get("sessionId")) { js::string(bd.get("sessionId")) } else { "main".into() };
    let id_words = if truthy(bd.get("id")) { js::string(bd.get("id")) } else { String::new() };
    // An answer made of several messages carries all their ids: the last is the answer.
    let id = js::trim(&id_words).split(js::is_js_space).filter(|s| !s.is_empty()).last().unwrap_or("").to_string();
    let why = bd.get("why").and_then(Value::as_str).unwrap_or("");
    let list = session_now(b, &sid);
    let Some(case) = case_for(&list, &id, why, js::now_ms()) else { return Reply::err(400, "That answer is in the older part of the chat, or has no question before it.") };
    let cfg = b.cfg();
    // lessons.rs: a question a model was taught the answer to is no test of it.
    let _one = super::lessons::ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    if super::lessons::is_lesson(&super::lessons::root(&cfg), &js::string(case.get("text"))) {
        return Reply::err(409, "That question is saved as a lesson, so it can't be a test too: a model must never be tested on what it was taught.");
    }
    let n = save_test(&cfg, &case);
    log(b, "lab", &format!("saved a test from the chat: \"{}\" ({n} saved)", js::slice(&js::string(case.get("text")), 80)));
    Reply::ok(json!({ "ok": true, "count": n }))
}

// ---- Sharing a chat (chat-files.js shareChat, help-bundle.js scrubber) --------------------------------------------

const SECRET_ENV: &[&str] = &["BOB_TELEGRAM_TOKEN", "BOB_DISCORD_TOKEN", "ANTHROPIC_API_KEY", "OPENAI_API_KEY", "GEMINI_API_KEY", "OPENROUTER_API_KEY", "HF_TOKEN", "TAVILY_API_KEY", "BRAVE_API_KEY", "FIRECRAWL_API_KEY"];
const SECRET_VALUE: &[&str] = &[
    r"\b\d{8,10}:[A-Za-z0-9_-]{30,}\b",
    r"\b[A-Za-z0-9_-]{24,28}\.[A-Za-z0-9_-]{6}\.[A-Za-z0-9_-]{27,40}\b",
    r"\bsk-[A-Za-z0-9_-]{16,}\b",
    r"\bhf_[A-Za-z0-9]{16,}\b",
    r"\bAIza[0-9A-Za-z_-]{30,}\b",
    r"\bgh[pousr]_[A-Za-z0-9]{30,}\b",
    r"\btskey-[A-Za-z0-9_-]{10,}\b",
    r"\b(?:Bearer|Basic)\s+[A-Za-z0-9+/=_.-]{16,}",
];
const WIN_PATH: &str = r#"\b[A-Za-z]:\\(?:[^\\\n"'<>|*?:]*\\)*"#;
const UNC_PATH: &str = r#"\\\\[^\\\s"'<>|]+\\(?:[^\\\n"'<>|*?:]*\\)*"#;
const NIX_PATH: &str = r#"(?<![\w.~])(?:~|\/(?:home|Users|root|mnt|media|Volumes|storage|sdcard|data|var|opt|srv|tmp))(?:\/[^/\s"'<>|]+)*\/"#;
const LAN_IP: &str = r"\b(?:192\.168|10\.\d{1,3}|172\.(?:1[6-9]|2\d|3[01]))\.\d{1,3}\.\d{1,3}\b";
const EMAIL: &str = r"\b[\w.+-]+@[\w-]+(?:\.[\w-]+)+\b";

/// The text of a pattern that matches `s` literally.
fn esc(s: &str) -> String {
    crate::lab_export::esc(s)
}

/// `s.split(x).join(y)`.
fn swap_all(s: &str, x: &str, y: &str) -> String {
    if x.is_empty() {
        return s.to_string();
    }
    s.replace(x, y)
}

/// help-bundle.js scrubber, then chat-files.js shareScrubber's own rules: a function that tidies one text.
fn share_scrubber(cfg: &Value, m: &Machine, hide: &[String]) -> impl Fn(&str) -> String {
    let mut names: Vec<String> = vec![];
    for x in [cfg.get("callMe"), cfg.get("userName"), cfg.get("windowsName"), Some(&json!(m.user_name))] {
        let s = js::trim(&str_or_empty(x)).to_string();
        if js::len16(&s) >= 2 && !names.contains(&s) {
            names.push(s);
        }
    }
    let mut secrets: Vec<String> = vec![js::at(cfg, &["remote", "passcode"]).cloned().unwrap_or(Value::Null)]
        .into_iter()
        .chain(js::at(cfg, &["share", "borrow", "bobs"]).and_then(Value::as_array).cloned().unwrap_or_default().iter().map(|b| b.get("passcode").cloned().unwrap_or(Value::Null)))
        .chain(js::at(cfg, &["telegram", "token"]).filter(|v| truthy(Some(v))).cloned())
        .map(|x| js::trim(&str_or_empty(Some(&x))).to_string())
        .collect();
    secrets.extend(SECRET_ENV.iter().map(|k| js::trim(m.env.get(*k).map(String::as_str).unwrap_or("")).to_string()));
    secrets.retain(|x| js::len16(x) >= 4);
    let home = m.home_dir.display().to_string();
    let mut homes: Vec<String> = vec![];
    let sep = if m.platform == "win32" { '\\' } else { '/' };
    for h in [home.clone(), home.split(sep).collect::<Vec<_>>().join("/"), home.split('/').collect::<Vec<_>>().join("\\")] {
        if js::len16(&h) > 3 && !homes.contains(&h) {
            homes.push(h);
        }
    }
    let host = m.env.get("COMPUTERNAME").or_else(|| m.env.get("HOSTNAME")).cloned().unwrap_or_default();
    let mut extra: Vec<String> = vec![];
    for w in hide {
        let w = js::trim(w).to_string();
        if js::len16(&w) >= 2 && !extra.contains(&w) {
            extra.push(w);
        }
    }
    extra.truncate(50);
    move |text: &str| {
        let mut t = text.to_string();
        for w in &extra {
            t = jsre::replace(&format!(r"(?<![\w]){}(?![\w])", esc(w)), "gi", &t, "[hidden]");
        }
        t = jsre::replace(EMAIL, "g", &t, "[email]");
        t = jsre::replace(WIN_PATH, "g", &t, "…\\");
        t = jsre::replace(UNC_PATH, "g", &t, "…\\");
        t = jsre::replace(NIX_PATH, "g", &t, "…/");
        // scrubber
        for s in &secrets {
            t = swap_all(&t, s, "[hidden]");
        }
        for re in SECRET_VALUE {
            t = jsre::replace(re, "g", &t, "[hidden]");
        }
        for h in &homes {
            t = swap_all(&t, h, "<home>");
        }
        for n in &names {
            t = jsre::replace(&format!(r"(?<![\w]){}(?![\w])", esc(n)), "gi", &t, "the owner");
        }
        if js::len16(&host) >= 3 {
            t = jsre::replace(&format!(r"(?<![\w-]){}(?![\w-])", esc(&host)), "gi", &t, "the replicant matrix");
        }
        t = jsre::replace(r"\b100\.(?:6[4-9]|[7-9]\d|1[01]\d|12[0-7])\.\d{1,3}\.\d{1,3}\b", "g", &t, "[tailscale address]");
        t = jsre::replace(r"\b[a-z0-9-]+\.[a-z0-9-]+\.ts\.net\b", "gi", &t, "[tailscale name]");
        // shareScrubber, after the scrubber
        t = jsre::replace_js(r#"<home>[\\/]?(?:[^\s"'<>|]*[\\/])?([^\\/\s"'<>|]*)"#, "g", &t, "…/$1");
        t = jsre::replace(r"\bthe owner\b", "g", &t, "[name]");
        jsre::replace(LAN_IP, "g", &t, "[home network address]")
    }
}

fn html_esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}

struct Shared {
    role: String,
    at: Value,
    text: String,
    media: Option<Vec<(Value, String)>>,
}

/// chat-files.js sharePageHtml.
fn share_page_html(m: &Machine, title: &str, msgs: &[Shared], now: f64) -> String {
    let stamp = |v: &Value| crate::chat_export::stamp(m, v);
    let rows: Vec<String> = msgs
        .iter()
        .map(|x| {
            let you = x.role == "user";
            let time = if truthy(Some(&x.at)) { format!(" <time>{}</time>", html_esc(&stamp(&x.at))) } else { String::new() };
            let files: String = x.media.iter().flatten().map(|(k, n)| format!("<p class=\"file\">({}: {})</p>", html_esc(&if truthy(Some(k)) { js::string(Some(k)) } else { "file".into() }), html_esc(n))).collect();
            format!("<article class=\"{}\"><header>{}{time}</header><div>{}</div>{files}</article>", if you { "you" } else { "bob" }, if you { "Me" } else { "Bob" }, html_esc(&x.text))
        })
        .collect();
    let day = js::slice(&stamp(&js::num(now)), 10);
    format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'">
<title>{t}</title>
<style>
:root {{ --bg: #f6f5f2; --card: #fff; --you: #e3eef6; --text: #1d1d1f; --muted: #6b6b70; --line: #ddd; }}
@media (prefers-color-scheme: dark) {{ :root {{ --bg: #17181a; --card: #222326; --you: #1f3340; --text: #ececec; --muted: #9a9aa0; --line: #333; }} }}
body {{ margin: 0; background: var(--bg); color: var(--text); font: 16px/1.5 system-ui, -apple-system, "Segoe UI", Roboto, sans-serif; }}
main {{ max-width: 760px; margin: 0 auto; padding: 24px 16px 40px; }}
h1 {{ font-size: 1.4em; margin: 0 0 4px; }} .about {{ color: var(--muted); font-size: .85em; margin: 0 0 20px; }}
article {{ background: var(--card); border: 1px solid var(--line); border-radius: 12px; padding: 10px 14px; margin: 10px 0; }}
article.you {{ background: var(--you); margin-left: 12%; }} article.bob {{ margin-right: 12%; }}
header {{ font-weight: 600; font-size: .85em; margin-bottom: 4px; }} time {{ font-weight: 400; color: var(--muted); margin-left: 6px; }}
article div {{ white-space: pre-wrap; overflow-wrap: anywhere; }} .file {{ color: var(--muted); font-size: .85em; margin: 6px 0 0; }}
footer {{ color: var(--muted); font-size: .8em; margin-top: 24px; text-align: center; }}
</style></head>
<body><main><h1>{t}</h1><p class="about">A chat with Bob, shared {day}. {n} message{s}.</p>
{rows}
<footer>Shared from Bob, a helper that runs on its owner's own computer. Names, folders and addresses were taken out.</footer></main></body></html>
"#,
        t = html_esc(title),
        day = html_esc(&day),
        n = msgs.len(),
        s = if msgs.len() == 1 { "" } else { "s" },
        rows = rows.join("\n"),
    )
}

/// chat-files.js shareChat at `now`: None when there is no such chat.
pub fn share_chat(b: &Brain, id: &str, hide: &[String], last: usize, now: f64) -> Result<Option<Value>, String> {
    if !chats::chat_ids(b).iter().any(|x| x == id) {
        return Ok(None);
    }
    let cfg = b.cfg();
    let scrub = share_scrubber(&cfg, &b.machine, hide);
    let c = crate::chat_export::chat_for_saving(b, id)?;
    let total = c.messages.len();
    let mut changed = 0;
    let mut tidy = |s: &str| {
        let t = scrub(s);
        if t != s {
            changed += 1;
        }
        t
    };
    let from = if last > 0 { total.saturating_sub(last) } else { 0 };
    let mut msgs: Vec<Shared> = vec![];
    for m in &c.messages[from..] {
        let text = tidy(&crate::chat_export::plain_for_paper(&m.text));
        let media = m.media.as_ref().map(|l| l.iter().map(|(k, n)| (k.clone(), tidy(n))).collect());
        msgs.push(Shared { role: m.role.clone(), at: m.at.clone(), text, media });
    }
    let title = scrub(&c.title);
    let saved = crate::chat_export::Chat { title: title.clone(), messages: vec![] };
    let name = crate::chat_export::file_name_for(&saved, "html", &b.machine, now).replacen("Bob chat - ", "Bob chat (shared) - ", 1);
    let html = share_page_html(&b.machine, &title, &msgs, now);
    let list: Vec<Value> = msgs
        .iter()
        .map(|x| {
            let mut o = Map::new();
            o.insert("role".into(), json!(x.role));
            o.insert("at".into(), x.at.clone());
            o.insert("text".into(), json!(x.text));
            if let Some(md) = &x.media {
                o.insert("media".into(), Value::Array(md.iter().map(|(k, n)| json!({ "kind": k, "name": n })).collect()));
            }
            Value::Object(o)
        })
        .collect();
    Ok(Some(json!({ "title": title, "messages": list, "changed": changed, "total": total, "name": name, "html": html })))
}

/// POST /api/chats/share.
pub fn post_share(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    if cfg.get("chatFiles") != Some(&json!(true)) {
        return Reply::err(403, crate::chat_export::OFF);
    }
    let bd = body(c);
    let id = safe_id(&str_or_empty(bd.get("id")));
    let hide: Vec<String> = match bd.get("hide").filter(|v| truthy(Some(v))) {
        Some(Value::Array(a)) => a.iter().take(50).map(|x| js::string(Some(x))).collect(),
        Some(v) => vec![js::string(Some(v))],
        None => vec![],
    };
    let last = js::number(bd.get("last"));
    let last = if last.is_nan() { 0.0 } else { last.clamp(0.0, 5000.0) };
    match share_chat(b, &id, &hide, last as usize, js::now_ms()) {
        Ok(Some(r)) => Reply::ok(r),
        Ok(None) => Reply::err(404, "No such chat."),
        Err(e) => Reply::err(500, &e),
    }
}

// ---- Bringing chats in (chat-files.js lookAtFile and bringIn, lab-build-read.js conversationsOf) ------------------

const MAX_IMPORT_BYTES: usize = 200 * 1024 * 1024;
const MAX_CHATS: usize = 2000;
const RECENT: usize = 40;

/// One conversation in a file: where it came from, its id there, its title, its time and what was said.
#[derive(Clone)]
pub struct Conv {
    pub source: String,
    pub id: String,
    pub title: String,
    pub at: f64,
    pub turns: Vec<(String, f64, String)>,
}

/// lab-build-read.js ms: seconds or milliseconds, or a date read as Date.parse reads it; 0 when there is none.
fn ms(m: &Machine, v: &Value) -> f64 {
    match v {
        Value::Null => 0.0,
        Value::String(s) if s.is_empty() => 0.0,
        Value::Number(n) => {
            let t = n.as_f64().unwrap_or(0.0);
            if t < 1e12 {
                js::round(t * 1000.0)
            } else {
                t
            }
        }
        Value::String(s) => {
            let s = if s.len() > 10 && s.as_bytes()[10] == b' ' { format!("{}T{}", &s[..10], &s[11..]) } else { s.clone() };
            let d = crate::everyday::date_parse(m, &s);
            if d.is_finite() {
                d
            } else {
                0.0
            }
        }
        _ => 0.0,
    }
}

fn turns_of(m: &Machine, t: Vec<Turn>) -> Vec<(String, f64, String)> {
    t.into_iter().map(|x| (x.role, ms(m, &x.at), x.text)).collect()
}

/// lab-build-read.js bobTurns.
fn bob_turns(m: &Machine, msgs: Option<&Value>) -> Vec<(String, f64, String)> {
    let Some(Value::Array(a)) = msgs else { return vec![] };
    a.iter()
        .filter(|x| truthy(Some(x)) && matches!(role(x), "user" | "assistant") && !truthy(x.get("tool_calls")) && !truthy(x.get("forgotten")))
        .map(|x| {
            let text = match x.get("text") {
                Some(t) if role(x) == "user" && !t.is_null() => survey::clean(Some(t)),
                _ => survey::clean(Some(&survey::text_of(x.get("content")))),
            };
            (role(x).to_string(), ms(m, x.get("at").unwrap_or(&Value::Null)), text)
        })
        .filter(|t| !t.2.is_empty())
        .collect()
}

/// lab-build-read.js bobMarkdownTurns: a chat Bob saved as Markdown.
fn bob_markdown(m: &Machine, raw: &str) -> Option<Conv> {
    let text = raw.replace("\r\n", "\n");
    let heads = jsre::all(r"^### (You|Bob)(?: · (.+))?$", "gm", &text);
    if heads.len() < 2 {
        return None;
    }
    let title = jsre::first(r"^# (.+)$", "m", &text).and_then(|g| g[1].clone()).map(|x| x.1).unwrap_or_default();
    let mut turns = vec![];
    for (i, h) in heads.iter().enumerate() {
        let (start, whole) = h[0].clone().unwrap();
        let end = heads.get(i + 1).map(|n| n[0].as_ref().unwrap().0).unwrap_or(text.len());
        let body = jsre::replace(r"\n---\s*$", "", &text[start + whole.len()..end], "");
        let at = h[2].as_ref().map(|x| ms(m, &json!(x.1))).unwrap_or(0.0);
        let t = survey::clean(Some(&json!(body)));
        if !t.is_empty() {
            turns.push((if h[1].as_ref().unwrap().1 == "You" { "user" } else { "assistant" }.to_string(), at, t));
        }
    }
    (!turns.is_empty()).then(|| Conv { source: "bob".into(), id: String::new(), title: js::trim(&title).to_string(), at: 0.0, turns })
}

fn s_of(v: Option<&Value>) -> String {
    str_or_empty(v)
}

/// lab-build-read.js conversationsOf (fromJson).
fn from_json(m: &Machine, j: &Value) -> Vec<Conv> {
    let list: Vec<Value> = match j {
        Value::Array(a) => a.clone(),
        x => vec![x.clone()],
    };
    if list.iter().any(|c| truthy(Some(c)) && truthy(c.get("mapping"))) {
        return list
            .iter()
            .filter(|c| truthy(c.get("mapping")))
            .map(|c| Conv { source: "chatgpt".into(), id: s_of(c.get("conversation_id").filter(|v| truthy(Some(v))).or(c.get("id"))), title: s_of(c.get("title")), at: ms(m, c.get("create_time").unwrap_or(&Value::Null)), turns: turns_of(m, survey::chatgpt_turns(c)) })
            .collect();
    }
    if list.iter().any(|c| matches!(c.get("chat_messages"), Some(Value::Array(_)))) {
        return list
            .iter()
            .filter(|c| matches!(c.get("chat_messages"), Some(Value::Array(_))))
            .map(|c| Conv { source: "claude".into(), id: s_of(c.get("uuid")), title: s_of(c.get("name")), at: ms(m, c.get("created_at").unwrap_or(&Value::Null)), turns: turns_of(m, survey::claude_turns(c)) })
            .collect();
    }
    if j.get("bob") == Some(&json!("chat")) && matches!(j.get("messages"), Some(Value::Array(_))) {
        return vec![Conv { source: "bob".into(), id: s_of(j.get("id")), title: s_of(j.get("title")), at: ms(m, j.get("started").unwrap_or(&Value::Null)), turns: bob_turns(m, j.get("messages")) }];
    }
    if list.iter().any(survey::is_open_webui) {
        return list
            .iter()
            .filter(|c| survey::is_open_webui(c))
            .map(|c| {
                let ow = survey::ow_chat(c);
                let id = if truthy(c.get("id")) { s_of(c.get("id")) } else { s_of(ow.get("id")) };
                let title = if truthy(c.get("title")) { s_of(c.get("title")) } else { s_of(ow.get("title")) };
                Conv { source: "openwebui".into(), id, title, at: ms(m, c.get("created_at").unwrap_or(&Value::Null)), turns: turns_of(m, survey::open_webui_turns(c)) }
            })
            .collect();
    }
    let turns = bob_turns(m, if j.is_array() { Some(j) } else { j.get("messages") });
    if turns.is_empty() {
        return vec![];
    }
    vec![Conv { source: "bob".into(), id: String::new(), title: s_of(j.get("title")), at: 0.0, turns }]
}

/// lab-build-read.js conversationsOf: every conversation in a file, or None when it isn't a chat Bob knows.
pub fn conversations_of(m: &Machine, raw: &str, file: &str) -> Option<Vec<Conv>> {
    let mut out: Vec<Conv> = vec![];
    if file.to_lowercase().ends_with(".jsonl") {
        for line in raw.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)) {
            if js::trim(line).is_empty() {
                continue;
            }
            if let Ok(j) = serde_json::from_str::<Value>(line) {
                out.extend(from_json(m, &j));
            }
        }
    } else {
        match serde_json::from_str::<Value>(raw.strip_prefix('\u{feff}').unwrap_or(raw)) {
            Ok(j @ (Value::Object(_) | Value::Array(_))) => out = from_json(m, &j),
            _ => {
                if let Some(md) = bob_markdown(m, raw) {
                    out = vec![md];
                } else if let Some(t) = survey::transcript_turns(raw) {
                    out = vec![Conv { source: "transcript".into(), id: String::new(), title: String::new(), at: 0.0, turns: turns_of(m, t) }];
                }
            }
        }
    }
    out.retain(|c| !c.turns.is_empty());
    (!out.is_empty()).then_some(out)
}

/// chat-files.js importId: the same conversation always gets the same chat id.
fn import_id(c: &Conv) -> String {
    let key = if !c.id.is_empty() {
        format!("{}:{}", c.source, c.id)
    } else {
        format!("{}:{}:{}", c.source, c.title, c.turns.iter().take(4).map(|t| js::slice(&t.2, 200)).collect::<Vec<_>>().join("|"))
    };
    format!("in-{}-{}", js::slice(&c.source, 9), &crate::hash::sha256_hex(key.as_bytes())[..16])
}

/// chat-files.js titleOf.
fn title_of(c: &Conv) -> String {
    let t = js::slice(js::trim(&js::squash_space(&c.title)), 70);
    if !t.is_empty() {
        return t;
    }
    let first = c.turns.iter().find(|t| t.0 == "user").map(|t| t.2.clone()).unwrap_or_else(|| "(no words)".into());
    js::slice(js::trim(&js::squash_space(&first)), 70)
}

fn source_words(s: &str) -> String {
    match s {
        "chatgpt" => "ChatGPT",
        "claude" => "Claude",
        "openwebui" => "Open WebUI",
        "bob" => "Bob",
        "transcript" => "a transcript",
        x => x,
    }
    .to_string()
}

/// The file looked at last: (the home's data folder, token, conversations, when). One at a time, as Node holds it.
static HELD: Mutex<Option<(PathBuf, String, Vec<Conv>, f64)>> = Mutex::new(None);

/// chat-files.js lookAtFile.
fn look_at_file(b: &Brain, raw: &str, name: &str) -> Result<(Vec<Value>, usize, Vec<Conv>), String> {
    let Some(convs) = conversations_of(&b.machine, raw, name) else {
        return Err("Bob doesn't know this kind of file. He can bring in exports from ChatGPT, Claude and Open WebUI (conversations.json, or the .json Export chats gives you), chats he saved himself (JSON or Markdown), and transcripts with \"Name: words\" lines.".into());
    };
    let have = chats::chat_ids(b);
    let more = convs.len().saturating_sub(MAX_CHATS);
    let convs: Vec<Conv> = convs.into_iter().take(MAX_CHATS).collect();
    let list = convs
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let id = import_id(c);
            let at = if c.at != 0.0 { c.at } else { c.turns.iter().find(|t| t.1 != 0.0).map(|t| t.1).unwrap_or(0.0) };
            json!({ "n": i, "id": id, "title": title_of(c), "source": c.source, "from": source_words(&c.source), "messages": c.turns.len(), "at": js::num(at), "here": have.contains(&id) })
        })
        .collect();
    Ok((list, more, convs))
}

/// POST /api/chats/look: a file's bytes; its name in the x-file-name header.
pub fn post_look(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = import_gate(b, c) {
        return r;
    }
    if c.raw.len() > MAX_IMPORT_BYTES {
        return Reply::err(413, "That file is over 200 MB. Split it, or bring in the conversations.json from inside the export zip.");
    }
    let name = crate::chat_export::decode_uri_component(&js::slice(&c.file_name, 200)).unwrap_or_else(|| js::slice(&c.file_name, 200));
    let raw = String::from_utf8_lossy(&c.raw);
    let mut held = HELD.lock().unwrap();
    match look_at_file(b, &raw, &name) {
        Err(why) => {
            *held = None;
            Reply::ok(json!({ "ok": false, "why": why }))
        }
        Ok((list, more, convs)) => {
            let token = crate::agent::live::new_uuid();
            *held = Some((b.home.data_dir.clone(), token.clone(), convs, js::now_ms()));
            Reply::ok(json!({ "ok": true, "token": token, "chats": list, "more": more }))
        }
    }
}

fn import_gate(b: &Brain, c: &Call) -> Option<Reply> {
    if !c.local {
        return Some(Reply::err(403, "Chats can only be brought in on this replicant matrix itself."));
    }
    if b.cfg().get("chatFiles") != Some(&json!(true)) {
        return Some(Reply::err(403, crate::chat_export::OFF));
    }
    None
}

/// chat-files.js bringIn at `now`: (done, skipped).
pub fn bring_in(b: &Brain, convs: &[Conv], picks: &[usize], now: f64) -> (Vec<Value>, Vec<Value>) {
    let mut done = vec![];
    let mut skipped = vec![];
    let dir = sessions(b);
    for &n in picks {
        let Some(c) = convs.get(n) else { continue };
        let id = import_id(c);
        if dir.join(format!("{id}.json")).exists() {
            skipped.push(json!(id));
            continue;
        }
        let mut last = c.at;
        let mut msgs: Vec<Value> = c
            .turns
            .iter()
            .map(|t| {
                last = if t.1 != 0.0 { t.1 } else if last != 0.0 { last } else { now };
                json!({ "id": crate::agent::live::new_msg_id(), "at": js::num(last), "role": t.0, "content": t.2 })
            })
            .collect();
        if msgs.is_empty() {
            continue;
        }
        let title = title_of(c);
        msgs[0]["chatTitle"] = json!(title);
        msgs[0]["from"] = json!(c.source);
        let cut = msgs.len().saturating_sub(RECENT);
        if cut > 0 {
            write_chat_json(&dir.join(format!("{id}.older.json")), &Value::Array(msgs[..cut].to_vec()));
        } else {
            let _ = std::fs::remove_file(dir.join(format!("{id}.older.json")));
        }
        write_chat_json(&dir.join(format!("{id}.json")), &Value::Array(msgs[cut..].to_vec()));
        done.push(json!({ "id": id, "title": title, "messages": msgs.len() }));
    }
    (done, skipped)
}

/// POST /api/chats/bring-in { token, picks }.
pub fn post_bring_in(b: &Brain, c: &Call) -> Reply {
    if let Some(r) = import_gate(b, c) {
        return r;
    }
    let bd = body(c);
    let mut held = HELD.lock().unwrap();
    let fresh = held.as_ref().is_some_and(|(home, token, _, at)| *home == b.home.data_dir && bd.get("token") == Some(&json!(token)) && js::now_ms() - at <= 30.0 * 60_000.0);
    if !fresh {
        return Reply::err(409, "Pick the file again (Bob only holds it for half an hour).");
    }
    let (_, _, convs, _) = held.take().unwrap();
    let picks: Vec<usize> = js::concat_list(bd.get("picks").filter(|v| truthy(Some(v))))
        .iter()
        .map(|x| js::number(Some(x)))
        .filter(|n| n.is_finite() && n.fract() == 0.0)
        .take(MAX_CHATS)
        .filter(|n| *n >= 0.0)
        .map(|n| n as usize)
        .collect();
    let (done, skipped) = bring_in(b, &convs, &picks, js::now_ms());
    let s = |n: usize| if n == 1 { "" } else { "s" };
    log(b, "chats", &format!("brought in {} chat{}{}", done.len(), s(done.len()), if skipped.is_empty() { String::new() } else { format!(", {} already here", skipped.len()) }));
    Reply::ok(json!({ "ok": true, "done": done, "skipped": skipped }))
}
