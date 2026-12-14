//! Jobs helpers that only add words (job-helps.js #59-61): sources under a web answer, the confidence line, and
//! file:line links; the time limit (flow.rs, live.rs time_check) and Stop after this step are ported too. The others
//! (steer, receipt, run tests, ask first, remember a no, look-up cache) aren't ported yet: check_settings refuses them by name when they're on.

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

fn failed(text: &str) -> bool {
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
        assert!(super::super::check_settings(&json!({ "jobHelps": { "sources": true, "howSure": true, "fileLinks": true } })).is_ok());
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
