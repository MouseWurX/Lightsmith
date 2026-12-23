// The chat as quick view keeps it: what you said, what Bob wrote, his steps, his questions (cards) and problems.
// Events from the brain change it here, with no drawing, so it can be tested on its own (cargo test).
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind { You, Bob, Step, Note, Problem, Card }

#[derive(Clone, Debug)]
pub struct Card {
    pub id: String,
    pub choices: Vec<String>, // a question with set answers; empty = an OK card (Allow / Don't)
    pub simple: bool,         // false: a card with a list or a plan to tick, answered in full Bob
    pub answer: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Msg {
    pub kind: Kind,
    pub text: String,
    pub turn: String,
    pub card: Option<Card>,
}

#[derive(Default)]
pub struct Chat {
    pub session: String,
    pub msgs: Vec<Msg>,
    pub busy: bool,
    pub turn: String,
    pub status: String,
    pub connected: bool,
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str { v.get(k).and_then(|x| x.as_str()).unwrap_or("") }
// No emoji (the owner, Dec 1 2026: "they are unprofessional"): picture emoji (U+1F000 to U+1FAFF) and the marks
// that build them (style marks U+FE0F/U+FE0E, the joiner U+200D, skin tones) are left out. Plain symbols that carry
// meaning, such as a tick or a warning sign, stay.
fn clean(t: &str) -> String { t.chars().filter(|c| !matches!(*c as u32, 0x1F000..=0x1FAFF | 0xFE0E | 0xFE0F | 0x200D)).collect() }

impl Chat {
    pub fn new(session: &str) -> Self { Chat { session: session.into(), ..Default::default() } }

    fn push(&mut self, kind: Kind, text: &str) { self.msgs.push(Msg { kind, text: clean(text), turn: self.turn.clone(), card: None }); }

    // /api/history: [{ role, content, steps? }]
    pub fn load_history(&mut self, list: &Value) {
        self.msgs.clear();
        for m in list.as_array().into_iter().flatten() {
            if m.get("forgotten").and_then(|x| x.as_bool()) == Some(true) { continue; }
            let text = s(m, "content");
            match s(m, "role") {
                "user" => self.push(Kind::You, text),
                "assistant" if m.get("step").and_then(|x| x.as_bool()) == Some(true) => self.push(Kind::Step, text),
                "assistant" => self.push(Kind::Bob, text),
                _ => {}
            }
        }
    }

