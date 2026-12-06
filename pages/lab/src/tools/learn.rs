//! Experiments (Bob's public/lab-learn.js): three guided experiments on the model Bob has loaded right now:
//! tokenization, next-token probabilities, and sampling temperature with min_p and top_p. GET /api/lab/learn, then
//! POST /api/lab/learn/{tokens,next,try}. Nothing is saved unless you press Save on a result (POST /api/lab/save).
use crate::kit::{self, Group, Net, Tool};
use crate::tools::overview::parts::{token_chip, Save};
use egui::{RichText, Ui};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, button, heading, Kind};
use serde_json::{json, Value};

pub const TOKEN_START: &str = "Bob's favourite cheese is Wensleydale, obviously.";
pub const WORD_START: &str = "The best thing about living by the sea is";
pub const MAX_STEPS: u32 = 12;

/// A probability as a percent with one decimal.
pub fn pct(x: f64) -> String { format!("{}%", (x * 1000.0).round() / 10.0) }
/// A token's text made visible: a leading space as "_", a line break as "\n", nothing as "(empty)".
pub fn shown(t: &str) -> String {
    if t.is_empty() { return "(empty)".into(); }
    let t = if let Some(rest) = t.strip_prefix(' ') { format!("_{}", rest) } else { t.to_string() };
    t.replace('\n', "\\n")
}

/// What the result means, one line each (Bob's "what you just saw", in the software's voice).
pub fn saw_tokens(out: &Value) -> String {
    let toks = kit::arr(out, "tokens");
    if toks.is_empty() { return String::new(); }
    if toks.iter().any(|t| kit::b(t, "partial")) { return "Some pieces are only part of a character. Emoji and other scripts take several tokens each, so they use more context than the same length of English.".into(); }
    if kit::n(out, "characters") / toks.len() as f64 >= 4.5 { "Common English words often fit in one token each, so this text is cheap.".into() }
    else { "A token is about three quarters of a word in English and less in other languages, which is why those use more context.".into() }
}
pub fn saw_next(top: &[Value]) -> String {
    let best = top.first().map(|x| kit::n(x, "odds")).unwrap_or(0.0);
    if best >= 0.6 { "The model was nearly certain: one token holds most of the probability.".into() }
    else if best < 0.15 { "No token holds much probability here, so sampling could go many ways.".into() }
    else { "Each token is sampled from this distribution. The weights come from training; nothing is looked up.".into() }
}
pub fn saw_temperature(t: f64) -> String {
    if t < 0.3 { "At this temperature the most likely token wins almost every time, so the three outputs are the same or nearly. Good for facts and code.".into() }
    else if t <= 1.0 { "The usual range: mostly likely tokens, with a little variation.".into() }
    else if t <= 1.5 { "The distribution is flattened, so output wanders. Useful for brainstorming, less for accuracy.".into() }
    else { "At this temperature unlikely tokens are picked often and the text falls apart.".into() }
}

#[derive(Default)]
pub struct Tok { pub text: String, pub out: Value }
#[derive(Default)]
pub struct Next { pub start: String, pub text: String, pub top: Vec<Value>, pub steps: u32 }
pub struct Temp { pub start: String, pub temperature: f64, pub min_p: f64, pub top_p: f64, pub out: Value }

pub struct Learn {
    /// GET /api/lab/learn: `{ on, ready, why, wake, busy, brain, ctx, cards }`.
    pub view: Value,
    pub msg: String,
    pub tok: Tok,
    pub nx: Next,
    pub tp: Temp,
    pub saves: [Save; 3],
}

impl Default for Learn {
    fn default() -> Self {
        Learn { view: Value::Null, msg: String::new(), tok: Tok { text: TOKEN_START.into(), out: Value::Null },
            nx: Next { start: WORD_START.into(), text: WORD_START.into(), ..Default::default() },
            tp: Temp { start: WORD_START.into(), temperature: 0.8, min_p: 0.0, top_p: 1.0, out: Value::Null }, saves: Default::default() }
    }
}

const SAVE_KEYS: [&str; 3] = ["learn-tokens", "learn-next", "learn-temperature"];

