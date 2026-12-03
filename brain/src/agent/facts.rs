// Links in a message (web.js findLinks, normaliseUrl, refersToLink, linkTurn; brain-words.js linkKey) and Facts first
// (facts-first.js), as Bob's loop uses them around the web tools. The patterns are copied as written in his source and
// run through jsre, so each matches exactly what his does; tests/golden/facts.json (tests/prompts/gen-facts.mjs) holds
// his own answers on 57 messages, and the test below checks every one.

use super::jsre::{all, replace, test};
use super::web::Url;
use crate::js;
use serde_json::Value;

const TLDS: &str = "com|org|net|io|dev|co|ca|uk|us|de|fr|eu|me|tv|gg|be|nl|au|jp|info|xyz|wiki|edu|gov|site|blog|tech|cloud|games|news|store|online";
const FULL: &str = r#"\bhttps?:\/{1,2}[^\s<>"'`)\]]+"#;

/// web.js normaliseUrl: "https:/x" becomes "https://x", a bare domain gets https://; "" when it isn't a web address
/// with a dot in its name.
pub fn normalise_url(u: &str) -> String {
    let s = replace(r"[.,;:!?]+$", "", js::trim(u), "");
    let mut s = replace_with_scheme(&s);
    if !test(r"^https?:\/\/", "i", &s) {
        s = format!("https://{s}");
    }
    match Url::parse(&s) {
        Some(x) if matches!(x.protocol().as_str(), "http:" | "https:") && x.hostname().contains('.') => x.href(),
        _ => String::new(),
    }
}

/// `s.replace(/^(https?):\/(?!\/)/i, '$1://')`.
fn replace_with_scheme(s: &str) -> String {
    match super::jsre::first(r"^(https?):\/(?!\/)", "i", s) {
        Some(m) => {
            let (whole, scheme) = (m[0].as_ref().map(|x| x.1.clone()).unwrap_or_default(), m[1].as_ref().map(|x| x.1.clone()).unwrap_or_default());
            format!("{scheme}://{}", &s[whole.len()..])
        }
        None => s.to_string(),
    }
}

