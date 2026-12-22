//! Jobs helpers that only add words (job-helps.js #59-61): sources under a web answer, the confidence line, and
//! file:line links; the time limit (flow.rs, live.rs time_check) and Stop after this step are ported too, and so are
//! Run tests after code edits, One question before a vague big job, Remember a "no", Reuse look-ups and the job
//! receipt (with its Undo), and Steer mid-job (live.rs `steer`; the notes are read at each step in flow.rs).

use serde_json::{json, Value};

use super::{jsre, stop_words, web::Url};
use crate::js;

pub const SURE_PROMPT: &str = "When you answer from web pages: if the pages you read disagree, or what you found is thin (few results, nothing current, one source only), add one short line saying how sure you are and why. If they agree and are solid, don't.";
pub const FILE_LINKS_PROMPT: &str = "When you point at a place in code, write the file's full path and the line, like /home/me/app/src/main.js:42 or C:\\work\\app\\main.py:7, so it shows as a link that opens the editor there.";

/// jobHelp: a helper is on only when its switch is exactly true.
pub fn on(cfg: &Value, k: &str) -> bool {
    js::is_true(cfg.get("jobHelps").and_then(|h| h.get(k)))
}

/// The job time limit's minutes: Bob PR 489's defaultJobTimeoutMinutes when set (1 to 480), else the Jobs setting's.
/// (In Bob PR 489 the override only reaches the always-on ceiling, which is off; here it sets the time limit itself.)
pub fn time_minutes(cfg: &Value) -> i64 {
    crate::config::job_timeout_minutes(cfg.get("defaultJobTimeoutMinutes")).unwrap_or_else(|| js::number(crate::config::clean_job_helps(cfg.get("jobHelps")).get("minutes")) as i64)
}

/// job-helps.js TIME_ASK: the card when the time is up.
pub fn time_ask(mins: i64) -> String {
    format!("keep going for {mins} more minutes. This job has used the {mins} minutes it was given. (Deny and I wrap up now with what I have.)")
}

/// jobHelpsPrompt: what the turn note gets after the effort line. Guest chats aren't ported, so every job is the
/// owner's own.
pub fn prompt(cfg: &Value) -> String {
    let mut out = Vec::new();
    if on(cfg, "howSure") {
        out.push(SURE_PROMPT);
    }
    if on(cfg, "fileLinks") {
        out.push(FILE_LINKS_PROMPT);
    }
    out.join(" ")
}

/// ctx.web: the look-ups this run made, for the sources and the confidence line.
#[derive(Default, Debug)]
pub struct WebRecord {
    pub searches: usize,
    pub empty: usize,
    pub pages: Vec<String>,
    /// url -> title, the first title seen for each address.
    titles: Vec<(String, String)>,
}

/// A tool's text says it failed, was refused or didn't run (job-helps.js failed).
pub fn failed(text: &str) -> bool {
    jsre::test(r"^Error:|said no|^\(Not (?:run|done|read)", "", text)
}

impl WebRecord {
    /// receiptAfter's look-up part. `text` is the tool's own text, before it is marked as from outside.
    pub fn after(&mut self, name: &str, args: &Value, text: &str) {
        if name == "web_search" {
            self.searches += 1;
            if jsre::test(r"^No results|^Error:", "", text) {
                self.empty += 1;
            }
            for m in jsre::all(r"^\d+\.\s+(.+)\n\s+(https?:\/\/\S+)", "gm", text) {
                let (Some(Some((_, title))), Some(Some((_, url)))) = (m.get(1), m.get(2)) else { continue };
                if !self.titles.iter().any(|(u, _)| u == url) {
                    self.titles.push((url.clone(), stop_words::clip_text(title, 90)));
                }
            }
        }
        if name == "fetch_page" && !failed(text) && !text.contains("not a page") {
            let url = args.get("url").and_then(Value::as_str).unwrap_or("");
            if jsre::test(r"^https?:\/\/", "", url) && !self.pages.iter().any(|p| p == url) {
                self.pages.push(url.to_string());
            }
        }
    }

