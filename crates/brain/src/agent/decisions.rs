//! Decisions the assistant made on its own during a job (Bob's assume.js; the owner, Dec 10 2026: keep working, and at
//! the end list what was decided alone, the other good ways, why, and how hard each is to change).
//!
//! A decision is one line in a reply:
//!   Decision: <what it picked> | Others: <other good ways> | Why: <why this one> | To change: <easy, medium or hard, and how>
//! (the labels may be left out, in that order; an "Assumption: ..." line counts too). Each is kept with the answer and in
//! decisions.jsonl in the data folder, newest last.

use super::jsre;
use crate::js;
use serde_json::{json, Value};
use std::path::Path;

/// Confidence below this is sent back to look things up first.
pub const DECIDE_MIN: u32 = 7;
/// Times a turn that a low confidence sends the reply back.
pub const LOW_CONFIDENCE_TRIES: u32 = 2;
const KEEP: usize = 2000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Decision {
    pub pick: String,
    pub others: String,
    pub why: String,
    pub change: String,
}

impl Decision {
    pub fn view(&self) -> Value {
        json!({ "pick": self.pick, "others": self.others, "why": self.why, "change": self.change })
    }
}

const LINE: &str = r"^[^\S\n]*(?:[-*•][^\S\n]*|\d+[.)][^\S\n]*)?(?:\*\*)?\[?(decision|assumption(?: made)?|assumed)\]?(?:\*\*)?[^\S\n]*[:\-–][^\S\n]*(?:\*\*)?[^\S\n]*([^\n]{3,900}?)[^\S\n]*$";
const FIELD: &str = r"^\s*(others?|other options?|alternatives?|why|reason|to change|change|undo)\s*[:=-]\s*";

/// The decisions a reply holds, at most 20, each pick once.
pub fn decisions_in(text: &str) -> Vec<Decision> {
    // Lines inside a code block are code.
    let text = jsre::replace(r"```[\s\S]*?(?:```|$)", "g", text, "");
    let mut out: Vec<Decision> = Vec::new();
    for m in jsre::all(LINE, "gim", &text) {
        let line = m.get(2).cloned().flatten().map(|g| g.1).unwrap_or_default();
        let mut d = Decision::default();
        for part in line.split('|').map(|p| js::squash_space(&p.replace("**", "")).trim().to_string()).filter(|p| !p.is_empty()) {
            let named = jsre::first(FIELD, "i", &part);
            let label = named.as_ref().and_then(|f| f[1].as_ref()).map(|g| g.1.to_lowercase());
            let slot = match label.as_deref() {
                Some(l) if l.starts_with("oth") || l.starts_with("alt") => &mut d.others,
                Some("why" | "reason") => &mut d.why,
                Some(_) => &mut d.change,
                None if d.pick.is_empty() => &mut d.pick,
                None if d.others.is_empty() => &mut d.others,
                None if d.why.is_empty() => &mut d.why,
                None => &mut d.change,
            };
            let cut = named.as_ref().and_then(|f| f[0].as_ref()).map_or(0, |g| g.1.len());
            if label.is_some() || slot.is_empty() {
                *slot = part[cut..].trim().to_string();
            }
        }
        if !d.pick.is_empty() && !out.iter().any(|o| o.pick == d.pick) {
            out.push(d);
        }
    }
    out.truncate(20);
    out
}

/// The lowest "Confidence: N/10" (or N out of 10) in a reply.
pub fn confidence_in(text: &str) -> Option<u32> {
    jsre::all(r"\bconfidence\s*(?:level|score)?\s*[:=]?\s*(\d{1,2})\s*(?:\/|out of)\s*10\b", "gi", text).iter().filter_map(|m| m[1].as_ref()?.1.parse().ok()).filter(|n| *n <= 10).min()
}

