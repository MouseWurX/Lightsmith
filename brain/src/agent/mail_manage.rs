// "Organize email" (email-manage.js, ported; Settings, Tools, Organize email; off by default, and only with Read email
// on): manage_email marks, flags, moves, archives and trashes mail, saves drafts, undoes its changes, and sorts a
// folder on a plan card the person approves.
//
// How it can't destroy mail:
// - Nothing is ever deleted for good. "trash" moves mail to the account's own Trash; nothing here empties a folder,
//   sets \Deleted on its own or runs a plain EXPUNGE. Mail already in Trash or Junk, and Gmail's All Mail (where a move
//   out would trash it), is never moved.
// - It never sends. "draft" saves a message in the Drafts folder; the person sends it from their own mail app.
// - Every change shows a card first with the messages it touches, even with "Work without asking" on (live.rs).
// - Every change can be undone (its undo id, or the last one): moves go back, flags flip back, a draft goes to Trash.
//   Messages are found again by their Message-ID, so it works on any server. The last 30 changes are kept.
// - Up to 50 messages a call. Folders are matched on the account's special-use marks first (\Trash, \Archive,
//   \Drafts, \All), then on the usual names in English and French.
// The sort plan shows each batch as a row on the card: an unticked batch stays as it is, and words typed on the card
// go back to the model as a change to make first. Bob's card also let the person drag single messages between
// batches; that card is not built in Lightsmith's chat page yet.

use super::mail_read::{self as read, decode_words, from_mutf7, header, parse_headers, quote, to_mutf7, Imap, Line, Mail};
use super::mail_safe::{self as safe, clean_field, MAIL_END, MAIL_START};
use super::jsre;
use crate::js;
use serde_json::{json, Value};
use unicode_normalization::UnicodeNormalization;

pub const MAX_IDS: usize = 50;
const KEEP_UNDO: usize = 30;
pub const ACTIONS: &[&str] = &["sort", "mark_read", "mark_unread", "flag", "unflag", "move", "archive", "trash", "draft", "undo"];
pub const MAX_SORT: usize = 100;
/// This many from one sender in the scan: a folder for them is suggested.
pub const BIG_SENDER: usize = 5;
const SORT_ACTIONS: &[&str] = &["keep", "mark_read", "archive", "trash", "move"];
const DAY: i64 = 86_400_000;

/// Subjects and names in an answer the model reads are e-mail: fenced like read_email's (the mail lock holds).
fn fenced(text: &str, after: &str) -> String {
    format!("{MAIL_START}\n{text}\n{MAIL_END}{}", if after.is_empty() { String::new() } else { format!("\n{after}") })
}

// ---------------------------------------------------------------- folders
#[derive(Debug, Clone, PartialEq)]
pub struct Folder {
    /// As the server spells it.
    pub name: String,
    /// Readable.
    pub shown: String,
    pub uses: Vec<String>,
}

fn names(kind: &str) -> &'static [&'static str] {
    match kind {
        "trash" => &["trash", "deleted", "deleted items", "deleted messages", "bin", "corbeille", "éléments supprimés", "[gmail]/trash", "[gmail]/corbeille", "[gmail]/bin"],
        "archive" => &["archive", "archives", "[gmail]/all mail", "[gmail]/tous les messages"],
        "drafts" => &["drafts", "draft", "brouillons", "[gmail]/drafts", "[gmail]/brouillons"],
        "junk" => &["junk", "spam", "junk email", "courrier indésirable", "pourriel", "[gmail]/spam"],
        _ => &[],
    }
}
fn use_of(kind: &str) -> &'static str {
    match kind {
        "trash" => "\\trash",
        "archive" => "\\archive",
        "drafts" => "\\drafts",
        "junk" => "\\junk",
        _ => "\\all",
    }
}

/// LIST lines as folders.
pub fn read_folders(lines: &[Line]) -> Vec<Folder> {
    let mut out = Vec::new();
    for l in lines {
        let Some(m) = jsre::first(r#"^\* LIST \(([^)]*)\) (?:"[^"]*"|NIL) (?:"((?:[^"\\]|\\.)*)"|(\S+)|\{#(\d+)\})$"#, "i", &l.text) else { continue };
        let g = |i: usize| m[i].as_ref().map(|x| x.1.clone());
        let name = match (g(2), g(4), g(3)) {
            (Some(q), _, _) => jsre::replace_js(r"\\(.)", "g", &q, "$1"),
            (None, Some(n), _) => l.literals.get(n.parse::<usize>().unwrap_or(0)).cloned().unwrap_or_default(),
            (None, None, Some(a)) => a,
            _ => continue,
        };
        let attrs = g(1).unwrap_or_default();
        if jsre::test(r"\\Noselect|\\NonExistent", "i", &attrs) {
            continue;
        }
        let uses = jsre::all(r"\\\w+", "g", &attrs).into_iter().map(|x| x[0].as_ref().unwrap().1.to_lowercase()).collect();
        out.push(Folder { shown: from_mutf7(&name), name, uses });
    }
    out
}

fn gmail_prefix(s: &str) -> String {
    jsre::replace(r"^\[(?:gmail|google mail)\]/", "", s, "")
}

/// The account's Trash, Archive, Drafts or Junk.
pub fn find_folder<'a>(folders: &'a [Folder], kind: &str) -> Option<&'a Folder> {
    let gmail = folders.iter().any(|f| jsre::test(r"^\[gmail\]/", "i", &f.shown) || jsre::test(r"^\[google mail\]/", "i", &f.shown));
    let want = if gmail && kind == "archive" { "\\all" } else { use_of(kind) };
    let list = names(kind);
    folders
        .iter()
        .find(|f| f.uses.iter().any(|u| u == want))
        .or_else(|| folders.iter().find(|f| list.contains(&f.shown.to_lowercase().as_str())))
        .or_else(|| folders.iter().find(|f| list.contains(&gmail_prefix(&f.shown.to_lowercase()).as_str())))
}

fn plain_name(s: &str) -> String {
    s.nfd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect::<String>().to_lowercase().trim().to_string()
}

/// A folder the person named ("Receipts", "Factures", "Work/2026"), matched without case or accents.
pub fn named_folder<'a>(folders: &'a [Folder], want: &str) -> Option<&'a Folder> {
    let w = plain_name(want);
    if w.is_empty() {
        return None;
    }
    folders.iter().find(|f| plain_name(&f.shown) == w).or_else(|| folders.iter().find(|f| plain_name(&f.shown).rsplit('/').next() == Some(w.as_str())))
}