    fn title(&self, url: &str) -> Option<&str> {
        self.titles.iter().find(|(u, _)| u == url).map(|(_, t)| t.as_str()).filter(|t| !t.is_empty())
    }

    /// sourcesBlock: the pages read, at most 10, as a numbered list of links.
    pub fn sources_block(&self) -> String {
        if self.pages.is_empty() {
            return String::new();
        }
        let host = |u: &str| Url::parse(u).map(|x| jsre::replace(r"^www\.", "", x.hostname(), "")).unwrap_or_else(|| u.to_string());
        let lines: Vec<String> = self
            .pages
            .iter()
            .take(10)
            .enumerate()
            .map(|(i, u)| {
                let name = self.title(u).map(str::to_string).unwrap_or_else(|| host(u));
                format!("{}. [{}]({u})", i + 1, name.replace(['[', ']'], ""))
            })
            .collect();
        format!("\n\n**Sources**\n{}", lines.join("\n"))
    }

    /// thinLine: searched but read no page.
    pub fn thin_line(&self) -> &'static str {
        if self.searches == 0 && self.pages.is_empty() || !self.pages.is_empty() {
            return "";
        }
        if self.searches > 0 && self.empty >= self.searches {
            "\n\n*How sure: not very. My searches came back empty, so this is from what I already knew.*"
        } else {
            "\n\n*How sure: not very. I only saw search snippets, not the pages themselves.*"
        }
    }
}

/// afterAnswer's words: what goes under the answer, or "".
pub fn after_answer(cfg: &Value, web: &WebRecord, reply: &str) -> String {
    let mut add = String::new();
    if on(cfg, "sources") {
        add.push_str(&web.sources_block());
    }
    if on(cfg, "howSure") && !jsre::test(r"how sure|not sure|unsure|uncertain|can't be sure|couldn't confirm", "i", reply) {
        add.push_str(web.thin_line());
    }
    add
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sources_and_thin_line() {
        let cfg = json!({ "jobHelps": { "sources": true, "howSure": true } });
        let mut w = WebRecord::default();
        w.after("web_search", &json!({}), "1. The [Fair] page\n   https://www.fair.example/a\n2. Other\n   https://b.example/");
        assert_eq!(after_answer(&cfg, &w, "It is in June."), "\n\n*How sure: not very. I only saw search snippets, not the pages themselves.*");
        assert_eq!(after_answer(&cfg, &w, "Not sure, but June."), "");
        w.after("fetch_page", &json!({ "url": "https://www.fair.example/a" }), "page text");
        w.after("fetch_page", &json!({ "url": "https://c.example/x" }), "page text");
        w.after("fetch_page", &json!({ "url": "https://d.example/" }), "Error: 404");
        assert_eq!(after_answer(&cfg, &w, "June."), "\n\n**Sources**\n1. [The Fair page](https://www.fair.example/a)\n2. [c.example](https://c.example/x)");
        let mut e = WebRecord::default();
        e.after("web_search", &json!({}), "No results for that.");
        assert!(e.thin_line().contains("came back empty"));
        assert_eq!(after_answer(&json!({}), &w, "June."), "");
    }

    #[test]
    fn prompt_joins_the_two_lines() {
        assert_eq!(prompt(&json!({ "jobHelps": { "howSure": true, "fileLinks": true } })), format!("{SURE_PROMPT} {FILE_LINKS_PROMPT}"));
        assert_eq!(prompt(&json!({ "jobHelps": { "howSure": "yes" } })), "");
    }
}

#[cfg(test)]
mod settings_tests {
    use serde_json::json;

    #[test]
    fn no_helper_refuses() {
        let all_off = crate::config::clean_job_helps(None);
        assert!(super::super::check_settings(&json!({ "jobHelps": all_off })).is_ok());
        assert!(super::super::check_settings(&json!({ "jobHelps": { "sources": true, "howSure": true, "fileLinks": true, "runTests": true, "askFirst": true, "rememberNo": true, "lookupCache": true } })).is_ok());
        // Every helper is ported: none refuses.
        assert!(super::super::check_settings(&json!({ "jobHelps": { "steer": true, "timeLimit": true, "receipt": true } })).is_ok());
    }
}

