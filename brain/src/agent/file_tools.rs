// The documents group's file tools and what goes with them (tools.js write_file, edit_file, search_files; made.js;
// files.js describe; verify.js afterTool for the two that save): each tool's `check` (the OK card it asks for, with
// the change it makes as a diff), the run, the backup kept before a file is changed, the check that the save really
// landed, and the Made by Bob list (made.json) that a saved file goes on.
//
// Everything about the computer comes from `Env` and the clock is passed in, so tests run these inside a temp home.

use super::run_tools::{self, Ctx};
use super::{jsre, unsupported, Built, Env};
use crate::js;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// tools.js BLOCKED_EXT: program and script files Bob doesn't write outside a project.
const BLOCKED_EXT: &[&str] = &[".exe", ".msi", ".bat", ".cmd", ".ps1", ".psm1", ".vbs", ".js", ".mjs", ".cjs", ".jse", ".wsf", ".hta", ".scr", ".lnk", ".reg", ".dll", ".com", ".jar", ".sh", ".bash", ".zsh", ".py", ".pyw", ".command", ".desktop", ".app"];

/// What a tool's check asks on its card: the words, and the change as - and + lines when there is one. A check that
/// gives back plain words has no diff (Node's string need).
#[derive(Debug, Clone, PartialEq)]
pub struct Need {
    pub text: String,
    pub diff: Option<String>,
}

impl Need {
    pub(crate) fn words(t: String) -> Need {
        Need { text: t, diff: None }
    }
}

fn arg<'a>(args: &'a Value, k: &str) -> Option<&'a Value> {
    args.get(k).filter(|v| !v.is_null())
}

/// String(x ?? '') as JavaScript writes it.
fn text_of(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(o) => js::string(Some(o)),
    }
}

fn cfg_list(env: &Env, k: &str) -> Vec<PathBuf> {
    env.cfg.get(k).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect()
}

fn ext_of(file: &Path) -> String {
    file.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default()
}

/// hands-settings.js readOnlyRoots with the read-only limit on (its default): Bob's own folders and the read-only
/// projects, and the Hands' read-only folders.
pub(crate) fn read_only_roots(env: &Env) -> Vec<PathBuf> {
    let mut out = cfg_list(env, "readOnlyRoots");
    out.extend(env.cfg.pointer("/hands/readOnlyFolders").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from));
    out
}

/// tools.js projectOf: the project a file is in.
fn project_of(env: &Env, file: &Path) -> bool {
    env.cfg.get("projects").and_then(Value::as_object).into_iter().flatten().filter_map(|(_, r)| r.as_str()).any(|r| run_tools::is_inside(Path::new(r), file))
}

fn inside_any(roots: &[PathBuf], file: &Path) -> bool {
    roots.iter().any(|r| run_tools::is_inside(r, file))
}

fn cfg_path(env: &Env, k: &str) -> PathBuf {
    PathBuf::from(env.cfg.get(k).and_then(Value::as_str).unwrap_or(""))
}

/// The limits both file tools share, before anything else: secrets, scripts outside a project, read-only folders, and
/// only inside the folders Bob may read.
/// Bob PR 489's order (tools.js check): read-only first, so the clearer reason is said, then secrets, scripts, and only
/// inside the write folders (the read folders and the extra write folders). A .py inside an extra write folder is
/// allowed even where scripts aren't.
fn may_change(env: &Env, file: &Path, script_msg: &str, outside: &str) -> Built<Result<(), String>> {
    let py = py_ok(env, file);
    if inside_any(&read_only_roots(env), file) && !py {
        return Ok(Err(format!("{} is in a read-only project.", file.display())));
    }
    if run_tools::is_sensitive(env, file)? {
        return Ok(Err(run_tools::SECRET_MSG.into()));
    }
    if BLOCKED_EXT.contains(&ext_of(file).as_str()) && !project_of(env, file) && !py {
        return Ok(Err(script_msg.into()));
    }
    if !inside_any(&write_roots(env), file) && !py && !outside_ok(env, file) {
        return Ok(Err(outside.to_string()));
    }
    Ok(Ok(()))
}

/// tools.js outsideOk (Bob's Dec 6 rule, owner: "autonomy shouldn't ask for anything... if it works outside the allowed
/// folders, we note it; any change should be revertable with the receipt system"): with Skip approvals on, a save
/// outside the ticked folders goes ahead and always gets a receipt line with its Undo (job_helps::outside_write).
/// Never Lightsmith's own program, its data folder or its settings files. Read-only projects, secrets and program
/// files outside a project stay refused (the checks above).
fn outside_ok(env: &Env, file: &Path) -> bool {
    if !super::live::free_on(&env.cfg) {
        return false;
    }
    let Some(m) = &env.machine else { return false };
    let own = [m.app_dir.clone(), env.home.data_dir.clone(), env.home.config_file.clone(), env.home.settings_file()];
    !own.iter().filter(|p| !p.as_os_str().is_empty()).any(|p| run_tools::is_inside(p, file))
}