/// Folders mail is never moved out of: Trash and Junk (a move there is the person's call), and Gmail's All Mail.
pub fn locked_folder(folders: &[Folder], name: &str) -> bool {
    let Some(f) = folders.iter().find(|x| x.name == name) else { return false };
    let hit = |k: &str| f.uses.iter().any(|u| u == use_of(k)) || names(k).contains(&f.shown.to_lowercase().as_str());
    hit("trash") || hit("junk") || f.uses.iter().any(|u| u == "\\all") || jsre::test(r"\[gmail\]/(all mail|tous les messages)", "i", &f.shown)
}

/// A new folder the person approved on the sort card (a label on Gmail): a plain name, at the top.
pub fn clean_folder_name(s: &str) -> String {
    let t = jsre::replace(r#"[\u0000-\u001f"\\/%*]"#, "g", s, " ");
    js::slice(jsre::replace(r"\s+", "g", &t, " ").trim(), 60)
}

// ---------------------------------------------------------------- the undo list
pub fn undo_file(m: &Mail) -> std::path::PathBuf {
    m.data_dir.join("email-undo.json")
}
pub fn load_undo(m: &Mail) -> Vec<Value> {
    match js::read_json(&undo_file(m)) {
        Some(Value::Array(a)) => a,
        _ => Vec::new(),
    }
}
fn save_undo(m: &Mail, list: &[Value]) {
    let keep = &list[list.len().saturating_sub(KEEP_UNDO)..];
    let _ = std::fs::create_dir_all(&m.data_dir);
    let _ = crate::saving::save_json(&undo_file(m), &Value::Array(keep.to_vec()), 2);
}
fn add_undo(m: &Mail, rec: Value) {
    let mut list = load_undo(m);
    list.push(rec);
    save_undo(m, &list);
}
fn drop_undo(m: &Mail, id: &str) {
    let list: Vec<Value> = load_undo(m).into_iter().filter(|r| r["id"] != id).collect();
    save_undo(m, &list);
}

// ---------------------------------------------------------------- talking to the server
#[derive(Debug, Clone)]
pub struct Head {
    pub uid: u64,
    pub mid: String,
    pub subject: String,
    pub from: String,
}

fn heads(imap: &mut Imap, uids: &[u64]) -> Result<Vec<Head>, String> {
    if uids.is_empty() {
        return Ok(Vec::new());
    }
    let list: Vec<String> = uids.iter().map(u64::to_string).collect();
    let got = imap.run(&format!("UID FETCH {} (UID FLAGS BODY.PEEK[HEADER.FIELDS (MESSAGE-ID SUBJECT FROM)])", list.join(","))).map_err(|e| e.message)?;
    Ok(got
        .iter()
        .filter(|l| jsre::test("FETCH", "i", &l.text))
        .map(|l| {
            let h = parse_headers(&l.literals.join("\n"));
            let s = header(&h, "subject");
            Head { uid: read::uid_of(l), mid: header(&h, "message-id").trim().to_string(), subject: decode_words(if s.is_empty() { "(no subject)" } else { s }), from: decode_words(header(&h, "from")) }
        })
        .filter(|x| x.uid > 0)
        .collect())
}

fn caps_of(imap: &mut Imap) -> Result<Vec<String>, String> {
    let lines = imap.run("CAPABILITY").map_err(|e| e.message)?;
    Ok(lines.iter().flat_map(|l| jsre::first(r"^\* CAPABILITY (.*)$", "i", &l.text).and_then(|m| m[1].clone()).map(|x| x.1.to_uppercase()).unwrap_or_default().split_whitespace().map(str::to_string).collect::<Vec<_>>()).collect())
}

fn move_uids(imap: &mut Imap, caps: &[String], uids: &[u64], to: &str) -> Result<(), String> {
    let list = uids.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
    if caps.iter().any(|c| c == "MOVE") {
        return imap.run(&format!("UID MOVE {list} {}", quote(to)?)).map(|_| ()).map_err(|e| e.message);
    }
    // Without MOVE: copy, then take only these copies' originals away with UID EXPUNGE (never a plain EXPUNGE, which
    // would also remove anything else marked deleted in the folder).
    if !caps.iter().any(|c| c == "UIDPLUS") {
        return Err("This mail server can't move messages safely (it has neither MOVE nor UIDPLUS), so they were left where they are.".into());
    }
    imap.run(&format!("UID COPY {list} {}", quote(to)?)).map_err(|e| e.message)?;
    imap.run(&format!("UID STORE {list} +FLAGS.SILENT (\\Deleted)")).map_err(|e| e.message)?;
    imap.run(&format!("UID EXPUNGE {list}")).map(|_| ()).map_err(|e| e.message)
}

fn make_folder(imap: &mut Imap, name: &str) -> Result<String, String> {
    let n = clean_folder_name(name);
    if n.is_empty() {
        return Err("A new folder needs a name.".into());
    }
    if let Err(e) = imap.run(&format!("CREATE {}", quote(&to_mutf7(&n))?)) {
        if !jsre::test("exist", "i", &e.message) {
            return Err(e.message);
        }
    }
    Ok(to_mutf7(&n))
}

/// A plain message for the Drafts folder (never sent from here): its Message-ID and its text.
pub fn draft_message(from: &str, to: &str, subject: &str, text: &str, now: i64, rand: &str) -> (String, String) {
    let clean = |s: &str, n: usize| js::slice(jsre::replace(r"[\r\n]+", "g", s, " ").trim(), n);
    let enc = |s: &str| if s.chars().all(|c| (' '..='~').contains(&c)) { s.to_string() } else { format!("=?UTF-8?B?{}?=", crate::voice::base64(s.as_bytes())) };
    let body_b64 = crate::voice::base64(jsre::replace(r"\r?\n", "g", text, "\r\n").as_bytes());
    let body = jsre::replace_js(r".{76}", "g", &body_b64, "$&\r\n");
    let mid = format!("<lightsmith-draft-{}-{rand}@localhost>", radix36(now as u64));
    let mut lines = vec![format!("From: {}", clean(from, 200))];
    if !to.is_empty() {
        lines.push(format!("To: {}", clean(to, 500)));
    }
    lines.push(format!("Subject: {}", enc(&clean(subject, 200))));
    lines.push(format!("Date: {}", utc_string(now)));
    lines.push(format!("Message-ID: {mid}"));
    lines.extend(["MIME-Version: 1.0".into(), "Content-Type: text/plain; charset=UTF-8".into(), "Content-Transfer-Encoding: base64".into(), String::new(), body, String::new()]);
    (mid.clone(), lines.join("\r\n"))
}

fn radix36(mut n: u64) -> String {
    let d = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut s = Vec::new();
    loop {
        s.push(d[(n % 36) as usize]);
        n /= 36;
        if n == 0 {
            break;
        }
    }
    s.reverse();
    String::from_utf8(s).unwrap()
}

/// Date's toUTCString with +0000: "Thu, 03 Dec 2026 09:05:00 +0000".
fn utc_string(ms: i64) -> String {
    let (y, m, d, h, mi) = crate::zone::civil(ms);
    let sec = ms.div_euclid(1000).rem_euclid(60);
    let wd = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][(ms.div_euclid(DAY)).rem_euclid(7) as usize];
    let mon = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(m - 1) as usize];
    format!("{wd}, {d:02} {mon} {y} {h:02}:{mi:02}:{sec:02} +0000")
}