#[cfg(test)]
mod time_tests {
    use serde_json::json;

    #[test]
    fn minutes_come_from_the_override_then_the_setting() {
        assert_eq!(super::time_minutes(&json!({})), 10);
        assert_eq!(super::time_minutes(&json!({ "jobHelps": { "minutes": 15 } })), 15);
        assert_eq!(super::time_minutes(&json!({ "jobHelps": { "minutes": 15 }, "defaultJobTimeoutMinutes": 30 })), 30);
        assert_eq!(super::time_minutes(&json!({ "jobHelps": { "minutes": 20 }, "defaultJobTimeoutMinutes": 999 })), 20);
        assert_eq!(super::time_minutes(&json!({ "defaultJobTimeoutMinutes": 2.6 })), 3);
    }
}

/// One project's test command (testCommandFor's answer).
#[derive(Debug, Clone, PartialEq)]
pub struct TestCmd {
    pub root: String,
    pub cmd: &'static str,
    pub args: &'static [&'static str],
}

/// testCommandFor: the test command for the project a code file sits in, looking up at most 8 folders and stopping
/// at the top of a repository. "~/" is the home folder; a relative path finds nothing (Bob's would read the app's
/// own folder).
pub fn test_command_for(file: &str, home: &str) -> Option<TestCmd> {
    if file.is_empty() || !jsre::test(r"\.(?:[cm]?[jt]sx?|py|rs|go|java|kt|kts|cs|cpp|cc|c|h|hpp|rb|php|swift|dart|lua|scala|ex|exs|vue|svelte)$", "i", file) {
        return None;
    }
    let full = match file.strip_prefix("~/").or_else(|| file.strip_prefix("~\\")) {
        Some(rest) => std::path::Path::new(home).join(rest),
        None => std::path::PathBuf::from(file),
    };
    if !full.is_absolute() {
        return None;
    }
    let mut dir = full.parent()?.to_path_buf();
    let read = |p: &std::path::Path| std::fs::read_to_string(p).unwrap_or_default();
    for _ in 0..8 {
        let at = |n: &str| dir.join(n);
        let found = |cmd, args| Some(TestCmd { root: dir.to_string_lossy().into_owned(), cmd, args });
        if at("package.json").exists() {
            let pkg: Value = serde_json::from_str(read(&at("package.json")).trim_start_matches('\u{feff}')).unwrap_or(Value::Null);
            if let Some(t) = pkg.pointer("/scripts/test").and_then(Value::as_str) {
                if !t.trim().is_empty() && !t.contains("no test specified") {
                    return found("npm", &["test"]);
                }
            }
        }
        if at("Cargo.toml").exists() {
            return found("cargo", &["test"]);
        }
        if at("go.mod").exists() {
            return found("go", &["test", "./..."]);
        }
        if at("pytest.ini").exists() || at("conftest.py").exists() || (at("pyproject.toml").exists() && read(&at("pyproject.toml")).contains("[tool.pytest")) {
            return found("python", &["-m", "pytest", "-q"]);
        }
        if at(".git").exists() {
            return None;
        }
        dir = dir.parent()?.to_path_buf();
    }
    None
}

/// TESTS_NOTE: the hidden note that sends the job back to run the project's tests before saying it's done.
pub fn tests_note(who: &str, t: &TestCmd) -> String {
    format!(
        "Before you say this is done: you changed code in {}. Run its tests with run_command (cmd \"{}\", args {}, in that folder). {who} sees the exact command and says yes first. If any test fails, fix what you broke and run them again. If {who} says no, say the tests weren't run.",
        t.root,
        t.cmd,
        serde_json::to_string(t.args).unwrap_or_default()
    )
}

/// bigAsk: the ask is a job of making or changing something, of 3 words or more, and big (Medium or High effort, or
/// 6 words or more).
pub fn big_ask(text: &str, effort_set: bool) -> bool {
    let words = text.split_whitespace().count();
    if words < 3 || !jsre::test(r"\b(?:make|build|write|create|fix|set ?up|clean|tidy|organi[sz]e|sort|change|update|redo|rewrite|refactor|plan|move|rename|delete|convert|install|improve|add)\b", "i", text) {
        return false;
    }
    effort_set || words >= 6
}

