// What a job did, kept so it can carry on (Bob's handoff.js and tool-kinds.js): the job's record (the ledger's view:
// each finished step, the step running now, the files it made), the carry-on plan when a job paused partway or Bob
// was closed while it ran, the line the chat shows when it picks up, and the rule that a step which changed something
// and already finished is never done twice.

use super::guards;
use crate::js;
use serde_json::{json, Value};

/// handoff.js STEP_IN and STEP_OUT: a step's input and result as kept (item 235).
pub const STEP_IN: usize = 2000;
pub const STEP_OUT: usize = 1000;
/// handoff.js MAX_AUTO_RESUMES.
pub const MAX_AUTO_RESUMES: u64 = 2;

/// tool-kinds.js TOOL_KINDS: (name, a look, can be left half done). A tool not listed is a change that may be half done.
const KINDS: &[(&str, bool, bool)] = &[
    ("list_folder", true, false), ("read_file", true, false), ("git_look", true, false), ("code_map", true, false),
    ("search_files", true, false), ("find_in_documents", true, false), ("bob_help", true, false), ("web_search", true, false),
    ("fetch_page", true, false), ("workshop_list", true, false), ("mcp_tools", true, false), ("pack_tools", true, false),
    ("my_howtos", true, false), ("use_tools", true, false), ("office_read", true, false), ("security_check", true, false),
    ("inspect_file", true, false), ("osint_lookup", true, false), ("check_exposure", true, false), ("security_tips", true, false),
    ("show_made", true, false), ("app_look", true, true), ("list_schedules", true, false), ("browser_read", true, false),
    ("look_at_job", true, false), ("ask_user", true, false), ("walk_me_through", true, false), ("lookup", true, false), ("use_skill", true, false),
    ("write_file", false, false), ("save_spreadsheet", false, false), ("save_reference", false, false), ("save_as", false, false),
    ("make_image", false, false), ("make_video", false, false), ("make_music", false, false), ("make_sound", false, false),
    ("workshop_run", false, false), ("make_diagram", false, false), ("make_3d_part", false, false), ("make_3d_model", false, false),
    ("office_make", false, false), ("convert_file", false, false), ("save_howto", false, false), ("run_in_sandbox", false, false),
    ("edit_file", false, true), ("office_edit", false, true), ("file_hands", false, true), ("undo_files", false, true),
    ("sort_files", false, true), ("strip_metadata", false, false), ("defender_scan", false, false), ("forget_topic", false, false),
    ("remember", false, false), ("reminders", false, false), ("notice_board", false, false), ("take_note", false, false),
    ("spending_sheet", false, false), ("edit_my_message", false, false), ("pick_session", false, false), ("schedule_job", false, true),
    ("routines", false, true), ("change_schedule", false, true), ("make_tool", false, false), ("my_tools", false, false),
    ("use_my_tool", false, false), ("use_pack_tool", false, false), ("run_command", false, true), ("run_recipe", false, true),
    ("open_app", false, false), ("app_act", false, true), ("browser_open", false, false), ("browser_act", false, false),
    ("mcp_use", false, true), ("pass_note", false, false), ("discord_mod", false, false),
    ("calculate", true, false), ("run_code", true, false), ("make_password", true, false), ("read_email", true, false), ("tool_record", true, false),
    ("manage_email", false, false), ("read_calendar", true, false), ("query_data", true, false), ("check_spelling", true, false),
    ("compare_files", true, false), ("read_picture_text", true, false), ("watch_page", false, false), ("make_chart", false, false),
    ("meeting_notes", false, false), ("call_api", false, true),
    ("show_plan", true, false), ("ask_together", true, false), ("offer_setup", true, false), ("ask_specialist", false, false),
    ("work_on_repo", false, false), ("hire_brain", false, false), ("ask_cloud", false, false), ("ask_head", false, false), ("pack_job", false, false),
    // Lightsmith's own Lab tools (lab_tools.rs).
    ("lab_status", true, false), ("lab_form", true, false), ("lab_report", true, false), ("lab_start", false, false),
    ("lab_stop", false, false), ("forge_plan", false, false),
];

fn kind(name: &str) -> Option<(bool, bool)> {
    KINDS.iter().find(|k| k.0 == name).map(|k| (k.1, k.2))
}

/// tool-kinds.js isReadOnly.
pub fn read_only(name: &str) -> bool {
    kind(name).is_some_and(|k| k.0)
}