/// A short random id: undo ids and draft names.
fn short_id(seed: i64) -> String {
    let mut x = (seed as u64) ^ (std::process::id() as u64).rotate_left(17) ^ std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos() as u64).unwrap_or(0);
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51afd7ed558ccd);
    x ^= x >> 33;
    let s = radix36(x);
    s[s.len().saturating_sub(5)..].to_string()
}

// ---------------------------------------------------------------- what a call will do (for the card) and doing it
fn clean_ids(v: Option<&Value>) -> Vec<u64> {
    let mut out: Vec<u64> = Vec::new();
    for x in js::concat_list(v) {
        for p in jsre::js(r"[\s,]+", "").split(&js::string(Some(&x))).flatten() {
            if let Ok(n) = p.parse::<u64>() {
                if jsre::test(r"^\d+$", "", p) && !out.contains(&n) {
                    out.push(n);
                }
            }
        }
    }
    out
}

fn word(action: &str) -> &'static str {
    match action {
        "mark_read" => "Mark as read",
        "mark_unread" => "Mark as unread",
        "flag" => "Flag",
        "unflag" => "Take the flag off",
        "move" => "Move",
        "archive" => "Archive",
        "trash" => "Move to Trash",
        _ => "",
    }
}

fn list(ms: &[Head]) -> String {
    let head = ms.iter().take(8).map(|m| format!("\"{}\"", clean_field(&m.subject, 60))).collect::<Vec<_>>().join(", ");
    if ms.len() > 8 {
        format!("{head} and {} more", ms.len() - 8)
    } else {
        head
    }
}

fn messages(n: usize) -> String {
    format!("{n} message{}", if n == 1 { "" } else { "s" })
}

/// What a change will do, worked out on the server before the card.
#[derive(Debug, Clone)]
pub struct Plan {
    pub action: String,
    pub text: String,
    pub folder: String,
    pub to: Option<Folder>,
    pub found: Vec<Head>,
    pub undo: Option<Value>,
}

fn s_arg(args: &Value, k: &str) -> String {
    if js::truthy(args.get(k)) {
        js::string(args.get(k))
    } else {
        String::new()
    }
}

/// email-manage.js planChange.
pub fn plan_change(m: &Mail, args: &Value) -> Result<Plan, String> {
    let action = js::string_or_empty(args.get("action"));
    if !ACTIONS.contains(&action.as_str()) {
        return Err(format!("action must be one of {}.", ACTIONS.join(", ")));
    }
    let empty = Plan { action: action.clone(), text: String::new(), folder: String::new(), to: None, found: Vec::new(), undo: None };
    if action == "draft" {
        if js::trim(&s_arg(args, "text")).is_empty() {
            return Err("A draft needs text: what the message says.".into());
        }
        let to = s_arg(args, "to");
        let subject = { let s = s_arg(args, "subject"); if s.is_empty() { "(no subject)".to_string() } else { s } };
        let text = format!("Save a draft{}: \"{}\". It goes in Drafts and is NOT sent: you send it from your mail app.", if to.is_empty() { String::new() } else { format!(" to {}", js::slice(&to, 80)) }, js::slice(&subject, 80));
        return Ok(Plan { text, ..empty });
    }
    if action == "undo" {
        let all = load_undo(m);
        let want = s_arg(args, "undo");
        let rec = if want.is_empty() { all.last().cloned() } else { all.iter().find(|r| r["id"] == want.as_str()).cloned() };
        let Some(rec) = rec else {
            return Err(if want.is_empty() { "Nothing to undo: no mail has been changed yet.".into() } else { format!("There's no change with undo id {want} (the last {KEEP_UNDO} are kept).") });
        };
        return Ok(Plan { text: format!("Undo: {}", js::string_or_empty(rec.get("said"))), undo: Some(rec), ..empty });
    }
    if action == "sort" {
        return Ok(Plan { text: String::new(), ..empty });
    }
    let ids = clean_ids(args.get("ids"));
    if ids.is_empty() {
        return Err("Which messages? Give ids from read_email (action list).".into());
    }
    if ids.len() > MAX_IDS {
        return Err(format!("Up to {MAX_IDS} messages at a time. Do the first {MAX_IDS}, then the rest."));
    }
    let folder = read::account(&m.cfg).folder;
    read::with_mailbox(m, false, |imap| {
        let folders = read_folders(&imap.run("LIST \"\" \"*\"").map_err(|e| e.message)?);
        let found = heads(imap, &ids)?;
        let missing: Vec<String> = ids.iter().filter(|id| !found.iter().any(|f| f.uid == **id)).map(u64::to_string).collect();
        if found.is_empty() {
            return Err(format!("None of those messages are in {} now. List them again with read_email.", from_mutf7(&folder)));
        }
        let mut to = None;
        if ["move", "archive", "trash"].contains(&action.as_str()) {
            if locked_folder(&folders, &folder) {
                return Err(format!("Mail isn't moved out of {} (Trash, Junk or All Mail): that's yours to do in your mail app.", from_mutf7(&folder)));
            }
            let t = if action == "move" { named_folder(&folders, &s_arg(args, "folder")) } else { find_folder(&folders, &action) };
            let shown: Vec<&str> = folders.iter().take(30).map(|f| f.shown.as_str()).collect();
            let Some(t) = t else {
                return Err(if action == "move" {
                    format!("There's no folder called \"{}\". Folders: {}.", js::slice(&s_arg(args, "folder"), 60), shown.join(", "))
                } else {
                    format!("This account has no {} folder that could be found. Folders: {}.", if action == "trash" { "Trash" } else { "Archive" }, shown.join(", "))
                });
            };
            if t.name == folder {
                return Err(format!("Those are already in {}.", t.shown));
            }
            to = Some(t.clone());
        }
        let text = format!(
            "{}{}: {}, {}.{}{}",
            word(&action),
            to.as_ref().map(|t| format!(" (to {})", t.shown)).unwrap_or_default(),
            messages(found.len()),
            list(&found),
            if missing.is_empty() { String::new() } else { format!(" Not found now: {}.", missing.join(", ")) },
            if action == "trash" { " Nothing is deleted for good; it stays in Trash until it is emptied." } else { "" }
        );
        Ok(Plan { action: action.clone(), text, folder: folder.clone(), to, found, undo: None })
    })
}

