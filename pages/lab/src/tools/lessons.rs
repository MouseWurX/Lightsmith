//! Lessons (Bob's public/lab-lessons.js): a short course from tokens to pruning and healing a model. Each lesson is
//! Read, Try it (one step on the loaded model, or a link to the Lab tool that does the real job) and Check (two
//! questions; every answer says why). GET /api/lab/lessons; POST /api/lab/lessons/{try,done,reset}. Off unless
//! "Lab: Lessons" is on in Settings (the `/api/lab` view's `lessons`).
use crate::kit::{self, Group, Net, Tool};
use crate::tools::learn::{pct, shown};
use crate::tools::overview::parts::{table, token_chip};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, button, heading, Kind, Status};
use serde_json::{json, Value};
use std::collections::HashMap;

/// The Lab tool a lesson's "open the page" step goes to (Bob's Lab tabs to Lightsmith tool ids).
pub fn page_tool(page: &str) -> Option<(&'static str, &'static str)> {
    match page {
        "teach" => Some(("finetune", "Open Fine-tuning")),
        "steps" => Some(("steps", "Open Steps and pipelines")),
        "make" => Some(("build", "Open Model builder")),
        "test" => Some(("evals", "Open Benchmarks")),
        "inside" => Some(("peek", "Open Expert inspection")),
        "forge" => Some(("forge", "Open Forge")),
        _ => None,
    }
}

/// Which lesson is showing: the list, one lesson, or the index of results.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum Open { #[default] List, Lesson(String), Index }

#[derive(Default, Clone, Debug)]
pub struct TryState { pub text: String, pub out: Value, pub err: String }

#[derive(Default)]
pub struct Lessons {
    pub view: Value,
    pub msg: String,
    pub open: Open,
    pub tries: HashMap<String, TryState>,
    /// lesson id -> question index -> answer index.
    pub picks: HashMap<String, HashMap<usize, usize>>,
    pub checked: HashMap<String, bool>,
}

impl Lessons {
    pub fn refresh(&mut self, net: &mut Net) { net.get("view", "/api/lab/lessons"); }
    fn lessons(&self) -> &[Value] { kit::arr(&self.view, "lessons") }
    fn lesson(&self, id: &str) -> Option<Value> { self.lessons().iter().find(|l| kit::s(l, "id") == id).cloned() }
    pub fn is_done(&self, id: &str) -> bool { self.view["done"].get(id).map_or(false, |v| !v.is_null()) }
    fn unit_of(&self, l: &Value) -> Value { kit::arr(&self.view, "units").iter().find(|u| kit::s(u, "id") == kit::s(l, "unit")).cloned().unwrap_or(Value::Null) }
    fn level_of(&self, l: &Value) -> String {
        let u = self.unit_of(l);
        kit::arr(&self.view, "levels").iter().find(|x| kit::s(x, "id") == kit::s(&u, "level")).map(|x| format!("{}, ", kit::s(x, "title"))).unwrap_or_default()
    }
    pub fn open_lesson(&mut self, id: &str) {
        self.open = Open::Lesson(id.to_string());
        if let Some(l) = self.lesson(id) { self.tries.entry(id.to_string()).or_insert_with(|| TryState { text: kit::s(&l["try"], "text").to_string(), ..Default::default() }); }
    }
    /// Try it: one step on the loaded model (POST /api/lab/lessons/try).
    pub fn try_it(&mut self, net: &mut Net, id: &str) {
        let s = self.tries.entry(id.to_string()).or_default();
        s.err.clear();
        net.post(&format!("try:{}", id), "/api/lab/lessons/try", json!({ "id": id, "text": s.text }));
    }
    pub fn answer(&mut self, id: &str, q: usize, a: usize) { self.picks.entry(id.to_string()).or_default().insert(q, a); }
    /// Check my answers: when every answer is right, the lesson is marked done (POST /api/lab/lessons/done).
    pub fn check(&mut self, net: &mut Net, id: &str) {
        self.checked.insert(id.to_string(), true);
        if self.all_right(id) && !self.is_done(id) { net.post("done", "/api/lab/lessons/done", json!({ "id": id, "done": true })); }
    }
    pub fn all_right(&self, id: &str) -> bool {
        let Some(l) = self.lesson(id) else { return false };
        let p = self.picks.get(id).cloned().unwrap_or_default();
        kit::arr(&l, "check").iter().enumerate().all(|(qi, q)| p.get(&qi).and_then(|a| kit::arr(q, "answers").get(*a)).map_or(false, |a| kit::b(a, "right")))
    }
    pub fn reset(&mut self, net: &mut Net) { net.post("reset", "/api/lab/lessons/reset", json!({})); }