/// ASK_FIRST_NOTE.
pub fn ask_first_note(who: &str) -> String {
    format!("Before a big job: if {who}'s ask could fairly mean two or more different things, and guessing wrong would waste several steps, call ask_user once now with a short question and the readings as choices, then do the one picked. If the ask is clear, don't ask: just do it. Ask at most once.")
}

/// NO_NOTE: a "no" kept for the whole chat. `what` is the tool's summary, `why` the reason typed on the card.
pub fn no_note(who: &str, what: &str, why: &str) -> String {
    let why = if why.is_empty() { String::new() } else { format!(" (their reason: \"{why}\")") };
    format!("{who} said no to: {what}{why}. Remember this for the rest of this chat: don't offer or try the same thing again, in other words or by another tool, unless {who} asks for it. Ask what they'd like instead.")
}

/// job-helps.js clip: spaces run together, cut with an ellipsis.
pub fn clip(s: &str, n: usize) -> String {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > n {
        format!("{}\u{2026}", t.chars().take(n - 1).collect::<String>())
    } else {
        t
    }
}

/// Reuse look-ups: a search or page read kept for an hour, at most 200 (LookCache).
pub const CACHE_MS: i64 = 3_600_000;
const CACHE_MAX: usize = 200;

/// cacheKey: the tool and its arguments in key order, words trimmed and lower case.
pub fn cache_key(name: &str, args: &Value) -> String {
    let mut pairs: Vec<(String, Value)> = args.as_object().map(|o| o.iter().map(|(k, v)| (k.clone(), match v.as_str() {
        Some(s) => Value::String(s.trim().to_lowercase()),
        None => v.clone(),
    })).collect()).unwrap_or_default();
    pairs.sort_by(|a, b| a.0.cmp(&b.0));
    let list: Vec<Value> = pairs.into_iter().map(|(k, v)| Value::Array(vec![Value::String(k), v])).collect();
    format!("{name} {}", serde_json::to_string(&list).unwrap_or_default())
}

#[derive(Default, Debug)]
pub struct LookCache {
    /// (key, text, at), oldest first.
    items: Vec<(String, String, i64)>,
}

impl LookCache {
    pub fn get(&self, name: &str, args: &Value, now: i64) -> Option<(String, i64)> {
        let key = cache_key(name, args);
        self.items.iter().find(|e| e.0 == key).filter(|e| now - e.2 <= CACHE_MS).map(|e| (e.1.clone(), e.2))
    }
    pub fn put(&mut self, name: &str, args: &Value, text: &str, now: i64) {
        if failed(text) {
            return;
        }
        let key = cache_key(name, args);
        // A Map's set keeps the first place of a key it already holds.
        match self.items.iter_mut().find(|e| e.0 == key) {
            Some(e) => {
                e.1 = text.to_string();
                e.2 = now;
            }
            None => self.items.push((key, text.to_string(), now)),
        }
        while self.items.len() > CACHE_MAX {
            self.items.remove(0);
        }
    }
}

/// How long ago a kept look-up was made, in words.
pub fn ago(ms: i64) -> String {
    let m = (ms as f64 / 60000.0).round() as i64;
    match m {
        m if m < 1 => "under a minute ago".into(),
        1 => "a minute ago".into(),
        m => format!("{m} minutes ago"),
    }
}

#[cfg(test)]
mod tests_and_noes {
    use super::*;
    use serde_json::json;