fn flag_cmd(action: &str) -> &'static str {
    match action {
        "mark_read" => "+FLAGS.SILENT (\\Seen)",
        "mark_unread" => "-FLAGS.SILENT (\\Seen)",
        "flag" => "+FLAGS.SILENT (\\Flagged)",
        _ => "-FLAGS.SILENT (\\Flagged)",
    }
}

/// email-manage.js doChange.
pub fn do_change(m: &Mail, plan: &Plan, args: &Value) -> Result<String, String> {
    let id = short_id(m.now);
    let action = plan.action.as_str();
    if action == "draft" {
        let user = read::account(&m.cfg).user;
        let (to, subject) = (s_arg(args, "to"), { let s = s_arg(args, "subject"); if s.is_empty() { "(no subject)".to_string() } else { s } });
        return read::with_mailbox(m, true, |imap| {
            let folders = read_folders(&imap.run("LIST \"\" \"*\"").map_err(|e| e.message)?);
            let Some(drafts) = find_folder(&folders, "drafts").cloned() else { return Err("This account has no Drafts folder that could be found, so nothing was saved.".into()) };
            let (mid, raw) = draft_message(&user, &to, &s_arg(args, "subject"), &s_arg(args, "text"), m.now, &short_id(m.now + 1));
            imap.append(&format!("APPEND {} (\\Draft \\Seen)", quote(&drafts.name)?), &raw).map_err(|e| e.message)?;
            add_undo(m, json!({ "id": id, "at": m.now, "action": action, "said": format!("saved the draft \"{}\" in {}", js::slice(&subject, 80), drafts.shown), "back": [{ "folder": drafts.name, "mids": [mid] }] }));
            Ok(format!("Saved a draft in {}: \"{}\"{}. It was NOT sent: open it in your mail app to check and send it. Undo id {id}.", drafts.shown, js::slice(&subject, 80), if to.is_empty() { String::new() } else { format!(" to {}", js::slice(&to, 80)) }))
        });
    }
    if action == "undo" {
        return undo_change(m, plan.undo.as_ref().ok_or("Nothing to undo.")?);
    }
    read::with_mailbox(m, true, |imap| {
        let caps = caps_of(imap)?;
        let uids: Vec<u64> = plan.found.iter().map(|x| x.uid).collect();
        let mids: Vec<&str> = plan.found.iter().map(|x| x.mid.as_str()).filter(|x| !x.is_empty()).collect();
        let said;
        if matches!(action, "mark_read" | "mark_unread" | "flag" | "unflag") {
            imap.run(&format!("UID STORE {} {}", uids.iter().map(u64::to_string).collect::<Vec<_>>().join(","), flag_cmd(action))).map_err(|e| e.message)?;
            let back = match action {
                "mark_read" => "mark_unread",
                "mark_unread" => "mark_read",
                "flag" => "unflag",
                _ => "flag",
            };
            said = format!("{}: {} ({})", word(action).to_lowercase(), messages(plan.found.len()), list(&plan.found));
            add_undo(m, json!({ "id": id, "at": m.now, "action": action, "said": said, "back": [{ "folder": plan.folder, "mids": mids, "flag": back }] }));
        } else {
            let to = plan.to.as_ref().ok_or("No folder to move to.")?;
            move_uids(imap, &caps, &uids, &to.name)?;
            said = format!("moved {} from {} to {} ({})", messages(plan.found.len()), from_mutf7(&plan.folder), to.shown, list(&plan.found));
            add_undo(m, json!({ "id": id, "at": m.now, "action": action, "said": said, "back": [{ "folder": to.name, "mids": mids, "moveTo": plan.folder }] }));
        }
        Ok(format!("Done: {said}.{} Undo id {id}.", if action == "trash" { " Nothing was deleted for good." } else { "" }))
    })
}

fn undo_change(m: &Mail, rec: &Value) -> Result<String, String> {
    let rid = js::string_or_empty(rec.get("id"));
    let said = js::string_or_empty(rec.get("said"));
    read::with_mailbox(m, true, |imap| {
        let caps = caps_of(imap)?;
        let folders = read_folders(&imap.run("LIST \"\" \"*\"").map_err(|e| e.message)?);
        let mut n = 0;
        for b in rec["back"].as_array().into_iter().flatten() {
            let folder = js::string_or_empty(b.get("folder"));
            imap.run(&format!("SELECT {}", quote(&folder)?)).map_err(|e| e.message)?;
            let mut uids = Vec::new();
            for mid in b["mids"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                uids.extend(read::uids_in(&imap.run(&format!("UID SEARCH HEADER Message-ID {}", quote(mid)?)).map_err(|e| e.message)?));
            }
            if uids.is_empty() {
                continue;
            }
            if let Some(flag) = b.get("flag").and_then(Value::as_str) {
                imap.run(&format!("UID STORE {} {}", uids.iter().map(u64::to_string).collect::<Vec<_>>().join(","), flag_cmd(flag))).map_err(|e| e.message)?;
            } else {
                // A draft goes to Trash, never deleted.
                let to = match b.get("moveTo").and_then(Value::as_str).filter(|x| !x.is_empty()) {
                    Some(t) => t.to_string(),
                    None => find_folder(&folders, "trash").map(|f| f.name.clone()).ok_or("There's no Trash folder to put the draft in, so it was left in Drafts.")?,
                };
                move_uids(imap, &caps, &uids, &to)?;
            }
            n += uids.len();
        }
        drop_undo(m, &rid);
        Ok(if n > 0 { format!("Undone ({rid}): {said}. {} put back.", messages(n)) } else { format!("Couldn't undo {rid}: those messages aren't where they were left any more (moved or changed since). Nothing was changed.") })
    })
}

// ---------------------------------------------------------------- the sort plan
fn sender_of(from: &str) -> String {
    let a = jsre::first(r"<([^>]+)>", "", from).and_then(|m| m[1].clone()).map(|x| x.1).unwrap_or_else(|| from.to_string());
    a.trim().to_lowercase()
}
fn sender_name(from: &str) -> String {
    let n = jsre::replace(r"<[^>]*>", "", from, "").replace('"', "");
    let n = n.trim();
    clean_field(if n.is_empty() { sender_of(from).split('@').next().unwrap_or("").to_string() } else { n.to_string() }.as_str(), 40)
}

