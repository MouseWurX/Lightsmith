//! MoE router tracing (Bob's Lab, Playground: Peek inside, public/lab-peek.js). A map of a mixture-of-experts model,
//! layers across and experts down, one cell per expert: shaded by how much of the work it carries (from the usage
//! counts), or lit up by a traced question as the engine reports which experts it routed every token to. A slider
//! steps token by token; the last two questions can be compared; the tally feeds "Cut these out" (the Model builder,
//! with a keep file) and the Forge. For a model whose router has a bias, unused experts can be switched off in place.
use crate::kit::{self, Group, Net, Tool};
use crate::tools::watch::draw::{self, Cell};
use egui::RichText;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, Kind, Status};
use serde_json::{json, Value};
use std::collections::HashSet;

/// Per-layer counts, as the brain sends them (`null` for a layer without experts).
pub type Counts = Vec<Option<Vec<f64>>>;

pub fn counts_of(v: &Value) -> Counts {
    v.as_array().map(|a| a.iter().map(|row| row.as_array().map(|r| r.iter().map(|x| x.as_f64().unwrap_or(0.0)).collect())).collect()).unwrap_or_default()
}

/// Per-layer expert ids (`lit`, or one token's `layers`).
pub fn ids_of(v: &Value) -> Vec<Vec<usize>> {
    v.as_array().map(|a| a.iter().map(|row| row.as_array().map(|r| r.iter().filter_map(|x| x.as_u64().map(|n| n as usize)).collect()).unwrap_or_default()).collect()).unwrap_or_default()
}

/// One token's picks as a map: 1 for each expert picked, on rows as wide as the question's counts.
pub fn word_counts(counts: &Counts, layers: &[Vec<usize>]) -> Counts {
    counts.iter().enumerate().map(|(li, row)| row.as_ref().map(|r| { let mut out = vec![0.0; r.len()]; for &e in layers.get(li).map(|v| v.as_slice()).unwrap_or(&[]) { if e < out.len() { out[e] = 1.0; } } out })).collect()
}

/// The experts both questions used, as a map.
pub fn overlap_counts(a: &[Vec<usize>], b: &[Vec<usize>], layers: usize) -> Counts {
    (0..layers).map(|li| {
        let (sa, sb) = (a.get(li).cloned().unwrap_or_default(), b.get(li).cloned().unwrap_or_default());
        let width = sa.iter().chain(sb.iter()).copied().max().map(|m| m + 1).unwrap_or(1);
        let set: HashSet<usize> = sa.into_iter().collect();
        let mut row = vec![0.0; width];
        for e in sb { if set.contains(&e) { row[e] = 1.0; } }
        Some(row)
    }).collect()
}

/// How alike two questions' lit sets are: experts used by both over experts used by either, in percent (one decimal).
pub fn overlap_pct(a: &[Vec<usize>], b: &[Vec<usize>]) -> f64 {
    let (mut both, mut either) = (0usize, 0usize);
    for li in 0..a.len().max(b.len()) {
        let sa: HashSet<usize> = a.get(li).cloned().unwrap_or_default().into_iter().collect();
        let sb: HashSet<usize> = b.get(li).cloned().unwrap_or_default().into_iter().collect();
        for e in &sa { either += 1; if sb.contains(e) { both += 1; } }
        for e in &sb { if !sa.contains(e) { either += 1; } }
    }
    if either == 0 { 0.0 } else { (1000.0 * both as f64 / either as f64).round() / 10.0 }
}