    // One event from /api/events. Returns true when the chat changed.
    pub fn on_event(&mut self, ev: &Value) -> bool {
        let t = s(ev, "type");
        match t {
            "quick-connected" => { self.connected = true; return true; }
            "quick-lost" => { self.connected = false; self.busy = false; self.status = "The brain isn't answering. Check that it is running.".into(); return true; }
            "status" => {
                let state = s(ev, "state");
                let model = s(ev, "label").to_string();
                self.status = match state {
                    "" => self.status.clone(),
                    "idle" | "ready" => if model.is_empty() { "Ready".into() } else { format!("Ready · {}", model) },
                    "waking" | "loading" => format!("Waking his brain{}", if model.is_empty() { String::new() } else { format!(" ({})", model) }),
                    other => other.to_string(),
                };
                return true;
            }
            _ => {}
        }
        // Everything else belongs to one chat: only this one's are shown.
        if let Some(sid) = ev.get("sessionId").and_then(|x| x.as_str()) { if sid != self.session { return false; } } else if t != "approval-result" { return false; }
        let turn = s(ev, "turnId");
        if t != "start" && !turn.is_empty() && !self.turn.is_empty() && turn != self.turn && t != "approval-result" { return false; }
        match t {
            "start" => { self.turn = turn.into(); self.busy = true; self.push(Kind::Bob, ""); }
            "token" => {
                let text = s(ev, "text");
                match self.msgs.last_mut() { Some(m) if m.kind == Kind::Bob && m.turn == self.turn => m.text.push_str(&clean(text)), _ => self.push(Kind::Bob, text) }
            }
            "token-undo" => {
                // Bob takes back what he just wrote this step (a tool call he wrote as words, a retry).
                if let Some(m) = self.msgs.iter_mut().rev().find(|m| m.kind == Kind::Bob && m.turn == self.turn) {
                    let n = ev.get("chars").and_then(|x| x.as_u64()).map(|n| n as usize);
                    match n { Some(n) => { let keep = m.text.chars().count().saturating_sub(n); m.text = m.text.chars().take(keep).collect(); } None => m.text.clear() }
                }
            }
            "tool" => { let sum = s(ev, "summary"); self.push(Kind::Step, if sum.is_empty() { s(ev, "name") } else { sum }); self.push(Kind::Bob, ""); }
            "announce" | "busy-note" | "waiting-line" | "aside" => { let x = s(ev, "text"); if !x.is_empty() { self.push(Kind::Note, x); } }
            "correction" => { let x = s(ev, "text"); if !x.is_empty() { self.push(Kind::Note, x); } }
            "error" => self.push(Kind::Problem, if s(ev, "text").is_empty() { "Something went wrong." } else { s(ev, "text") }),
            "approval" => {
                let choices: Vec<String> = ev.pointer("/ask/choices").and_then(|c| c.as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
                // Cards with a list, a plan, several things at once or a quarantine are answered in full Bob.
                let simple = ["items", "plan", "together", "rows", "sort", "quarantine", "hands", "walk"].iter().all(|k| ev.get(*k).is_none());
                self.msgs.push(Msg { kind: Kind::Card, text: s(ev, "text").into(), turn: self.turn.clone(), card: Some(Card { id: s(ev, "id").into(), choices, simple, answer: None }) });
            }
            "approval-result" => {
                let id = s(ev, "id");
                let allowed = ev.get("allowed").and_then(|x| x.as_bool()).unwrap_or(false);
                let Some(c) = self.msgs.iter_mut().filter_map(|m| m.card.as_mut()).find(|c| c.id == id) else { return false };
                if c.answer.is_none() { c.answer = Some(if allowed { "Allowed".into() } else { "Answered".into() }); }
            }
            "done" => { self.busy = false; self.msgs.retain(|m| !(m.kind == Kind::Bob && m.text.trim().is_empty())); }
            _ => return false,
        }
        true
    }

    // What you typed goes in at once; Bob's reply follows on the stream.
    pub fn said(&mut self, text: &str) { self.push(Kind::You, text); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_reply_streams_into_one_message_and_empty_ones_go() {
        let mut c = Chat::new("main");
        c.said("hi");
        c.on_event(&json!({ "type": "start", "sessionId": "main", "turnId": "t1" }));
        c.on_event(&json!({ "type": "token", "sessionId": "main", "turnId": "t1", "text": "Hel" }));
        c.on_event(&json!({ "type": "token", "sessionId": "main", "turnId": "t1", "text": "lo" }));
        c.on_event(&json!({ "type": "tool", "sessionId": "main", "turnId": "t1", "name": "web_search", "summary": "Looking up the weather" }));
        c.on_event(&json!({ "type": "done", "sessionId": "main", "turnId": "t1" }));
        let kinds: Vec<_> = c.msgs.iter().map(|m| (m.kind.clone(), m.text.clone())).collect();
        assert_eq!(kinds, vec![(Kind::You, "hi".into()), (Kind::Bob, "Hello".into()), (Kind::Step, "Looking up the weather".into())]);
        assert!(!c.busy);
    }

    #[test]
    fn other_chats_and_old_turns_are_ignored() {
        let mut c = Chat::new("main");
        assert!(!c.on_event(&json!({ "type": "token", "sessionId": "ask-box", "text": "x" })));
        c.on_event(&json!({ "type": "start", "sessionId": "main", "turnId": "t2" }));
        assert!(!c.on_event(&json!({ "type": "token", "sessionId": "main", "turnId": "t1", "text": "late" })));
        assert!(!c.on_event(&json!({ "type": "token", "text": "no chat" })));
    }

    #[test]
    fn cards_ask_and_hear_back() {
        let mut c = Chat::new("main");
        c.on_event(&json!({ "type": "approval", "sessionId": "main", "id": "a1", "text": "Delete 3 files?" }));
        c.on_event(&json!({ "type": "approval", "sessionId": "main", "id": "a2", "text": "Which?", "ask": { "question": "Which?", "choices": ["Red", "Blue"] } }));
        c.on_event(&json!({ "type": "approval", "sessionId": "main", "id": "a3", "text": "Sort mail", "items": [1, 2] }));
        let cards: Vec<_> = c.msgs.iter().filter_map(|m| m.card.clone()).collect();
        assert!(cards[0].simple && cards[0].choices.is_empty());
        assert_eq!(cards[1].choices, vec!["Red", "Blue"]);
        assert!(!cards[2].simple, "a card with a list is answered in full Bob");
        c.on_event(&json!({ "type": "approval-result", "id": "a1", "allowed": true }));
        assert_eq!(c.msgs[0].card.as_ref().unwrap().answer.as_deref(), Some("Allowed"));
    }

    #[test]
    fn history_loads_and_the_line_going_down_says_so() {
        let mut c = Chat::new("main");
        c.load_history(&json!([{ "role": "user", "content": "a" }, { "role": "assistant", "content": "b" }, { "role": "assistant", "content": "x", "forgotten": true }]));
        assert_eq!(c.msgs.len(), 2);
        c.on_event(&json!({ "type": "quick-lost" }));
        assert!(!c.connected && c.status.contains("isn't answering"));
        c.on_event(&json!({ "type": "status", "state": "idle", "label": "Qwen 3.6 35B" }));
        assert_eq!(c.status, "Ready · Qwen 3.6 35B");
    }

    #[test]
    fn picture_emoji_are_left_out_and_plain_symbols_stay() {
        let mut c = Chat::new("main");
        c.on_event(&json!({ "type": "start", "sessionId": "main", "turnId": "t" }));
        c.on_event(&json!({ "type": "token", "sessionId": "main", "turnId": "t", "text": "snow \u{1F328}\u{FE0F}! \u{1F468}\u{200D}\u{1F4BB} done \u{2713} \u{26A0}" }));
        assert_eq!(c.msgs[0].text, "snow !  done \u{2713} \u{26A0}");
    }
}