    fn list(&mut self, ui: &mut Ui, net: &mut Net) {
        let all = self.lessons().to_vec();
        let n = all.iter().filter(|l| self.is_done(kit::s(l, "id"))).count();
        kit::muted(ui, "A short course on how language models work, from the basics up. Each lesson: read a little, try it on the loaded model, then two quick questions. Nothing here changes a model or rents anything.");
        kit::card(ui, |ui| {
            ui.label(format!("{} of {} done", n, all.len()));
            kit::progress(ui, if all.is_empty() { 0.0 } else { n as f64 / all.len() as f64 });
            ui.horizontal(|ui| {
                match all.iter().find(|l| !self.is_done(kit::s(l, "id"))) {
                    Some(nx) => { if button(ui, Kind::Primary, None, &format!("{}: {}", if n > 0 { "Continue" } else { "Start" }, kit::s(nx, "title"))).clicked() { let id = kit::s(nx, "id").to_string(); self.open_lesson(&id); } }
                    None => { badge(ui, Status::Ok, "All done"); }
                }
                if n > 0 && kit::act(ui, Kind::Ghost, "Start over", net.busy("reset")) { self.reset(net); }
            });
        });
        ui.horizontal(|ui| {
            if button(ui, Kind::Ghost, None, "Where every measured result comes from").clicked() { self.open = Open::Index; }
            kit::muted(ui, "One table: lesson, chapter, result, evidence strength and source file.");
        });
        let levels = { let l = kit::arr(&self.view, "levels").to_vec(); if l.is_empty() { vec![json!({ "id": "", "title": "", "about": "" })] } else { l } };
        let (mut i, mut ui_n) = (0usize, 0usize);
        for lv in &levels {
            if !kit::s(lv, "title").is_empty() { heading(ui, kit::s(lv, "title")); }
            if !kit::s(lv, "about").is_empty() { kit::muted(ui, kit::s(lv, "about")); }
            let units: Vec<Value> = kit::arr(&self.view, "units").iter().filter(|u| kit::s(lv, "id").is_empty() || kit::s(u, "level") == kit::s(lv, "id")).cloned().collect();
            for u in units {
                ui_n += 1;
                let ls: Vec<&Value> = all.iter().filter(|l| kit::s(l, "unit") == kit::s(&u, "id")).collect();
                kit::card(ui, |ui| {
                    ui.label(widgets::strong(&format!("{}. {}", ui_n, kit::s(&u, "title")), BODY));
                    kit::muted(ui, &format!("{}{}", kit::s(&u, "about"), if ls.is_empty() { " Coming next." } else { "" }));
                    for l in ls {
                        i += 1;
                        let id = kit::s(l, "id").to_string();
                        let done = self.is_done(&id);
                        ui.horizontal_wrapped(|ui| {
                            if done { badge(ui, Status::Ok, "Done"); } else { badge(ui, Status::Off, "To do"); }
                            if button(ui, Kind::Ghost, None, &format!("{}. {}", i, kit::s(l, "title"))).clicked() { self.open_lesson(&id); }
                            kit::muted(ui, kit::s(l, "pro"));
                        });
                    }
                });
                ui.add_space(SPACE[0]);
            }
        }
    }

