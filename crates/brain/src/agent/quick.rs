//! The Quick brain's parts of a turn (Bob's edit-own.js, meanwhile.js and the Quick follow-ups lines of
//! brain-words.js and toolbox.js):
//!
//! - Edit his own messages (`editOwn`): the edit_my_message tool changes the words of one of the assistant's own
//!   recent messages in the chat it is in. The first wording is kept with the message (`was`), and the chat shows it
//!   as edited.
//! - Quick follow-ups in long chats (`quickFollowUps`): the turn's note goes just after the latest message, every tool
//!   group the chat was offered stays for the rest of it, in one fixed order, so a short follow-up re-reads little.
//! - Quick brain sees the job (`quickSeesJob`): the app keeps a short record of the job running now (the job's
//!   watch), and answers "how's it going?" or "tell the job to ..." itself from that record while the job runs.
//!   Bob's Quick brain could also take those messages beside the job; Lightsmith runs one job at a time, so the app
//!   always answers them (Bob's own answer when no Quick brain is free).

use serde_json::{json, Value};

use super::job_helps::clip;

/// edit-own.js editOwnOn. On by default in Lightsmith (Bob shipped it off): it costs nothing and sends nothing, and
/// docs/default-on.md lists it to turn on. `editOwn: false` turns it off. The parity tests' base settings
/// (tests/homes/fresh/config.json) set it off, as Bob's recordings were made.
pub fn edit_own_on(cfg: &Value) -> bool {
    cfg.get("editOwn") != Some(&Value::Bool(false))
}

/// toolbox.js quickFollowUpsOn. Off by default: it waits on a measured speed result (docs/default-on.md, "waiting on a
/// real speed or quality result").
pub fn follow_ups_on(cfg: &Value) -> bool {
    super::is_true(cfg, "/quickFollowUps")
}

/// meanwhile.js meanwhileOn: Quick brain sees the job, with Chat while busy not switched off. On by default in
/// Lightsmith (Bob shipped it off), like Edit his own messages; `quickSeesJob: false` turns it off.
pub fn sees_job_on(cfg: &Value) -> bool {
    cfg.get("quickSeesJob") != Some(&Value::Bool(false)) && cfg.get("chatWhileBusy") != Some(&Value::Bool(false))
}

// ---- Edit his own messages (edit-own.js) ----

/// How many of the assistant's own recent messages the tool can reach (LOOK_BACK).
pub const LOOK_BACK: usize = 20;
/// The longest a changed message can be (MAX_TEXT), in characters.
pub const MAX_TEXT: usize = 6000;

/// The tool's answer when it changed a message.
pub const CHANGED: &str = "Changed. The chat shows it as edited, with what it said first. Don't repeat the fix in your reply; if there's nothing else to say, answer in a few words, like \"Fixed that above.\"";

/// edit-own.js ownMessages: the indexes of the assistant's own words in the chat, newest first, at most LOOK_BACK. The
/// step calling the tool right now (the last message, when it carries tool calls) is left out, so 1 is the message
/// before it.
pub fn own_messages(msgs: &[Value]) -> Vec<usize> {
    let skip = msgs.len().checked_sub(1).filter(|&i| msgs[i]["role"] == "assistant" && msgs[i]["tool_calls"].as_array().is_some_and(|c| !c.is_empty()));
    (0..msgs.len())
        .rev()
        .filter(|&i| Some(i) != skip)
        .filter(|&i| {
            let m = &msgs[i];
            m["role"] == "assistant" && !super::truthy(m.get("hidden")) && !super::truthy(m.get("failed")) && m["content"].as_str().is_some_and(|c| !crate::js::trim(c).is_empty())
        })
        .take(LOOK_BACK)
        .collect()
}

fn squash(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(v) => crate::js::string(Some(v)).replace("\r\n", "\n"),
    }
}