/// A message as the sort scan sees it (headers only).
#[derive(Debug, Clone, Default)]
pub struct Scanned {
    pub uid: u64,
    pub from: String,
    pub subject: String,
    pub at: i64,
    pub unread: bool,
    pub list: bool,
    pub precedence: String,
    pub danger: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Batch {
    pub key: String,
    pub name: String,
    pub why: String,
    pub action: String,
    pub folder: String,
    pub new_folder: bool,
    pub ids: Vec<u64>,
}

fn bulk(m: &Scanned) -> bool {
    m.list || jsre::test("bulk|list", "i", &m.precedence)
}

/// email-manage.js suggestBatches: the app's own batches, from the headers alone (no model).
pub fn suggest_batches(mail: &[Scanned], now: i64) -> Vec<Value> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for m in mail.iter().filter(|m| !bulk(m) && m.danger.is_empty()) {
        let s = sender_of(&m.from);
        match counts.iter_mut().find(|(k, _)| *k == s) {
            Some((_, n)) => *n += 1,
            None => counts.push((s, 1)),
        }
    }
    let mut out = Vec::new();
    let mut used = std::collections::HashSet::new();
    let mut add = |b: Value, ms: Vec<&Scanned>, used: &mut std::collections::HashSet<u64>| {
        if !ms.is_empty() {
            let mut b = b;
            b["ids"] = json!(ms.iter().map(|m| m.uid).collect::<Vec<_>>());
            for m in ms {
                used.insert(m.uid);
            }
            out.push(b);
        }
    };
    let old = |m: &Scanned| m.at > 0 && now - m.at > 60 * DAY;
    add(json!({ "name": "Looks dangerous", "why": "Found by the checks (each one says why). Don't open their links or attachments; report them as spam in your mail app.", "action": "keep" }), mail.iter().filter(|m| !m.danger.is_empty()).collect(), &mut used);
    add(json!({ "name": "Old newsletters and offers, already read", "why": "Mailing lists more than 2 months old that you've opened.", "action": "trash" }), mail.iter().filter(|m| bulk(m) && !m.unread && old(m)).collect(), &mut used);
    let left: Vec<&Scanned> = mail.iter().filter(|m| bulk(m) && !used.contains(&m.uid)).collect();
    add(json!({ "name": "Newsletters and offers", "why": "Sent to a mailing list (they have an unsubscribe link).", "action": "archive" }), left, &mut used);
    counts.sort_by(|a, b| b.1.cmp(&a.1));
    for (who, n) in counts {
        if n < BIG_SENDER {
            break;
        }
        let ms: Vec<&Scanned> = mail.iter().filter(|m| !used.contains(&m.uid) && sender_of(&m.from) == who).collect();
        let name = sender_name(ms.first().map(|m| m.from.as_str()).unwrap_or(&who));
        add(json!({ "name": format!("From {name}"), "why": format!("{n} messages from one sender: a folder of their own keeps the inbox clear."), "action": "move", "folder": name, "newFolder": true }), ms, &mut used);
    }
    let rest: Vec<&Scanned> = mail.iter().filter(|m| !used.contains(&m.uid)).collect();
    add(json!({ "name": "Keep in the inbox", "why": "Everything else stays as it is.", "action": "keep" }), rest, &mut used);
    out
}

/// email-manage.js cleanBatches: the model's batches (or the app's), checked: real ids from the scan only, each id in
/// one batch, known actions.
pub fn clean_batches(batches: &[Value], mail: &[Scanned]) -> Vec<Batch> {
    let have: std::collections::HashSet<u64> = mail.iter().map(|m| m.uid).collect();
    let mut seen = std::collections::HashSet::new();
    let mut out: Vec<Batch> = Vec::new();
    for b in batches.iter().take(12) {
        let ids: Vec<u64> = js::concat_list(b.get("ids")).iter().filter_map(|x| { let n = js::number(Some(x)); (n >= 0.0 && n == n.trunc()).then_some(n as u64) }).filter(|id| have.contains(id) && seen.insert(*id)).collect();
        let action = b.get("action").and_then(Value::as_str).filter(|a| SORT_ACTIONS.contains(a)).unwrap_or("keep").to_string();
        if !ids.is_empty() {
            let name = { let n = s_arg(b, "name"); if n.is_empty() { "Batch".to_string() } else { n } };
            out.push(Batch { key: format!("b{}", out.len() + 1), name: clean_field(&name, 60), why: clean_field(&s_arg(b, "why"), 160), folder: if action == "move" { clean_folder_name(&s_arg(b, "folder")) } else { String::new() }, new_folder: js::truthy(b.get("newFolder")), action, ids });
        }
    }
    let rest: Vec<u64> = mail.iter().map(|m| m.uid).filter(|id| !seen.contains(id)).collect();
    if !rest.is_empty() {
        out.push(Batch { key: format!("b{}", out.len() + 1), name: "Everything else".into(), why: "Not in a batch: stays as it is.".into(), action: "keep".into(), folder: String::new(), new_folder: false, ids: rest });
    }
    out
}

const NOREPLY: &str = r"no-?reply|do-?not-?reply|notifications?@|mailer-daemon|newsletter|news@|info@|marketing";
const URGENT: &str = r"\b(urgent|asap|today|tomorrow|deadline|overdue|due|reminder|invoice|payment|action required|important|please reply|répondre|urgent|rappel|facture|paiement|échéance)\b";

/// email-manage.js replyFirst: which to answer first, most important first. The model's order when it gives one;
/// otherwise a guess from the headers.
pub fn reply_first(mail: &[Scanned], given: Option<&Value>, max: usize) -> Vec<(u64, String, String, String)> {
    let by = |id: u64| mail.iter().find(|m| m.uid == id);
    let mut mine: Vec<(u64, String)> = Vec::new();
    for g in given.and_then(Value::as_array).into_iter().flatten() {
        let id = js::number(Some(g.get("id").unwrap_or(g)));
        if id.is_nan() || id < 0.0 {
            continue;
        }
        let id = id as u64;
        if by(id).is_some_and(|m| m.danger.is_empty()) {
            mine.push((id, js::slice(&s_arg(g, "why"), 120)));
        }
    }
    let seen: std::collections::HashSet<u64> = mine.iter().map(|x| x.0).collect();
    let urgent = |m: &Scanned| jsre::test(URGENT, "i", &m.subject);
    let asks = |m: &Scanned| m.subject.contains('?');
    let thread = |m: &Scanned| jsre::test(r"^(re|tr|fwd?):", "i", &m.subject);
    let score = |m: &Scanned| (if m.unread { 4 } else { 0 }) + (if asks(m) { 2 } else { 0 }) + (if urgent(m) { 3 } else { 0 }) + (if thread(m) { 1 } else { 0 });
    let mut guess: Vec<&Scanned> = mail.iter().filter(|m| !seen.contains(&m.uid) && m.danger.is_empty() && !bulk(m) && !jsre::test(NOREPLY, "i", &m.from) && (m.unread || urgent(m))).collect();
    guess.sort_by(|a, b| score(b).cmp(&score(a)).then(b.at.cmp(&a.at)));
    let guessed = guess.into_iter().map(|m| {
        let why: Vec<&str> = [urgent(m).then_some("sounds time-bound"), asks(m).then_some("asks you something"), thread(m).then_some("part of a conversation"), m.unread.then_some("unread, from a person")].into_iter().flatten().take(2).collect();
        (m.uid, why.join(", "))
    });
    mine.into_iter().chain(guessed).take(max).filter_map(|(id, why)| by(id).map(|m| (id, clean_field(&why, 120), clean_field(&m.subject, 120), sender_name(&m.from)))).collect()
}