    #[test]
    fn test_command_walks_up_to_the_project() {
        let d = std::env::temp_dir().join(format!("ls-tests-{}", std::process::id()));
        let src = d.join("app").join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(d.join("app").join("Cargo.toml"), "[package]").unwrap();
        let f = src.join("main.rs");
        let t = test_command_for(&f.to_string_lossy(), "").unwrap();
        assert_eq!((t.root.as_str(), t.cmd, t.args), (d.join("app").to_string_lossy().as_ref(), "cargo", &["test"][..]));
        assert_eq!(test_command_for(&src.join("notes.md").to_string_lossy(), ""), None);
        assert_eq!(test_command_for("src/main.rs", ""), None);
        std::fs::write(d.join("app").join("package.json"), r#"{"scripts":{"test":"echo \"Error: no test specified\""}}"#).unwrap();
        assert_eq!(test_command_for(&f.to_string_lossy(), "").unwrap().cmd, "cargo");
        std::fs::remove_dir_all(&d).ok();
        assert!(tests_note("Sam", &TestCmd { root: "/p".into(), cmd: "go", args: &["test", "./..."] }).contains(r#"args ["test","./..."]"#));
    }

    #[test]
    fn big_asks() {
        assert!(big_ask("build me a small website for my bakery", false));
        assert!(!build_short());
        assert!(big_ask("fix the login page", true));
        assert!(!big_ask("what is the weather like today", true));
        fn build_short() -> bool {
            big_ask("fix the login page", false)
        }
    }

    #[test]
    fn look_cache_keeps_an_hour() {
        let mut c = LookCache::default();
        c.put("web_search", &json!({"query": " Rust "}), "1. A\n   https://a.example", 0);
        c.put("web_search", &json!({"query": "x"}), "Error: offline", 0);
        assert!(c.get("web_search", &json!({"query": "rust"}), CACHE_MS).is_some());
        assert!(c.get("web_search", &json!({"query": "rust"}), CACHE_MS + 1).is_none());
        assert!(c.get("web_search", &json!({"query": "x"}), 1).is_none());
        assert_eq!((ago(20_000), ago(70_000), ago(300_000)), ("under a minute ago".into(), "a minute ago".into(), "5 minutes ago".into()));
        assert!(no_note("Sam", "ran ls", "").starts_with("Sam said no to: ran ls. Remember"));
        assert!(no_note("Sam", "ran ls", "too slow").contains("(their reason: \"too slow\")"));
    }
}

/// meanwhile.js NOTE_MAX and NOTES_MAX: a note's length, and how many wait at once.
pub const NOTE_MAX: usize = 400;
pub const NOTES_MAX: usize = 3;

/// STEER_LINE: the line the chat shows at once when a message goes to the running job.
pub fn steer_line(text: &str) -> String {
    format!("Got it. I'll read this before my next step: \"{}\"", clip(text, 120))
}

/// noteForBig: the hidden note the job reads at its next step. `typed`: every note was typed in the job's chat (Steer
/// mid-job), not passed along by the app for the Quick brain (Quick brain sees the job, quick.rs).
pub fn note_for_big(notes: &[String], who: &str, typed: bool) -> String {
    let list: Vec<String> = notes.iter().map(|n| format!("- \"{n}\"")).collect();
    format!("{} from {who}, {} while you work:\n{}\nTake it into account from this step on. A note is not an order to stop: only {who} stops or pauses a job, with the Stop button.", if notes.len() == 1 { "A note" } else { "Notes" }, if typed { "typed in the chat" } else { "passed along by your Quick brain" }, list.join("\n"))
}

/// noteAfterAnswer: the answer was out before the note was read.
pub fn note_after_answer(notes: &[String], who: &str, typed: bool) -> String {
    format!("{}\nYour answer above is already shown to {who}. If the note changes it, do or say what changes now; if not, say in one line that you saw it.", note_for_big(notes, who, typed))
}

/// noteGotLine: the chat says the job read the notes.
pub fn note_got_line(notes: &[String]) -> String {
    if notes.len() == 1 { format!("Your note reached me: \"{}\"", clip(&notes[0], 120)) } else { format!("{} notes reached me.", notes.len()) }
}

/// noteMissedLine: the job ended with notes nobody read.
pub fn note_missed_line(notes: &[String]) -> String {
    let what = if notes.len() == 1 { format!("your note (\"{}\")", clip(&notes[0], 100)) } else { format!("your {} notes", notes.len()) };
    format!("The job finished before it could read {what}. Send it as a new message if you still want it.")
}

/// A job receipt's Undo keeps what a file held up to this size (MAX_UNDO_BYTES).
const MAX_UNDO_BYTES: u64 = 2 * 1024 * 1024;
/// A receipt's Undo lasts a week (pruneReceipts).
pub const RECEIPT_KEEP_MS: i64 = 7 * 86_400_000;

fn receipts_dir(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join("receipts")
}

/// receiptBefore: what a file held before write_file or edit_file, so Undo can put it back.
#[derive(Debug, Clone, Default)]
pub struct Before {
    pub file: String,
    pub existed: Option<bool>,
    pub before: Option<String>,
}

/// job-helps.js outsideWrite (Bob's Dec 6 rule, owner: "autonomy shouldn't ask for anything... if it works outside the
/// allowed folders, we note it; any change should be revertable with the receipt system"): write_file or edit_file on
/// a full path outside the ticked folders. It always gets its receipt line and Undo, whether Jobs' receipt is on or not.
pub fn outside_write(cfg: &Value, home: &str, name: &str, args: &Value) -> bool {
    if !matches!(name, "write_file" | "edit_file") {
        return false;
    }
    outside_path(cfg, &full_path(&js::string_or_empty(args.get("path")), home))
}

fn outside_path(cfg: &Value, file: &str) -> bool {
    let p = std::path::Path::new(file);
    if file.is_empty() || !p.is_absolute() {
        return false;
    }
    let roots = cfg.get("readRoots").and_then(Value::as_array).cloned().unwrap_or_default();
    !roots.iter().filter_map(Value::as_str).any(|r| super::run_tools::is_inside(std::path::Path::new(r), p))
}

/// receiptBefore. "~/" is the home folder (Bob's left such a path without Undo).
pub fn receipt_before(cfg: &Value, home: &str, name: &str, args: &Value) -> Option<Before> {
    if !(on(cfg, "receipt") || outside_write(cfg, home, name, args)) || !matches!(name, "write_file" | "edit_file") {
        return None;
    }
    let file = full_path(&js::string_or_empty(args.get("path")), home);
    let p = std::path::Path::new(&file);
    if file.is_empty() || !p.is_absolute() {
        return Some(Before { file, ..Default::default() });
    }
    let Ok(st) = std::fs::metadata(p) else { return Some(Before { file, existed: Some(false), before: None }) };
    if !st.is_file() || st.len() > MAX_UNDO_BYTES {
        return Some(Before { file, existed: Some(true), before: None });
    }
    let before = std::fs::read_to_string(p).ok();
    Some(Before { file, existed: Some(true), before })
}

fn full_path(file: &str, home: &str) -> String {
    match file.strip_prefix("~/").or_else(|| file.strip_prefix("~\\")) {
        Some(rest) if !home.is_empty() => std::path::Path::new(home).join(rest).to_string_lossy().into_owned(),
        _ => file.to_string(),
    }
}

/// receiptAfter's receipt part: one line for a file saved, a command run or a page read (at most 40). `undo_id` makes
/// the id of a file's undo record.
#[allow(clippy::too_many_arguments)]
pub fn receipt_after(cfg: &Value, data_dir: &std::path::Path, name: &str, args: &Value, summary: &str, text: &str, before: Option<&Before>, items: &mut Vec<Value>, now: i64, undo_id: &dyn Fn() -> String) {
    let outside = matches!(name, "write_file" | "edit_file") && before.is_some_and(|b| outside_path(cfg, &b.file));
    if !(on(cfg, "receipt") || outside) || failed(text) || items.len() >= 40 {
        return;
    }
    match name {
        "write_file" | "edit_file" => {
            let file = before.map(|b| b.file.clone()).unwrap_or_else(|| js::string_or_empty(args.get("path")));
            let mut undo = String::new();
            if let Some(b) = before.filter(|b| b.existed == Some(false) || b.before.is_some()) {
                if let Ok(after) = std::fs::read_to_string(&b.file) {
                    let id: String = undo_id().chars().take(12).collect();
                    let rec = json!({ "file": b.file, "existed": b.existed, "before": b.before, "afterHash": crate::hash::sha256_hex(after.as_bytes()), "at": now });
                    let dir = receipts_dir(data_dir);
                    if std::fs::create_dir_all(&dir).is_ok() && std::fs::write(dir.join(format!("{id}.json")), rec.to_string()).is_ok() {
                        undo = id;
                    }
                }
            }
            let what = if name == "write_file" { if before.and_then(|b| b.existed) == Some(false) { "Created" } else { "Wrote" } } else { "Edited" };
            let mut item = json!({ "kind": "file", "what": what, "path": file });
            if !undo.is_empty() {
                item["undo"] = json!(undo);
            }
            if outside {
                item["outside"] = json!(true);
            }
            items.push(item);
        }
        "run_command" => items.push(json!({ "kind": "command", "what": "Ran", "text": clip(summary, 200) })),
        "fetch_page" => {
            let url = js::string_or_empty(args.get("url"));
            if (url.starts_with("http://") || url.starts_with("https://")) && !items.iter().any(|i| i["kind"] == "page" && i["url"] == url.as_str()) {
                items.push(json!({ "kind": "page", "what": "Read", "url": url }));
            }
        }
        _ => {}
    }
}

/// undoReceipt: one file change undone from a receipt (the person's own click), only while the file still holds what
/// was written. A file the job created goes to the backups folder, never deleted for good.
pub fn undo_receipt(data_dir: &std::path::Path, id: &str, now: i64) -> Result<Value, String> {
    const TOO_OLD: &str = "That receipt line is too old to undo.";
    if !(6..=40).contains(&id.len()) || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return Err(TOO_OLD.into());
    }
    let f = receipts_dir(data_dir).join(format!("{id}.json"));
    let r: Value = std::fs::read_to_string(&f).ok().and_then(|t| serde_json::from_str(&t).ok()).ok_or(TOO_OLD)?;
    let file = js::string_or_empty(r.get("file"));
    let now_text = std::fs::read_to_string(&file).ok();
    if now_text.as_deref().map(|t| crate::hash::sha256_hex(t.as_bytes())) != r.get("afterHash").and_then(Value::as_str).map(String::from) {
        return Err("That file has changed since, so it was left as it is.".into());
    }
    let existed = js::truthy(r.get("existed"));
    if existed {
        std::fs::write(&file, r.get("before").and_then(Value::as_str).unwrap_or("")).map_err(|e| e.to_string())?;
    } else {
        let base = std::path::Path::new(&file).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let to = data_dir.join("backups").join("undone").join(format!("{now}-{base}"));
        std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::rename(&file, &to).map_err(|e| e.to_string())?;
    }
    let _ = std::fs::remove_file(&f);
    Ok(json!({ "file": file, "restored": existed }))
}

/// pruneReceipts: undo records older than a week go.
pub fn prune_receipts(data_dir: &std::path::Path, now: i64) {
    let Ok(list) = std::fs::read_dir(receipts_dir(data_dir)) else { return };
    for e in list.flatten() {
        let at = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64);
        let old = at.is_some_and(|t| now - t > RECEIPT_KEEP_MS);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

#[cfg(test)]
mod receipt_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_written_file_can_be_put_back_once() {
        let d = std::env::temp_dir().join(format!("ls-receipt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("notes.md");
        std::fs::write(&f, "old\n").unwrap();
        let cfg = json!({ "jobHelps": { "receipt": true }, "readRoots": [d.to_string_lossy()] });
        let args = json!({ "path": f.to_string_lossy() });
        let b = receipt_before(&cfg, "", "write_file", &args).unwrap();
        std::fs::write(&f, "new\n").unwrap();
        let mut items = Vec::new();
        receipt_after(&cfg, &d, "write_file", &args, "write notes.md", "Saved.", Some(&b), &mut items, 1, &|| "abcdef123456789".into());
        receipt_after(&cfg, &d, "fetch_page", &json!({ "url": "https://a.example" }), "", "page", None, &mut items, 1, &|| String::new());
        receipt_after(&cfg, &d, "fetch_page", &json!({ "url": "https://a.example" }), "", "page", None, &mut items, 1, &|| String::new());
        assert_eq!(items, vec![json!({ "kind": "file", "what": "Wrote", "path": f.to_string_lossy(), "undo": "abcdef123456" }), json!({ "kind": "page", "what": "Read", "url": "https://a.example" })]);
        assert_eq!(undo_receipt(&d, "abcdef123456", 5).unwrap()["restored"], json!(true));
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "old\n");
        assert_eq!(undo_receipt(&d, "abcdef123456", 5).err().unwrap(), "That receipt line is too old to undo.");
        // A created file goes to the backups, and a changed file is left.
        let g = d.join("new.txt");
        let b = receipt_before(&cfg, "", "write_file", &json!({ "path": g.to_string_lossy() })).unwrap();
        std::fs::write(&g, "x").unwrap();
        let mut items = Vec::new();
        receipt_after(&cfg, &d, "write_file", &json!({ "path": g.to_string_lossy() }), "", "Saved.", Some(&b), &mut items, 1, &|| "created0000001".into());
        assert_eq!(items[0]["what"], "Created");
        std::fs::write(&g, "changed").unwrap();
        assert!(undo_receipt(&d, "created00000", 5).is_err());
        std::fs::write(&g, "x").unwrap();
        assert_eq!(undo_receipt(&d, "created00000", 5).unwrap()["restored"], json!(false));
        assert!(!g.exists() && d.join("backups/undone/5-new.txt").exists());
        std::fs::remove_dir_all(&d).ok();
    }

    /// Bob's Dec 6 rule: a save outside the ticked folders gets its receipt line and Undo even with Jobs' receipt off.
    #[test]
    fn a_save_outside_the_ticked_folders_is_always_on_the_receipt() {
        let d = std::env::temp_dir().join(format!("ls-receipt-out-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("ticked")).unwrap();
        let f = d.join("elsewhere.txt");
        std::fs::write(&f, "old").unwrap();
        let cfg = json!({ "readRoots": [d.join("ticked").to_string_lossy()] });
        let args = json!({ "path": f.to_string_lossy() });
        assert!(outside_write(&cfg, "", "write_file", &args));
        assert!(!outside_write(&cfg, "", "write_file", &json!({ "path": d.join("ticked/a.txt").to_string_lossy() })));
        let b = receipt_before(&cfg, "", "write_file", &args).expect("kept for Undo, receipt off or not");
        std::fs::write(&f, "new").unwrap();
        let mut items = Vec::new();
        receipt_after(&cfg, &d, "write_file", &args, "", "Saved.", Some(&b), &mut items, 1, &|| "outside000001".into());
        assert_eq!(items, vec![json!({ "kind": "file", "what": "Wrote", "path": f.to_string_lossy(), "undo": "outside00000", "outside": true })]);
        assert!(receipt_before(&cfg, "", "write_file", &json!({ "path": d.join("ticked/a.txt").to_string_lossy() })).is_none(), "inside the ticked folders, the receipt switch decides");
        std::fs::remove_dir_all(&d).ok();
    }
}

#[cfg(test)]
mod steer_tests {
    use super::*;

    #[test]
    fn notes_typed_in_the_chat() {
        let one = vec!["keep it short".to_string()];
        assert_eq!(steer_line("keep it short"), "Got it. I'll read this before my next step: \"keep it short\"");
        assert_eq!(note_for_big(&one, "Sam", true), "A note from Sam, typed in the chat while you work:\n- \"keep it short\"\nTake it into account from this step on. A note is not an order to stop: only Sam stops or pauses a job, with the Stop button.");
        assert!(note_after_answer(&one, "Sam", true).ends_with("If the note changes it, do or say what changes now; if not, say in one line that you saw it."));
        assert_eq!(note_got_line(&one), "Your note reached me: \"keep it short\"");
        assert_eq!(note_got_line(&[one[0].clone(), "and in French".into()]), "2 notes reached me.");
        assert_eq!(note_missed_line(&one), "The job finished before it could read your note (\"keep it short\"). Send it as a new message if you still want it.");
    }
}
