// What one turn changed, so Undo can take the whole turn back (Bob's turn-changes.js, reliability item 238). Always on;
// nothing here reaches the brain.
//
// While a tool runs for a turn, the turn is known to every save under it (Node: AsyncLocalStorage; here: the job's
// thread, since a turn's tools run on it). The first time a turn changes a file, what the file held is kept in
// inn/bob/turn-changes/<turn>.json and a .bin beside it (up to 2 MB a file, 20 MB a turn). Undo puts every file back
// the way it was before the turn, newest change first, but only a file that still holds what the turn left in it:
// anything changed since is left alone and named. A file the turn made is moved to inn/bob/backups/undone, never
// deleted. Records go after a week.

use crate::hash::{sha1_hex, sha256_hex};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

pub const MAX_FILE: u64 = 2 * 1024 * 1024;
pub const MAX_TURN: u64 = 20 * 1024 * 1024;
pub const KEEP_MS: i64 = 7 * 86_400_000;

/// The turn a tool runs for (turn-changes.js inTurn's scope).
#[derive(Debug, Clone)]
pub struct Scope {
    /// Bob's data folder (inn/bob).
    pub data_dir: PathBuf,
    pub session: String,
    pub ask: String,
    pub job: String,
    pub tool: String,
    /// When the record was started (milliseconds since 1970).
    pub now: i64,
    pending: Vec<PathBuf>,
}

impl Scope {
    pub fn new(data_dir: &Path, session: &str, ask: &str, job: &str, tool: &str, now: i64) -> Scope {
        Scope { data_dir: data_dir.to_path_buf(), session: session.into(), ask: ask.into(), job: job.into(), tool: tool.into(), now, pending: Vec::new() }
    }
}

thread_local! {
    static TURN: RefCell<Option<Scope>> = const { RefCell::new(None) };
}

fn dir_of(data_dir: &Path) -> PathBuf {
    data_dir.join("turn-changes")
}

/// turn-changes.js turnKey: the record's name for a chat's message.
pub fn turn_key(session: &str, ask: &str) -> String {
    sha1_hex(format!("{session}\n{ask}").as_bytes())[..20].to_string()
}

fn rec_file(data_dir: &Path, session: &str, ask: &str) -> PathBuf {
    dir_of(data_dir).join(format!("{}.json", turn_key(session, ask)))
}

fn read_rec(f: &Path) -> Option<Value> {
    let t = std::fs::read_to_string(f).ok()?;
    serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok().filter(Value::is_object)
}

