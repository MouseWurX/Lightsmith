//! Quick notes and Auto notes (notes.js), riding on the notice board tool: `note` writes one down at once, `notes`
//! lists them or finds them by words or a #tag, `unnote` takes one away. One plain Markdown file, inn/quick-notes.md,
//! one line per note, oldest first; a note taken away (or replaced) goes to archive/quick-notes-removed.md first.
//!
//! Auto notes (smartNotes, on top of Quick notes): the model may note things on its own (noticed true, the note ends in
//! "(noticed by Bob)", the file format Bob reads too), a note without a #tag gets the project or topic the chat is on,
//! a note that says much the same as an earlier one replaces it, and the notes that fit a message (up to 3) go in the
//! turn note (recall.rs). Lightsmith difference: the line the model is asked to end its reply with has no emoji
//! ("Noted: ...", house.rs).

use serde_json::Value;
use std::path::PathBuf;

use super::run_tools::{save, Ctx};
use super::{is_true, jsre, Built, Env};
use crate::js;

pub const NOTICED: &str = "(noticed by Bob)";
const SAME_AS: f64 = 0.8;
const FIT: f64 = 0.4;
const MAX_NOTE: usize = 2000;
const HEAD: &str = "# Quick notes\n\nOne note per line, oldest first. You can edit this file; keep each note on one line starting with \"- \".\n\n";

pub fn on(cfg: &Value) -> bool {
    is_true(cfg, "/quickNotes")
}

/// smartNotesOn: Auto notes works with Quick notes.
pub fn smart_on(cfg: &Value) -> bool {
    on(cfg) && is_true(cfg, "/smartNotes")
}

fn notes_file(env: &Env) -> PathBuf {
    env.home.inn_dir.join("quick-notes.md")
}

fn removed_file(env: &Env) -> PathBuf {
    let arch = env.cfg.get("archiveDir").and_then(Value::as_str).filter(|a| !a.is_empty()).map(PathBuf::from).unwrap_or_else(|| env.home.inn_dir.join("archive"));
    arch.join("quick-notes-removed.md")
}

#[derive(Clone, Debug)]
struct Note {
    n: usize,
    text: String,
}

/// loadNotes: the notes, oldest first, numbered from 1.
fn load(env: &Env) -> Vec<Note> {
    let raw = std::fs::read_to_string(notes_file(env)).unwrap_or_default();
    raw.replace("\r\n", "\n").split('\n').filter(|l| jsre::test(r"^- \S", "", l)).enumerate().map(|(i, l)| Note { n: i + 1, text: l[2..].to_string() }).collect()
}

/// stamp: "2026-11-10 22:15" in Bob's time zone.
fn stamp(env: &Env, now: i64) -> String {
    let off = env.zone_offset(now).unwrap_or(0);
    let l = crate::days::split(now, off);
    format!("{:04}-{:02}-{:02} {:02}:{:02}", l.y, l.mo + 1, l.d, l.h, l.mi)
}

/// tagFor: #Tag from a project or topic name ("Moon Garden" is #MoonGarden).
pub fn tag_for(name: &str) -> String {
    let t = jsre::replace(r"[^\p{L}\p{N}]+", "gu", name, "");
    if t.is_empty() {
        String::new()
    } else {
        format!("#{}", js::slice(&t, 30))
    }
}

fn note_words(t: &str) -> String {
    let t = jsre::replace(r"^\d{4}-\d\d-\d\d \d\d:\d\d · ", "", t, "");
    let t = t.replace(NOTICED, "");
    jsre::replace(r"#[\p{L}\p{N}_-]+", "gu", &t, " ")
}

fn word_count(t: &str) -> usize {
    super::recall::words(t).len()
}

/// sameNote: the newest earlier note that says much the same (neither much longer than the other).
fn same_note(env: &Env, text: &str) -> Option<Note> {
    let w = word_count(&note_words(text));
    if w < 2 {
        return None;
    }
    load(env).into_iter().rev().find(|x| {
        let o = word_count(&note_words(&x.text));
        o >= 2 && super::recall::overlap(&note_words(text), &note_words(&x.text)) >= SAME_AS && (w.min(o) as f64) / (w.max(o) as f64) >= 0.6
    })
}

fn append(file: &std::path::Path, text: &str) {
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::OpenOptions::new().create(true).append(true).open(file).and_then(|mut h| std::io::Write::write_all(&mut h, text.as_bytes()));
}