/// tool-kinds.js SIDE_EFFECT: changes something (a restart must not redo it blindly).
pub fn side_effect(name: &str) -> bool {
    !read_only(name)
}

/// tool-kinds.js WAIT_IF_CUT: may be left half done when cut off.
pub fn wait_if_cut(name: &str) -> bool {
    kind(name).is_none_or(|k| k.1)
}

/// handoff.js clip.
fn clip(x: &str, n: usize) -> String {
    guards::Action::clip(x, n)
}

/// A step's input as the ledger keeps it (JSON.stringify of the arguments, clipped).
pub fn args_text(args: &Value) -> String {
    let a = match args {
        Value::String(s) => s.clone(),
        Value::Null => "{}".to_string(),
        v => serde_json::to_string(v).unwrap_or_default(),
    };
    clip(&a, STEP_IN)
}

/// handoff.js Ledger: what one run of the loop did (its view is saved with the job as `handoff`).
#[derive(Debug, Clone, Default)]
pub struct Ledger {
    pub actions: Vec<Value>,
    pub outputs: Vec<Value>,
    pub current: Option<Value>,
}

impl Ledger {
    /// Ledger.begin: the tool running now, so a restart knows which step was cut off.
    pub fn begin(&mut self, name: &str, args: &Value, at: i64) {
        self.current = Some(json!({ "name": name, "args": args_text(args), "at": at }));
    }
    /// Ledger.action: a finished step.
    pub fn action(&mut self, name: &str, args: &Value, ok: bool, text: &str, at: i64) {
        self.current = None;
        self.actions.push(json!({ "name": name, "args": args_text(args), "ok": ok, "text": clip(text, STEP_OUT), "at": at }));
    }
    /// Ledger.output: a file the step made.
    pub fn output(&mut self, kind: &str, file: Option<&str>, url: Option<&str>, tool: Option<&str>, at: i64) {
        self.outputs.push(json!({ "type": kind, "file": file, "url": url, "tool": tool, "at": at }));
    }
    /// Ledger.view (the part saved with the job).
    pub fn view(&self) -> Value {
        let tail = |l: &Vec<Value>, n: usize| Value::Array(l[l.len().saturating_sub(n)..].to_vec());
        json!({ "expect": null, "steps": [], "outputs": tail(&self.outputs, 24), "actions": tail(&self.actions, 40), "current": self.current })
    }
}

/// handoff.js slimHandoff: a finished job keeps what it made and what it did, short.
pub fn slim(h: &Value) -> Value {
    if !h.is_object() {
        return h.clone();
    }
    let tail = |k: &str, n: usize| {
        let l = h.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
        l[l.len().saturating_sub(n)..].to_vec()
    };
    let outputs: Vec<Value> = tail("outputs", 12).iter().map(|o| json!({ "type": o["type"], "file": o["file"], "tool": o["tool"] })).collect();
    let actions: Vec<Value> = tail("actions", 12).iter().map(|a| json!({ "name": a["name"], "ok": a["ok"], "at": a["at"] })).collect();
    json!({ "expect": h.get("expect").cloned().unwrap_or(Value::Null), "outputs": outputs, "actions": actions })
}

/// handoff.js finishedSteps: what a cut-off job did, kept across restarts and pauses.
pub fn finished_steps(before: &[Value], handoff: Option<&Value>) -> Vec<Value> {
    let now = handoff.and_then(|h| h.get("actions")).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut all: Vec<Value> = before.to_vec();
    all.extend(now.iter().filter(|a| a["ok"] == true && a["text"] != "declined").map(|a| json!({ "name": a["name"], "args": a["args"], "text": a["text"] })));
    all[all.len().saturating_sub(20)..].to_vec()
}

/// handoff.js carryOnPlan: how the job carries on, and the note the brain is told.
pub struct Plan {
    /// "restart", "carry" or "wait".
    pub mode: &'static str,
    pub note: Option<String>,
    pub cut: Option<Value>,
}