/// One line per layer, so the map never relies on colour alone.
pub fn layer_lines(counts: &Counts) -> Vec<String> {
    counts.iter().enumerate().filter_map(|(li, row)| {
        let row = row.as_ref()?;
        let used = row.iter().filter(|x| **x > 0.0).count();
        let mut top: Vec<(f64, usize)> = row.iter().enumerate().filter(|(_, x)| **x > 0.0).map(|(e, x)| (*x, e)).collect();
        top.sort_by(|p, q| q.0.partial_cmp(&p.0).unwrap_or(std::cmp::Ordering::Equal).then(p.1.cmp(&q.1)));
        let top: Vec<String> = top.into_iter().take(3).map(|(_, e)| e.to_string()).collect();
        let mut s = format!("Layer {}: {} of {} used", li, used, row.len());
        if !top.is_empty() { s.push_str(&format!(", mostly {}", top.join(", "))); }
        if row.len() > used { s.push_str(&format!(", {} never", row.len() - used)); }
        s.push('.');
        Some(s)
    }).collect()
}

/// The brain's own word for an "ask first" answer: unload the loaded model before continuing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unload { pub names: Vec<String>, pub flag: bool }

pub struct Peek {
    pub brain: String,
    /// The `/api/lab/peek` answer for the picked model.
    pub data: Value,
    /// What the map shows: "total", a thing's index, or "live" (the last question).
    pub thing: String,
    pub question: String,
    /// The last few traced questions (each answer with its `question`), newest last.
    pub asks: Vec<Value>,
    pub msg: String,
    pub ask_unload: Option<Unload>,
    pub tally: bool,
    pub show_cold: bool,
    /// -1 for the whole answer, or a token index.
    pub scrub: i64,
    pub compare: bool,
    pub switch_ask: Option<Unload>,
    pub per_word: String,
    pub per_word_saved: String,
    /// The keep file "Cut these out" made: `{ brain, file, experts }`, for the Model builder.
    pub cut: Option<Value>,
    asking_off: bool,
    asking_q: String,
    switching_back: bool,
}

impl Default for Peek {
    fn default() -> Self {
        Peek {
            brain: String::new(), data: Value::Null, thing: "total".into(), question: "Write a haiku about rain, then explain what a prime number is.".into(), asks: vec![], msg: String::new(),
            ask_unload: None, tally: false, show_cold: false, scrub: -1, compare: false, switch_ask: None, per_word: String::new(), per_word_saved: String::new(), cut: None,
            asking_off: false, asking_q: String::new(), switching_back: false,
        }
    }
}

const MAX_ASKS: usize = 6;

impl Peek {
    fn cur(&self) -> Option<&Value> { self.asks.last() }

    /// Picks a model and reads its map (`POST /api/lab/peek { brain }`).
    pub fn pick_brain(&mut self, net: &mut Net, id: &str) {
        self.brain = id.to_string(); self.asks.clear(); self.thing = "total".into(); self.scrub = -1; self.compare = false; self.msg.clear(); self.cut = None;
        self.data = Value::Null;
        self.read(net);
    }

    fn read(&mut self, net: &mut Net) { if !self.brain.is_empty() { net.post("load", "/api/lab/peek", json!({ "brain": self.brain })); } }

    /// Traces the question. `off`: only the experts the last question lit stay on. `unload`: the person agreed to
    /// unload the model that holds the graphics card.
    pub fn ask(&mut self, net: &mut Net, off: bool, unload: bool) {
        self.msg.clear(); self.per_word_saved.clear();
        let off = off || (unload && self.ask_unload.as_ref().is_some_and(|u| u.flag));
        let mut body = json!({ "brain": self.brain, "question": self.question, "tally": self.tally, "unload": unload });
        let pw = self.per_word.trim();
        if !pw.is_empty() { body["perWord"] = json!(pw); }
        if off { if let Some(c) = self.cur() { body["maskCounts"] = c["counts"].clone(); } }
        self.asking_off = off; self.asking_q = self.question.clone();
        net.post("ask", "/api/lab/peek/ask", body);
    }

    pub fn no_unload(&mut self) { self.ask_unload = None; }
    pub fn clear(&mut self) { self.asks.clear(); self.thing = "total".into(); self.scrub = -1; self.compare = false; }