/// RFC 2822 dates as mail carries them ("Wed, 2 Dec 2026 09:00:00 +0000 (UTC)"): milliseconds, or 0.
pub fn mail_date(s: &str) -> i64 {
    let Some(m) = jsre::first(r"(\d{1,2})\s+(Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)[a-z]*\s+(\d{2,4})\s+(\d{1,2}):(\d{2})(?::(\d{2}))?\s*([+-]\d{4}|[A-Z]{1,5})?", "i", s) else { return 0 };
    let g = |i: usize| m[i].as_ref().map(|x| x.1.clone()).unwrap_or_default();
    let n = |i: usize| g(i).parse::<i64>().unwrap_or(0);
    let mon = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|x| g(2).to_lowercase().starts_with(x)).unwrap_or(0) as i64 + 1;
    let mut y = n(3);
    if y < 100 {
        y += if y < 50 { 2000 } else { 1900 };
    }
    let zone = g(7);
    let off = if let Some(z) = jsre::first(r"^([+-])(\d{2})(\d{2})$", "", &zone) {
        let sign = if z[1].as_ref().unwrap().1 == "-" { -1 } else { 1 };
        sign * (z[2].as_ref().unwrap().1.parse::<i64>().unwrap_or(0) * 60 + z[3].as_ref().unwrap().1.parse::<i64>().unwrap_or(0))
    } else {
        match zone.to_uppercase().as_str() {
            "EST" => -300,
            "EDT" => -240,
            "CST" => -360,
            "CDT" => -300,
            "MST" => -420,
            "MDT" => -360,
            "PST" => -480,
            "PDT" => -420,
            _ => 0,
        }
    };
    crate::zone::days_from_civil(y, mon, n(1)) * DAY + n(4) * 3_600_000 + n(5) * 60_000 + n(6) * 1000 - off * 60_000
}