pub fn carry_on_plan(before: &[Value], handoff: Option<&Value>) -> Plan {
    let done = finished_steps(before, handoff);
    let cut = handoff.and_then(|h| h.get("current")).filter(|c| c.is_object()).cloned();
    let outputs: Vec<String> = handoff.and_then(|h| h.get("outputs")).and_then(Value::as_array).into_iter().flatten().filter_map(|o| [o.get("file"), o.get("url")].into_iter().flatten().find(|v| js::truthy(Some(v))).map(|v| js::string(Some(v)))).collect();
    let outputs = &outputs[outputs.len().saturating_sub(6)..];
    if done.is_empty() && cut.is_none() {
        return Plan { mode: "restart", note: None, cut };
    }
    let mut lines = vec!["[Bob note, not from the user: Bob was closed (an update, a restart or a crash) while working on this message, and has opened again. Carry on from where you stopped. Don't greet the user again or start over.".to_string()];
    let text_of = |v: &Value, or: &str| match v {
        Value::Null => or.to_string(),
        Value::String(s) if s.is_empty() => or.to_string(),
        other => js::string(Some(other)),
    };
    if !done.is_empty() {
        lines.push("Already finished. Do NOT do these again:".into());
        for (i, a) in done.iter().enumerate() {
            lines.push(format!("{}. {} {} -> {}", i + 1, js::string(a.get("name")), js::slice(&text_of(&a["args"], "{}"), 300), js::slice(&text_of(&a["text"], "done"), 160)));
        }
    }
    if !outputs.is_empty() {
        lines.push(format!("Files already made: {}", outputs.join(", ")));
    }
    match &cut {
        Some(c) => lines.push(format!("Cut off before it finished: {} {}. Do that step again with the same settings (it may have half happened, so check first if it changes files), then finish the rest.", js::string(c.get("name")), text_of(&c["args"], "{}"))),
        None => lines.push("Do the next step that is still left, then answer.".into()),
    }
    lines.push("]".into());
    let mode = if cut.as_ref().is_some_and(|c| wait_if_cut(c["name"].as_str().unwrap_or(""))) { "wait" } else { "carry" };
    Plan { mode, note: Some(lines.join("\n")), cut }
}

fn parse_args(x: &Value) -> Value {
    match x {
        Value::String(s) => serde_json::from_str(if s.is_empty() { "{}" } else { s }).unwrap_or(json!({})),
        Value::Null => json!({}),
        v => v.clone(),
    }
}

/// handoff.js plainStep: a step in words, starting small.
fn plain_step(a: &Value) -> String {
    let d = guards::describe(a["name"].as_str().unwrap_or(""), &parse_args(&a["args"]));
    let mut c = d.chars();
    match c.next() {
        Some(f) if f.is_ascii_alphanumeric() || f == '_' => f.to_lowercase().collect::<String>() + c.as_str(),
        Some(f) => f.to_string() + c.as_str(),
        None => String::new(),
    }
}

/// handoff.js carryOnLine: the plain line in the chat when a job picks up again.
pub fn carry_on_line(before: &[Value], cut: Option<&Value>) -> String {
    if before.is_empty() && cut.is_none() {
        return "I was closed partway through this one, so I'm starting it again.".into();
    }
    let n = before.len();
    let mut bits = Vec::new();
    if n > 0 {
        bits.push(format!("{n} step{} already done, so I won't redo {}", if n == 1 { " was" } else { "s were" }, if n == 1 { "it" } else { "them" }));
    }
    if let Some(c) = cut {
        bits.push(format!("I'm doing {} again from the start", plain_step(c)));
    }
    format!("I was closed partway through this one. Picking up where I left off: {}.", bits.join(", and "))
}

/// handoff.js interruptedNote: why a job that was running when Bob closed waits in Tasks.
pub fn interrupted_note(handoff: Option<&Value>) -> String {
    let acts = handoff.and_then(|h| h.get("actions")).and_then(Value::as_array).cloned().unwrap_or_default();
    let mut done: Vec<String> = Vec::new();
    for a in acts.iter().filter(|a| a["ok"] == true && side_effect(a["name"].as_str().unwrap_or(""))) {
        let s = plain_step(a);
        if !done.contains(&s) {
            done.push(s);
        }
    }
    let made = handoff.and_then(|h| h.get("outputs")).and_then(Value::as_array).map_or(0, Vec::len);
    let mut parts = Vec::new();
    if !done.is_empty() {
        parts.push(format!("it had started {}", done.iter().take(3).cloned().collect::<Vec<_>>().join(", ")));
    }
    if made > 0 {
        parts.push(format!("made {made} file{}", if made == 1 { "" } else { "s" }));
    }
    if let Some(cut) = handoff.and_then(|h| h.get("current")).filter(|c| c.is_object()) {
        if wait_if_cut(cut["name"].as_str().unwrap_or("")) {
            return format!("Bob was closed in the middle of this step: {}. Check how far it got first (it may be half done), then press Carry on: Bob carries on from there and won't redo the finished steps.", plain_step(cut));
        }
    }
    format!("Bob was closed while this was running{}. Carry on picks up from where it stopped.", if parts.is_empty() { String::new() } else { format!(" ({})", parts.join("; ")) })
}