/// web.js findLinks: the message's links, full ones first, then bare addresses, at most `max`.
pub fn find_links(text: &str, max: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut add = |u: &str| {
        let n = normalise_url(u);
        if !n.is_empty() && !out.contains(&n) {
            out.push(n);
        }
    };
    for m in all(FULL, "gi", text) {
        add(&m[0].as_ref().map(|x| x.1.clone()).unwrap_or_default());
    }
    let rest = replace(FULL, "gi", text, " ");
    let bare = format!(r#"(?<![\w@./\\-])((?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+(?:{TLDS}))(?![\w-])((?:/[^\s<>"'`)\]]*)?)"#);
    for m in all(&bare, "gi", &rest) {
        let g = |i: usize| m.get(i).cloned().flatten().map(|x| x.1).unwrap_or_default();
        add(&format!("{}{}", g(1), g(2)));
    }
    out.truncate(max);
    out
}

/// web.js refersToLink: "the page", "that link", "I sent you earlier".
pub fn refers_to_link(text: &str) -> bool {
    test(r"\b(?:the|that|this|my|your|our)\s+(?:page|link|site|website|repo|repository|url|address|article|post|github(?:\s+page)?)\b|\b(?:i|we)\s+(?:told|sent|gave|showed|mentioned|linked)\s+(?:you|earlier|before)\b|\b(?:from|mentioned)\s+(?:before|earlier)\b", "i", text)
}

/// A user message's own words (`m.text ?? m.content`).
fn user_words(m: &Value) -> String {
    match m.get("text") {
        Some(t) if !t.is_null() => js::string(Some(t)),
        _ => js::string_or_empty(m.get("content")),
    }
}

/// The newest link in the last four user messages before the turn (brain-run-on.js earlierLink).
pub fn earlier_link(earlier: &[Value]) -> Option<String> {
    let users: Vec<&Value> = earlier.iter().filter(|m| m["role"] == "user").collect();
    users.iter().rev().take(4).find_map(|m| find_links(&user_words(m), 1).into_iter().next())
}

/// web.js linkTurn: a link in the message, or "that page" with a link in the last few user messages.
pub fn link_turn(text: &str, earlier: &[Value]) -> bool {
    if !find_links(text, 1).is_empty() {
        return true;
    }
    if !refers_to_link(text) {
        return false;
    }
    let users: Vec<&Value> = earlier.iter().filter(|m| m["role"] == "user").collect();
    users.iter().rev().take(4).any(|m| !find_links(&user_words(m), 1).is_empty())
}

/// brain-words.js linkKey: a link without its scheme, fragment and trailing slashes, the host in lower case.
pub fn link_key(u: &str) -> String {
    let s = replace(r"#.*$", "", js::trim(u), "");
    let s = replace(r"^https?:\/\/", "i", &s, "");
    let s = replace(r"\/+$", "", &s, "");
    match s.find('/') {
        None => s.to_lowercase(),
        Some(i) => format!("{}{}", s[..i].to_lowercase(), &s[i..]),
    }
}

// ---------- facts-first.js ----------

const PATHLIKE: &str = r#"(?:[a-z]:\\|\\\\[\w.-]+\\|~\/|(?:^|\s)\/(?:home|users|mnt|tmp|var|etc|opt)\/|(?:^|[\s"'(])[\w ()-]{1,60}\.(?:txt|md|csv|tsv|json|ya?ml|xml|html?|log|ini|cfg|conf|toml|docx?|xlsx?|pptx?|odt|ods|pdf|rtf|epub|py|js|mjs|ts|tsx|jsx|c|cpp|h|cs|java|go|rs|rb|php|sh|ps1|bat|cmd|sql|ipynb)\b)"#;
const LOCAL: &str = r"\b(?:my|this|that|the|attached|these|those|our)\s+(?:own\s+)?(?:files?|folders?|documents?|docs|notes?|spreadsheets?|sheets?|pdfs?|reports?|logs?|downloads|desktop|projects?|repo(?:sitory)?|code(?:base)?|scripts?|drafts?|letters?|cv|resume|invoices?|receipts?|config(?:uration)? files?)\b|\b(?:in|from|on)\s+(?:my\s+)?(?:documents|downloads|desktop)\b|\b(?:on|in)\s+(?:this|my)\s+(?:pc|computer|laptop|machine|drive|disk)\b";
const VAGUE_LOCAL: &str = r"\b(?:my|our)\s+(?:files?|documents?|docs|notes?|spreadsheets?|reports?|letters?|drafts?|cv|resume|invoices?|receipts?)\b|\bin\s+(?:my\s+)?(?:documents|downloads|desktop)\b";
const CHAT: &str = r"^(?:hi|hey|hello|yo|thanks?|thank you|cheers|good (?:morning|night|evening|afternoon)|ok(?:ay)?|cool|nice|great|lol|bye|sup)\b[\s!.,]*\S{0,30}$|\b(?:how are you|what do you think|your (?:opinion|favou?rite)|do you (?:like|feel|enjoy|remember me)|tell me a joke|who are you|what can you do|are you (?:ok|there|alive))\b";
const MAKE: &str = r"^\s*(?:please\s+)?(?:write|draft|compose|make|create|draw|paint|generate|code|build|fix|refactor|debug|rewrite|translate|summari[sz]e|edit|improve|sort|rename|move|copy|delete|remind|schedule|play|sing|imagine|pretend|let's|lets)\b";
const FACTY: &str = r"\b(?:who|whom|whose|when|where|which|why|what(?:'s| is| are| was| were| does| did)|how (?:many|much|long|old|big|tall|far|often|fast|does|did)|is it true|price|prices|cost|costs|limit|limits|free (?:plan|tier)|quota|release(?:d)?|version|author|wrote|founded|invented|born|died|population|capital|latest|current|news|record|rules?|law|deadline|statistics?|according to|look (?:it )?up|find out|fact[- ]check|check (?:if|whether|that))\b";
const ABOUT_BOB: &str = r"\b(?:did|have|are|were|do|can|could|will|would|why did|why do|why are|why were) you\b(?!\s+(?:tell|find|look|check|search|know|recall))";
const SUM: &str = r"^[\d\s+\-*\/^().,=x×÷%]+\??$";
const QUESTION: &str = r"\?\s*$|^\s*(?:who|whom|whose|what|when|where|which|why|how|is|are|was|were|do|does|did|can|could|has|have|will|would|should)\b|\b(?:tell me (?:about|what|who|when|where|how)|look (?:it )?up|find out|fact[- ]check|i (?:want|need) to know|explain (?:who|when|why|what))\b";

/// facts-first.js localAsk: Some((named, vague)) when the ask points at this computer.
pub fn local_ask(text: &str, files: usize) -> Option<(bool, bool)> {
    if files > 0 || test(PATHLIKE, "i", text) {
        return Some((true, false));
    }
    if test(VAGUE_LOCAL, "i", text) || test(LOCAL, "i", text) {
        return Some((false, true));
    }
    None
}

/// facts-first.js askKind: "fact" for a question of fact Bob should check, "" otherwise.
pub fn ask_kind(text: &str, files: usize) -> &'static str {
    let t = js::trim(text);
    let n = js::len16(t);
    if !(8..=4000).contains(&n) {
        return "";
    }
    if test(CHAT, "i", t) || test(ABOUT_BOB, "i", t) || test(SUM, "", t) {
        return "";
    }
    if local_ask(t, files).is_some() {
        return "";
    }
    if test(MAKE, "i", t) && !test(r"\?\s*$", "", t) {
        return "";
    }
    if test(QUESTION, "i", t) && test(FACTY, "i", t) {
        return "fact";
    }
    ""
}