/// Bob PR 489 (tools.js writeRoots): where write_file and edit_file may land, the read folders and the extra write
/// folders (settings.json "extraWriteRoots").
pub fn write_roots(env: &Env) -> Vec<PathBuf> {
    let mut out = cfg_list(env, "readRoots");
    for r in run_tools::extra_write_roots(env) {
        if !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

/// Bob PR 489 (tools.js pyOk): a Python script inside an extra write folder. Bob also opens his own work folders;
/// Lightsmith doesn't, so it never writes into its own program.
fn py_ok(env: &Env, file: &Path) -> bool {
    ext_of(file) == ".py" && inside_any(&run_tools::extra_write_roots(env), file)
}

fn utf8(b: &[u8]) -> String {
    String::from_utf8_lossy(b).to_string()
}

/// tools.js lineChanges: what overwriting a file really changes, as - and + lines between the same start and the same
/// end, and a count. None when nothing changes.
pub fn line_changes(before: &str, after: &str) -> Option<(String, String)> {
    const SHOW: usize = 12;
    let (before, after) = (before.replace("\r\n", "\n"), after.replace("\r\n", "\n"));
    let a: Vec<&str> = before.split('\n').collect();
    let b: Vec<&str> = after.split('\n').collect();
    if a == b {
        return None;
    }
    let mut top = 0;
    while top < a.len() && top < b.len() && a[top] == b[top] {
        top += 1;
    }
    let mut end = 0;
    while end < a.len() - top && end < b.len() - top && a[a.len() - 1 - end] == b[b.len() - 1 - end] {
        end += 1;
    }
    let gone = &a[top..a.len() - end];
    let added = &b[top..b.len() - end];
    let clip = |l: &str| if js::len16(l) > 200 { format!("{}…", js::slice(l, 200)) } else { l.to_string() };
    let mut lines: Vec<String> = gone.iter().take(SHOW).map(|l| format!("- {}", clip(l))).collect();
    if gone.len() > SHOW {
        lines.push(format!("- ... {} more", gone.len() - SHOW));
    }
    lines.extend(added.iter().take(SHOW).map(|l| format!("+ {}", clip(l))));
    if added.len() > SHOW {
        lines.push(format!("+ ... {} more", added.len() - SHOW));
    }
    let s = |n: usize| if n == 1 { "" } else { "s" };
    Some((format!("{} line{} out, {} in, from line {}", gone.len(), s(gone.len()), added.len(), top + 1), format!("@@ line {}\n{}", top + 1, lines.join("\n"))))
}

/// tools.js editList: the first change and up to 19 more, each as plain text.
fn edit_list(args: &Value) -> Vec<(String, String)> {
    let mut list = vec![(text_of(args.get("find")), text_of(args.get("replace")))];
    if let Some(more) = args.get("more").and_then(Value::as_array) {
        for e in more {
            list.push((text_of(e.get("find")), text_of(e.get("replace"))));
        }
    }
    list.truncate(20);
    list
}

/// tools.js looseFind (Bob, Dec 6; in Bob PR 489's tree): a brain copies text with plain line breaks from a file with
/// Windows ones, or drops spaces at line ends, so the exact text never matched however often it re-read the file.
/// When the exact text isn't there, the same lines with the file's own line breaks count, then the lines ignoring
/// spaces and tabs at their ends. (how many places, the text found at the first, the file's line break)
fn loose_find(out: &str, find: &str) -> Option<(usize, String, &'static str)> {
    let crlf = out.contains("\r\n");
    let eol = if crlf { "\r\n" } else { "\n" };
    if crlf {
        let f = regex::Regex::new(r"\r?\n").expect("a fixed pattern").replace_all(find, "\r\n").into_owned();
        let n = out.matches(f.as_str()).count();
        if n > 0 {
            return Some((n, f, eol));
        }
    }
    let lines: Vec<String> = find.replace('\r', "").split('\n').map(|l| l.trim_end_matches([' ', '\t']).to_string()).collect();
    if lines.len() < 2 && !find.ends_with([' ', '\t']) {
        return None;
    }
    let re = regex::Regex::new(&lines.iter().map(|l| regex::escape(l)).collect::<Vec<_>>().join("[ \\t]*\\r?\\n")).ok()?;
    let hits: Vec<regex::Match> = re.find_iter(out).collect();
    hits.first().map(|h| (hits.len(), h.as_str().to_string(), eol))
}

/// tools.js missHint: where the find text's first line is, so the next read goes straight there.
fn miss_hint(out: &str, find: &str) -> String {
    let Some(first) = find.replace('\r', "").split('\n').map(|l| l.trim().to_string()).find(|l| !l.is_empty()) else { return String::new() };
    let lines: Vec<&str> = regex::Regex::new(r"\r?\n").expect("a fixed pattern").split(out).collect();
    match lines.iter().position(|l| l.trim() == first) {
        None => " Its first line isn't in the file either: read the file again (use find to jump to it) and copy the text exactly.".into(),
        Some(at) => format!(" Its first line is at line {}, but the lines after it are different: read lines {} to {} again and copy them exactly.", at + 1, at + 1, at + find.split('\n').count() + 2),
    }
}

/// tools.js applyEdits: each change in turn on the text the earlier ones left; the reason when one doesn't fit.
fn apply_edits(body: &str, edits: &[(String, String)]) -> Result<String, String> {
    let mut out = body.to_string();
    for (i, (find, replace)) in edits.iter().enumerate() {
        let which = if edits.len() > 1 { format!(" (change {} of {}; nothing was changed)", i + 1, edits.len()) } else { String::new() };
        let (mut at, mut with) = (find.clone(), replace.clone());
        let mut count = if find.is_empty() { 0 } else { out.matches(find.as_str()).count() };
        if count == 0 && !find.is_empty() {
            if let Some((n, hit, eol)) = loose_find(&out, find) {
                count = n;
                at = hit;
                with = regex::Regex::new(r"\r?\n").expect("a fixed pattern").replace_all(replace, eol).into_owned();
            }
        }
        if count == 0 {
            let hint = if find.is_empty() { " Read the file again and copy the text exactly.".to_string() } else { miss_hint(&out, find) };
            return Err(format!("The find text isn't in the file{which}.{hint}"));
        }
        if count > 1 {
            return Err(format!("The find text appears {count} times{which}. Include more surrounding lines so it is unique."));
        }
        out = out.replacen(at.as_str(), &with, 1);
    }
    Ok(out)
}

fn resolved(env: &Env, p: Option<&Value>) -> Result<PathBuf, String> {
    let s = match p {
        Some(Value::String(s)) => s.as_str(),
        _ => return Err("A full file path is needed.".into()),
    };
    run_tools::resolve_user_path(env, s).map(|f| js::resolve(&f))
}

/// Byte length of a JS string written as UTF-8 (Buffer.byteLength).
fn bytes(s: &str) -> usize {
    s.len()
}

/// write_file's and edit_file's check (the OK card): Ok(None) when no OK is needed (a new file in the inn), Err(why)
/// when a hard limit refuses it (Node throws).
pub fn check(env: &Env, name: &str, args: &Value) -> Built<Result<Option<Need>, String>> {
    match name {
        "write_file" => {
            let file = match resolved(env, args.get("path")) {
                Ok(f) => f,
                Err(e) => return Ok(Err(e)),
            };
            let roots = write_roots(env).iter().map(|r| r.display().to_string()).collect::<Vec<_>>().join("; ");
            if let Err(e) = may_change(env, &file, "I don't write program or script files that could be run.", &format!("I'm not allowed to write in that folder. Allowed: {roots}"))? {
                return Ok(Err(e));
            }
            let exists = file.exists();
            let inn = cfg_path(env, "innDir");
            if run_tools::is_inside(&inn, &file) && !exists && !run_tools::is_inside(&inn.join("own-code"), &file) {
                return Ok(Ok(None));
            }
            let content = text_of(args.get("content"));
            let head = format!("{} {} ({} bytes)", if exists { "Overwrite" } else { "Create" }, file.display(), bytes(&content));
            if !exists {
                return Ok(Ok(Some(Need::words(head))));
            }
            let was = match std::fs::metadata(&file) {
                Ok(m) if m.len() <= 2_000_000 => match std::fs::read(&file) {
                    Ok(b) => utf8(&b),
                    Err(_) => return Ok(Ok(Some(Need::words(head)))),
                },
                Ok(_) => String::new(),
                Err(_) => return Ok(Ok(Some(Need::words(head)))),
            };
            Ok(Ok(Some(match line_changes(&was, &content) {
                None => Need { text: format!("{head}: it already holds exactly this"), diff: Some(String::new()) },
                Some((summary, diff)) => Need { text: format!("{head}: {summary}"), diff: Some(diff) },
            })))
        }
        "edit_file" => {
            let file = match resolved(env, args.get("path")) {
                Ok(f) => f,
                Err(e) => return Ok(Err(e)),
            };
            if let Err(e) = may_change(env, &file, "I don't edit program or script files outside a project.", "I'm not allowed to edit files there.")? {
                return Ok(Err(e));
            }
            if !file.exists() {
                return Ok(Err("That file doesn't exist. Use write_file to create it.".into()));
            }
            let edits = edit_list(args);
            let body = match std::fs::read(&file) {
                Ok(b) => utf8(&b),
                Err(e) => return Ok(Err(run_tools::sys_err(&e, "open", &file))),
            };
            if let Err(e) = apply_edits(&body, &edits) {
                return Ok(Err(e));
            }
            let clip = |s: &str| if js::len16(s) > 700 { format!("{}\n...", js::slice(s, 700)) } else { s.to_string() };
            let one = |(f, r): &(String, String)| format!("- {}\n+ {}", clip(f).replace('\n', "\n- "), clip(r).replace('\n', "\n+ "));
            let text = if edits.len() > 1 { format!("Edit {} ({} changes)", file.display(), edits.len()) } else { format!("Edit {}", file.display()) };
            Ok(Ok(Some(Need { text, diff: Some(edits.iter().map(one).collect::<Vec<_>>().join("\n\n")) })))
        }
        // data-query.js and charts.js: a database file can hold saved passwords, so it is opened only after an OK.
        "query_data" | "make_chart" => {
            let on = super::self_help::tool_on(&env.cfg, if name == "query_data" { "dataQuery" } else { "charts" });
            Ok(Ok(super::data::check(env, name, args, on)?.map(Need::words)))
        }
        // tools.js t.save_spreadsheet check: a card only for a path outside the ledger, with real Excel files on.
        "save_spreadsheet" => super::sheet::check(env, args, ""),
        other => unsupported(format!("the {other} tool's check")),
    }
}

/// The tools that ask on a card of their own (a `check`), and the group an Allow all covers.
pub fn approval_group(name: &str) -> Option<&'static str> {
    match name {
        "write_file" | "edit_file" | "save_spreadsheet" => Some("edit"),
        "query_data" | "make_chart" => Some("query_data"),
        _ => None,
    }
}

pub fn has_check(name: &str) -> bool {
    matches!(name, "write_file" | "edit_file" | "save_spreadsheet" | "forget_topic" | "query_data" | "make_chart")
}

/// tools.js uniquePath: name-2.ext, name-3.ext ... when the name is taken.
fn unique_path(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..).map(|i| dir.join(format!("{stem}-{i}{ext}"))).find(|c| !c.exists()).unwrap()
}