/// handoff.js stable: JSON with its keys sorted.
fn stable(v: &Value) -> String {
    match v {
        Value::Array(a) => format!("[{}]", a.iter().map(stable).collect::<Vec<_>>().join(",")),
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            format!("{{{}}}", keys.iter().map(|k| format!("{}:{}", serde_json::to_string(k).unwrap_or_default(), stable(&o[*k]))).collect::<Vec<_>>().join(","))
        }
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn as_obj(x: &Value) -> Option<Value> {
    match x {
        Value::Object(_) | Value::Array(_) => Some(x.clone()),
        Value::String(s) => serde_json::from_str(if s.is_empty() { "{}" } else { s }).ok(),
        Value::Null => Some(json!({})),
        other => serde_json::from_str(&js::string(Some(other))).ok(),
    }
}

/// handoff.js doneBefore and doneBeforeNote (item 245): a step that changed something and already finished before,
/// with the same input, isn't done twice; the call gets its earlier result back.
pub fn done_before(before: &[Value], name: &str, args: &Value) -> Option<String> {
    if before.is_empty() || name.is_empty() || !side_effect(name) {
        return None;
    }
    let raw = clip(&match args {
        Value::String(s) => s.clone(),
        Value::Null => "{}".into(),
        v => serde_json::to_string(v).unwrap_or_default(),
    }, 300);
    let mine = as_obj(args);
    let b = before.iter().find(|b| {
        b["name"] == name && (b["args"].as_str() == Some(raw.as_str()) || matches!((&mine, as_obj(&b["args"])), (Some(m), Some(o)) if stable(m) == stable(&o)))
    })?;
    Some(format!("(Not done again: this exact step already finished before Bob was restarted. Its result then: {}) Carry on from the next step.", js::slice(&js::string(b.get("text")), 300)))
}

/// tool-kinds.js lastFinished: the last step of `before` that changed something, as (name, args, text).
pub fn last_finished(before: &[Value]) -> Option<(String, Value, String)> {
    let a = before.iter().rev().find(|x| x["name"].as_str().is_some_and(|n| !n.is_empty() && !read_only(n)))?;
    let args: Value = serde_json::from_str(a["args"].as_str().filter(|s| !s.is_empty()).unwrap_or("{}")).ok()?;
    let text = match &a["text"] {
        Value::String(s) if !s.is_empty() => s.clone(),
        Value::Null => "done".into(),
        Value::String(_) => "done".into(),
        other => js::string(Some(other)),
    };
    Some((a["name"].as_str().unwrap_or("").to_string(), args, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_and_lines() {
        let mut l = Ledger::default();
        l.begin("notice_board", &json!({ "action": "add" }), 1);
        l.action("notice_board", &json!({ "action": "add", "content": "Buy seeds" }), true, "Added to the notice board: Buy seeds.", 2);
        let p = carry_on_plan(&[], Some(&l.view()));
        assert_eq!(p.mode, "carry");
        assert!(p.note.unwrap().contains("1. notice_board {\"action\":\"add\",\"content\":\"Buy seeds\"} -> Added to the notice board: Buy seeds.\nDo the next step"));
        let before = finished_steps(&[], Some(&l.view()));
        assert_eq!(carry_on_line(&before, None), "I was closed partway through this one. Picking up where I left off: 1 step was already done, so I won't redo it.");
        assert!(done_before(&before, "notice_board", &json!({ "content": "Buy seeds", "action": "add" })).is_some());
        assert!(done_before(&before, "list_folder", &json!({})).is_none());
        assert_eq!(carry_on_plan(&[], Some(&Ledger::default().view())).mode, "restart");
        let mut cut = Ledger::default();
        cut.begin("edit_file", &json!({ "path": "a.txt" }), 1);
        assert_eq!(carry_on_plan(&[], Some(&cut.view())).mode, "wait");
        assert_eq!(interrupted_note(Some(&cut.view())), "Bob was closed in the middle of this step: changing a.txt. Check how far it got first (it may be half done), then press Carry on: Bob carries on from there and won't redo the finished steps.");
        assert_eq!(interrupted_note(None), "Bob was closed while this was running. Carry on picks up from where it stopped.");
    }
}