impl Learn {
    pub fn refresh(&mut self, net: &mut Net) { net.get("view", "/api/lab/learn"); }
    pub fn split(&mut self, net: &mut Net) { self.msg.clear(); net.post("tokens", "/api/lab/learn/tokens", json!({ "text": self.tok.text })); }
    /// Show the distribution for the start of the sentence (starts the walk again).
    pub fn odds(&mut self, net: &mut Net) { self.msg.clear(); self.nx.text = self.nx.start.clone(); self.nx.steps = 0; net.post("next", "/api/lab/learn/next", json!({ "text": self.nx.text })); }
    /// Append a chosen token and show the next distribution.
    pub fn pick(&mut self, net: &mut Net, token: &str) { self.nx.text.push_str(token); self.nx.steps += 1; net.post("next", "/api/lab/learn/next", json!({ "text": self.nx.text })); }
    /// Let the model sample the next token (its `picked`), then show the distribution after it.
    pub fn let_model(&mut self, net: &mut Net) { net.post("letme", "/api/lab/learn/next", json!({ "text": self.nx.text })); }
    pub fn reset_next(&mut self) { self.nx.top.clear(); self.nx.steps = 0; self.nx.text = self.nx.start.clone(); }
    pub fn write_three(&mut self, net: &mut Net) {
        self.msg.clear();
        net.post("try", "/api/lab/learn/try", json!({ "text": self.tp.start, "temperature": self.tp.temperature, "minP": self.tp.min_p, "topP": self.tp.top_p }));
    }
    /// Each card's result as `{ title, head, rows, note }` for Save.
    pub fn table_of(&self, k: usize) -> Value {
        let brain = kit::s(&self.view, "brain");
        match k {
            0 => json!({ "title": "Tokenization", "head": ["Token", "Token id"], "rows": kit::arr(&self.tok.out, "tokens").iter().map(|t| json!([shown(kit::s(t, "text")), t["id"]])).collect::<Vec<_>>(), "note": format!("{}: {} characters, {} tokens.", brain, kit::num_text(&self.tok.out["characters"]), kit::arr(&self.tok.out, "tokens").len()) }),
            1 => json!({ "title": "Next-token probabilities", "head": ["Next token", "Probability"], "rows": self.nx.top.iter().map(|x| json!([shown(kit::s(x, "token")), pct(kit::n(x, "odds"))])).collect::<Vec<_>>(), "note": format!("{}, after: {}", brain, self.nx.text) }),
            _ => json!({ "title": format!("Temperature {}", self.tp.temperature), "head": ["Try", "Output"], "rows": kit::arr(&self.tp.out, "tries").iter().enumerate().map(|(i, t)| json!([format!("Try {}", i + 1), format!("{}{}", self.tp.start, kit::s(t, "text"))])).collect::<Vec<_>>(), "note": format!("{}, min_p {}, top_p {}.", brain, self.tp.min_p, self.tp.top_p) }),
        }
    }
    pub fn save(&mut self, net: &mut Net, k: usize) { let t = self.table_of(k); self.saves[k].send(net, &format!("save{}", k), &t); }

    fn save_box(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value, k: usize) {
        let busy = net.busy(&format!("save{}", k));
        if self.saves[k].show(ui, SAVE_KEYS[k], kit::s(lab, "hardware"), busy) { self.save(net, k); }
    }

    fn odds_list(ui: &mut Ui, top: &[Value], pickable: bool) -> Option<String> {
        let mut picked = None;
        let t = widgets::theme(ui);
        for x in top {
            let tok = kit::s(x, "token");
            let p = kit::n(x, "odds");
            ui.horizontal(|ui| {
                let label = format!("{}  {}", shown(tok), pct(p));
                if pickable { if ui.button(RichText::new(label).monospace()).on_hover_text("Choose this token").clicked() { picked = Some(tok.to_string()); } }
                else { ui.label(RichText::new(label).monospace()); }
                let (r, _) = ui.allocate_exact_size(egui::vec2(160.0, 6.0), egui::Sense::hover());
                ui.painter().rect_filled(r, egui::CornerRadius::same(2), t.surface2);
                let mut f = r; f.set_width(r.width() * p.clamp(0.0, 1.0) as f32);
                ui.painter().rect_filled(f, egui::CornerRadius::same(2), t.accent);
            });
        }
        picked
    }

