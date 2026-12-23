// What Terminal Bob prints, worked out from the chat (bob-talk) with no terminal in sight, so it can be tested on
// its own (cargo test). Bob's words are printed as they stream in; when he takes some back (token-undo) on the
// same line, they're rubbed out; further back, the rest starts on a new line.
use bob_talk::chat::{Chat, Kind, Msg};
use serde_json::{json, Value};
use std::io::Write;

#[derive(Clone)]
pub struct Paint { pub on: bool }

impl Paint {
    fn wrap(&self, code: &str, t: &str) -> String { if self.on { format!("\x1b[{}m{}\x1b[0m", code, t) } else { t.to_string() } }
    pub fn dim(&self, t: &str) -> String { self.wrap("2", t) }
    pub fn accent(&self, t: &str) -> String { self.wrap("36", t) }
    pub fn problem(&self, t: &str) -> String { self.wrap("31", t) }
    pub fn strong(&self, t: &str) -> String { self.wrap("1", t) }
}

pub struct Term {
    p: Paint,
    printed: usize,               // messages before this one are on the screen in full
    open: Option<(usize, String)>, // Bob's message being written now, and what of it is on the screen
}

impl Term {
    pub fn new(p: Paint) -> Self { Term { p, printed: 0, open: None } }

    // Everything in the chat counts as shown (what you typed is on the screen already, as are older messages).
    pub fn caught_up(&mut self, chat: &Chat) { self.printed = chat.msgs.len(); self.open = None; }

    pub fn prompt(&self, out: &mut impl Write, chat: &Chat) {
        if !chat.busy { let _ = write!(out, "{}", self.p.accent("> ")); let _ = out.flush(); }
    }

    fn line(&self, m: &Msg) -> String {
        match m.kind {
            Kind::You => format!("{}\n", self.p.dim(&format!("> {}", m.text))),
            Kind::Bob => if m.text.trim().is_empty() { String::new() } else { format!("{} {}\n", self.p.accent("Bob"), m.text.trim_end()) },
            Kind::Step => format!("{}\n", self.p.dim(&format!("  - {}", m.text))),
            Kind::Note => format!("{}\n", self.p.dim(&m.text)),
            Kind::Problem => format!("{}\n", self.p.problem(&m.text)),
            Kind::Card => {
                let Some(c) = &m.card else { return String::new() };
                let how = if let Some(a) = &c.answer { self.p.dim(&format!("  ({})", a)) }
                    else if !c.simple { self.p.dim("  This one has a list: answer it in full Bob (/full).") }
                    else if c.choices.is_empty() { format!("  {}  {}", self.p.strong("y Allow"), "n Don't") }
                    else { format!("  {}", c.choices.iter().enumerate().map(|(i, x)| format!("{} {}", self.p.strong(&(i + 1).to_string()), x)).collect::<Vec<_>>().join("   ")) };
                format!("{} {}\n{}\n", self.p.accent("?"), self.p.strong(&m.text), how)
            }
        }
    }

    // The last few messages, when the chat opens.
    pub fn history(&self, chat: &Chat, n: usize) -> String {
        chat.msgs.iter().skip(chat.msgs.len().saturating_sub(n)).map(|m| self.line(m)).collect()
    }

    // Bob's message `i` now reads `text`: print what's new of it.
    fn stream(&mut self, i: usize, text: &str) -> String {
        if self.open.as_ref().map(|o| o.0) != Some(i) { self.open = Some((i, String::new())); }
        let shown = self.open.as_ref().unwrap().1.clone();
        let mut s = String::new();
        let text_c: Vec<char> = text.chars().collect();
        let shown_c: Vec<char> = shown.chars().collect();
        let same = text_c.iter().zip(&shown_c).take_while(|(a, b)| a == b).count();
        if same < shown_c.len() {
            let gone: String = shown_c[same..].iter().collect();
            if gone.contains('\n') { s.push('\n'); } else { for _ in 0..gone.chars().count() { s.push_str("\x08 \x08"); } }
        }
        let new: String = text_c[same..].iter().collect();
        if shown.is_empty() && !new.trim().is_empty() { s.push_str(&self.p.accent("Bob")); s.push(' '); s.push_str(new.trim_start()); }
        else if !shown.is_empty() || !new.trim().is_empty() { s.push_str(&new); }
        let kept = if shown.is_empty() && !new.trim().is_empty() { new.trim_start().to_string() } else { new };
        self.open = Some((i, if shown.is_empty() { kept } else { shown_c[..same].iter().collect::<String>() + &kept }));
        s
    }

    fn close(&mut self) -> String {
        let s = match &self.open { Some((_, t)) if !t.is_empty() && !t.ends_with('\n') => "\n".to_string(), _ => String::new() };
        self.open = None;
        s
    }

    // After each event: what to print.
    pub fn update(&mut self, chat: &Chat, event: &str) -> String {
        let mut s = String::new();
        if event == "done" {
            // The reply is finished: end its line. (Empty messages were tidied away, so the count starts again.)
            s += &self.close();
            self.printed = chat.msgs.len();
            return s;
        }
        if event == "approval-result" { return s; }
        let n = chat.msgs.len();
        while self.printed < n {
            let i = self.printed;
            let m = &chat.msgs[i];
            if m.kind == Kind::Bob {
                s += &self.stream(i, &m.text);
                if i + 1 == n && chat.busy { break; } // still being written
                s += &self.close();
            } else if m.kind != Kind::You {
                s += &self.close();
                s += &self.line(m);
            }
            self.printed = i + 1;
        }
        s
    }