    /// The counts the map shows now.
    pub fn shown(&self) -> Option<Counts> {
        if self.thing == "live" {
            if let Some(live) = self.cur() {
                let counts = counts_of(&live["counts"]);
                if self.scrub >= 0 {
                    if let Some(w) = live["words"].get(self.scrub as usize) { return Some(word_counts(&counts, &ids_of(&w["layers"]))); }
                }
                return Some(counts);
            }
        }
        if !kit::b(&self.data, "have") { return None; }
        if self.thing == "total" { return Some(counts_of(&self.data["total"])); }
        let i: usize = self.thing.parse().unwrap_or(usize::MAX);
        Some(match self.data["things"].get(i) { Some(t) => counts_of(&t["counts"]), None => counts_of(&self.data["total"]) })
    }

    fn uses_live(&self) -> bool { self.thing == "live" && self.cur().is_some() }

    /// Cut these out: a keep file from the tally (or from the last question's lit experts), then the Model builder.
    pub fn cut_out(&mut self, net: &mut Net) {
        self.msg.clear();
        let mut body = json!({ "brain": self.brain });
        if self.uses_live() { body["counts"] = self.cur().unwrap()["counts"].clone(); }
        net.post("keep", "/api/lab/peek/keep", body);
    }

    /// Send to the Forge: the tally's keep file is listed there for a Forge plan.
    pub fn to_forge(&mut self, net: &mut Net) { net.open = Some("forge"); }

    /// Switches the unused experts off in the model file (router-bias models), or all back on with `back`.
    pub fn switch_experts(&mut self, net: &mut Net, back: bool, unload: bool) {
        self.msg.clear();
        let back = back || (unload && self.switch_ask.as_ref().is_some_and(|u| u.flag));
        let mut body = json!({ "brain": self.brain, "back": back, "unload": unload });
        if !back && self.uses_live() { body["counts"] = self.cur().unwrap()["counts"].clone(); }
        self.switching_back = back;
        net.post("switch", "/api/lab/peek/switch", body);
    }

    pub fn no_switch_unload(&mut self) { self.switch_ask = None; }

    /// Saves the last question's experts-per-token setting for chats with this model.
    pub fn use_per_word(&mut self, net: &mut Net) {
        let Some(live) = self.cur() else { return };
        let mut per = serde_json::Map::new(); per.insert(self.brain.clone(), live["perWord"].clone());
        net.post("perword", "/api/settings", json!({ "speed": { "expertsPerWord": Value::Object(per) } }));
    }

    fn brains(lab: &Value) -> Vec<(String, String)> {
        kit::arr(lab, "brains").iter().filter(|b| kit::n(&b["facts"], "experts") > 0.0).map(|b| {
            let f = &b["facts"]; let layers = if kit::n(f, "engineLayers") > 0.0 { kit::n(f, "engineLayers") } else { kit::n(f, "layers") };
            (kit::s(b, "id").to_string(), format!("{} - {} experts, {} layers", kit::s(b, "name"), kit::n(f, "experts"), layers))
        }).collect()
    }

    fn draw_map(ui: &mut egui::Ui, counts: &Counts) {
        let t = widgets::theme(ui);
        let experts = counts.iter().filter_map(|r| r.as_ref().map(|r| r.len())).max().unwrap_or(1).max(1);
        let maxes: Vec<f64> = counts.iter().map(|r| r.as_ref().map(|r| r.iter().copied().fold(1.0, f64::max)).unwrap_or(1.0)).collect();
        draw::map(ui, counts.len(), experts, 600.0, |l, e| {
            let Some(row) = counts[l].as_ref() else { return Cell::default() };
            let Some(&v) = row.get(e) else { return Cell::default() };
            if v <= 0.0 { return Cell { outline: Some(t.border), ..Default::default() }; }
            Cell { fill: Some(draw::lerp(t.surface, t.accent, (0.25 + 0.75 * v / maxes[l]) as f32)), ..Default::default() }
        });
    }

