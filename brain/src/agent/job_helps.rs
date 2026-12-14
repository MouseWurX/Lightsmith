//! Jobs helpers that only add words (job-helps.js #59-61): sources under a web answer, the confidence line, and
//! file:line links; the time limit (flow.rs, live.rs time_check) and Stop after this step are ported too, and so are
//! Run tests after code edits, One question before a vague big job, Remember a "no" and Reuse look-ups. Steer and the
//! job receipt aren't ported yet: check_settings refuses them by name when they're on.

use serde_json::Value;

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
    fn only_unported_helpers_refuse() {
        let all_off = crate::config::clean_job_helps(None);
        assert!(super::super::check_settings(&json!({ "jobHelps": all_off })).is_ok());
        assert!(super::super::check_settings(&json!({ "jobHelps": { "sources": true, "howSure": true, "fileLinks": true, "runTests": true, "askFirst": true, "rememberNo": true, "lookupCache": true } })).is_ok());
        let e = super::super::check_settings(&json!({ "jobHelps": { "steer": true, "timeLimit": true, "receipt": true } })).err().map(|e| e.0).unwrap_or_default();
        assert_eq!(e, "Jobs helpers: Steer mid-job, Job receipt");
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