/// facts-first.js factsFirstFor: the level, the setting ('off' by default), the ask, and a web search that can run.
pub fn facts_first_for(cfg: &Value, effort: super::Effort, text: &str, search_ready: bool) -> bool {
    if !search_ready {
        return false;
    }
    let mode = cfg.get("factsFirst").and_then(Value::as_str).filter(|m| matches!(*m, "high" | "all")).unwrap_or("off");
    if mode == "off" || (mode == "high" && !effort.careful()) {
        return false;
    }
    ask_kind(text, 0) == "fact"
}

/// facts-first.js readFirstOn: Read what you were given, off unless switched on.
pub fn read_first_on(cfg: &Value) -> bool {
    cfg.get("readFirst") == Some(&Value::Bool(true))
}

/// facts-first.js readFirstAsk: Some(named) when the ask hands him something to read on this computer (a path or file
/// name: named; "my documents" without one: not named); None for an ask to make a new file.
pub fn read_first_ask(text: &str) -> Option<bool> {
    const CREATE: &str = r"^\s*(?:please\s+)?(?:(?:can|could|would) you\s+)?(?:write|save|create|make|draft|start|new|put|add|jot|note down|record|log)\b";
    const READS: &str = r"\b(?:read|open|look at|check|from|based on|using|summary|summari[sz]e|review|translate|according to)\b";
    if test(CREATE, "i", text) && !test(READS, "i", text) {
        return None;
    }
    local_ask(text, 0).map(|(named, _)| named)
}

/// facts-first.js FILE_LOOKS and FILE_WORK: tools that touched the files.
const FILE_LOOKS: &[&str] = &["read_file", "list_folder", "search_files", "inspect_file", "office_read", "find_in_documents", "code_map", "compare_files", "query_data", "git_look"];
const FILE_WORK: &[&str] = &["write_file", "edit_file", "office_edit", "office_make", "convert_file", "sort_files", "save_as", "save_spreadsheet", "strip_metadata", "undo_files", "run_command", "work_on_repo", "file_hands"];

/// facts-first.js lookedLocal: a tool this turn looked at the files or did a job on them.
pub fn looked_local(turn: &[Value]) -> bool {
    turn.iter().filter(|m| m["role"] == "tool").map(tool_name).any(|n| FILE_LOOKS.contains(&n.as_str()) || FILE_WORK.contains(&n.as_str()))
}

/// facts-first.js READ_FIRST_NUDGE, LOOK_FIRST_NUDGE, READ_FIRST_BOUNCE and LOOK_FIRST_BOUNCE.
pub fn read_first_nudge(named: bool, who: &str) -> String {
    if named {
        let at = "a file or folder in the ask";
        format!("{who} gave you {at}. Read it with your tools first (read_file, office_read, list_folder or search_files), then answer from what it says. Don't ask {who} about it before you've looked.")
    } else {
        format!("{who} means files on this computer. Look first: search_files or list_folder in the folders you can read (Documents, Desktop, Downloads, notes). Ask {who} only if you still can't tell which one after looking.")
    }
}
pub fn read_first_bounce(named: bool) -> String {
    if named {
        "Not run: read the file or folder in the ask first. The file or folder in the ask was given with the ask, so look at it with read_file, office_read or list_folder before asking a question about it.".to_string()
    } else {
        "Not run: look first. Search the folders you can read (search_files or list_folder) before asking which file is meant.".to_string()
    }
}

