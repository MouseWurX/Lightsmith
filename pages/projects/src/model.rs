//! The Projects page's data, read from the brain's answers, with no drawing: topics grouped by project, the saved
//! chats, chats tidied away, search results, a topic's messages and the forget preview. Tested on plain JSON.
use serde_json::{json, Value};

fn s(v: &Value, k: &str) -> String { v.get(k).and_then(Value::as_str).unwrap_or("").to_string() }
fn n(v: &Value, k: &str) -> u64 { v.get(k).and_then(Value::as_f64).filter(|x| x.is_finite() && *x > 0.0).map(|x| x as u64).unwrap_or(0) }
fn b(v: &Value, k: &str) -> bool { v.get(k).and_then(Value::as_bool).unwrap_or(false) }
fn strings(v: &Value, k: &str) -> Vec<String> {
    v.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default()
}

/// The brain answers some failed reads with `{ "error": "..." }` and a 4xx/5xx code; the client hands that back as
/// a value. This turns it into the error it is.
pub fn checked(v: Value) -> Result<Value, String> {
    match v.get("error").and_then(Value::as_str) {
        Some(e) if !v.is_array() => Err(e.to_string()),
        _ => Ok(v),
    }
}

// ---------- Topics (/api/topics) ----------

/// How long a topic may go unused before housekeeping asks to forget it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fade { pub n: u64, pub unit: String }

impl Fade {
    pub fn label(&self) -> String {
        let unit = if self.n == 1 { self.unit.trim_end_matches('s') } else { self.unit.as_str() };
        format!("{} {}", self.n, unit)
    }
}