/// saving.js saveJson(file, rec, 0): whole or not at all.
fn write_rec(f: &Path, rec: &Value) {
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = f.with_extension(format!("json.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, serde_json::to_string(rec).unwrap_or_default()).is_ok() && std::fs::rename(&tmp, f).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

fn hash_of(f: &Path) -> Value {
    std::fs::read(f).map(|b| json!(sha256_hex(&b))).unwrap_or(Value::Null)
}

/// Run `f` as part of a turn (turn-changes.js inTurn). Returns what `f` returned and how many files the turn's record
/// holds when this tool changed one (0 when it changed nothing): Node says turn-changed then.
pub fn in_turn<T>(scope: Scope, f: impl FnOnce() -> T) -> (T, usize) {
    let was = TURN.with(|t| t.borrow_mut().replace(scope));
    let out = f();
    let n = after_changes();
    TURN.with(|t| *t.borrow_mut() = was);
    (out, n)
}

/// `in_turn` in two halves, for a tool whose run the turn itself drives (ask_specialist: the hat's own tool calls run
/// inside it, each in its own scope). Returns the scope that was in place, for `leave`.
pub fn enter(scope: Scope) -> Option<Scope> {
    TURN.with(|t| t.borrow_mut().replace(scope))
}

/// The end of a scope `enter` started: the files it changed go on the record, and the scope before it is back.
pub fn leave(was: Option<Scope>) -> usize {
    let n = after_changes();
    TURN.with(|t| *t.borrow_mut() = was);
    n
}

/// turn-changes.js beforeChange: before a file changes inside a turn, what it held is kept (once per file per turn).
pub fn before_change(file: &Path) {
    TURN.with(|t| {
        // A save the record itself makes (write_rec) finds the scope held, and is no change of the turn's.
        let Ok(mut t) = t.try_borrow_mut() else { return };
        let Some(s) = t.as_mut() else { return };
        let f = crate::js::resolve(file);
        let dir = dir_of(&s.data_dir);
        if f.starts_with(&dir) || f.file_name().is_some_and(|n| n == "memory-changes.jsonl") {
            return;
        }
        let rf = rec_file(&s.data_dir, &s.session, &s.ask);
        let mut rec = read_rec(&rf).unwrap_or_else(|| json!({ "sessionId": s.session, "askId": s.ask, "jobId": if s.job.is_empty() { Value::Null } else { json!(s.job) }, "at": s.now, "bytes": 0, "files": [] }));
        if !s.pending.contains(&f) {
            s.pending.push(f.clone());
        }
        let fs = f.display().to_string();
        if rec["files"].as_array().is_some_and(|l| l.iter().any(|x| x["file"] == fs.as_str())) {
            return;
        }
        let n = rec["files"].as_array().map_or(0, Vec::len);
        let mut entry = json!({ "file": fs, "existed": false, "tool": s.tool });
        if let Ok(meta) = std::fs::metadata(&f) {
            if meta.is_file() {
                entry["existed"] = json!(true);
                let bytes = rec["bytes"].as_u64().unwrap_or(0);
                if meta.len() > MAX_FILE || bytes + meta.len() > MAX_TURN {
                    entry["tooBig"] = json!(true);
                } else if let Ok(b) = std::fs::read(&f) {
                    let stem = rf.file_stem().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                    let blob = format!("{stem}-{n}.bin");
                    let _ = std::fs::create_dir_all(&dir);
                    if std::fs::write(dir.join(&blob), &b).is_ok() {
                        entry["blob"] = json!(blob);
                        rec["bytes"] = json!(bytes + b.len() as u64);
                    }
                }
            }
        }
        if let Some(l) = rec["files"].as_array_mut() {
            l.push(entry);
        }
        write_rec(&rf, &rec);
    });
}

/// turn-changes.js afterChange: after a save inside a turn, what the file holds now, so Undo can tell whether someone
/// changed it since.
pub fn after_change(file: &Path) {
    TURN.with(|t| {
        let Ok(t) = t.try_borrow() else { return };
        let Some(s) = t.as_ref() else { return };
        let f = crate::js::resolve(file);
        if !s.pending.contains(&f) {
            return;
        }
        let rf = rec_file(&s.data_dir, &s.session, &s.ask);
        let Some(mut rec) = read_rec(&rf) else { return };
        let fs = f.display().to_string();
        if let Some(e) = rec["files"].as_array_mut().and_then(|l| l.iter_mut().find(|x| x["file"] == fs.as_str())) {
            e["after"] = hash_of(&f);
            write_rec(&rf, &rec);
        }
    });
}

/// turn-changes.js afterChanges: after the tool, what each changed file holds now. Returns the record's file count
/// when this tool changed something, else 0.
fn after_changes() -> usize {
    TURN.with(|t| {
        let mut t = t.borrow_mut();
        let Some(s) = t.as_mut() else { return 0 };
        if s.pending.is_empty() {
            return 0;
        }
        let rf = rec_file(&s.data_dir, &s.session, &s.ask);
        let Some(mut rec) = read_rec(&rf) else { return 0 };
        for e in rec["files"].as_array_mut().into_iter().flatten() {
            let f = PathBuf::from(e["file"].as_str().unwrap_or(""));
            if s.pending.contains(&f) {
                e["after"] = hash_of(&f);
            }
        }
        s.pending.clear();
        write_rec(&rf, &rec);
        rec["files"].as_array().map_or(0, Vec::len)
    })
}

/// Whether a save on this thread is part of a turn.
pub fn in_scope() -> bool {
    TURN.with(|t| t.borrow().is_some())
}

/// turn-changes.js changedTurns: the messages in a chat whose turn changed something (for the ... menu).
pub fn changed_turns(data_dir: &Path, session: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir_of(data_dir)) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "json") {
            continue;
        }
        if let Some(r) = read_rec(&p) {
            if r["sessionId"] == session && r["files"].as_array().is_some_and(|l| !l.is_empty()) {
                out.push(crate::js::string(r.get("askId")));
            }
        }
    }
    out
}

/// What Undo did: the files put back, and those left as they are with why.
#[derive(Debug, Clone, PartialEq)]
pub struct Undone {
    pub restored: Vec<String>,
    pub skipped: Vec<(String, String)>,
}

/// turn-changes.js undoTurn: the whole turn taken back. `now` names the copy of a file the turn made.
pub fn undo_turn(data_dir: &Path, session: &str, ask: &str, now: i64) -> Result<Undone, String> {
    let rf = rec_file(data_dir, session, ask);
    let rec = read_rec(&rf).filter(|r| r["files"].as_array().is_some_and(|l| !l.is_empty()));
    let Some(rec) = rec else { return Err("There is nothing to undo for that message (or it's more than a week old).".into()) };
    let files = rec["files"].as_array().cloned().unwrap_or_default();
    let (mut restored, mut skipped) = (Vec::new(), Vec::new());
    for e in files.iter().rev() {
        let file = e["file"].as_str().unwrap_or("").to_string();
        let path = PathBuf::from(&file);
        if e["tooBig"] == true {
            skipped.push((file, "too big to keep a copy of".to_string()));
            continue;
        }
        let now_bytes = std::fs::read(&path).ok();
        let now_hash = now_bytes.as_ref().map(|b| json!(sha256_hex(b))).unwrap_or(Value::Null);
        if let Some(after) = e.get("after") {
            if *after != now_hash {
                skipped.push((file, "changed since".to_string()));
                continue;
            }
        }
        let res: Result<bool, String> = (|| {
            if e["existed"] == true {
                let blob = dir_of(data_dir).join(e["blob"].as_str().unwrap_or(""));
                let b = std::fs::read(&blob).map_err(|x| x.to_string())?;
                save_raw(&path, &b).map_err(|x| x.to_string())?;
                Ok(true)
            } else if now_bytes.is_some() {
                let base = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let to = data_dir.join("backups").join("undone").join(format!("{now}-{base}"));
                if let Some(d) = to.parent() {
                    std::fs::create_dir_all(d).map_err(|x| x.to_string())?;
                }
                if std::fs::rename(&path, &to).is_err() {
                    std::fs::copy(&path, &to).map_err(|x| x.to_string())?;
                    let _ = std::fs::remove_file(&path);
                }
                Ok(true)
            } else {
                Ok(false)
            }
        })();
        match res {
            Ok(true) => restored.push(file),
            Ok(false) => {}
            Err(why) => skipped.push((file, crate::js::slice(&why, 80))),
        }
    }
    let _ = std::fs::remove_file(&rf);
    for e in &files {
        if let Some(b) = e["blob"].as_str() {
            let _ = std::fs::remove_file(dir_of(data_dir).join(b));
        }
    }
    Ok(Undone { restored, skipped })
}