/// facts-first.js WEB_LOOKS.
const WEB_LOOKS: &[&str] = &["web_search", "fetch_page", "browser_read", "watch_page", "osint_lookup"];

fn tool_name(m: &Value) -> String {
    for k in ["tool_name", "name"] {
        if let Some(s) = m.get(k).filter(|v| js::truthy(Some(v))) {
            return js::string(Some(s));
        }
    }
    String::new()
}

/// facts-first.js lookedUpWeb.
pub fn looked_up_web(turn: &[Value]) -> bool {
    turn.iter().any(|m| m["role"] == "tool" && WEB_LOOKS.contains(&tool_name(m).as_str()))
}

/// facts-first.js webSourceRead: a look-up that gave something to read.
pub fn web_source_read(turn: &[Value]) -> bool {
    turn.iter().any(|m| m["role"] == "tool" && WEB_LOOKS.contains(&tool_name(m).as_str()) && !test(r"^\s*(?:Error:|Not run:|\(Not run|The search pages are blocking|No results|Give me some words)", "i", &js::string_or_empty(m.get("content"))))
}

/// facts-first.js saysUnchecked.
pub fn says_unchecked(text: &str) -> bool {
    test(r"\b(?:not checked|unchecked|couldn'?t (?:check|verify|confirm|find a source|reach)|could not (?:check|verify|confirm)|unable to (?:check|verify|confirm)|from memory|unverified|no source)\b", "i", text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn links_and_facts_match_node() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("golden").join("facts.json");
        let g: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap().replace("\r\n", "\n")).unwrap();
        let earlier: Vec<Vec<Value>> = vec![
            vec![],
            vec![json!({ "role": "user", "content": "Look at https://docs.example.org/guide" }), json!({ "role": "assistant", "content": "ok" })],
            vec![json!({ "role": "user", "content": "see example.com/a", "text": "see example.com/a" }), json!({ "role": "user", "content": "thanks" })],
            vec![json!({ "role": "user", "content": "x", "text": "see b.example.net/q" })],
            (1..=5).map(|n| json!({ "role": "user", "content": if n == 1 { "https://old.example.com/".to_string() } else { format!("message {n}") } })).collect(),
        ];
        let mut n = 0;
        for c in g["texts"].as_array().unwrap() {
            let t = c["text"].as_str().unwrap();
            assert_eq!(json!(find_links(t, 2)), c["links"], "findLinks {t:?}");
            assert_eq!(json!(find_links(t, 1)), c["first"], "findLinks 1 {t:?}");
            assert_eq!(json!(refers_to_link(t)), c["refers"], "refersToLink {t:?}");
            assert_eq!(ask_kind(t, 0), c["askKind"].as_str().unwrap(), "askKind {t:?}");
            let local = local_ask(t, 0).map(|(named, vague)| json!({ "named": named, "vague": vague })).unwrap_or(Value::Null);
            assert_eq!(local, c["local"], "localAsk {t:?}");
            assert_eq!(json!(says_unchecked(t)), c["unchecked"], "saysUnchecked {t:?}");
            assert_eq!(link_key(t), c["linkKey"].as_str().unwrap(), "linkKey {t:?}");
            let turns: Vec<bool> = earlier.iter().map(|e| link_turn(t, e)).collect();
            assert_eq!(json!(turns), c["turns"], "linkTurn {t:?}");
            n += 1;
        }
        for c in g["answers"].as_array().unwrap() {
            assert_eq!(json!(says_unchecked(c["text"].as_str().unwrap())), c["unchecked"]);
        }
        for c in g["turns"].as_array().unwrap() {
            let msgs = c["msgs"].as_array().unwrap();
            assert_eq!(json!(looked_up_web(msgs)), c["looked"], "{msgs:?}");
            assert_eq!(json!(web_source_read(msgs)), c["sourced"], "{msgs:?}");
        }
        for c in g["factsFor"].as_array().unwrap() {
            let cfg = json!({ "factsFirst": c["mode"] });
            let e = super::super::Effort::parse(c["effort"].as_str().unwrap());
            assert_eq!(json!(facts_first_for(&cfg, e, "Who invented the telephone?", c["searchReady"] == true)), c["on"], "{c}");
        }
        assert!(n >= 50, "{n} messages");
    }
}