/// What a change did: the message changed (its index), its words before and after.
#[derive(Debug, PartialEq)]
pub struct Edit {
    pub at: usize,
    pub before: String,
    pub after: String,
}

/// edit-own.js applyEdit: the change itself, on the chat's messages. `back` (1 = the latest), `find` and `replace`
/// for a few words, or `text` for the whole new message. The Err is the tool's own words, without "Error: ".
pub fn apply_edit(msgs: &mut [Value], args: &Value, now: i64, new_id: &dyn Fn() -> String) -> Result<Edit, String> {
    let own = own_messages(msgs);
    if own.is_empty() {
        return Err("There is no earlier message of yours in this chat to change.".into());
    }
    let find = squash(args.get("find"));
    let has_text = args.get("text").and_then(Value::as_str).is_some_and(|t| !crate::js::trim(t).is_empty());
    if find.is_empty() && !has_text {
        return Err("Say what to change: find and replace for a few words, or text for the whole new message.".into());
    }
    let back = match args.get("back") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.is_empty() => None,
        Some(v) => Some(crate::js::number(Some(v))),
    };
    if let Some(b) = back {
        if b.fract() != 0.0 || b < 1.0 || b > own.len() as f64 {
            return Err(format!("back must be a whole number from 1 (your latest message) to {}.", own.len()));
        }
    }
    let back = back.map(|b| b as usize);
    let text_of = |i: usize, msgs: &[Value]| msgs[i]["content"].as_str().unwrap_or("").replace("\r\n", "\n");
    let at = if !find.is_empty() {
        let pool: Vec<usize> = match back {
            Some(b) => vec![own[b - 1]],
            None => own.clone(),
        };
        let lower = find.to_lowercase();
        match pool.iter().find(|&&i| text_of(i, msgs).contains(&find)).or_else(|| pool.iter().find(|&&i| text_of(i, msgs).to_lowercase().contains(&lower))) {
            Some(&i) => i,
            None => {
                let which = if pool.len() == 1 { "message".to_string() } else { format!("{} messages", pool.len()) };
                return Err(format!("None of your last {which} has the words \"{}\". Copy them exactly, or use text for the whole message.", crate::js::slice(&find, 80)));
            }
        }
    } else {
        own[back.unwrap_or(1) - 1]
    };
    let before = text_of(at, msgs);
    let after = if !find.is_empty() {
        let replace = squash(args.get("replace"));
        match before.find(&find) {
            Some(p) => format!("{}{replace}{}", &before[..p], &before[p + find.len()..]),
            None => {
                // Found only without case: the same place in the lower-case words (one character for one where they
                // match, as in JS for the letters a chat message holds).
                let lb = before.to_lowercase();
                let p = lb.find(&find.to_lowercase()).unwrap_or(0);
                let start = lb[..p].chars().count();
                let len = find.chars().count();
                let chars: Vec<char> = before.chars().collect();
                format!("{}{replace}{}", chars[..start].iter().collect::<String>(), chars[(start + len).min(chars.len())..].iter().collect::<String>())
            }
        }
    } else {
        squash(args.get("text"))
    };
    let after = crate::js::slice(crate::js::trim(&after), MAX_TEXT);
    if after.is_empty() {
        return Err("A message can't be changed to nothing. If it was wrong, change it to say what's right.".into());
    }
    if after == crate::js::trim(&before) {
        return Err("That message already says that. Nothing changed.".into());
    }
    let m = &mut msgs[at];
    if m.get("was").is_none_or(Value::is_null) {
        m["was"] = json!(before);
    }
    m["content"] = json!(after);
    m["edited"] = json!(now);
    m["edits"] = json!(m.get("edits").and_then(Value::as_i64).unwrap_or(0) + 1);
    if !super::truthy(m.get("id")) {
        m["id"] = json!(new_id());
    }
    if !super::truthy(m.get("at")) {
        m["at"] = json!(now);
    }
    Ok(Edit { at, before, after })
}