/// tools.js backup: a copy of a file about to change, in inn/bob/backups/<day>/.
fn backup(c: &Ctx, file: &Path) -> Built<()> {
    if !file.exists() {
        return Ok(());
    }
    let dir = cfg_path(c.env, "dataDir").join("backups").join(&c.today);
    let _ = std::fs::create_dir_all(&dir);
    let name = jsre::replace(r"[:\\/]+", "g", &file.display().to_string(), "_");
    let n = name.chars().count();
    let name: String = name.chars().skip(n.saturating_sub(180)).collect();
    let to = unique_path(&dir.join(name));
    if let Err(e) = std::fs::copy(file, &to) {
        // Node: "EACCES: permission denied, copyfile 'from' -> 'to'".
        let words = super::run_tools::sys_err(&e, "copyfile", file);
        return super::thrown(format!("{words} -> '{}'", to.display()));
    }
    Ok(())
}

/// Runs write_file or edit_file once its card is answered (or none was needed).
pub fn run(c: &Ctx, name: &str, args: &Value) -> Built<Result<String, String>> {
    let env = c.env;
    match name {
        "write_file" => {
            let file = match resolved(env, args.get("path")) {
                Ok(f) => f,
                Err(e) => return Ok(Err(e)),
            };
            backup(c, &file)?;
            run_tools::save(&file, &text_of(args.get("content")))?;
            Ok(Ok(format!("Saved {}.", file.display())))
        }
        "edit_file" => {
            let file = match resolved(env, args.get("path")) {
                Ok(f) => f,
                Err(e) => return Ok(Err(e)),
            };
            let edits = edit_list(args);
            let body = match std::fs::read(&file) {
                Ok(b) => utf8(&b),
                Err(e) => return Ok(Err(run_tools::sys_err(&e, "open", &file))),
            };
            let out = match apply_edits(&body, &edits) {
                Ok(o) => o,
                Err(e) => return Ok(Err(e)),
            };
            backup(c, &file)?;
            run_tools::save(&file, &out)?;
            Ok(Ok(format!("Edited {}{}. (Backup kept in the inn.)", file.display(), if edits.len() > 1 { format!(" ({} changes)", edits.len()) } else { String::new() })))
        }
        "search_files" => search_files(c, args),
        other => unsupported(format!("running the {other} tool")),
    }
}

/// What the file looked like just before an edit (brain-words.js fileBefore), to check the edit against.
pub fn file_before(args: &Value) -> Option<(PathBuf, String)> {
    let p = args.get("path").and_then(Value::as_str)?;
    if !js::is_abs(p) {
        return None;
    }
    let file = js::resolve(Path::new(p));
    if std::fs::metadata(&file).ok()?.len() > 8_000_000 {
        return None;
    }
    Some((file.clone(), utf8(&std::fs::read(&file).ok()?)))
}