    fn try_result(&self, ui: &mut Ui, l: &Value, s: &TryState) {
        let o = &s.out;
        if !o.is_object() { return; }
        match kit::s(o, "kind") {
            "tokens" => {
                ui.horizontal_wrapped(|ui| { for t in kit::arr(o, "tokens") { token_chip(ui, &shown(kit::s(t, "text")), &kit::num_text(&t["id"]), kit::b(t, "partial")); } });
                ui.label(format!("{} characters, {} tokens.", kit::num_text(&o["characters"]), kit::arr(o, "tokens").len()));
            }
            "next" => {
                let top = kit::arr(o, "top");
                let rows: Vec<Vec<String>> = top.iter().map(|x| vec![shown(kit::s(x, "token")), pct(kit::n(x, "odds"))]).collect();
                table(ui, "lesson-next", &["Next token", "Probability"], &rows);
                if kit::b(&l["try"], "loss") {
                    if let Some(t) = top.first() {
                        let p = kit::n(t, "odds");
                        kit::muted(ui, &format!("If {} is the correct next token, the cross-entropy loss is -ln({}) = {:.2}. A correct token given low probability would cost much more.", shown(kit::s(t, "token")), (p * 1000.0).round() / 1000.0, -(p.max(1e-9)).ln()));
                    }
                }
            }
            "temps" => {
                ui.columns(2, |c| {
                    c[0].label(widgets::strong("Temperature 0.2", SMALL)); for t in kit::strs(o, "cold") { c[0].label(format!("{}{}", s.text, t)); }
                    c[1].label(widgets::strong("Temperature 1.5", SMALL)); for t in kit::strs(o, "hot") { c[1].label(format!("{}{}", s.text, t)); }
                });
            }
            "context" => {
                let ctx = kit::n(o, "ctx");
                ui.label(format!("{} tokens from {} characters.{}", kit::num_text(&o["tokens"]), kit::num_text(&o["characters"]), if ctx > 0.0 { format!(" That is {}% of the {} token context loaded now.", kit::num_text(&o["share"]), kit::num_text(&o["ctx"])) } else { String::new() }));
                if ctx > 0.0 { kit::progress(ui, (kit::n(o, "share") / 100.0).min(1.0)); }
            }
            "facts" => {
                let name = if kit::s(o, "name").is_empty() { kit::s(&self.view, "brain") } else { kit::s(o, "name") };
                kit::muted(ui, name);
                let moe = kit::n(o, "experts") > 0.0;
                let row = |k: &str| -> (String, String) { match k {
                    "params" => ("Parameters".into(), format!("{} billion", kit::num_text(&o["paramsB"]))),
                    "layers" => ("Layers".into(), kit::num_text(&o["layers"])),
                    "size" => ("File size".into(), format!("{} GB", kit::num_text(&o["sizeGB"]))),
                    "experts" => ("Experts".into(), if moe { format!("{} per layer, {} active per token", kit::num_text(&o["experts"]), kit::num_text(&o["used"])) } else { "None: a dense model, every weight is used for every token".into() }),
                    "active" => ("Active per token".into(), if moe { format!("about {} of {} billion", kit::num_text(&o["activeB"]), kit::num_text(&o["paramsB"])) } else { format!("all {} billion", kit::num_text(&o["paramsB"])) }),
                    "type" => ("Stored as".into(), if kit::s(o, "type").is_empty() { "unknown".into() } else { kit::s(o, "type").to_string() }),
                    "bits" => ("Bits per weight".into(), if o["bits"].is_null() || kit::n(o, "bits") == 0.0 { "unknown".into() } else { format!("about {}", kit::num_text(&o["bits"])) }),
                    k => (k.to_string(), kit::num_text(&o[k])),
                } };
                let rows: Vec<Vec<String>> = kit::strs(&l["try"], "show").iter().map(|k| { let (a, b) = row(k); vec![a, b] }).collect();
                table(ui, "lesson-facts", &["", ""], &rows);
            }
            "gguf" => {
                ui.label(format!("GGUF version {}: {} metadata keys, {} tensors, data starts at byte {}.", kit::num_text(&o["version"]), kit::num_text(&o["keys"]), kit::num_text(&o["tensors"]), kit::num_text(&o["dataStart"])));
                let facts: Vec<Vec<String>> = kit::arr(o, "facts").iter().map(|f| f.as_array().map(|a| a.iter().map(kit::num_text).collect()).unwrap_or_default()).collect();
                table(ui, "lesson-gguf", &["Key", "Value"], &facts);
                let first: Vec<Vec<String>> = kit::arr(o, "first").iter().map(|t| vec![kit::s(t, "name").to_string(), kit::arr(t, "dims").iter().map(kit::num_text).collect::<Vec<_>>().join(" x "), kit::num_text(&t["type"]), kit::num_text(&t["offset"])]).collect();
                kit::muted(ui, &format!("The first {} tensors", first.len()));
                table(ui, "lesson-tensors", &["Name", "Shape", "Type", "Offset"], &first);
            }
            "chat" if kit::s(o, "mode") == "tools" => {
                let calls = kit::arr(o, "calls");
                if calls.is_empty() {
                    ui.label("It answered without the tool:"); ui.label(kit::s(o, "text"));
                    kit::muted(ui, "It cannot know today's weather, so it should have called get_weather. Fine-tuning trains out this kind of mistake.");
                } else {
                    ui.label("It called a tool:");
                    kit::mono(ui, &calls.iter().map(|c| format!("{}({})", kit::s(c, "name"), kit::num_text(&c["args"]))).collect::<Vec<_>>().join("\n"));
                    kit::muted(ui, if kit::b(o, "right") { "Correct tool and name. Bob would now run it and return the weather." } else { "That is not the one tool it was given. Fine-tuning trains out this kind of mistake." });
                }
            }
            "chat" => {
                let answers = kit::arr(o, "answers");
                for (k, a) in answers.iter().enumerate() {
                    kit::card(ui, |ui| {
                        ui.label(widgets::strong(kit::s(a, "label"), SMALL));
                        if !kit::s(a, "thought").is_empty() { kit::fold(ui, &format!("lesson-thought-{}", k), "Its reasoning", |ui| { ui.label(kit::s(a, "thought")); }); }
                        ui.label(kit::s(a, "text"));
                    });
                }
                if kit::s(o, "mode") == "think" && answers.get(1).map_or(false, |a| !kit::b(a, "thinks")) { kit::muted(ui, "This model did not reason out loud, so it may not be a reasoning model. The answers can still differ."); }
            }
            _ => kit::json_view(ui, "lesson-try-out", o),
        }
    }