    // The card waiting for an answer, if what you typed answers it: y / n, or the number of a choice.
    pub fn card_answer(&self, chat: &Chat, typed: &str) -> Option<(String, Value)> {
        let c = chat.msgs.iter().rev().filter_map(|m| m.card.as_ref()).find(|c| c.answer.is_none() && c.simple)?;
        let t = typed.trim().to_lowercase();
        if matches!(t.as_str(), "n" | "no") { return Some((c.id.clone(), json!({ "id": c.id, "allow": false }))); }
        if c.choices.is_empty() {
            if matches!(t.as_str(), "y" | "yes") { return Some((c.id.clone(), json!({ "id": c.id, "allow": true }))); }
            return None;
        }
        let k: usize = t.parse().ok()?;
        let pick = c.choices.get(k.checked_sub(1)?)?;
        Some((c.id.clone(), json!({ "id": c.id, "allow": true, "note": pick })))
    }

    pub fn answered(&self, chat: &mut Chat, id: &str, body: &Value) {
        let a = match (body.get("allow").and_then(|x| x.as_bool()), body.get("note").and_then(|x| x.as_str())) { (_, Some(n)) => n.to_string(), (Some(true), _) => "Allowed".into(), _ => "Not allowed".into() };
        println!("{}", self.p.dim(&format!("  {}", a)));
        if let Some(c) = chat.msgs.iter_mut().filter_map(|m| m.card.as_mut()).find(|c| c.id == id) { c.answer = Some(a); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(chat: &mut Chat, term: &mut Term, ev: Value) -> String {
        let t = ev["type"].as_str().unwrap().to_string();
        if chat.on_event(&ev) { term.update(chat, &t) } else { String::new() }
    }
    fn plain() -> Term { Term::new(Paint { on: false }) }

    #[test]
    fn words_stream_in_steps_get_lines_and_the_reply_ends_on_a_new_line() {
        let (mut c, mut t) = (Chat::new("main"), plain());
        c.said("hi"); t.caught_up(&c);
        let mut out = String::new();
        for ev in [json!({"type":"start","sessionId":"main","turnId":"a"}), json!({"type":"token","sessionId":"main","turnId":"a","text":"Hel"}),
                   json!({"type":"token","sessionId":"main","turnId":"a","text":"lo."}), json!({"type":"tool","sessionId":"main","turnId":"a","name":"web_search","summary":"Looking it up"}),
                   json!({"type":"token","sessionId":"main","turnId":"a","text":"Found it."}), json!({"type":"done","sessionId":"main","turnId":"a"})] {
            out += &run(&mut c, &mut t, ev);
        }
        assert_eq!(out, "Bob Hello.\n  - Looking it up\nBob Found it.\n");
    }

    #[test]
    fn taken_back_words_are_rubbed_out_on_the_same_line() {
        let (mut c, mut t) = (Chat::new("main"), plain());
        let mut out = String::new();
        out += &run(&mut c, &mut t, json!({"type":"start","sessionId":"main","turnId":"a"}));
        out += &run(&mut c, &mut t, json!({"type":"token","sessionId":"main","turnId":"a","text":"Sure ok"}));
        out += &run(&mut c, &mut t, json!({"type":"token-undo","sessionId":"main","turnId":"a","chars":2}));
        out += &run(&mut c, &mut t, json!({"type":"token","sessionId":"main","turnId":"a","text":"thing"}));
        assert_eq!(out, "Bob Sure ok\x08 \x08\x08 \x08thing");
    }

    #[test]
    fn other_chats_print_nothing() {
        let (mut c, mut t) = (Chat::new("main"), plain());
        assert_eq!(run(&mut c, &mut t, json!({"type":"token","sessionId":"ask-box","turnId":"x","text":"no"})), "");
    }

    #[test]
    fn cards_are_answered_with_y_n_or_a_number() {
        let (mut c, mut t) = (Chat::new("main"), plain());
        let shown = run(&mut c, &mut t, json!({"type":"approval","sessionId":"main","id":"a1","text":"Delete 3 files?"}));
        assert_eq!(shown, "? Delete 3 files?\n  y Allow  n Don't\n");
        assert_eq!(t.card_answer(&c, "y").unwrap().1, json!({"id":"a1","allow":true}));
        assert_eq!(t.card_answer(&c, "N").unwrap().1, json!({"id":"a1","allow":false}));
        assert!(t.card_answer(&c, "what files?").is_none(), "anything else goes to Bob as a message");
        run(&mut c, &mut t, json!({"type":"approval","sessionId":"main","id":"a2","text":"Which colour?","ask":{"choices":["Red","Blue"]}}));
        assert_eq!(t.card_answer(&c, "2").unwrap().1, json!({"id":"a2","allow":true,"note":"Blue"}));
        assert!(t.card_answer(&c, "3").is_none());
        let list = run(&mut c, &mut t, json!({"type":"approval","sessionId":"main","id":"a3","text":"Sort mail","items":[1]}));
        assert!(list.contains("/full"), "a card with a list goes to full Bob");
    }

    #[test]
    fn history_shows_the_last_few() {
        let mut c = Chat::new("main");
        c.load_history(&json!([{"role":"user","content":"a"},{"role":"assistant","content":"b"},{"role":"user","content":"c"}]));
        assert_eq!(plain().history(&c, 2), "Bob b\n> c\n");
    }
}