/// verify.js afterTool for the two tools that save: the file read back. Some(text) when the check replaces the tool's
/// answer (it failed); the bool is whether it worked. Node's one automatic retry isn't made: the brain reads the error.
pub fn after_tool(name: &str, args: &Value, text: &str, before: Option<&(PathBuf, String)>) -> Built<(bool, Option<String>)> {
    let file_in = |src: &str| jsre::first(src, "m", text).and_then(|m| m.get(1).cloned().flatten()).map(|(_, s)| js::trim(&s).to_string()).filter(|s| !s.is_empty());
    if js::trim(text).is_empty() {
        // verify.js fail(..., { retry: true, text }). Lightsmith doesn't run it a second time by itself: the brain reads
        // the error and can call it again (a deliberate difference; the turn goes on instead of stopping).
        return Ok((false, Some(format!("Error: {name} gave back nothing at all, so the app can't tell whether it ran. Don't say it worked."))));
    }
    if text.starts_with("Error:") || jsre::test(r"^The user said no\b", "", text) {
        return Ok((!text.starts_with("Error:"), None));
    }
    match name {
        "write_file" => {
            let file = file_in(r"^Saved (.+?)\.?$").unwrap_or_else(|| text_of(args.get("path")));
            let Ok(body) = std::fs::read(&file) else {
                return Ok((false, Some(format!("Error: the app looked for {file} after saving, and it isn't there. Nothing was saved. Don't say it was."))));
            };
            let want = text_of(args.get("content"));
            if body != want.as_bytes() {
                return Ok((false, Some(format!("Error: {file} is there, but what's in it isn't what was written ({} bytes on disk, {} sent). (Checked by the app.)", body.len(), want.len()))));
            }
            Ok((true, None))
        }
        "edit_file" => {
            let file = file_in(r"^Edited (.+?)\. \(").unwrap_or_else(|| text_of(args.get("path")));
            let body = match std::fs::read(&file) {
                Ok(b) => utf8(&b),
                Err(_) => return Ok((false, Some(format!("Error: the app looked for {file} after the edit, and it isn't there.")))),
            };
            let replace = text_of(args.get("replace"));
            if !replace.is_empty() && !body.contains(&replace) {
                return Ok((false, Some(format!("Error: the app read {file} back and the new text isn't in it, so the edit didn't land. Read the file and try again."))));
            }
            let edits = edit_list(args);
            if !edits.is_empty() && edits.iter().all(|(f, r)| f == r) {
                return Ok((false, Some(format!("Error: the edit's new text is the same as its old text, so {file} didn't change. (Checked by the app.) Don't say it was changed."))));
            }
            let was = before.filter(|(f, _)| js::resolve(f) == js::resolve(Path::new(&file))).map(|(_, b)| b.clone());
            if let Some(was) = was {
                if body == was {
                    return Ok((false, Some(format!("Error: the app read {file} back and it's the same as before the edit, so nothing changed. (Checked by the app.) Read the file and try again."))));
                }
                let mut want = Some(was);
                for (f, r) in &edits {
                    want = want.filter(|w| !f.is_empty() && w.split(f.as_str()).count() == 2).map(|w| w.replacen(f.as_str(), r, 1));
                }
                if want.is_some_and(|w| w != body) {
                    return Ok((false, Some(format!("Error: the app read {file} back and it isn't what the edit should have made (something else changed it, or only part landed). (Checked by the app.) Read the file before saying it's done."))));
                }
            } else {
                let left = edits.iter().enumerate().any(|(i, (f, r))| !f.is_empty() && !r.contains(f.as_str()) && !edits.iter().enumerate().any(|(j, o)| j != i && o.1.contains(f.as_str())) && body.contains(f.as_str()));
                if left {
                    return Ok((false, Some(format!("Error: the app read {file} back and the old text is still there, so the edit didn't land. Read the file and try again."))));
                }
            }
            Ok((true, None))
        }
        // verify.js: the spreadsheet must be there and not empty. Lightsmith difference: Bob's pattern only finds the
        // file in a CSV's answer ("(N lines"), so his real .xlsx always read as missing and was saved a second time;
        // here the Excel answer is read too. And a missing file is an error for this step, not a second try.
        "save_spreadsheet" => {
            let size = file_in(r"^Saved (.+?) \((?:\d+ lines|an Excel file)").and_then(|f| std::fs::metadata(f).ok()).filter(|m| m.is_file()).map(|m| m.len());
            match size {
                Some(n) if n > 0 => Ok((true, None)),
                Some(_) => Ok((false, Some("Error: the app checked and the spreadsheet is empty. Nothing usable was saved.".into()))),
                None => Ok((false, Some("Error: the app checked and the spreadsheet isn't there. Nothing usable was saved.".into()))),
            }
        }
        _ => Ok((true, None)),
    }
}

// ---- search_files ---------------------------------------------------------------------------------------------

const SKIP_DIRS: &[&str] = &[".git", "node_modules", "Binaries", "Intermediate", "Saved", "DerivedDataCache", "build", ".gradle", ".idea", ".vs", "Build", "dist", "out"];
const TEXT_EXT: &str = r"\.(cpp|h|hpp|c|cs|rs|kt|kts|java|xml|gradle|py|js|mjs|ts|tsx|jsx|html|css|json|md|txt|ini|toml|yaml|yml|uproject|uplugin|build\.cs|target\.cs|sh|ps1|bat|cfg)$";

/// A test on one line of a file.
type LineTest = Box<dyn Fn(&str) -> bool>;

/// tools.js searchMatcher: /pattern/ (case-blind unless it says otherwise) or plain words, case-blind.
fn matcher(text: &str) -> Result<LineTest, String> {
    if let Some(m) = jsre::first(r"^\/(.+)\/([i]?)$", "s", text) {
        let src = m[1].clone().map(|x| x.1).unwrap_or_default();
        let flags = m[2].clone().map(|x| x.1).filter(|f| !f.is_empty()).unwrap_or("i".into());
        let pat = jsre::translate(&src, &flags);
        let Ok(re) = fancy_regex::Regex::new(&pat) else { return Err("That pattern doesn't work here (not ported: JavaScript's own message).".into()) };
        return Ok(Box::new(move |s: &str| re.is_match(s).unwrap_or(false)));
    }
    let needle = text.to_lowercase();
    if needle.encode_utf16().count() < 2 {
        return Err("Give me at least 2 characters to look for.".into());
    }
    Ok(Box::new(move |s: &str| s.to_lowercase().contains(&needle)))
}