    fn lesson_view(&mut self, ui: &mut Ui, net: &mut Net, id: &str) {
        let Some(l) = self.lesson(id) else { self.open = Open::List; return };
        let all = self.lessons().to_vec();
        let i = all.iter().position(|x| kit::s(x, "id") == id).unwrap_or(0);
        ui.horizontal_wrapped(|ui| {
            if button(ui, Kind::Ghost, Some("chevronLeft"), "All lessons").clicked() { self.open = Open::List; }
            kit::muted(ui, &format!("Lesson {} of {}, {}{}", i + 1, all.len(), self.level_of(&l), kit::s(&self.unit_of(&l), "title")));
            if self.is_done(id) { badge(ui, Status::Ok, "Done"); }
        });
        ui.label(widgets::strong(kit::s(&l, "title"), SUBTITLE));
        let first = kit::strs(&l, "read").first().cloned().unwrap_or_default();
        ui.label(egui::RichText::new(format!("Standard term: {}", kit::s(&l, "pro"))).size(SMALL)).on_hover_text(first.split(". ").next().unwrap_or(""));

        heading(ui, "1. Read");
        for p in kit::strs(&l, "read") { ui.label(p); }
        if let Some(r) = l.get("real").filter(|r| r.is_object()) {
            kit::card(ui, |ui| {
                ui.label(widgets::strong("Measured result from Bob's own research", SMALL));
                ui.label(kit::s(r, "text"));
                kit::muted(ui, &format!("From {}.", kit::s(r, "from")));
                if !kit::s(r, "status").is_empty() { kit::muted(ui, &format!("Evidence strength: {}", kit::s(r, "status"))); }
            });
        }
        if let Some(c) = l.get("cite").filter(|r| r.is_object()) {
            kit::card(ui, |ui| {
                ui.label(widgets::strong("From published research", SMALL));
                ui.label(kit::s(c, "text"));
                ui.horizontal_wrapped(|ui| { kit::muted(ui, &format!("{}.", kit::s(c, "who"))); if !kit::s(c, "url").is_empty() { ui.hyperlink_to("Source", kit::s(c, "url")); } });
            });
        }
        if let Some(c) = l.get("code").filter(|r| r.is_object()) { kit::muted(ui, kit::s(c, "from")); kit::mono(ui, kit::s(c, "text")); }

        heading(ui, "2. Try it");
        let t = l["try"].clone();
        kit::muted(ui, kit::s(&t, "ask"));
        if kit::s(&t, "kind") == "page" {
            ui.horizontal_wrapped(|ui| {
                if let Some((tool, label)) = page_tool(kit::s(&t, "page")) {
                    let label = if kit::s(&t, "button").is_empty() { label.to_string() } else { kit::s(&t, "button").to_string() };
                    if button(ui, Kind::Primary, None, &label).clicked() { net.open = Some(tool); }
                }
                kit::muted(ui, "It opens the tool. Nothing starts until you press its own button.");
            });
        } else if !kit::b(&self.view, "ready") {
            kit::card(ui, |ui| {
                ui.label(kit::s(&self.view, "why"));
                if kit::b(&self.view, "wake") && button(ui, Kind::Secondary, None, "Open Chat").clicked() { net.cx.go_to = Some("chat"); }
                if kit::s(&self.view, "why").contains("Settings, Engines") && button(ui, Kind::Secondary, None, "Open Settings").clicked() { net.cx.go_to = Some("settings"); }
            });
        } else {
            let kind = kit::s(&t, "kind").to_string();
            let mut st = self.tries.get(id).cloned().unwrap_or_default();
            if ["tokens", "next", "temps", "context", "chat"].contains(&kind.as_str()) {
                ui.label(match kind.as_str() { "context" => "Text to count", "chat" => "Your question", _ => "Text" });
                let max = if kind == "context" { 40000 } else { 2000 };
                ui.add(egui::TextEdit::multiline(&mut st.text).desired_rows(if kind == "context" { 6 } else { 2 }).char_limit(max).desired_width(f32::INFINITY));
            }
            let tag = format!("try:{}", id);
            let busy = net.busy(&tag);
            let busy_word = match kind.as_str() { "tokens" => "Splitting...", "next" => "Looking...", "temps" => "Writing...", "context" => "Counting...", "facts" => "Reading...", _ => "Asking..." };
            let mut go = false;
            ui.horizontal(|ui| {
                go = kit::act(ui, Kind::Primary, if busy { busy_word } else { "Try it" }, busy);
                if kind == "chat" { kit::muted(ui, "It can take a minute."); }
            });
            kit::error(ui, &st.err);
            self.try_result(ui, &l, &st);
            self.tries.insert(id.to_string(), st);
            if go { self.try_it(net, id); }
        }

        heading(ui, "3. Check");
        let checked = self.checked.get(id).copied().unwrap_or(false);
        for (qi, q) in kit::arr(&l, "check").iter().enumerate() {
            kit::card(ui, |ui| {
                ui.label(widgets::strong(kit::s(q, "q"), BODY));
                let cur = self.picks.get(id).and_then(|p| p.get(&qi)).copied();
                for (ai, a) in kit::arr(q, "answers").iter().enumerate() {
                    if ui.radio(cur == Some(ai), kit::s(a, "t")).clicked() { self.answer(id, qi, ai); }
                }
                if checked {
                    match cur.and_then(|c| kit::arr(q, "answers").get(c)) {
                        Some(a) => {
                            let right = kit::b(a, "right");
                            ui.horizontal_wrapped(|ui| {
                                badge(ui, if right { Status::Ok } else { Status::Bad }, if right { "Correct" } else { "Not quite" });
                                ui.label(kit::s(a, "why").trim_start_matches("Right. "));
                            });
                        }
                        None => { badge(ui, Status::Warn, "Pick an answer"); }
                    }
                }
            });
        }
        ui.horizontal(|ui| {
            if kit::act(ui, Kind::Primary, "Check my answers", net.busy("done")) { self.check(net, id); }
            if checked { if self.all_right(id) { badge(ui, Status::Ok, "Lesson done"); } else { kit::muted(ui, "Change an answer and check again."); } }
        });
        ui.horizontal(|ui| {
            if i > 0 { let p = kit::s(&all[i - 1], "id").to_string(); if button(ui, Kind::Ghost, Some("chevronLeft"), kit::s(&all[i - 1], "title")).clicked() { self.open_lesson(&p); } }
            if let Some(nx) = all.get(i + 1) { let n = kit::s(nx, "id").to_string(); if button(ui, Kind::Ghost, None, &format!("Next: {}", kit::s(nx, "title"))).clicked() { self.open_lesson(&n); } }
        });
    }