/// The hidden note after a reply that rated itself below [`DECIDE_MIN`].
pub fn low_confidence_note(n: u32) -> String {
    format!("[App note, not from the user: you rated your confidence {n}/10, under {DECIDE_MIN}. Don't act on it yet: look it up with a read-only tool (read, search, list, look at), then rate it again. Only at {DECIDE_MIN} or more take the safest way that can be undone, with a Decision: line.]")
}

/// How to decide when nobody answered: the end of the answer a card's tool gets.
pub const DECIDE_YOURSELF: &str = "write \"Confidence: N/10\" (under 7, look up more first). At 7 or more, take the safest way forward that can be undone (a new file instead of overwriting, a draft instead of sending, the Recycle Bin instead of deleting) and write one line: Decision: <what you did> | Others: <other good ways> | Why: <why this one> | To change: <easy, medium or hard, and how>. Then carry on with the job.";

/// The rows added to decisions.jsonl, the newest 2000 kept.
pub fn save(data_dir: &Path, rows: &[Value]) {
    if rows.is_empty() {
        return;
    }
    let f = data_dir.join("decisions.jsonl");
    crate::saving::one_writer(&f, || {
        let old = std::fs::read_to_string(&f).unwrap_or_default();
        let mut all: Vec<String> = old.lines().filter(|l| !l.trim().is_empty()).map(str::to_string).collect();
        all.extend(rows.iter().map(Value::to_string));
        let skip = all.len().saturating_sub(KEEP);
        let _ = crate::saving::save_file(&f, &(all[skip..].join("\n") + "\n"));
    });
}

/// The line in the chat about steps nobody gave an OK for.
pub fn left_line(list: &[String]) -> String {
    let steps: Vec<String> = list.iter().enumerate().map(|(i, a)| format!("{}. {a}", i + 1)).collect();
    format!("Left for your OK (nobody answered the card in time, so the job went on without {}): {} Press Carry on in Tasks to be asked again.", if list.len() == 1 { "it" } else { "them" }, steps.join(" "))
}

/// Why the job waits in Tasks.
pub const PARKED: &str = "Waiting for your OK: a card timed out with no answer. Press Carry on to be asked again.";

/// What the model reads when the person pressed Carry on after that.
pub fn carry_on_why(left: &[String]) -> String {
    format!("[App note, not from the user: these steps were left undone because nobody answered their cards: {}. The rest of the job went on. The user pressed Carry on: ask for the OK on those again (one card if you can), do them, and finish; don't greet the user again.", left.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decision_line_is_read_with_its_parts() {
        let d = decisions_in("Decision: new file | Others: overwrite | Why: nothing lost | To change: easy\n- **Decision:** port 8080\nDecision: tabs | spaces | the project uses them | easy, one setting\nDecision: new file");
        assert_eq!(d[0], Decision { pick: "new file".into(), others: "overwrite".into(), why: "nothing lost".into(), change: "easy".into() });
        assert_eq!(d[1].pick, "port 8080");
        assert_eq!(d[2], Decision { pick: "tabs".into(), others: "spaces".into(), why: "the project uses them".into(), change: "easy, one setting".into() });
        assert_eq!(d.len(), 3);
        assert!(decisions_in("The decision was hard.\n```\nDecision: x marks\n```").is_empty());
    }

    #[test]
    fn the_lowest_confidence_is_read() {
        assert_eq!(confidence_in("Confidence: 8/10 ... confidence 6 out of 10"), Some(6));
        assert_eq!(confidence_in("no score"), None);
    }

    #[test]
    fn the_file_keeps_every_row_in_order() {
        let d = std::env::temp_dir().join(format!("ls-decisions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        save(&d, &[json!({ "pick": "a" })]);
        save(&d, &[json!({ "pick": "b" }), json!({ "pick": "c" })]);
        assert_eq!(std::fs::read_to_string(d.join("decisions.jsonl")).unwrap(), "{\"pick\":\"a\"}\n{\"pick\":\"b\"}\n{\"pick\":\"c\"}\n");
        let _ = std::fs::remove_dir_all(&d);
    }
}