fn search_files(c: &Ctx, args: &Value) -> Built<Result<String, String>> {
    let env = c.env;
    let projects: Vec<(String, String)> = env.cfg.get("projects").and_then(Value::as_object).into_iter().flatten().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_string()))).collect();
    let named = |k: &str| projects.iter().find(|(n, _)| n == k).map(|(_, p)| p.clone());
    let project = arg(args, "project").filter(|p| js::truthy(Some(p))).map(|p| js::string(Some(p)));
    if let Some(p) = &project {
        if named(p).is_none() {
            return Ok(Err(format!("Unknown project. I know: {}", projects.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", "))));
        }
    }
    let folder = arg(args, "folder").filter(|f| js::truthy(Some(f)));
    let mut roots = Vec::new();
    if let Some(f) = folder {
        let dir = match resolved(env, Some(f)) {
            Ok(d) => d,
            Err(e) => return Ok(Err(e)),
        };
        let readable = run_tools::readable_roots(env)?;
        if !inside_any(&readable, &dir) {
            return Ok(Err(format!("I'm not allowed to look in {}. Allowed: {}", dir.display(), readable.iter().map(|r| r.display().to_string()).collect::<Vec<_>>().join("; "))));
        }
        if run_tools::is_sensitive(env, &dir)? {
            return Ok(Err(run_tools::SECRET_MSG.into()));
        }
        roots.push(dir);
    } else if let Some(p) = &project {
        roots.extend(named(p).map(PathBuf::from));
    } else {
        // 1.5.34: the main project (Settings, Projects) is searched first, then every project once.
        let main = env.cfg.get("defaultProject").and_then(Value::as_str).and_then(named);
        for r in main.into_iter().chain(projects.iter().map(|(_, p)| p.clone())).filter(|r| !r.is_empty()) {
            let r = PathBuf::from(r);
            if !roots.contains(&r) {
                roots.push(r);
            }
        }
    }
    let text = match args.get("text") {
        None | Some(Value::Null) => String::new(),
        Some(v) => text_of(Some(v)),
    };
    let matches = match matcher(&text) {
        Ok(m) => m,
        Err(e) => return Ok(Err(e)),
    };
    let want = arg(args, "files").map(|f| text_of(Some(f))).and_then(|f| run_tools::file_pattern(&f));
    if roots.is_empty() {
        return Ok(Err("No projects are set up yet, so there's nothing to search. I'll look in a folder instead: tell me which one, or I'll start with Documents. (For you, Bob: use list_folder and read_file. Projects live under \"projects\" in config.json; there is no switch for them in the app yet.)".into()));
    }
    let mut hits: Vec<String> = Vec::new();
    let mut scanned = 0usize;
    fn walk(env: &Env, dir: &Path, hits: &mut Vec<String>, scanned: &mut usize, want: &Option<String>, matches: &dyn Fn(&str) -> bool) -> Built<()> {
        if hits.len() >= 60 || *scanned > 20000 {
            return Ok(());
        }
        let Ok(read) = std::fs::read_dir(dir) else { return Ok(()) };
        // Node walks in the order the system lists a folder, which no two computers need agree on; sorted by name here,
        // so the same folder always gives the same list.
        let mut entries: Vec<std::fs::DirEntry> = read.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            if hits.len() >= 60 {
                return Ok(());
            }
            let name = e.file_name().to_string_lossy().to_string();
            let full = dir.join(&name);
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if !SKIP_DIRS.contains(&name.as_str()) {
                    walk(env, &full, hits, scanned, want, matches)?;
                }
                continue;
            }
            let fits = match want {
                Some(w) => jsre::test(w, "i", &name),
                None => jsre::test(TEXT_EXT, "i", &name),
            };
            if !fits || run_tools::is_sensitive(env, &full)? {
                continue;
            }
            *scanned += 1;
            let Ok(meta) = std::fs::metadata(&full) else { continue };
            if meta.len() > 1_000_000 {
                continue;
            }
            let Ok(b) = std::fs::read(&full) else { continue };
            let body = utf8(&b);
            if !matches(&body) {
                continue;
            }
            for (i, line) in body.split('\n').enumerate() {
                let line = line.strip_suffix('\r').unwrap_or(line);
                if hits.len() < 60 && matches(line) {
                    hits.push(format!("{}:{}: {}", full.display(), i + 1, js::slice(js::trim(line), 200)));
                }
            }
        }
        Ok(())
    }
    for r in &roots {
        walk(env, r, &mut hits, &mut scanned, &want, matches.as_ref())?;
    }
    // Lightsmith: at the cap, a line says the list stopped there, so the model narrows the search instead of taking
    // the first 60 as all of them (Bob says nothing).
    if hits.len() >= 60 {
        return Ok(Ok(format!("{}\n(Stopped at 60 matches. Narrow it with files or a smaller folder to see the rest.)", hits.join("\n"))));
    }
    Ok(if hits.is_empty() { Ok(format!("No matches in {scanned} files.")) } else { Ok(hits.join("\n")) })
}

pub fn search_summary(args: &Value) -> String {
    let t = |k: &str| arg(args, k).filter(|v| js::truthy(Some(v))).map(|v| text_of(Some(v)));
    let place = t("folder").or_else(|| t("project")).unwrap_or_else(|| "all projects".into());
    let files = t("files").map(|f| format!(" ({f})")).unwrap_or_default();
    format!("search {place}{files} for \"{}\"", match args.get("text") {
        None => "undefined".to_string(),
        Some(v) => text_of(Some(v)),
    })
}

// ---- Made by Bob (made.js, files.js) ---------------------------------------------------------------------------

/// encodeURIComponent.
pub fn uri_component(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

const OPEN_OK: &[&str] = &[".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp", ".tif", ".tiff", ".wav", ".mp3", ".ogg", ".flac", ".m4a", ".mp4", ".webm", ".mov", ".mkv", ".avi", ".txt", ".md", ".csv", ".tsv", ".json", ".log", ".pdf", ".docx", ".xlsx", ".pptx", ".odt", ".ods", ".odp", ".rtf", ".glb", ".gltf", ".obj", ".fbx", ".stl", ".psd", ".kra", ".xcf"];
const PANEL_TEXT: &[&str] = &[".txt", ".md", ".csv", ".tsv", ".json", ".log", ".html", ".htm", ".css", ".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx", ".py", ".c", ".h", ".cpp", ".hpp", ".cs", ".rs", ".java", ".kt", ".kts", ".gradle", ".xml", ".yml", ".yaml", ".ini", ".cfg", ".toml", ".ps1", ".bat", ".cmd", ".sh", ".lua", ".gd", ".sql", ".svg", ".srt", ".vtt", ".scad"];

/// files.js allowedFile.
fn allowed_file(env: &Env, file: &Path) -> Built<bool> {
    let mut roots = vec![cfg_path(env, "innDir"), cfg_path(env, "painterDir")];
    roots.extend(cfg_list(env, "readRoots"));
    roots.extend(env.cfg.get("projects").and_then(Value::as_object).into_iter().flatten().filter_map(|(_, v)| v.as_str()).map(PathBuf::from));
    if !inside_any(&roots, file) || run_tools::is_sensitive(env, file)? {
        return Ok(false);
    }
    Ok(js::resolve(file) != js::resolve(&cfg_path(env, "agentDir").join("inn").join("bob").join("settings.json")))
}

/// config.js outputDirs: where made files are saved, now and before (painterDir, defaultPainterDir, saveDir,
/// saveDirsUsed), each once.
fn output_dirs(env: &Env) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = ["painterDir", "defaultPainterDir", "saveDir"].iter().map(|k| cfg_path(env, k)).collect();
    all.extend(cfg_list(env, "saveDirsUsed"));
    let mut seen = std::collections::HashSet::new();
    all.into_iter().filter(|d| !d.as_os_str().is_empty()).filter(|d| seen.insert(d.display().to_string().to_lowercase().replace('\\', "/"))).collect()
}