    fn tokens_card(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        heading(ui, "Tokenization");
        kit::muted(ui, "The model reads tokens, not letters or words. See how it splits your text: try a long word, a number, an emoji or another language.");
        ui.add(egui::TextEdit::multiline(&mut self.tok.text).desired_rows(2).char_limit(2000).desired_width(f32::INFINITY));
        ui.horizontal_wrapped(|ui| {
            let busy = net.busy("tokens");
            if kit::act(ui, Kind::Primary, if busy { "Splitting..." } else { "Split it" }, busy) { self.split(net); }
            kit::muted(ui, "Try: antidisestablishmentarianism, 1234567, Je ne parle pas francais");
        });
        let out = self.tok.out.clone();
        if out.is_object() {
            let toks = kit::arr(&out, "tokens");
            ui.horizontal_wrapped(|ui| {
                for tk in toks {
                    token_chip(ui, &shown(kit::s(tk, "text")), &kit::num_text(&tk["id"]), kit::b(tk, "partial"));
                }
            });
            let per = if toks.is_empty() { String::new() } else { format!(" (about {} characters a token)", ((kit::n(&out, "characters") / toks.len() as f64) * 10.0).round() / 10.0) };
            ui.label(format!("{} characters, {} token{}{}.", kit::num_text(&out["characters"]), toks.len(), if toks.len() == 1 { "" } else { "s" }, per));
            let s = saw_tokens(&out); if !s.is_empty() { kit::muted(ui, &s); }
            self.save_box(ui, net, lab, 0);
        }
    }

    fn next_card(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        heading(ui, "Next-token probabilities");
        kit::muted(ui, "Every token comes from a probability distribution over the vocabulary. Here are the top ten for the text below. Pick one to append it, or let the model sample.");
        let busy = net.busy("next") || net.busy("letme");
        ui.add_enabled_ui(self.nx.top.is_empty(), |ui| {
            if ui.add(egui::TextEdit::singleline(&mut self.nx.start).char_limit(300).desired_width(f32::INFINITY)).changed() { self.nx.text = self.nx.start.clone(); }
        });
        if self.nx.top.is_empty() {
            if kit::act(ui, Kind::Primary, if busy { "Looking..." } else { "Show the probabilities" }, busy) { self.odds(net); }
            return;
        }
        kit::mono(ui, &format!("{}|", self.nx.text));
        let top = self.nx.top.clone();
        if let Some(tok) = Self::odds_list(ui, &top, self.nx.steps < MAX_STEPS && !busy) { self.pick(net, &tok); }
        ui.horizontal_wrapped(|ui| {
            if self.nx.steps < MAX_STEPS {
                if kit::act(ui, Kind::Primary, "Let the model choose", busy) { self.let_model(net); }
                kit::muted(ui, &format!("or pick a token above, step {} of {}", self.nx.steps + 1, MAX_STEPS));
            } else { kit::muted(ui, "That is twelve tokens. Start again to try another sentence."); }
            if button(ui, Kind::Ghost, None, "Start again").clicked() { self.reset_next(); }
        });
        kit::muted(ui, &saw_next(&top));
        self.save_box(ui, net, lab, 1);
    }