    fn index(&mut self, ui: &mut Ui) {
        if button(ui, Kind::Ghost, Some("chevronLeft"), "All lessons").clicked() { self.open = Open::List; }
        ui.label(widgets::strong("Where every measured result comes from", SUBTITLE));
        kit::muted(ui, "Every measured result in this course was measured in Bob's own research and checked against its file: the lesson, the chapter of the write-up, the evidence strength and the file. Findings from published papers are listed apart, below.");
        let all = self.lessons().to_vec();
        let ch = self.view["chapters"].clone();
        let chap = |n: &Value| -> String { let k = kit::num_text(n); if n.is_null() { String::new() } else { match ch.get(&k) { Some(c) => format!("{}. {}", k, kit::s(c, "title")), None => k } } };
        let mine: Vec<&Value> = all.iter().filter(|l| l["real"].is_object()).collect();
        let theirs: Vec<&Value> = all.iter().filter(|l| l["cite"].is_object()).collect();
        heading(ui, &format!("Bob's own measured results ({})", mine.len()));
        let mut open = None;
        egui::Grid::new("lesson-index").striped(true).num_columns(5).spacing([12.0, 4.0]).show(ui, |ui| {
            for h in ["Lesson", "Chapter", "What was measured", "Evidence strength", "Source"] { ui.label(widgets::strong(h, SMALL)); }
            ui.end_row();
            for l in &mine {
                if ui.link(kit::s(l, "title")).clicked() { open = Some(kit::s(l, "id").to_string()); }
                ui.label(chap(&l["real"]["ch"]));
                ui.add(egui::Label::new(kit::s(&l["real"], "text")).wrap());
                ui.label(kit::s(&l["real"], "status"));
                ui.label(egui::RichText::new(kit::s(&l["real"], "from")).monospace());
                ui.end_row();
            }
        });
        heading(ui, &format!("From published research ({})", theirs.len()));
        egui::Grid::new("lesson-cites").striped(true).num_columns(4).spacing([12.0, 4.0]).show(ui, |ui| {
            for h in ["Lesson", "Finding", "Who", "Link"] { ui.label(widgets::strong(h, SMALL)); }
            ui.end_row();
            for l in &theirs {
                if ui.link(kit::s(l, "title")).clicked() { open = Some(kit::s(l, "id").to_string()); }
                ui.add(egui::Label::new(kit::s(&l["cite"], "text")).wrap());
                ui.label(kit::s(&l["cite"], "who"));
                ui.hyperlink_to("Source", kit::s(&l["cite"], "url"));
                ui.end_row();
            }
        });
        kit::muted(ui, "The chapters are in the write-up, docs/dissertation in Bob's folder. A result that has not been re-run says so under evidence strength.");
        if let Some(id) = open { self.open_lesson(&id); }
    }
}