/// The note lines of the file with note `n` changed (Some) or taken out (None), the other lines as they were.
fn with_note(raw: &str, n: usize, to: Option<&str>) -> String {
    let mut seen = 0;
    let mut out = Vec::new();
    for l in raw.replace("\r\n", "\n").split('\n') {
        if jsre::test(r"^- \S", "", l) {
            seen += 1;
            if seen == n {
                if let Some(t) = to {
                    out.push(t.to_string());
                }
                continue;
            }
        }
        out.push(l.to_string());
    }
    out.join("\n")
}

/// addNote: (its number, the note it replaced).
fn add(env: &Env, text: &str, now: i64, tag: &str, noticed: bool, merge: bool) -> Built<Result<(usize, Option<Note>), String>> {
    let file = notes_file(env);
    crate::saving::one_writer(&file, || {
        let mut clean = js::slice(js::trim(&jsre::replace(r"\s+", "g", text, " ")), MAX_NOTE).to_string();
        if clean.is_empty() {
            return Ok(Err("There was nothing to note down.".to_string()));
        }
        if !tag.is_empty() && !jsre::test(r"#[\p{L}\p{N}]", "u", &clean) {
            clean.push_str(&format!(" {tag}"));
        }
        if noticed {
            clean.push_str(&format!(" {NOTICED}"));
        }
        if let Some(d) = file.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if !file.exists() {
            let _ = std::fs::write(&file, HEAD);
        }
        let old = if merge { same_note(env, &clean) } else { None };
        let line = format!("- {} · {clean}", stamp(env, now));
        if let Some(old) = old {
            append(&removed_file(env), &format!("- replaced {}: {}\n", stamp(env, now), old.text));
            let raw = std::fs::read_to_string(&file).unwrap_or_default();
            save(&file, &with_note(&raw, old.n, Some(&line)))?;
            return Ok(Ok((old.n, Some(old))));
        }
        let before = std::fs::read_to_string(&file).unwrap_or_default();
        super::turn_changes::before_change(&file);
        append(&file, &format!("{}{line}\n", if before.ends_with('\n') { "" } else { "\n" }));
        super::turn_changes::after_change(&file);
        Ok(Ok((load(env).len(), None)))
    })
}

/// fittingNotes: the notes that fit a message, best first (shared words, or a #tag or the project named in it).
fn fitting(env: &Env, text: &str, project: &str) -> Vec<Note> {
    if word_count(text) < 1 {
        return Vec::new();
    }
    let ptag = tag_for(project).to_lowercase();
    let low = format!(" {} ", text.to_lowercase());
    let mut scored: Vec<(Note, f64)> = load(env)
        .into_iter()
        .map(|x| {
            let tags: Vec<String> = jsre::all(r"#[\p{L}\p{N}_-]+", "gu", &x.text).into_iter().filter_map(|m| m.first().cloned().flatten().map(|(_, t)| t.to_lowercase())).collect();
            let mut sc = super::recall::overlap(text, &note_words(&x.text));
            if tags.iter().any(|t| low.contains(t.as_str()) || (js::len16(t) > 4 && low.contains(&t[1..]))) {
                sc += 0.5;
            }
            if !ptag.is_empty() && tags.contains(&ptag) {
                sc += 0.1;
            }
            (x, sc)
        })
        .filter(|(_, sc)| *sc >= FIT)
        .collect();
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then(b.0.n.cmp(&a.0.n)));
    scored.into_iter().take(3).map(|(x, _)| x).collect()
}

/// notesPrompt: the quick notes that fit the message, in the turn note (Auto notes on).
pub fn notes_prompt(env: &Env, text: &str, project: &str) -> String {
    if !smart_on(&env.cfg) {
        return String::new();
    }
    let xs = fitting(env, text, project);
    if xs.is_empty() {
        return String::new();
    }
    format!("From the user's quick notes (bring these up if they help; the numbers are for notice_board unnote):\n{}", xs.iter().map(|x| format!("- {}. {}", x.n, x.text)).collect::<Vec<_>>().join("\n"))
}

fn listed(xs: &[Note]) -> String {
    xs.iter().map(|x| format!("{}. {}", x.n, x.text)).collect::<Vec<_>>().join("\n")
}