    fn live_ui(&mut self, ui: &mut egui::Ui, net: &mut Net, lab: &Value) {
        let d = &self.data;
        if !kit::b(&d["live"], "ok") {
            kit::card(ui, |ui| {
                ui.horizontal(|ui| { ui.label(widgets::strong("Trace a question", BODY)); badge(ui, Status::Off, "Not available"); });
                kit::muted(ui, kit::s(&d["live"], "why"));
            });
            return;
        }
        let busy = net.busy("ask");
        let own = kit::arr(lab, "brains").iter().find(|b| kit::s(b, "id") == self.brain).map(|b| kit::num_text(&b["facts"]["used"])).filter(|x| x != "-").unwrap_or_default();
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Which experts did the model use for this question?", BODY));
            kit::muted(ui, "Your question");
            ui.add(egui::TextEdit::multiline(&mut self.question).char_limit(500).desired_rows(2).desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                ui.label("Experts per token");
                badge(ui, Status::Warn, "Experimental");
                ui.add(egui::TextEdit::singleline(&mut self.per_word).desired_width(90.0).hint_text(if own.is_empty() { "its own".to_string() } else { format!("its own {}", own) }));
            });
            kit::muted(ui, &format!("How many experts the router picks per token, for this question only. Leave empty for the model's own{}. One number, or one per layer separated by commas. Nothing is reloaded and the model file is not changed.", if own.is_empty() { String::new() } else { format!(" ({})", own) }));
            ui.checkbox(&mut self.tally, "Add to the running tally");
            kit::muted(ui, "Adds each traced answer to this model's usage counts, so \"never used\" covers everything you ask.");
            if let Some(u) = self.ask_unload.clone() {
                kit::card(ui, |ui| {
                    ui.label(widgets::strong("A model is loaded on the graphics card", BODY));
                    kit::muted(ui, &format!("{} is loaded. Tracing needs the graphics card, so it is unloaded first; it loads again with your next chat.", u.names.join(", ")));
                    ui.horizontal(|ui| {
                        if kit::act(ui, Kind::Primary, "Unload and ask", busy) { self.ask(net, false, true); }
                        if kit::act(ui, Kind::Ghost, "Not now", false) { self.no_unload(); }
                    });
                });
            }
            ui.horizontal_wrapped(|ui| {
                let label = if busy { "Asking..." } else if self.asks.is_empty() { "Ask" } else { "Ask another" };
                if kit::act(ui, Kind::Primary, label, busy || self.question.trim().is_empty()) { self.ask(net, false, false); }
                if self.cur().is_some() && kit::act(ui, Kind::Secondary, "Keep only these experts and ask again", busy) { self.ask(net, true, false); }
                if self.asks.len() >= 2 && kit::act(ui, Kind::Secondary, if self.compare { "Hide the comparison" } else { "Compare the last two" }, false) { self.compare = !self.compare; }
                if self.cur().is_some() && kit::act(ui, Kind::Ghost, "Clear", false) { self.clear(); }
            });
            if let Some(live) = self.cur().cloned() {
                widgets::divider(ui);
                ui.label(widgets::strong(&format!("\"{}\"", kit::s(&live, "question")), BODY));
                if kit::b(&live, "masked") { kit::muted(ui, "Asked with only the experts lit last time switched on."); }
                let ans = kit::s(&live, "answer");
                ui.label(if ans.is_empty() { RichText::new("(no answer)").color(widgets::theme(ui).muted) } else { RichText::new(ans) });
                if !live["perWord"].is_null() {
                    let pw = match &live["perWord"] { Value::Array(a) => a.iter().map(kit::num_text).collect::<Vec<_>>().join(", "), o => kit::num_text(o) };
                    let guess = kit::s(&live, "perWordGuess");
                    ui.horizontal_wrapped(|ui| {
                        kit::muted(ui, &format!("Asked with {} experts per token instead of {}{}.", pw, kit::num_text(&live["ownPerWord"]), if guess.is_empty() { String::new() } else { format!("; {}", guess) }));
                        if kit::act(ui, Kind::Ghost, "Use for chats", net.busy("perword")) { self.use_per_word(net); }
                        if !self.per_word_saved.is_empty() { kit::muted(ui, &self.per_word_saved); }
                    });
                }
                let words = kit::arr(&live, "words");
                let mut line = format!("{} tokens; {} experts lit, {}% of the model.", words.len(), kit::num_text(&live["used"]), kit::num_text(&live["share"]));
                if kit::n(&live, "tps") > 0.0 { line.push_str(&format!(" {} tokens per second.", kit::num_text(&live["tps"]))); }
                if live["tallied"].is_object() { line.push_str(&format!(" Tally so far: {} tokens.", kit::num_text(&live["tallied"]["tokens"]))); }
                line.push_str(" Experts specialise by token pattern more than by topic, so most questions light up a similar set.");
                kit::muted(ui, &line);
                if !words.is_empty() {
                    ui.horizontal(|ui| {
                        ui.label("Token by token");
                        ui.add(egui::Slider::new(&mut self.scrub, -1..=(words.len() as i64 - 1)).show_value(false));
                    });
                    let say = if self.scrub < 0 { "The whole answer.".to_string() } else {
                        let w = &words[self.scrub as usize];
                        let n: usize = ids_of(&w["layers"]).iter().map(|l| l.len()).sum();
                        format!("Token {} of {}: \"{}\", {} experts.", self.scrub + 1, words.len(), kit::s(w, "text"), n)
                    };
                    kit::muted(ui, &say);
                }
                if self.compare && self.asks.len() >= 2 { self.compare_ui(ui); }
            }
        });
    }

    fn compare_ui(&self, ui: &mut egui::Ui) {
        let (a, b) = (&self.asks[self.asks.len() - 2], &self.asks[self.asks.len() - 1]);
        let (la, lb) = (ids_of(&a["lit"]), ids_of(&b["lit"]));
        let layers = counts_of(&b["counts"]).len().max(la.len()).max(lb.len());
        let both = overlap_counts(&la, &lb, layers);
        ui.columns(3, |cols| {
            kit::muted(&mut cols[0], &format!("\"{}\"", kit::s(a, "question"))); Self::draw_map(&mut cols[0], &counts_of(&a["counts"]));
            kit::muted(&mut cols[1], &format!("\"{}\"", kit::s(b, "question"))); Self::draw_map(&mut cols[1], &counts_of(&b["counts"]));
            kit::muted(&mut cols[2], "Both"); Self::draw_map(&mut cols[2], &both);
        });
        ui.label(widgets::strong(&format!("These two used {}% of the same experts.", overlap_pct(&la, &lb)), BODY));
        kit::muted(ui, "This is usually high: experts specialise by token pattern more than by topic.");
    }

    fn switch_ui(&mut self, ui: &mut egui::Ui, net: &mut Net) {
        let sw = self.data["switch"].clone();
        if !kit::b(&sw, "can") { return; }
        let st = &sw["state"];
        let busy = net.busy("switch");
        kit::card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(widgets::strong("Switch off unused experts", BODY));
                if st.is_object() { badge(ui, Status::Warn, &format!("{} switched off", kit::num_text(&st["off"]))); }
            });
            kit::muted(ui, "This model's router has a bias, so experts can be switched off without pruning: the router never picks them again, in any engine, and unpicked experts are never read. Only a few kilobytes of the file change, and Switch all back on restores it exactly. The file stays the same size; Cut these out is what makes it smaller.");
            if let Some(u) = self.switch_ask.clone() {
                kit::card(ui, |ui| {
                    ui.label(widgets::strong("A model is loaded", BODY));
                    kit::muted(ui, &format!("{} is loaded. The model file changes, so it is unloaded first; it loads again with your next chat.", u.names.join(", ")));
                    ui.horizontal(|ui| {
                        if kit::act(ui, Kind::Primary, "Unload and continue", busy) { self.switch_experts(net, false, true); }
                        if kit::act(ui, Kind::Ghost, "Not now", false) { self.no_switch_unload(); }
                    });
                });
            }
            ui.horizontal(|ui| {
                if kit::act(ui, Kind::Primary, if st.is_object() { "Switch off these instead" } else { "Switch off unused experts" }, busy) { self.switch_experts(net, false, false); }
                if st.is_object() && kit::act(ui, Kind::Secondary, "Switch all back on", busy) { self.switch_experts(net, true, false); }
            });
            kit::muted(ui, if self.uses_live() { "It keeps the same experts as Cut these out: the ones the last question lit." } else { "It keeps the same experts as Cut these out: the ones in the tally." });
        });
    }
}