fn scan_mail(m: &Mail, days: f64) -> Result<(Vec<Folder>, Vec<Scanned>), String> {
    let d = (if days.is_nan() || days == 0.0 { 30.0 } else { js::round(days) }).clamp(1.0, 365.0) as i64;
    let since = m.now - d * DAY;
    read::with_mailbox(m, false, |imap| {
        let folders = read_folders(&imap.run("LIST \"\" \"*\"").map_err(|e| e.message)?);
        let mut uids = read::uids_in(&imap.run(&format!("UID SEARCH SINCE {}", read::imap_date(since))).map_err(|e| e.message)?);
        uids.sort_unstable_by(|a, b| b.cmp(a));
        uids.truncate(MAX_SORT);
        if uids.is_empty() {
            return Ok((folders, Vec::new()));
        }
        let got = imap.run(&format!("UID FETCH {} (UID FLAGS BODYSTRUCTURE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT DATE MESSAGE-ID LIST-UNSUBSCRIBE LIST-ID PRECEDENCE REPLY-TO AUTHENTICATION-RESULTS)])", uids.iter().map(u64::to_string).collect::<Vec<_>>().join(","))).map_err(|e| e.message)?;
        let mail = got
            .iter()
            .filter(|l| jsre::test("FETCH", "i", &l.text))
            .map(|l| {
                let h = parse_headers(&l.literals.join("\n"));
                let hd: Vec<(String, String)> = h.iter().map(|(k, v)| (k.clone(), decode_words(v))).collect();
                // Attachment names from BODYSTRUCTURE (never the attachments themselves), for the danger check.
                let files: Vec<String> = jsre::all(r#""(?:file)?name\*?"\s+"((?:[^"\\]|\\.)*)""#, "gi", &l.text).into_iter().map(|x| decode_words(&x[1].as_ref().unwrap().1)).take(10).collect();
                let subject = header(&hd, "subject");
                Scanned {
                    uid: read::uid_of(l),
                    from: header(&hd, "from").into(),
                    subject: if subject.is_empty() { "(no subject)".into() } else { subject.into() },
                    at: mail_date(header(&h, "date")),
                    unread: !jsre::test(r"\\Seen", "i", &read::flags_of(l)),
                    list: !header(&h, "list-unsubscribe").is_empty() || !header(&h, "list-id").is_empty(),
                    precedence: header(&h, "precedence").into(),
                    danger: safe::danger_signs(&hd, &safe::Body { attachments: &files, ..Default::default() }),
                }
            })
            .filter(|x| x.uid > 0)
            .collect();
        Ok((folders, mail))
    })
}

/// The person's answer on the sort card.
pub struct SortAnswer {
    pub allow: bool,
    /// Words typed on the card: a change to make first.
    pub note: String,
    /// The batch rows left ticked (None: the card had no rows to tick).
    pub picked: Option<Vec<String>>,
}

fn action_word(b: &Batch) -> String {
    match b.action.as_str() {
        "keep" => "Leave as is".into(),
        "mark_read" => "Mark as read".into(),
        "archive" => "Archive".into(),
        "trash" => "Move to Trash".into(),
        _ => format!("Move to {}{}", b.folder, if b.new_folder { " (new folder)" } else { "" }),
    }
}

/// email-manage.js sortPlan: scan the folder, show the plan on a card, do what was approved.
pub fn sort_plan(m: &Mail, args: &Value, who: &str, card: &mut dyn FnMut(Value) -> Result<SortAnswer, String>) -> Result<String, String> {
    let days = js::number(args.get("days"));
    let (folders, mail) = scan_mail(m, days)?;
    let folder = read::account(&m.cfg).folder;
    if mail.is_empty() {
        let d = if days.is_nan() || days < 1.0 { 30.0 } else { days };
        return Ok(format!("No mail in {folder} from the last {} days to sort.", js::num_text(d)));
    }
    let given: Vec<Value> = args.get("batches").and_then(Value::as_array).cloned().unwrap_or_default();
    let raw = if given.is_empty() { suggest_batches(&mail, m.now) } else { given };
    let mut batches = clean_batches(&raw, &mail);
    for b in batches.iter_mut().filter(|b| b.action == "move") {
        b.new_folder = named_folder(&folders, &b.folder).is_none();
    }
    let first = reply_first(&mail, args.get("reply_first"), 8);
    let by = |id: u64| mail.iter().find(|x| x.uid == id);
    // One row per batch that changes something: unticked, it stays as it is.
    let rows: Vec<Value> = batches
        .iter()
        .filter(|b| b.action != "keep")
        .map(|b| {
            let subjects: Vec<String> = b.ids.iter().take(3).filter_map(|id| by(*id)).map(|x| format!("\"{}\"", clean_field(&x.subject, 50))).collect();
            let more = if b.ids.len() > 3 { format!(" and {} more", b.ids.len() - 3) } else { String::new() };
            json!({ "id": b.key, "op": action_word(b), "from": format!("{} ({})", b.name, messages(b.ids.len())), "note": format!("{}{}{}", if b.why.is_empty() { String::new() } else { format!("{} ", b.why) }, subjects.join(", "), more) })
        })
        .collect();
    let kept: Vec<String> = batches.iter().filter(|b| b.action == "keep").map(|b| format!("{}: {}", b.name, messages(b.ids.len()))).collect();
    let bad = mail.iter().filter(|x| !x.danger.is_empty()).count();
    let mut text = format!("Plan for {} in {}.", messages(mail.len()), from_mutf7(&folder));
    if !kept.is_empty() {
        text.push_str(&format!(" Left as is: {}.", kept.join("; ")));
    }
    if bad > 0 {
        text.push_str(&format!(" {} look{} dangerous: don't open their links or attachments.", messages(bad), if bad == 1 { "s" } else { "" }));
    }
    if !first.is_empty() {
        text.push_str(&format!(" Reply first: {}.", first.iter().enumerate().map(|(i, r)| format!("{}) \"{}\" from {}", i + 1, js::slice(&r.2, 60), r.3)).collect::<Vec<_>>().join("; ")));
    }
    let mut c = json!({ "text": text, "hand": true });
    if !rows.is_empty() {
        c["plan"] = json!(rows);
    }
    let answer = card(c)?;
    if !js::trim(&answer.note).is_empty() {
        return Ok(format!("{who} wants a change before anything is done: \"{}\". Nothing was changed. Make new batches with that change and call manage_email with action sort again.", answer.note));
    }
    if !answer.allow {
        return Ok(format!("{who} said not now. Nothing was changed. Say that's fine."));
    }
    let plan: Vec<&Batch> = batches.iter().filter(|b| b.action != "keep" && answer.picked.as_ref().is_none_or(|p| p.contains(&b.key))).collect();
    if plan.is_empty() {
        return Ok(format!("{who} kept everything where it is. Nothing was changed."));
    }
    let mut done = Vec::new();
    for b in plan {
        let r: Result<(), String> = (|| {
            let mut folder = b.folder.clone();
            if b.action == "move" && b.new_folder {
                folder = from_mutf7(&read::with_mailbox(m, true, |imap| make_folder(imap, &b.folder))?);
            }
            for (i, chunk) in b.ids.chunks(MAX_IDS).enumerate() {
                let one = json!({ "action": b.action, "ids": chunk, "folder": folder });
                let p = plan_change(m, &one)?;
                let r = do_change(m, &p, &one)?;
                done.push(format!("{}: {}{}", b.name, r.strip_prefix("Done: ").unwrap_or(&r), if b.new_folder && i == 0 { format!(" (new folder {folder})") } else { String::new() }));
            }
            Ok(())
        })();
        if let Err(e) = r {
            done.push(format!("{}: not done ({e})", b.name));
        }
    }
    let first_line = if first.is_empty() { String::new() } else { format!("\nReply first (most important first): {}.", first.iter().enumerate().map(|(i, r)| format!("{}) id {} \"{}\"", i + 1, r.0, js::slice(&r.2, 60))).collect::<Vec<_>>().join("; ")) };
    Ok(fenced(
        &format!("{}{first_line}", done.join("\n")),
        &format!("{who} approved the plan, and the lines above are what was done.{} Tell {who} in a few lines what changed; every batch has its own undo id.", if bad > 0 { format!(" {} looked dangerous (shown on the card).", messages(bad)) } else { String::new() }),
    ))
}

// ---------------------------------------------------------------- the tool
pub const OFF: &str = "Organize email is off. It can be turned on in Settings, Tools, Organize email (with Read email on).";

/// email-manage.js check: what the card says (None for the sort plan, which is its own card), or why it can't run.
pub fn check(m: &Mail, args: &Value, on: bool) -> Result<Option<String>, String> {
    if !on {
        return Err(OFF.into());
    }
    if args.get("action").and_then(Value::as_str) == Some("sort") {
        return Ok(None);
    }
    plan_change(m, args).map(|p| Some(p.text))
}

/// email-manage.js run, for everything but the sort plan. Planned again on its own connection: only the messages
/// still there are changed, and the answer says which.
pub fn run(m: &Mail, args: &Value, on: bool) -> Result<String, String> {
    if !on {
        return Ok(OFF.into());
    }
    let p = plan_change(m, args)?;
    Ok(fenced(&do_change(m, &p, args)?, "That is what was done. Tell the user in one or two lines."))
}

/// email-manage.js summary.
pub fn summary(args: &Value) -> String {
    let n = args.get("ids").and_then(Value::as_array).map_or(0, Vec::len);
    format!("email: {}{}", js::string(args.get("action")), if n > 0 { format!(" {}", messages(n)) } else { String::new() })
}

#[cfg(test)]
mod tests {
    use super::super::mail_read::fake::*;
    use super::*;

    const LIST: &str = "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n* LIST (\\HasNoChildren \\Trash) \"/\" \"Trash\"\r\n* LIST (\\HasNoChildren) \"/\" \"Receipts\"\r\n* LIST (\\HasNoChildren \\Drafts) \"/\" \"Drafts\"\r\n* LIST (\\Noselect) \"/\" \"[Gmail]\"\r\n";

    fn temp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("ls-mail-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn trash_moves_and_undo_puts_back() {
        let dir = temp("trash");
        let s = Server::default();
        let head = "Message-ID: <a1@x.test>\r\nSubject: Sale ends\r\nFrom: shop@x.test\r\n\r\n";
        s.on("LIST", LIST, "OK").on("UID FETCH 5", &fetch(5, "", "BODY[HEADER.FIELDS (MESSAGE-ID SUBJECT FROM)]", head), "OK");
        let m = fake_mail(&s, &dir);
        let args = json!({ "action": "trash", "ids": [5, 9] });
        assert_eq!(check(&m, &args, true).unwrap().unwrap(), "Move to Trash (to Trash): 1 message, \"Sale ends\". Not found now: 9. Nothing is deleted for good; it stays in Trash until it is emptied.");
        s.on("LIST", LIST, "OK").on("UID FETCH 5", &fetch(5, "", "BODY[HEADER.FIELDS (MESSAGE-ID SUBJECT FROM)]", head), "OK").on("CAPABILITY", "* CAPABILITY IMAP4rev1 MOVE\r\n", "OK");
        let out = run(&m, &args, true).unwrap();
        assert!(out.contains("Done: moved 1 message from INBOX to Trash (\"Sale ends\"). Nothing was deleted for good. Undo id "), "{out}");
        assert!(s.sent().iter().any(|c| c == "UID MOVE 5 \"Trash\""));
        assert!(s.sent().iter().any(|c| c == "SELECT \"INBOX\""), "changes open the folder for writing");
        assert!(!s.sent().iter().any(|c| c.contains("EXPUNGE") || c.contains("\\Deleted")), "nothing deleted");
        let undo = load_undo(&m);
        assert_eq!(undo.len(), 1);
        s.on("CAPABILITY", "* CAPABILITY IMAP4rev1 MOVE\r\n", "OK").on("LIST", LIST, "OK").on("UID SEARCH HEADER Message-ID", "* SEARCH 31\r\n", "OK");
        let back = run(&m, &json!({ "action": "undo" }), true).unwrap();
        assert!(back.contains("Undone (") && back.contains("1 message put back."), "{back}");
        assert!(s.sent().iter().any(|c| c == "UID MOVE 31 \"INBOX\""));
        assert!(load_undo(&m).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_draft_is_saved_never_sent() {
        let dir = temp("draft");
        let s = Server::default();
        s.on("LIST", LIST, "OK").on("APPEND", "", "OK");
        let m = fake_mail(&s, &dir);
        let args = json!({ "action": "draft", "to": "ann@friend.test", "subject": "Café", "text": "Yes, noon works.\nSee you." });
        assert!(check(&m, &args, true).unwrap().unwrap().contains("NOT sent"));
        let out = run(&m, &args, true).unwrap();
        assert!(out.contains("Saved a draft in Drafts: \"Café\" to ann@friend.test. It was NOT sent"), "{out}");
        let sent = s.sent();
        assert!(sent.iter().any(|c| c.starts_with("APPEND \"Drafts\" (\\Draft \\Seen) {")));
        let lit = sent.iter().find(|c| c.starts_with("(literal)")).unwrap();
        assert!(lit.contains("Subject: =?UTF-8?B?Q2Fmw6k=?=") && lit.contains("To: ann@friend.test") && lit.contains("From: me@example.test"));
        assert!(!sent.iter().any(|c| c.contains("SMTP") || c.contains("SEND")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mail_is_never_moved_out_of_trash() {
        let dir = temp("locked");
        let s = Server::default();
        let mut m = fake_mail(&s, &dir);
        m.cfg["moreTools"]["emailFolder"] = json!("Trash");
        s.on("LIST", LIST, "OK").on("UID FETCH 5", &fetch(5, "", "BODY[HEADER.FIELDS (MESSAGE-ID)]", "Subject: x\r\n\r\n"), "OK");
        assert!(check(&m, &json!({ "action": "archive", "ids": [5] }), true).unwrap_err().contains("isn't moved out of Trash"));
        assert!(check(&m, &json!({ "action": "trash" }), true).unwrap_err().starts_with("Which messages?"));
        assert_eq!(check(&m, &json!({ "action": "trash", "ids": [1] }), false).unwrap_err(), OFF);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sort_shows_batches_and_does_the_ticked_ones() {
        let dir = temp("sort");
        let s = Server::default();
        let news = |uid: u64| fetch(uid, "\\Seen", "BODY[HEADER.FIELDS (FROM)]", &format!("From: News <news@shop.test>\r\nSubject: Deals {uid}\r\nList-Unsubscribe: <mailto:x@shop.test>\r\nDate: Tue, 1 Dec 2026 09:00:00 +0000\r\nMessage-ID: <n{uid}@shop.test>\r\n\r\n"));
        let friend = fetch(3, "", "BODY[HEADER.FIELDS (FROM)]", "From: Ann <ann@friend.test>\r\nSubject: Dinner tomorrow?\r\nDate: Tue, 1 Dec 2026 10:00:00 +0000\r\n\r\n");
        s.on("LIST", LIST, "OK").on("UID SEARCH SINCE", "* SEARCH 1 2 3\r\n", "OK").on("UID FETCH 3,2,1", &format!("{}{}{friend}", news(1), news(2)), "OK");
        let with_archive = format!("{LIST}* LIST (\\HasNoChildren \\Archive) \"/\" \"Archive\"\r\n");
        s.on("LIST", &with_archive, "OK").on("UID FETCH 1,2", &format!("{}{}", news(1), news(2)), "OK").on("CAPABILITY", "* CAPABILITY IMAP4rev1 MOVE\r\n", "OK");
        let m = fake_mail(&s, &dir);
        let mut shown = Value::Null;
        let out = sort_plan(&m, &json!({ "action": "sort" }), "Sam", &mut |c| {
            shown = c;
            Ok(SortAnswer { allow: true, note: String::new(), picked: Some(vec!["b1".into()]) })
        })
        .unwrap();
        assert_eq!(shown["plan"][0]["op"], "Archive");
        assert_eq!(shown["plan"][0]["from"], "Newsletters and offers (2 messages)");
        assert!(shown["text"].as_str().unwrap().contains("Reply first: 1) \"Dinner tomorrow?\" from Ann"), "{shown}");
        assert!(out.starts_with(MAIL_START) && out.contains("Newsletters and offers: moved 2 messages") && out.contains("Sam approved the plan"), "{out}");
        s.on("LIST", LIST, "OK").on("UID SEARCH SINCE", "* SEARCH 1 2 3\r\n", "OK").on("UID FETCH 3,2,1", &format!("{}{}{friend}", news(1), news(2)), "OK");
        let typed = sort_plan(&m, &json!({ "action": "sort" }), "Sam", &mut |_| Ok(SortAnswer { allow: false, note: "keep the deals".into(), picked: None })).unwrap();
        assert!(typed.contains("wants a change before anything is done: \"keep the deals\""), "{typed}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folders_and_dates() {
        let lines = vec![Line { text: "* LIST (\\HasNoChildren) \"/\" \"&AMk-l&AOk-ments supprim&AOk-s\"".into(), literals: vec![] }];
        let f = read_folders(&lines);
        assert_eq!(f[0].shown, "Éléments supprimés");
        assert_eq!(find_folder(&f, "trash").unwrap().name, f[0].name);
        assert_eq!(named_folder(&f, "elements supprimes").unwrap().shown, "Éléments supprimés");
        assert_eq!(clean_folder_name(" A/B \"c\" "), "A B c");
        assert_eq!(mail_date("Wed, 2 Dec 2026 09:00:00 -0600 (CST)"), crate::zone::days_from_civil(2026, 12, 2) * DAY + 15 * 3_600_000);
        assert_eq!(utc_string(crate::zone::days_from_civil(2026, 12, 3) * DAY + 3_600_000), "Thu, 03 Dec 2026 01:00:00 +0000");
    }

    fn fake_mail(s: &Server, dir: &std::path::Path) -> Mail {
        mail(s, dir)
    }
}