/// The choices for "Forget after": 1, 2, 3 and 6 days, weeks and months.
pub fn fade_choices() -> Vec<Fade> {
    let mut out = vec![];
    for unit in ["days", "weeks", "months"] { for n in [1, 2, 3, 6] { out.push(Fade { n, unit: unit.into() }); } }
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Topic {
    pub id: String,
    pub name: String,
    /// The project it belongs to; empty for none.
    pub project: String,
    pub summary: String,
    /// "Where it landed": the user's own words once edited.
    pub note: String,
    /// Questions still open.
    pub open: Vec<String>,
    pub pinned: bool,
    pub last_seen: u64,
    pub messages: u64,
    pub fade: Option<Fade>,
    /// An update the assistant made after you edited the note, waiting for you to take it or leave it.
    pub suggested: Option<String>,
}

impl Topic {
    /// One line for the list: the summary, else the start of the note.
    pub fn line(&self) -> String {
        if !self.summary.trim().is_empty() { return self.summary.trim().to_string(); }
        let note: String = self.note.trim().chars().take(140).collect();
        if note.is_empty() { "No note yet.".into() } else { note }
    }
    /// "Project > Name", or the name alone.
    pub fn full_name(&self) -> String {
        if self.project.is_empty() { self.name.clone() } else { format!("{} > {}", self.project, self.name) }
    }
}

pub fn topics(v: &Value) -> Vec<Topic> {
    let Some(a) = v.as_array() else { return vec![] };
    a.iter().filter(|t| !s(t, "id").is_empty()).map(|t| Topic {
        id: s(t, "id"),
        name: { let x = s(t, "name"); if x.trim().is_empty() { "Untitled topic".into() } else { x } },
        project: s(t, "project").trim().to_string(),
        summary: s(t, "summary"),
        note: s(t, "note"),
        open: strings(t, "open"),
        pinned: b(t, "pinned"),
        last_seen: n(t, "lastSeen"),
        messages: n(t, "messages"),
        fade: t.get("fade").filter(|f| f.is_object()).and_then(|f| {
            let (k, u) = (n(f, "n"), s(f, "unit"));
            (k > 0 && !u.is_empty()).then_some(Fade { n: k, unit: u })
        }),
        suggested: t.get("suggested").filter(|x| x.is_object()).map(|x| { let a = s(x, "note"); if a.is_empty() { s(x, "summary") } else { a } }).filter(|x| !x.is_empty()),
    }).collect()
}

/// Topics grouped by project, in the order the brain sent them (pinned first, then most recently discussed). Topics
/// with no project come last, under "No project".
pub fn groups(list: &[Topic]) -> Vec<(String, Vec<&Topic>)> {
    let mut out: Vec<(String, Vec<&Topic>)> = vec![];
    for t in list.iter().filter(|t| !t.project.is_empty()) {
        match out.iter_mut().find(|(g, _)| g.eq_ignore_ascii_case(&t.project)) {
            Some((_, v)) => v.push(t),
            None => out.push((t.project.clone(), vec![t])),
        }
    }
    let none: Vec<&Topic> = list.iter().filter(|t| t.project.is_empty()).collect();
    if !none.is_empty() { out.push(("No project".into(), none)); }
    out
}

/// "Discussed 3 days ago · 12 messages · Forgotten after 3 months unused"
pub fn topic_meta(t: &Topic, now: u64) -> String {
    let mut parts = vec![];
    if t.last_seen > 0 { parts.push(format!("Discussed {}", ago(now, t.last_seen).to_lowercase())); }
    if t.messages > 0 { parts.push(plural(t.messages, "message")); }
    if let Some(f) = &t.fade { parts.push(format!("Forgotten after {} unused", f.label())); }
    parts.join(" · ")
}

// ---------- A topic's messages (/api/topics/messages) ----------

#[derive(Clone, Debug, PartialEq)]
pub struct TopicMsg { pub session: String, pub msg_id: String, pub chat: String, pub yours: bool, pub at: u64, pub text: String }

pub fn topic_msgs(v: &Value) -> Vec<TopicMsg> {
    let Some(a) = v.as_array() else { return vec![] };
    a.iter().map(|m| TopicMsg {
        session: s(m, "session"), msg_id: s(m, "msgId"), chat: s(m, "chat"), yours: s(m, "role") == "user", at: n(m, "at"), text: s(m, "text"),
    }).collect()
}

// ---------- Chats (/api/chats) ----------

#[derive(Clone, Debug, PartialEq)]
pub struct ChatRow { pub id: String, pub title: String, pub messages: u64, pub touched: u64, pub summary: String, pub pinned: bool, pub from: String }

#[derive(Clone, Debug, PartialEq)]
pub struct Tidied { pub title: String, pub summary: String, pub from: u64, pub to: u64 }

/// `{ chats: [...], tidied: [...] }`: every saved chat, pinned first, then the most recently used.
pub fn chats(v: &Value) -> (Vec<ChatRow>, Vec<Tidied>) {
    let list = v.get("chats").and_then(Value::as_array).map(|a| a.iter().filter(|c| !s(c, "id").is_empty()).map(|c| ChatRow {
        id: s(c, "id"), title: s(c, "title"), messages: n(c, "messages"), touched: n(c, "lastTouched"), summary: s(c, "summary"),
        pinned: b(c, "pinned"), from: s(c, "from"),
    }).collect()).unwrap_or_default();
    let tidied = v.get("tidied").and_then(Value::as_array).map(|a| a.iter().map(|t| Tidied {
        title: s(t, "title"), summary: s(t, "summary"), from: n(t, "from"), to: n(t, "to"),
    }).collect()).unwrap_or_default();
    (list, tidied)
}

/// Where an imported chat came from, in words.
pub fn source(from: &str) -> &str {
    match from {
        "" => "",
        "chatgpt" => "Imported from ChatGPT",
        "claude" => "Imported from Claude",
        "openwebui" => "Imported from Open WebUI",
        "transcript" => "Imported from a transcript",
        "bob-net" => "From another device",
        _ => "Imported",
    }
}

/// "14 messages · Used 3 days ago"
pub fn chat_meta(c: &ChatRow, now: u64) -> String {
    let mut parts = vec![plural(c.messages, "message")];
    if c.touched > 0 { parts.push(format!("Used {}", ago(now, c.touched).to_lowercase())); }
    let src = source(&c.from);
    if !src.is_empty() { parts.push(src.to_string()); }
    parts.join(" · ")
}

// ---------- Search (/api/search) ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitKind { Topic, Summary, Note, Message, Tidied, File }

impl HitKind {
    pub fn label(self) -> &'static str {
        match self { HitKind::Topic => "Topic", HitKind::Summary => "Chat summary", HitKind::Note => "Note", HitKind::Message => "Message", HitKind::Tidied => "Tidied chat", HitKind::File => "File" }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub kind: HitKind,
    pub title: String,
    pub snippet: String,
    /// The chat a message or summary is in.
    pub session: String,
    /// The topic a topic result is.
    pub topic: String,
    /// "You" or "Assistant", for messages.
    pub who: String,
    pub at: u64,
}

impl Hit {
    /// What pressing the result does.
    pub fn opens(&self) -> Option<Open> {
        match self.kind {
            HitKind::Message | HitKind::Summary if !self.session.is_empty() => Some(Open::Chat(self.session.clone())),
            HitKind::Topic if !self.topic.is_empty() => Some(Open::Topic(self.topic.clone())),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Open { Chat(String), Topic(String) }

pub fn hits(v: &Value) -> Vec<Hit> {
    let Some(a) = v.as_array() else { return vec![] };
    a.iter().filter_map(|h| {
        let kind = match s(h, "type").as_str() {
            "topic" => HitKind::Topic, "summary" => HitKind::Summary, "note" => HitKind::Note, "chat" => HitKind::Message,
            "removed" => HitKind::Tidied, "file" => HitKind::File, _ => return None,
        };
        let raw = s(h, "title");
        // The kind is shown as a tag, so the brain's own prefixes go.
        let title = match kind {
            HitKind::Summary => raw.strip_prefix("Summary: ").unwrap_or(&raw).to_string(),
            HitKind::Tidied => raw.strip_prefix("Tidied chat: ").unwrap_or(&raw).to_string(),
            HitKind::Note => match s(h, "kind").as_str() { "memory" => "Memory".into(), "about" => "About you".into(), "board" => "Notice board".into(), "quick" => "Quick notes".into(), _ => raw },
            _ => raw,
        };
        let who = match (kind, s(h, "who").as_str()) { (HitKind::Message, "you") => "You", (HitKind::Message, _) => "Assistant", _ => "" };
        Some(Hit { kind, title, snippet: s(h, "snippet"), session: s(h, "session"), topic: s(h, "id"), who: who.into(), at: n(h, "at") })
    }).collect()
}

/// The search runs once the words have at least two letters, as the brain ignores shorter words.
pub fn searchable(q: &str) -> bool { q.split_whitespace().any(|w| w.chars().count() > 1) }

pub fn search_path(q: &str) -> String { format!("/api/search?q={}", enc(q.trim())) }

// ---------- Forget (/api/topics/forget-preview) ----------

#[derive(Clone, Debug, PartialEq)]
pub struct Preview { pub messages: u64, pub chats: usize, pub samples: Vec<String>, pub memory: Vec<String>, pub pictures: usize }

pub fn preview(v: &Value) -> Preview {
    let chats = v.get("chats").and_then(Value::as_array).cloned().unwrap_or_default();
    Preview {
        messages: n(v, "messages"),
        chats: chats.len(),
        samples: chats.iter().flat_map(|c| strings(c, "sample")).take(4).collect(),
        memory: strings(v, "memory"),
        pictures: v.get("pictures").and_then(Value::as_array).map(Vec::len).unwrap_or(0),
    }
}

/// The sentence above the Forget button.
pub fn preview_line(name: &str, p: &Preview, all: bool) -> String {
    let mut out = format!("Forget \"{}\"? {} in {} will be replaced with \"[forgotten]\".", name, plural(p.messages, "message"), plural(p.chats as u64, "chat"));
    if all {
        out.push_str(" The note goes too");
        if !p.memory.is_empty() { out.push_str(&format!(", with {} from memory", plural(p.memory.len() as u64, "line"))); }
        out.push('.');
    } else {
        out.push_str(" The note stays.");
    }
    out.push_str(" The chats as they are now go to the Recycle Bin first, so you can restore them.");
    out
}

/// "Forgot 12 messages; the note stays."
pub fn forgot_line(v: &Value) -> String {
    let mut out = format!("Forgot {}", plural(n(v, "messages"), "message"));
    let pics = n(v, "pictures");
    if pics > 0 { out.push_str(&format!(" and {}", plural(pics, "picture"))); }
    out.push_str(if b(v, "keptNote") { "; the note stays." } else { "." });
    out
}

// ---------- Requests ----------

pub fn pin_chat_body(id: &str, pinned: bool) -> Value { json!({ "kind": "chats", "id": id, "pinned": pinned }) }
pub fn pin_topic_body(id: &str, pinned: bool) -> Value { json!({ "id": id, "pinned": pinned }) }
pub fn note_body(id: &str, note: &str) -> Value { json!({ "id": id, "note": note }) }
pub fn rename_body(id: &str, name: &str, project: &str) -> Value { json!({ "id": id, "name": name.trim(), "project": project.trim() }) }
pub fn merge_body(id: &str, into: &str) -> Value { json!({ "id": id, "into": into }) }
pub fn move_body(m: &TopicMsg, to: &str) -> Value { json!({ "session": m.session, "msgId": m.msg_id, "to": to }) }
pub fn fade_body(id: &str, f: Option<&Fade>) -> Value {
    match f { Some(f) => json!({ "id": id, "after": { "n": f.n, "unit": f.unit } }), None => json!({ "id": id, "after": null }) }
}
pub fn forget_body(id: &str, all: bool, pictures: bool) -> Value { json!({ "id": id, "mode": if all { "all" } else { "note" }, "pictures": pictures }) }
pub fn forget_preview_path(id: &str, all: bool) -> String { format!("/api/topics/forget-preview?id={}&mode={}", enc(id), if all { "all" } else { "note" }) }
pub fn topic_msgs_path(id: &str) -> String { format!("/api/topics/messages?id={}", enc(id)) }

// ---------- Words ----------

pub fn plural(k: u64, word: &str) -> String { format!("{} {}{}", k, word, if k == 1 { "" } else { "s" }) }

/// "Just now", "5 min ago", "3 h ago", "Yesterday", "4 days ago", "12 weeks ago". Relative, so no time zone is needed.
pub fn ago(now_ms: u64, then_ms: u64) -> String {
    if then_ms == 0 { return String::new(); }
    let m = now_ms.saturating_sub(then_ms) / 60_000;
    match m {
        0 => "Just now".into(),
        1..=59 => format!("{} min ago", m),
        60..=1439 => format!("{} h ago", m / 60),
        1440..=2879 => "Yesterday".into(),
        2880..=20159 => format!("{} days ago", m / 1440),
        20160..=524159 => format!("{} weeks ago", m / 10080),
        _ => { let y = m / 525600; if y <= 1 { "A year ago".into() } else { format!("{} years ago", y) } }
    }
}

/// Percent-encodes a query value.
pub fn enc(s: &str) -> String {
    s.bytes().map(|c| if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) { (c as char).to_string() } else { format!("%{:02X}", c) }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_topics() -> Value {
        json!([
            { "id": "t1", "name": "Release notes", "project": "Lightsmith", "summary": "How release notes are written", "pinned": true, "lastSeen": 1000, "messages": 4,
              "fade": { "n": 3, "unit": "months" }, "open": ["Who signs the build?"] },
            { "id": "t2", "name": "Garden", "project": "", "note": "Tomatoes go in after the last frost.", "lastSeen": 900, "messages": 1 },
            { "id": "t3", "name": "Engine flags", "project": "lightsmith", "summary": "", "note": "", "suggested": { "summary": "Flags for the engine" } },
            { "name": "No id, dropped" },
        ])
    }

    #[test]
    fn topics_are_read_and_grouped_by_project_with_none_last() {
        let ts = topics(&sample_topics());
        assert_eq!(ts.len(), 3);
        assert_eq!(ts[0].fade, Some(Fade { n: 3, unit: "months".into() }));
        assert_eq!(ts[2].suggested.as_deref(), Some("Flags for the engine"));
        let g = groups(&ts);
        assert_eq!(g.iter().map(|(n, v)| (n.as_str(), v.len())).collect::<Vec<_>>(), vec![("Lightsmith", 2), ("No project", 1)]);
        assert_eq!(ts[1].line(), "Tomatoes go in after the last frost.");
        assert_eq!(ts[2].line(), "No note yet.");
        assert_eq!(ts[0].full_name(), "Lightsmith > Release notes");
    }

    #[test]
    fn meta_lines_read_as_sentences() {
        let ts = topics(&sample_topics());
        let now = 1000 + 3 * 86_400_000;
        assert_eq!(topic_meta(&ts[0], now), "Discussed 3 days ago · 4 messages · Forgotten after 3 months unused");
        assert_eq!(topic_meta(&ts[1], 900), "Discussed just now · 1 message");
        assert_eq!(Fade { n: 1, unit: "weeks".into() }.label(), "1 week");
        assert_eq!(fade_choices().len(), 12);
    }

    #[test]
    fn chats_and_tidied_chats_are_read() {
        let (c, t) = chats(&json!({ "chats": [{ "id": "a", "title": "Build log", "messages": 3, "lastTouched": 0, "pinned": true, "from": "chatgpt" }, { "title": "no id" }],
            "tidied": [{ "title": "Old", "summary": "It was about X", "from": 1, "to": 2 }] }));
        assert_eq!(c.len(), 1);
        assert!(c[0].pinned);
        assert_eq!(chat_meta(&c[0], 10), "3 messages · Imported from ChatGPT");
        assert_eq!(t[0].summary, "It was about X");
    }

    #[test]
    fn search_results_lose_the_brain_prefixes_and_say_who_wrote_them() {
        let h = hits(&json!([
            { "type": "topic", "id": "t1", "title": "Lightsmith > Release notes", "snippet": "…notes", "at": 5 },
            { "type": "summary", "session": "s1", "title": "Summary: Build log", "snippet": "x", "at": 0 },
            { "type": "chat", "session": "s1", "msgId": "m1", "who": "Bob", "title": "Build log", "snippet": "y", "at": 3 },
            { "type": "chat", "session": "s1", "who": "you", "title": "Build log", "snippet": "z", "at": 2 },
            { "type": "removed", "title": "Tidied chat: Old", "snippet": "w", "at": 1 },
            { "type": "note", "kind": "memory", "title": "Bob's memory", "snippet": "v" },
            { "type": "file", "title": "cat.png", "url": "/images/cat.png" },
            { "type": "something new" },
        ]));
        assert_eq!(h.len(), 7);
        assert_eq!(h[1].title, "Build log");
        assert_eq!(h[2].who, "Assistant");
        assert_eq!(h[3].who, "You");
        assert_eq!(h[4].title, "Old");
        assert_eq!(h[5].title, "Memory");
        assert_eq!(h[0].opens(), Some(Open::Topic("t1".into())));
        assert_eq!(h[2].opens(), Some(Open::Chat("s1".into())));
        assert_eq!(h[4].opens(), None);
        assert!(h.iter().all(|x| !x.title.contains("Bob")));
    }

    #[test]
    fn search_waits_for_a_real_word_and_encodes_it() {
        assert!(!searchable(" a "));
        assert!(searchable("a log"));
        assert_eq!(search_path(" build log & more "), "/api/search?q=build%20log%20%26%20more");
    }

    #[test]
    fn forget_says_what_goes_and_what_stays() {
        let p = preview(&json!({ "messages": 3, "chats": [{ "session": "a", "count": 2, "sample": ["one", "two"] }, { "session": "b", "count": 1, "sample": ["three"] }],
            "memory": ["a line"], "pictures": [] }));
        assert_eq!(p.samples, vec!["one", "two", "three"]);
        assert!(preview_line("Garden", &p, false).starts_with("Forget \"Garden\"? 3 messages in 2 chats"));
        assert!(preview_line("Garden", &p, false).contains("The note stays."));
        assert!(preview_line("Garden", &p, true).contains("with 1 line from memory"));
        assert_eq!(forgot_line(&json!({ "messages": 1, "pictures": 0, "keptNote": true })), "Forgot 1 message; the note stays.");
        assert_eq!(forgot_line(&json!({ "messages": 2, "pictures": 1, "keptNote": false })), "Forgot 2 messages and 1 picture.");
    }

    #[test]
    fn request_bodies_match_the_brain_routes() {
        assert_eq!(pin_chat_body("c", true), json!({ "kind": "chats", "id": "c", "pinned": true }));
        assert_eq!(fade_body("t", None), json!({ "id": "t", "after": null }));
        assert_eq!(fade_body("t", Some(&Fade { n: 2, unit: "weeks".into() })), json!({ "id": "t", "after": { "n": 2, "unit": "weeks" } }));
        assert_eq!(rename_body("t", " New ", " P "), json!({ "id": "t", "name": "New", "project": "P" }));
        assert_eq!(forget_body("t", true, false), json!({ "id": "t", "mode": "all", "pictures": false }));
        let m = TopicMsg { session: "s".into(), msg_id: "m".into(), chat: String::new(), yours: true, at: 0, text: String::new() };
        assert_eq!(move_body(&m, "t2"), json!({ "session": "s", "msgId": "m", "to": "t2" }));
        assert_eq!(forget_preview_path("a b", true), "/api/topics/forget-preview?id=a%20b&mode=all");
    }

    #[test]
    fn errors_in_a_body_are_errors() {
        assert_eq!(checked(json!({ "error": "No such topic." })), Err("No such topic.".into()));
        assert!(checked(json!([])).is_ok());
    }
}