/// The tool's summary line (editOwnTool summary).
pub fn edit_summary(args: &Value) -> String {
    match args.get("find") {
        Some(f) if super::truthy(Some(f)) => format!("edited his earlier message: \"{}\"", crate::js::slice(&crate::js::string(Some(f)), 40)),
        _ => "edited his earlier message".into(),
    }
}

// ---- Quick follow-ups in long chats (brain-words.js noteAfterAsk) ----

/// brain-words.js noteAfterAsk: the turn's note just after the latest message from the user, instead of before it, so
/// on the next turn only the last reply and the new message are new to the engine.
pub fn note_after_ask(mut list: Vec<Value>, line: &str) -> Vec<Value> {
    if line.is_empty() {
        return list;
    }
    let note = json!({ "role": "system", "content": line });
    match list.iter().rposition(|m| m["role"] == "user") {
        Some(at) => list.insert(at + 1, note),
        None => list.push(note),
    }
    list
}

/// brain-prompting.js steadyGroups for one chat: every group it was offered, in the order first offered. Kept in
/// memory for the newest 50 chats (a restart starts each chat's list again).
pub const STEADY_CHATS: usize = 50;

/// keepSteady: the groups offered now join the chat's list.
pub fn keep_steady(all: &mut Vec<(String, Vec<String>)>, session: &str, loaded: &[String]) {
    let mut had = all.iter().position(|(s, _)| s == session).map(|i| all.remove(i).1).unwrap_or_default();
    for g in loaded {
        if !had.contains(g) {
            had.push(g.clone());
        }
    }
    all.push((session.to_string(), had));
    if all.len() > STEADY_CHATS {
        all.remove(0);
    }
}

// ---- Quick brain sees the job (meanwhile.js) ----

/// Steps kept per job (STEP_KEEP).
pub const STEP_KEEP: usize = 40;

#[derive(Debug, Clone, Default)]
pub struct Step {
    pub what: String,
    pub at: i64,
    pub result: String,
}

/// meanwhile.js JobWatch's record of the job running now. The notes waiting for it are the desk's (Steer mid-job's).
#[derive(Debug, Clone, Default)]
pub struct Watch {
    pub id: String,
    pub title: String,
    pub session: String,
    pub started_at: i64,
    pub steps: Vec<Step>,
    pub planned: u32,
    pub chars: usize,
    pub tail: String,
}

impl Watch {
    /// JobWatch start.
    pub fn start(id: &str, text: &str, session: &str, now: i64) -> Watch {
        Watch { id: id.into(), title: clip(text, 80), session: session.into(), started_at: now, ..Watch::default() }
    }
    /// JobWatch step: a tool the job called (its summary line), still going.
    pub fn step(&mut self, what: &str, now: i64) {
        self.steps.push(Step { what: clip(what, 120), at: now, result: String::new() });
        if self.steps.len() > STEP_KEEP {
            let cut = self.steps.len() - STEP_KEEP;
            self.steps.drain(..cut);
        }
    }
    /// JobWatch result: the last step's answer.
    pub fn result(&mut self, text: &str) {
        if let Some(s) = self.steps.last_mut().filter(|s| s.result.is_empty()) {
            let r = clip(text, 200);
            s.result = if r.is_empty() { "(no answer)".into() } else { r };
        }
    }
    /// JobWatch plan: show_plan's step count.
    pub fn plan(&mut self, count: usize) {
        if count > 0 {
            self.planned = count.min(99) as u32;
        }
    }
    /// JobWatch wrote: the answer's words as they stream.
    pub fn wrote(&mut self, text: &str) {
        self.chars += crate::js::len16(text);
        let t = format!("{}{text}", self.tail);
        let n = t.chars().count();
        self.tail = t.chars().skip(n.saturating_sub(300)).collect();
    }
}

fn mins(ms: i64) -> String {
    let m = ((ms.max(0) as f64) / 60000.0).round() as i64;
    match m {
        0 => "under a minute".into(),
        1 => "1 minute".into(),
        _ => format!("{m} minutes"),
    }
}