fn names(v: &Value) -> Vec<String> { kit::strs(v, "names") }

impl Tool for Peek {
    fn id(&self) -> &'static str { "peek" }
    fn title(&self) -> &'static str { "MoE router tracing" }
    fn group(&self) -> Group { Group::Inside }
    fn icon(&self) -> &'static str { "research" }

    fn load(&mut self, net: &mut Net) { self.read(net); }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        let r = kit::settle(r);
        match tag {
            "load" => match r { Ok(v) => { if kit::s(&v, "brain") == self.brain || v.get("brain").is_none() { self.data = v; } } Err(e) => self.msg = e },
            "ask" => match r {
                Ok(v) if kit::b(&v, "needUnload") => { self.ask_unload = Some(Unload { names: names(&v), flag: self.asking_off }); }
                Ok(mut v) => {
                    self.ask_unload = None;
                    v["question"] = json!(self.asking_q);
                    self.asks.push(v); if self.asks.len() > MAX_ASKS { self.asks.remove(0); }
                    self.thing = "live".into(); self.scrub = -1;
                    if self.tally { self.read(net); }
                }
                Err(e) => { self.msg = e; self.read(net); }
            },
            "keep" => match r {
                Ok(v) => {
                    let cut = json!({ "brain": self.brain, "file": v["file"], "experts": v["experts"] });
                    net.status(format!("Keep file ready with {} experts per layer. Opening the Model builder.", kit::num_text(&v["experts"])));
                    self.cut = Some(cut.clone());
                    net.hand("build", json!({ "kind": "cut", "cut": cut }));
                }
                Err(e) => { self.msg = e; self.read(net); }
            },
            "switch" => match r {
                Ok(v) if kit::b(&v, "needUnload") => { self.switch_ask = Some(Unload { names: names(&v), flag: self.switching_back }); }
                Ok(v) => { self.switch_ask = None; if self.data.is_object() { self.data["switch"] = v["switch"].clone(); } }
                Err(e) => { self.switch_ask = None; self.msg = e; }
            },
            "perword" => match r {
                Ok(_) => self.per_word_saved = "Saved. Chats with this model use it from the next answer, without a reload.".into(),
                Err(e) => self.msg = e,
            },
            _ => {}
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, net: &mut Net, lab: &Value) {
        kit::muted(ui, "Which experts a mixture-of-experts model uses: layers across, experts down. Brighter cells carry more of the work; outlined cells did none. Trace a question below to light up the experts the router picks, token by token.");
        ui.add_space(SPACE[1]);
        let list = Self::brains(lab);
        if list.is_empty() {
            kit::muted(ui, "No mixture-of-experts model is installed. Download one with \"experts\" or \"A3B\" in its name from Models.");
        } else {
            ui.horizontal(|ui| {
                ui.label("Model");
                let mut pick = self.brain.clone();
                if kit::pick(ui, "peek-brain", &mut pick, &list, "(pick one)") { self.pick_brain(net, &pick); }
                if net.busy("load") { badge(ui, Status::Busy, "Reading"); }
            });
        }
        if !self.brain.is_empty() && self.data.is_object() {
            let d = self.data.clone();
            let have = kit::b(&d, "have");
            let mut things: Vec<(String, String)> = vec![];
            if have {
                things.push(("total".into(), "Everything counted so far".into()));
                for (i, t) in kit::arr(&d, "things").iter().enumerate() {
                    things.push((i.to_string(), format!("{}{}", kit::s(t, "name"), if kit::s(t, "source") == "peek" { " (router tracing)" } else { "" })));
                }
            }
            if self.cur().is_some() { things.push(("live".into(), "The last question".into())); }
            if !things.is_empty() {
                ui.horizontal(|ui| {
                    ui.label("Show");
                    if kit::pick(ui, "peek-thing", &mut self.thing, &things, "Everything counted so far") { self.scrub = -1; }
                });
            }
            let counts = self.shown();
            match &counts {
                Some(c) => { Self::draw_map(ui, c); }
                None => kit::muted(ui, "Nothing is counted for this model yet. Run Router statistics (expert activation counts) from the Model builder, or trace a question below."),
            }
            if have {
                kit::muted(ui, &format!("Across everything counted: {} of {} experts were never used, about {}% of the model. This covers only what you tested, so test widely before pruning.",
                    kit::num_text(&d["cold"]), (kit::n(&d, "experts") * kit::n(&d, "layers")) as i64, kit::num_text(&d["coldShare"])));
            }
            if let Some(c) = &counts {
                let lines = layer_lines(c);
                kit::fold(ui, "peek-layers", "Layer by layer, in words", |ui| { for l in &lines { ui.label(RichText::new(l).size(SMALL)); } });
            }
            if have {
                if kit::act(ui, Kind::Ghost, if self.show_cold { "Hide unused experts" } else { "Show unused experts" }, false) { self.show_cold = !self.show_cold; }
                if self.show_cold {
                    for l in kit::arr(&d, "perLayer") {
                        let ids: Vec<String> = kit::arr(l, "coldIds").iter().map(kit::num_text).collect();
                        ui.label(RichText::new(format!("Layer {}: {}", kit::num_text(&l["layer"]), if kit::n(l, "cold") > 0.0 { ids.join(", ") } else { "none".into() })).size(SMALL));
                    }
                }
            }
            self.live_ui(ui, net, lab);
            if have || self.cur().is_some() {
                ui.horizontal(|ui| {
                    if kit::act(ui, Kind::Secondary, "Cut these out", net.busy("ask") || net.busy("keep")) { self.cut_out(net); }
                    if kit::act(ui, Kind::Secondary, "Send to the Forge", !have) { self.to_forge(net); }
                });
                kit::muted(ui, &format!("Cut these out opens the Model builder with a keep file that drops the unused experts{}. Send to the Forge offers the same list in a Forge plan.", if self.uses_live() { " (from the last question)" } else { "" }));
                if let Some(c) = &self.cut { kit::muted(ui, &format!("Last keep file: {} ({} experts per layer).", kit::s(c, "file"), kit::num_text(&c["experts"]))); }
                self.switch_ui(ui, net);
            }
        }
        kit::error(ui, &self.msg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlap_is_both_over_either() {
        let a = vec![vec![0, 1], vec![2]];
        let b = vec![vec![1, 3], vec![2]];
        assert_eq!(overlap_pct(&a, &b), 50.0);
        assert_eq!(overlap_pct(&[], &[]), 0.0);
        let o = overlap_counts(&a, &b, 2);
        assert_eq!(o[0], Some(vec![0.0, 1.0, 0.0, 0.0]));
        assert_eq!(o[1], Some(vec![0.0, 0.0, 1.0]));
    }

    #[test]
    fn layer_lines_name_the_busiest() {
        let c = vec![Some(vec![0.0, 5.0, 2.0, 5.0]), None, Some(vec![1.0])];
        assert_eq!(layer_lines(&c), vec!["Layer 0: 3 of 4 used, mostly 1, 3, 2, 1 never.".to_string(), "Layer 2: 1 of 1 used, mostly 0.".to_string()]);
    }

    #[test]
    fn one_token_lights_its_experts() {
        let c = vec![Some(vec![3.0, 0.0, 1.0]), None];
        assert_eq!(word_counts(&c, &[vec![2], vec![0]]), vec![Some(vec![0.0, 0.0, 1.0]), None]);
    }
}