/// withNotes run: notice_board's note, notes and unnote (Quick notes on).
pub fn run(c: &Ctx, args: &Value) -> Built<Result<String, String>> {
    let env = c.env;
    let tpl = |v: Option<&Value>| js::string(v);
    // args.content ?? args.text
    let text_v = args.get("content").filter(|v| !v.is_null()).or_else(|| args.get("text").filter(|v| !v.is_null()));
    let text = || tpl(text_v);
    let given = text_v.map(|v| js::string(Some(v))).filter(|t| text_v.is_some_and(|v| js::truthy(Some(v))) && !js::trim(t).is_empty());
    match args.get("action").and_then(Value::as_str) {
        Some("note") => {
            let smart = smart_on(&env.cfg);
            let noticed = args.get("noticed");
            let own = smart && (noticed == Some(&Value::Bool(true)) || noticed.and_then(Value::as_str) == Some("true"));
            let words = if text_v.is_some_and(|v| js::truthy(Some(v))) { text() } else { String::new() };
            let (n, replaced) = match if smart { add(env, &words, c.now, &tag_for(&c.notes_project), own, true)? } else { add(env, &words, c.now, "", false, false)? } {
                Ok(r) => r,
                Err(e) => return Ok(Err(e)),
            };
            let said = load(env).into_iter().find(|x| x.n == n).map(|x| x.text).unwrap_or_default();
            let end = if own {
                let bare = jsre::replace(r"^\S+ \S+ · ", "", &said, "").replacen(&format!(" {NOTICED}"), "", 1);
                format!(" Now end your reply with \"Noted: {bare}\".")
            } else {
                String::new()
            };
            Ok(Ok(match replaced {
                Some(old) => format!("Noted (note {n}, in place of the older note that said much the same: \"{}\").{end}", old.text),
                None => format!("Noted (note {n}).{end}"),
            }))
        }
        Some("unnote") => {
            let file = notes_file(env);
            let number = args.get("number");
            crate::saving::one_writer(&file, || {
                let all = load(env);
                let want = js::number(number);
                let Some(hit) = all.iter().find(|x| x.n as f64 == want).cloned() else {
                    return Ok(Err(format!("There's no note number {}. List the notes first.", tpl(number))));
                };
                let check = if text_v.is_some_and(|v| js::truthy(Some(v))) { text() } else { String::new() };
                if !check.is_empty() && !hit.text.to_lowercase().contains(js::trim(&check.to_lowercase())) {
                    return Ok(Err(format!("Note {} now says \"{}\", not that. List the notes again.", tpl(number), hit.text)));
                }
                append(&removed_file(env), &format!("- removed {}: {}\n", stamp(env, c.now), hit.text));
                let raw = std::fs::read_to_string(&file).unwrap_or_default();
                save(&file, &with_note(&raw, hit.n, None))?;
                Ok(Ok(format!("Took note {} away (\"{}\"). It's kept in the removed-notes file, in case.", hit.n, hit.text)))
            })
        }
        // notes: with words in content, a find; with none, the list.
        _ => match given {
            Some(q) => {
                let terms: Vec<String> = q.to_lowercase().split_whitespace().take(8).map(str::to_string).collect();
                let xs: Vec<Note> = load(env).into_iter().filter(|x| terms.iter().all(|w| x.text.to_lowercase().contains(w.as_str()))).collect();
                Ok(Ok(if xs.is_empty() { format!("No notes have \"{q}\" in them.") } else { listed(&xs[xs.len().saturating_sub(30)..]) }))
            }
            None => {
                let all = load(env);
                Ok(Ok(if all.is_empty() { "No notes yet.".to_string() } else { format!("{} notes, newest last:\n{}", all.len(), listed(&all[all.len().saturating_sub(20)..])) }))
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_and_note_words() {
        assert_eq!(tag_for("Moon Garden"), "#MoonGarden");
        assert_eq!(tag_for(""), "");
        assert_eq!(note_words("2026-03-14 09:26 · Ring the vet #Pets (noticed by Bob)").trim(), "Ring the vet");
        assert_eq!(with_note("# Quick notes\n\n- a\n- b\n- c\n", 2, None), "# Quick notes\n\n- a\n- c\n");
        assert_eq!(with_note("- a\n- b\n", 1, Some("- z")), "- z\n- b\n");
    }
}