fn worked(text: &str) -> &'static str {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?i)^Error:|said no|declined|not allowed|couldn't|could not|failed").unwrap());
    if re.is_match(text) {
        "it failed"
    } else {
        "it worked"
    }
}

/// toLocaleString('en-US') for a whole number.
fn grouped(n: i64) -> String {
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}

/// meanwhile.js meanwhileLine without its opening and its closing words: what the job is, how long it has run, where
/// it is, and the notes waiting for it.
fn job_words(w: &Watch, notes: usize, now: i64) -> String {
    let n = w.steps.len();
    let words = (((w.chars as f64) / 6.0 / 50.0).round() as i64) * 50;
    let at = if n > 0 {
        format!("step {n}{}", if w.planned as usize >= n { format!(" of about {}", w.planned) } else { String::new() })
    } else if words != 0 {
        "writing its answer".into()
    } else {
        "no steps yet".into()
    };
    let writ = if words != 0 { format!(", about {} words written so far", grouped(words)) } else { String::new() };
    let last = w.steps.last().map(|s| format!("; last step: {}, {}", clip(&s.what, 60), if s.result.is_empty() { "still going" } else { worked(&s.result) })).unwrap_or_default();
    let waiting = match notes {
        0 => String::new(),
        1 => "; a note is waiting for it".into(),
        k => format!("; {k} notes are waiting for it"),
    };
    let session = if w.session.is_empty() { String::new() } else { format!(" ({} session)", w.session) };
    format!("\"{}\"{session}, {} in, {at}{writ}{last}{waiting}", clip(&w.title, 60), mins(now - w.started_at))
}

/// meanwhile.js meanwhileLine: the line beside "Right now", written by the app from the record.
pub fn meanwhile_line(w: &Watch, notes: usize, now: i64) -> String {
    format!("Meanwhile (real, from the app): the job running right now is {}. Earlier replies in this chat are about jobs that already finished. That is all you know about this one; for more, call look_at_job. Never guess how long it has left.", job_words(w, notes, now))
}

/// meanwhile.js statusLine: the app's own answer to "how's it going?", the record word for word.
pub fn status_line(w: &Watch, notes: usize, now: i64) -> String {
    format!("My big brain is on {}.", job_words(w, notes, now))
}

/// meanwhile.js noteQueuedLine (with no picture in front).
pub fn note_queued_line(text: &str) -> String {
    format!("Passed along to the job: \"{}\". My big brain reads it at its next step.", clip(text, 120))
}

/// meanwhile.js asksAboutJob: a message about the running job.
pub fn asks_about_job(text: &str) -> bool {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"(?i)\b(?:how(?:'s| is| are)? (?:it|the job|that|things|my|the) ?(?:\w+ )?going|progress|status|still (?:working|going|busy)|done yet|finished yet|tell (?:the|my|your) (?:job|big brain)|pass (?:it|this|that|a note) (?:on|along)|what(?:'s| is) (?:it|the job|your big brain) (?:doing|on))\b").unwrap()).is_match(text)
}