/// files.js resolveMention: a path, an inn/ path under the agent folder, or a bare name of a made file (the first
/// output folder that has it, else the painter folder).
fn resolve_mention(env: &Env, p: &str) -> Option<PathBuf> {
    let s = jsre::replace(r#"^["'`]+|["'`.,;:!?)]+$"#, "g", js::trim(p), "");
    if s.is_empty() || s.chars().count() > 1000 || s.contains('\0') {
        return None;
    }
    let find = |name: &str| -> PathBuf {
        let base = Path::new(name).file_name().map(|b| b.to_os_string()).unwrap_or_default();
        output_dirs(env).into_iter().map(|d| d.join(&base)).find(|f| f.exists()).unwrap_or_else(|| cfg_path(env, "painterDir").join(&base))
    };
    let file = if let Some(rest) = s.strip_prefix("/images/") {
        let name = rest.split('?').next().unwrap_or("");
        find(&jsre::replace(r"%20", "g", name, " "))
    } else if jsre::test(r"^inn[\\/]", "i", &s) {
        cfg_path(env, "agentDir").join(format!("inn{}", &s[3..]))
    } else if !js::is_abs(&s) && !jsre::test(r"^[a-zA-Z]:[\\/]", "", &s) {
        find(&s)
    } else {
        PathBuf::from(&s)
    };
    let sep = std::path::MAIN_SEPARATOR.to_string();
    Some(js::resolve(Path::new(&jsre::replace(r"[\\/]", "g", &file.display().to_string(), &sep))))
}

/// files.js describe for an absolute path, with made.js kindOf: what the chat shows for a file. None when it isn't
/// there or isn't allowed.
fn describe(env: &Env, p: &str) -> Built<Option<Value>> {
    let Some(file) = resolve_mention(env, p) else { return Ok(None) };
    if !allowed_file(env, &file)? {
        return Ok(None);
    }
    let Ok(st) = std::fs::metadata(&file) else { return Ok(None) };
    let ext = ext_of(&file);
    let dir = st.is_dir();
    let kind = if [".png", ".jpg", ".jpeg", ".webp", ".gif"].contains(&ext.as_str()) {
        "image"
    } else if [".wav", ".mp3", ".ogg", ".flac", ".m4a"].contains(&ext.as_str()) {
        "audio"
    } else if [".mp4", ".webm", ".mov"].contains(&ext.as_str()) {
        "video"
    } else if dir {
        "folder"
    } else if PANEL_TEXT.contains(&ext.as_str()) || jsre::test(r"\.(pdf|docx?|xlsx?|pptx?|odt|ods|odp|rtf)$", "i", &file.display().to_string()) {
        "document"
    } else if jsre::test(r"\.(stl|obj|glb)$", "i", &file.display().to_string()) {
        "model"
    } else {
        "file"
    };
    let ps = file.display().to_string();
    Ok(Some(json!({
        "type": "file",
        "kind": kind,
        "name": file.file_name().map(|b| b.to_string_lossy().to_string()).unwrap_or_default(),
        "path": ps,
        "url": if dir { String::new() } else { format!("/api/file?path={}", uri_component(&ps)) },
        "bytes": if dir { 0 } else { st.len() },
        "canOpen": dir || OPEN_OK.contains(&ext.as_str()),
    })))
}

/// JSON.stringify(v, null, spaces).
pub fn json_spaced(v: &Value, spaces: usize) -> String {
    fn go(v: &Value, pad: &str, depth: usize, out: &mut String) {
        let inner = pad.repeat(depth + 1);
        match v {
            Value::Array(a) if !a.is_empty() => {
                out.push_str("[\n");
                for (i, x) in a.iter().enumerate() {
                    out.push_str(&inner);
                    go(x, pad, depth + 1, out);
                    out.push_str(if i + 1 < a.len() { ",\n" } else { "\n" });
                }
                out.push_str(&pad.repeat(depth));
                out.push(']');
            }
            Value::Object(o) if !o.is_empty() => {
                out.push_str("{\n");
                for (i, (k, x)) in o.iter().enumerate() {
                    out.push_str(&inner);
                    out.push_str(&serde_json::to_string(k).unwrap_or_default());
                    out.push_str(": ");
                    go(x, pad, depth + 1, out);
                    out.push_str(if i + 1 < o.len() { ",\n" } else { "\n" });
                }
                out.push_str(&pad.repeat(depth));
                out.push('}');
            }
            other => out.push_str(&serde_json::to_string(other).unwrap_or_default()),
        }
    }
    let mut out = String::new();
    go(v, &" ".repeat(spaces), 0, &mut out);
    out
}

fn made_file(env: &Env) -> PathBuf {
    cfg_path(env, "dataDir").join("made.json")
}

fn made_load(env: &Env) -> Vec<Value> {
    std::fs::read(made_file(env)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

/// made.js pathsIn: the paths a tool's answer says it saved (only for the tools that make files).
pub fn made_paths(name: &str, text: &str) -> Vec<String> {
    const SAVERS: &[&str] = &["write_file", "edit_file", "save_spreadsheet", "convert_file", "office_make", "office_edit", "strip_metadata"];
    if !SAVERS.contains(&name) || jsre::test(r"^Error|said no", "i", text) {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for m in jsre::all(r#"[A-Za-z]:\\[^\n\r"<>|*?]*?\.[A-Za-z0-9]{1,8}(?=$|[\s.,;:)'"]|\.\s)"#, "g", text) {
        if let Some(Some((_, s))) = m.first() {
            out.push(s.clone());
        }
    }
    for m in jsre::all(r#"(?:^|\s)(\/[^\s"'<>]+\.[A-Za-z0-9]{1,8})(?=$|[\s.,;:)'"])"#, "g", text) {
        if let Some(Some((_, s))) = m.get(1) {
            out.push(s.clone());
        }
    }
    let mut seen = Vec::new();
    for p in out {
        let p = jsre::replace(r"[.,;:]+$", "", &p, "");
        if !seen.contains(&p) {
            seen.push(p);
        }
    }
    seen.truncate(6);
    seen
}

/// made.js Made.add: the file goes on the list (newest first, at most 400) and the chat's card for it comes back.
pub fn made_add(env: &Env, file: &str, tool: &str, chat: &str, now: i64) -> Built<Option<Value>> {
    made_add_with(env, file, tool, chat, now, None)
}

/// made.js cleanSong: what a song's card shows (title, style, music or sound effect, lyrics), short plain text.
fn clean_song(song: Option<&Value>) -> Option<Value> {
    let s = song.filter(|v| v.is_object())?;
    let line = |v: Option<&Value>, n: usize| {
        let t: String = js::string_or_empty(v).chars().map(|c| if (c as u32) < 0x20 { ' ' } else { c }).collect();
        js::slice(&t.split(js::is_js_space).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "), n)
    };
    let mut out = json!({ "title": line(s.get("title"), 80), "style": line(s.get("style"), 200), "sound": if s["sound"] == "sfx" { "sfx" } else { "music" } });
    let lyrics: String = js::string_or_empty(s.get("lyrics")).replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| *c == '\t' || *c == '\n' || (*c as u32) >= 0x20).collect();
    let lyrics = js::slice(js::trim(&lyrics), 4000);
    if !lyrics.is_empty() {
        out["lyrics"] = json!(lyrics);
    }
    (out["title"] != "" || out["style"] != "" || out.get("lyrics").is_some()).then_some(out)
}

/// made.js Made.add with a song's title, style and lyrics kept beside the file (its player in the chat).
pub fn made_add_with(env: &Env, file: &str, tool: &str, chat: &str, now: i64, song: Option<Value>) -> Built<Option<Value>> {
    let Some(mut d) = describe(env, file)? else { return Ok(None) };
    let key = d["path"].as_str().unwrap_or("").to_lowercase();
    let mut list: Vec<Value> = made_load(env).into_iter().filter(|x| js::resolve(Path::new(x["path"].as_str().unwrap_or(""))).display().to_string().to_lowercase() != key).collect();
    let mut row = json!({ "path": d["path"], "at": now, "tool": js::slice(tool, 40), "chat": js::slice(chat, 80) });
    let song = clean_song(song.as_ref());
    if let Some(s) = &song {
        row["song"] = s.clone();
    }
    list.insert(0, row);

    list.truncate(400);
    let f = made_file(env);
    if let Some(dir) = f.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = run_tools::save(&f, &json_spaced(&Value::Array(list), 1));
    d["at"] = json!(now);
    d["tool"] = json!(js::slice(tool, 40));
    if let Some(t) = song.as_ref().map(|s| s["title"].clone()).filter(|t| t != "") {
        d["title"] = t;
        d["sound"] = song.as_ref().map(|s| s["sound"].clone()).unwrap_or(Value::Null);
    }
    Ok(Some(d))
}

/// save-to.js newest (Made.list with a kind, the first three): the newest thing of this kind on the list made at
/// `since` or later, by its path.
pub fn made_newest(env: &Env, kind: &str, since: i64) -> Option<String> {
    let mut rows = made_load(env);
    rows.sort_by(|a, b| b["at"].as_f64().unwrap_or(0.0).partial_cmp(&a["at"].as_f64().unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal));
    let mut n = 0;
    for x in rows {
        let p = x["path"].as_str().unwrap_or("").to_string();
        let Ok(Some(d)) = describe(env, &p) else { continue };
        if d["kind"] != kind {
            continue;
        }
        n += 1;
        if n > 3 {
            break;
        }
        if x["at"].as_f64().unwrap_or(0.0) >= since as f64 {
            return Some(p);
        }
    }
    None
}

/// save-as.js saveAsTool's "last" (Made.list with a kind, the first, newest of the kinds): its path.
pub fn made_last(env: &Env, kinds: &[&str]) -> Option<String> {
    let mut rows = made_load(env);
    rows.sort_by(|a, b| b["at"].as_f64().unwrap_or(0.0).partial_cmp(&a["at"].as_f64().unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal));
    rows.into_iter().map(|x| x["path"].as_str().unwrap_or("").to_string()).find(|p| matches!(describe(env, p), Ok(Some(d)) if kinds.iter().any(|k| d["kind"] == *k)))
}

const KINDS: &[&str] = &["image", "video", "audio", "document", "model", "folder", "file"];

/// made.js when: how long ago, in words.
fn when(now: i64, t: f64) -> String {
    let m = ((now as f64 - t) / 60000.0).round() as i64;
    if m < 2 {
        return "just now".into();
    }
    if m < 60 {
        return format!("{m} minutes ago");
    }
    let h = (m as f64 / 60.0).round() as i64;
    if h < 24 {
        return format!("{h} hour{} ago", if h == 1 { "" } else { "s" });
    }
    run_tools::ymd(t as i64)
}

/// Node's fs.statSync(p).mtimeMs: the last change in milliseconds, with its fraction.
fn mtime_ms(p: &Path) -> Option<f64> {
    let d = std::fs::metadata(p).ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(d.as_secs() as f64 * 1000.0 + d.subsec_nanos() as f64 / 1e6)
}

/// show_made's summary.
pub fn show_made_summary(args: &Value) -> String {
    let name = arg(args, "name").filter(|v| js::truthy(Some(v)));
    if let Some(n) = name {
        return format!("showing \"{}\"", text_of(Some(n)));
    }
    let kind = arg(args, "kind").and_then(Value::as_str).unwrap_or("");
    match kind {
        "image" => "showing the latest picture",
        "video" => "showing the latest clip",
        "audio" => "showing the latest sound",
        "document" => "showing the latest document",
        "model" => "showing the latest 3D model",
        _ => "showing what I made",
    }
    .into()
}

/// made.js showMadeTool run: what Bob made, newest first; the items go to the chat as a made card.
pub fn show_made(env: &Env, args: &Value, now: i64) -> Built<(String, Vec<Value>)> {
    let words: &[(&str, &str)] = &[("picture", "image"), ("pictures", "image"), ("image", "image"), ("images", "image"), ("photo", "image"), ("pic", "image"), ("video", "video"), ("clip", "video"), ("clips", "video"), ("sound", "audio"), ("sounds", "audio"), ("song", "audio"), ("music", "audio"), ("audio", "audio"), ("document", "document"), ("documents", "document"), ("doc", "document"), ("spreadsheet", "document"), ("model", "model"), ("models", "model"), ("3d", "model"), ("stl", "model"), ("part", "model"), ("parts", "model"), ("file", ""), ("files", ""), ("anything", "")];
    let mut kind = js::trim(&text_of(arg(args, "kind")).to_lowercase()).to_string();
    if let Some((_, k)) = words.iter().find(|(w, _)| *w == kind) {
        kind = k.to_string();
    }
    if kind == "any" || !KINDS.contains(&kind.as_str()) {
        kind = String::new();
    }
    let count = js::number(arg(args, "count"));
    let count = if count.is_nan() || count == 0.0 { 1 } else { count.clamp(1.0, 6.0) as usize };
    let q = text_of(arg(args, "name").filter(|v| js::truthy(Some(v))));
    let mut rows: Vec<Value> = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for x in made_load(env) {
        let key = js::resolve(Path::new(x["path"].as_str().unwrap_or(""))).display().to_string().to_lowercase();
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        rows.push(x);
    }
    // Pictures, clips and sounds in the painter folder that the list doesn't know about yet (Bob's own folder only:
    // a folder picked for saving can hold the user's own files). Dated by the file's last change.
    let own_dir = env.cfg.get("defaultPainterDir").filter(|v| js::truthy(Some(v))).or_else(|| env.cfg.get("painterDir")).and_then(Value::as_str).unwrap_or("");
    if !own_dir.is_empty() {
        let mut names: Vec<String> = std::fs::read_dir(own_dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
        names.sort(); // readdir order (sorted on the systems Bob runs on)
        for n in names {
            if !jsre::test(r"\.(png|jpe?g|webp|gif|mp4|webm|mov|wav|mp3|ogg|flac|m4a|stl|glb)$", "i", &n) {
                continue;
            }
            let p = Path::new(own_dir).join(&n);
            let key = js::resolve(&p).display().to_string().to_lowercase();
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            let Some(at) = mtime_ms(&p) else { continue };
            rows.push(json!({ "path": p.display().to_string(), "at": crate::chats::js::num_value(at), "tool": "painter" }));
        }
    }
    rows.sort_by(|a, b| b["at"].as_f64().unwrap_or(0.0).partial_cmp(&a["at"].as_f64().unwrap_or(0.0)).unwrap_or(std::cmp::Ordering::Equal));
    let words: Vec<String> = q.to_lowercase().split_whitespace().map(str::to_string).collect();
    let mut items = Vec::new();
    for x in rows {
        if items.len() >= count {
            break;
        }
        let p = x["path"].as_str().unwrap_or("").to_string();
        let base = Path::new(&p).file_name().map(|b| b.to_string_lossy().to_lowercase()).unwrap_or_default();
        if !words.is_empty() && !words.iter().all(|w| base.contains(w.as_str())) {
            continue;
        }
        let Some(mut d) = describe(env, &p)? else { continue };
        if !kind.is_empty() && d["kind"] != kind.as_str() {
            continue;
        }
        d["at"] = x["at"].clone();
        d["tool"] = json!(x["tool"].as_str().unwrap_or(""));
        // A song or sound keeps its title for its player in the chat (made.js view, 1.5.41).
        if let Some(t) = x.pointer("/song/title").filter(|t| js::truthy(Some(t))) {
            d["title"] = t.clone();
            d["sound"] = x.pointer("/song/sound").cloned().unwrap_or(Value::Null);
        }
        items.push(d);
    }
    if items.is_empty() {
        let what = match kind.as_str() {
            "" => String::new(),
            "image" => " (no pictures)".into(),
            "model" => " (no 3D models)".into(),
            k => format!(" (no {k}s)"),
        };
        let named = if q.is_empty() { String::new() } else { format!(" with \"{q}\" in the name") };
        return Ok((format!("Nothing like that made yet{what}{named}. Say so plainly."), items));
    }
    let list: Vec<String> = items.iter().map(|x| format!("{} ({})", x["name"].as_str().unwrap_or(""), when(now, x["at"].as_f64().unwrap_or(0.0)))).collect();
    Ok((format!("Shown to {} in the chat and the side panel: {}. Say in one short line what it is; don't paste paths or links.", super::who(&env.cfg), list.join("; ")), items))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_find_text_across_windows_line_breaks_and_line_end_spaces() {
        let win = "fn a() {\r\n    x();  \r\n}\r\n";
        let e = |f: &str, r: &str| vec![(f.to_string(), r.to_string())];
        assert_eq!(apply_edits(win, &e("    x();  \n}", "    y();\n}")), Ok("fn a() {\r\n    y();\r\n}\r\n".into()));
        assert_eq!(apply_edits(win, &e("fn a() {\n    x();\n}", "z")), Ok("z\r\n".into()));
        assert_eq!(apply_edits("a\nb\nc\n", &e("b\nd", "q")), Err("The find text isn't in the file. Its first line is at line 2, but the lines after it are different: read lines 2 to 5 again and copy them exactly.".into()));
        assert_eq!(apply_edits("a\n", &e("zz", "q")), Err("The find text isn't in the file. Its first line isn't in the file either: read the file again (use find to jump to it) and copy the text exactly.".into()));
    }

    #[test]
    fn changes_read_like_nodes() {
        assert_eq!(line_changes("a\nb\n", "a\nb\n"), None);
        let (s, d) = line_changes("buy milk\nbuy eggs\n", "buy milk\nbuy bread\nbuy eggs\n").unwrap();
        assert_eq!(s, "0 lines out, 1 in, from line 2");
        assert_eq!(d, "@@ line 2\n+ buy bread");
        assert_eq!(apply_edits("a b a", &[("a".into(), "x".into())]).unwrap_err(), "The find text appears 2 times. Include more surrounding lines so it is unique.");
        assert_eq!(apply_edits("first\nsecond", &[("first".into(), "one".into()), ("second".into(), "two".into())]).unwrap(), "one\ntwo");
        assert_eq!(uri_component("/tmp/a b.txt"), "%2Ftmp%2Fa%20b.txt");
        assert_eq!(made_paths("write_file", "Saved /tmp/x/list.txt."), vec!["/tmp/x/list.txt".to_string()]);
    }

    /// Dec 20: a check after saving that fails goes back to the brain as an error; the turn goes on.
    #[test]
    fn a_failed_check_after_saving_is_an_error_for_the_brain() {
        let (ok, t) = after_tool("write_file", &json!({ "path": "/x/y.txt", "content": "hi" }), "", None).unwrap();
        assert!(!ok);
        assert_eq!(t.unwrap(), "Error: write_file gave back nothing at all, so the app can't tell whether it ran. Don't say it worked.");
        let d = std::env::temp_dir().join(format!("ls-after-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a.txt");
        let fs_ = f.display().to_string();
        let (ok, t) = after_tool("write_file", &json!({ "path": fs_, "content": "hi" }), &format!("Saved {fs_}."), None).unwrap();
        assert!(!ok && t.unwrap().contains("isn't there"));
        std::fs::write(&f, "hello").unwrap();
        let (ok, t) = after_tool("write_file", &json!({ "path": fs_, "content": "hi" }), &format!("Saved {fs_}."), None).unwrap();
        assert!(!ok && t.unwrap().contains("(5 bytes on disk, 2 sent)"));
        std::fs::write(&f, "hi").unwrap();
        assert_eq!(after_tool("write_file", &json!({ "path": fs_, "content": "hi" }), &format!("Saved {fs_}."), None).unwrap(), (true, None));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// files.js resolveMention: a bare name is looked for in the output folders, then the painter folder.
    #[test]
    fn a_bare_file_name_is_found_in_the_output_folders() {
        let d = std::env::temp_dir().join(format!("ls-mention-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (paint, save) = (d.join("paint"), d.join("save"));
        std::fs::create_dir_all(&paint).unwrap();
        std::fs::create_dir_all(&save).unwrap();
        std::fs::write(save.join("cat.png"), b"x").unwrap();
        let cfg = json!({ "painterDir": paint, "saveDir": save, "agentDir": d });
        let env = Env { home: crate::Home::new(PathBuf::from("/none/config.json"), None, &cfg), cfg, os: super::super::Os::Linux, home_dir: String::new(), ram_total: 0, ram_free: 0, can: super::super::Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
        assert_eq!(resolve_mention(&env, "\"cat.png\"."), Some(js::resolve(&save.join("cat.png"))));
        assert_eq!(resolve_mention(&env, "dog.png"), Some(js::resolve(&paint.join("dog.png"))));
        assert_eq!(resolve_mention(&env, "inn/bob/x.md"), Some(js::resolve(&d.join("inn").join("bob").join("x.md"))));
        assert_eq!(resolve_mention(&env, ""), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