impl Tool for Lessons {
    fn id(&self) -> &'static str { "lessons" }
    fn title(&self) -> &'static str { "Lessons" }
    fn group(&self) -> Group { Group::Learn }
    fn icon(&self) -> &'static str { "books" }
    fn load(&mut self, net: &mut Net) { self.refresh(net); }
    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        let (kind, id) = tag.split_once(':').unwrap_or((tag, ""));
        match (kind, kit::settle(r)) {
            ("view", Ok(v)) => { self.view = v; self.msg.clear(); }
            ("done", Ok(v)) | ("reset", Ok(v)) => {
                if let Some(m) = self.view.as_object_mut() { m.insert("done".into(), v["done"].clone()); }
                if kind == "reset" { self.checked.clear(); self.picks.clear(); }
            }
            ("try", Ok(v)) => { self.tries.entry(id.to_string()).or_default().out = v; }
            ("try", Err(e)) => {
                if e.contains("No brain is loaded") || e.contains("answering in the chat") { self.refresh(net); }
                self.tries.entry(id.to_string()).or_default().err = e;
            }
            (_, Err(e)) => self.msg = e,
            _ => {}
        }
    }
    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        kit::error(ui, &self.msg);
        // Off unless "Lab: Lessons" is on: the shared view says so, and so does the lessons answer.
        let on = lab.get("lessons").and_then(Value::as_bool).unwrap_or(false) && (self.view.is_null() || kit::b(&self.view, "on"));
        if !on {
            kit::card(ui, |ui| {
                ui.label("Lessons are off. Turn on Lab: Lessons in Settings, How Bob works, Models.");
                if button(ui, Kind::Secondary, None, "Open Settings").clicked() { net.cx.go_to = Some("settings"); }
            });
            return;
        }
        if self.view.is_null() { kit::muted(ui, if net.busy("view") { "Loading..." } else { "" }); return; }
        if kit::b(&self.view, "ready") { kit::muted(ui, &format!("Try it uses the loaded model: {}.", kit::s(&self.view, "brain"))); }
        match self.open.clone() {
            Open::List => self.list(ui, net),
            Open::Lesson(id) => self.lesson_view(ui, net, &id),
            Open::Index => self.index(ui),
        }
    }
}