/// meanwhile.js noteAsk: "tell the job to keep it short" gives "keep it short"; anything else gives "".
pub fn note_ask(text: &str) -> String {
    static A: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static B: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let a = A.get_or_init(|| regex::Regex::new(r"(?i)^(?:(?:can|could) you |please |hey,? )*(?:tell|ask|remind) (?:the job|my job|your job|the big brain|my big brain|your big brain|it|bob's big brain)(?: to| that)?[ ,:]+(.{2,400})$").unwrap());
    let b = B.get_or_init(|| regex::Regex::new(r"(?i)^(?:pass (?:this|it|a note) (?:on|along)(?: to the job)?|note for the job)[ ,:]+(.{2,400})$").unwrap());
    let t = crate::js::trim(text);
    let Some(m) = a.captures(t).or_else(|| b.captures(t)) else { return String::new() };
    crate::js::trim(m[1].trim_end_matches(['.', '!'])).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_by_default_except_follow_ups() {
        assert!(edit_own_on(&json!({})) && sees_job_on(&json!({})) && !follow_ups_on(&json!({})));
        assert!(!edit_own_on(&json!({ "editOwn": false })) && !sees_job_on(&json!({ "quickSeesJob": false })) && !sees_job_on(&json!({ "chatWhileBusy": false })));
    }

    #[test]
    fn edits_his_own_latest_message() {
        let mut msgs = vec![json!({ "role": "user", "content": "When?" }), json!({ "role": "assistant", "content": "On Tuesday.", "id": "a" }), json!({ "role": "user", "content": "Fix it" }), json!({ "role": "assistant", "content": "", "tool_calls": [{ "id": "c" }] })];
        let e = apply_edit(&mut msgs, &json!({ "find": "tuesday", "replace": "Wednesday" }), 5, &|| "x".into()).unwrap();
        assert_eq!((e.at, e.after.as_str()), (1, "On Wednesday."));
        assert_eq!(msgs[1]["was"], "On Tuesday.");
        assert_eq!(msgs[1]["edits"], 1);
        assert_eq!(apply_edit(&mut msgs, &json!({ "back": 2, "text": "x" }), 5, &|| "x".into()).unwrap_err(), "back must be a whole number from 1 (your latest message) to 1.");
        assert_eq!(apply_edit(&mut msgs, &json!({ "text": "On Wednesday." }), 5, &|| "x".into()).unwrap_err(), "That message already says that. Nothing changed.");
        let e = apply_edit(&mut msgs, &json!({ "text": "On Friday." }), 6, &|| "x".into()).unwrap();
        assert_eq!((e.before.as_str(), msgs[1]["was"].as_str()), ("On Wednesday.", Some("On Tuesday.")));
        assert_eq!(msgs[1]["edits"], 2);
    }

    #[test]
    fn sorts_messages_about_the_job() {
        assert!(asks_about_job("how's it going?") && asks_about_job("Any progress?") && !asks_about_job("Hello there"));
        assert_eq!(note_ask("tell the job to keep it short."), "keep it short");
        assert_eq!(note_ask("Could you ask my big brain that it uses metric!"), "it uses metric");
        assert_eq!(note_ask("pass this on: in French"), "in French");
        assert_eq!(note_ask("tell me a joke"), "");
    }

    #[test]
    fn says_where_the_job_is() {
        let mut w = Watch::start("j", "What is 12 times 7, and then write a long poem about the sea.", "Normal", 0);
        assert_eq!(status_line(&w, 0, 1000), "My big brain is on \"What is 12 times 7, and then write a long poem about the se\u{2026}\" (Normal session), under a minute in, no steps yet.");
        w.step("calculate: 12*7", 10);
        assert!(status_line(&w, 1, 90_000).ends_with("2 minutes in, step 1; last step: calculate: 12*7, still going; a note is waiting for it."));
        w.result("Error: no sum");
        w.plan(3);
        w.wrote(&"word ".repeat(200));
        assert!(status_line(&w, 0, 0).ends_with("step 1 of about 3, about 150 words written so far; last step: calculate: 12*7, it failed."));
        assert_eq!(grouped(12350), "12,350");
    }

    #[test]
    fn note_goes_after_the_ask_and_groups_stay() {
        let l = note_after_ask(vec![json!({ "role": "user", "content": "a" }), json!({ "role": "assistant", "content": "b" })], "n");
        assert_eq!(l[1]["content"], "n");
        let mut all = Vec::new();
        keep_steady(&mut all, "main", &["diagrams".into()]);
        keep_steady(&mut all, "main", &["calc".into(), "diagrams".into()]);
        assert_eq!(all, vec![("main".to_string(), vec!["diagrams".to_string(), "calc".to_string()])]);
    }
}