/// Undo isn't a turn: written whole, without a record.
fn save_raw(file: &Path, b: &[u8]) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = PathBuf::from(format!("{}.{}-undo.bob-tmp", file.display(), std::process::id()));
    std::fs::write(&tmp, b)?;
    if std::fs::rename(&tmp, file).is_err() {
        std::fs::copy(&tmp, file)?;
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(())
}

fn base(f: &str) -> String {
    Path::new(f).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| f.to_string())
}

/// turn-changes.js undoLine: the plain line under the chat after Undo.
pub fn undo_line(r: &Undone) -> String {
    let n = r.restored.len();
    let put = if n > 0 {
        format!("Put back {} the way {} before that message.", if n == 1 { base(&r.restored[0]) } else { format!("{n} files") }, if n == 1 { "it was" } else { "they were" })
    } else {
        "Nothing needed putting back.".to_string()
    };
    let left = if r.skipped.is_empty() {
        String::new()
    } else {
        let names: Vec<String> = r.skipped.iter().take(4).map(|(f, why)| format!("{} ({why})", base(f))).collect();
        format!(" Left as {}: {}{}.", if r.skipped.len() == 1 { "it is" } else { "they are" }, names.join(", "), if r.skipped.len() > 4 { "…" } else { "" })
    };
    put + &left
}

/// POST /api/turn-undo's answer: { restored, skipped, text }, or 400 { error }.
pub fn undo_reply(data_dir: &Path, session: &str, ask: &str, now: i64) -> crate::Reply {
    match undo_turn(data_dir, session, ask, now) {
        Ok(r) => crate::Reply::ok(json!({ "restored": r.restored, "skipped": r.skipped.iter().map(|(f, w)| json!({ "file": f, "why": w })).collect::<Vec<_>>(), "text": undo_line(&r) })),
        Err(e) => crate::Reply::json(400, json!({ "error": e })),
    }
}

/// turn-changes.js pruneTurns: records older than a week go. Returns how many records went.
pub fn prune(data_dir: &Path, now: i64) -> usize {
    let mut n = 0;
    let Ok(rd) = std::fs::read_dir(dir_of(data_dir)) else { return 0 };
    for e in rd.flatten() {
        let p = e.path();
        let m = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
        if m.is_some_and(|m| now - m > KEEP_MS) && std::fs::remove_file(&p).is_ok() && p.extension().is_some_and(|x| x == "json") {
            n += 1;
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_is_recorded_and_undone() {
        let root = std::env::temp_dir().join(format!("ls-turn-changes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let data = root.join("inn").join("bob");
        std::fs::create_dir_all(&data).unwrap();
        let old = root.join("notes.md");
        std::fs::write(&old, "first\n").unwrap();
        let new = root.join("new.txt");
        assert_eq!(turn_key("main", "b8041b64"), "efb678858386f6cf04cd");
        let ((), n) = in_turn(Scope::new(&data, "main", "a1", "job", "edit_file", 5), || {
            for (f, t) in [(&old, "one\n"), (&new, "made\n")] {
                before_change(f);
                std::fs::write(f, t).unwrap();
                after_change(f);
            }
        });
        assert_eq!(n, 2);
        assert_eq!(changed_turns(&data, "main"), vec!["a1".to_string()]);
        let ((), none) = in_turn(Scope::new(&data, "main", "a2", "job", "list_folder", 5), || {});
        assert_eq!(none, 0, "a tool that saved nothing leaves no record");
        let r = undo_turn(&data, "main", "a1", 9).unwrap();
        assert_eq!(r.restored.len(), 2);
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "first\n");
        assert!(!new.exists() && data.join("backups").join("undone").join("9-new.txt").exists());
        assert_eq!(undo_line(&r), "Put back 2 files the way they were before that message.");
        assert!(undo_turn(&data, "main", "a1", 9).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }
}