    fn temperature_card(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        heading(ui, "Sampling temperature");
        kit::muted(ui, "Temperature reshapes the distribution before sampling. Low makes the likeliest token even likelier; high flattens it so unlikely tokens get a turn. The model writes the same start three times.");
        ui.horizontal(|ui| {
            ui.label("Temperature");
            ui.add(egui::Slider::new(&mut self.tp.temperature, 0.0..=2.0).step_by(0.1));
            let t = self.tp.temperature;
            kit::muted(ui, if t < 0.3 { "near-greedy" } else if t <= 1.0 { "typical" } else if t <= 1.5 { "high" } else { "very high" });
        });
        kit::fold(ui, "learn-knobs", "More samplers", |ui| {
            ui.horizontal(|ui| { ui.label("min_p"); ui.add(egui::Slider::new(&mut self.tp.min_p, 0.0..=0.5).step_by(0.05)); });
            kit::muted(ui, "Drops any token with less than this share of the top token's probability. 0 keeps them all.");
            ui.horizontal(|ui| { ui.label("top_p"); ui.add(egui::Slider::new(&mut self.tp.top_p, 0.5..=1.0).step_by(0.05)); });
            kit::muted(ui, "Keeps only the likeliest tokens that add up to this much probability. 1 keeps them all.");
        });
        ui.horizontal(|ui| { ui.label("Prompt"); ui.add(egui::TextEdit::singleline(&mut self.tp.start).char_limit(300).desired_width(f32::INFINITY)); });
        let busy = net.busy("try");
        if kit::act(ui, Kind::Primary, if busy { "Writing..." } else { "Write it three times" }, busy) { self.write_three(net); }
        let out = self.tp.out.clone();
        if out.is_object() {
            for (i, t) in kit::arr(&out, "tries").iter().enumerate() {
                kit::card(ui, |ui| {
                    kit::muted(ui, &format!("Try {}, {} s", i + 1, kit::num_text(&t["seconds"])));
                    ui.label(format!("{}{}", self.tp.start, kit::s(t, "text")));
                });
            }
            kit::muted(ui, "Probabilities for the first token at this setting:");
            Self::odds_list(ui, kit::arr(&out, "top"), false);
            kit::muted(ui, &saw_temperature(self.tp.temperature));
            self.save_box(ui, net, lab, 2);
        }
    }

    fn failed(&mut self, e: String, net: &mut Net) {
        if e.contains("No brain is loaded") || e.contains("answering in the chat") { self.refresh(net); }
        self.msg = e;
    }
}

impl Tool for Learn {
    fn id(&self) -> &'static str { "learn" }
    fn title(&self) -> &'static str { "Experiments" }
    fn group(&self) -> Group { Group::Learn }
    fn icon(&self) -> &'static str { "thought" }
    fn load(&mut self, net: &mut Net) { self.refresh(net); }
    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        let r = kit::settle(r);
        match (tag, r) {
            ("view", Ok(v)) => { self.view = v; self.msg.clear(); }
            ("tokens", Ok(v)) => self.tok.out = v,
            ("next", Ok(v)) => self.nx.top = kit::arr(&v, "top").to_vec(),
            ("letme", Ok(v)) => { let w = kit::s(&v, "picked").to_string(); self.pick(net, &w); }
            ("try", Ok(v)) => self.tp.out = v,
            (t, r) if t.starts_with("save") => { let k = t[4..].parse::<usize>().unwrap_or(0).min(2); self.saves[k].reply(r); }
            (_, Err(e)) => self.failed(e, net),
            _ => {}
        }
    }
    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        if self.view.is_null() { kit::error(ui, &self.msg); kit::muted(ui, if net.busy("view") { "Loading..." } else { "" }); return; }
        if kit::b(&self.view, "ready") {
            kit::title(ui, "Experiments", &format!("These run on the model Bob has loaded: {}. Nothing here changes how it answers in the chat, and nothing is saved.", kit::s(&self.view, "brain")));
        } else {
            kit::title(ui, "Experiments", "");
            kit::card(ui, |ui| {
                ui.label(kit::s(&self.view, "why"));
                ui.horizontal(|ui| {
                    if kit::b(&self.view, "wake") && button(ui, Kind::Secondary, None, "Open Chat").clicked() { net.cx.go_to = Some("chat"); }
                    if kit::s(&self.view, "why").contains("Settings, Engines") && button(ui, Kind::Secondary, None, "Open Settings").clicked() { net.cx.go_to = Some("settings"); }
                    if kit::act(ui, Kind::Ghost, "Check again", net.busy("view")) { self.refresh(net); }
                });
            });
        }
        kit::error(ui, &self.msg);
        if !kit::b(&self.view, "ready") { return; }
        self.tokens_card(ui, net, lab);
        ui.add_space(SPACE[2]);
        self.next_card(ui, net, lab);
        ui.add_space(SPACE[2]);
        self.temperature_card(ui, net, lab);
    }
}
