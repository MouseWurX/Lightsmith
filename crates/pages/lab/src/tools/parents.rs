//! Teach with parents (Bob's Workbench tool of that name; crates/brain/src/lab_council.rs): parent models grade the child
//! model's own answers, each on the kinds of job it is best at, and the best and worst become preference pairs for the
//! Forge's training. GET /api/lab/council; POST /api/lab/council/{check,start,allow}. A run shows in Overview.
use crate::kit::{self, Group, Net, Tool};
use crate::tools::finetune::source;
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, badge, button, heading, Kind, Status};
use serde_json::{json, Value};

/// One parent as the form holds it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parent {
    /// A model of the view's list, or "address".
    pub who: String,
    pub url: String,
    pub model: String,
    pub jobs: Vec<String>,
    /// Only looks for made-up facts; ranks nothing.
    pub check: bool,
}

pub struct Parents {
    /// The brain's `/api/lab/council` view.
    pub view: Value,
    pub msg: String,
    pub child: String,
    pub child_url: String,
    pub groups: Vec<String>,
    pub answers: i64,
    pub cap: i64,
    pub parents: Vec<Parent>,
    /// What Check found, for the form as it is now (Null after a change).
    pub found: Value,
    pub started: bool,
}

impl Default for Parents {
    fn default() -> Self {
        let both = vec!["code".to_string(), "lookup".to_string()];
        Parents {
            view: Value::Null, msg: String::new(), child: "own".into(), child_url: String::new(), groups: both.clone(), answers: 4, cap: 5,
            parents: vec![Parent { who: "minimax".into(), jobs: both, ..Default::default() }], found: Value::Null, started: false,
        }
    }
}

fn paid(who: &str) -> bool { who == "minimax" || who.starts_with("rental:") || who.starts_with("head:") }

impl Parents {
    fn agents(&self) -> &[Value] { kit::arr(&self.view, "agents") }
    fn name_of(&self, who: &str) -> String {
        if who == "address" { return "Model at an address".into(); }
        self.agents().iter().find(|a| kit::s(a, "id") == who).map(|a| kit::s(a, "name").to_string()).unwrap_or_default()
    }
    pub fn costs(&self) -> bool { paid(&self.child) || self.parents.iter().any(|p| paid(&p.who)) }
    pub fn reload(&mut self, net: &mut Net) { net.get("view", "/api/lab/council"); }

    /// The plan as the brain reads it.
    pub fn plan(&self) -> Value {
        let parents: Vec<Value> = self.parents.iter().map(|p| {
            let mut o = json!({ "who": p.who, "name": self.name_of(&p.who), "jobs": if p.check { vec![] } else { p.jobs.clone() }, "role": if p.check { "check" } else { "judge" } });
            if p.who == "address" { o["url"] = json!(p.url); o["model"] = json!(p.model); }
            o
        }).collect();
        json!({
            "child": if self.child == "address" { json!({ "who": "address", "url": self.child_url }) } else { json!({ "who": self.child }) },
            "groups": self.groups, "answers": self.answers, "cap": if self.costs() { self.cap } else { 0 }, "parents": parents,
        })
    }
    pub fn check(&mut self, net: &mut Net) { self.msg.clear(); net.post("check", "/api/lab/council/check", json!({ "plan": self.plan() })); }
    pub fn start(&mut self, net: &mut Net) { self.msg.clear(); net.post("start", "/api/lab/council/start", json!({ "plan": self.plan() })); }
    pub fn allow(&mut self, net: &mut Net, on: bool) { self.msg.clear(); net.post("allow", "/api/lab/council/allow", json!({ "on": on })); }

    /// The models as a drop-down list. A model that may not teach is left out of the parents' list and named under it.
    fn models(&self, parent: bool) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self.agents().iter()
            .filter(|a| if parent { kit::b(a, "teachOk") } else { ["own", "rental"].contains(&kit::s(a, "kind")) })
            .map(|a| (kit::s(a, "id").to_string(), format!("{}{}", kit::s(a, "name"), if kit::s(a, "pay") == "free" { String::new() } else { format!(", {}", kit::s(a, "pay")) })))
            .collect();
        out.push(("address".into(), "A model at an address".into()));
        out
    }
    fn not_ready(&self, ui: &mut Ui, who: &str) {
        if let Some(a) = self.agents().iter().find(|a| kit::s(a, "id") == who && !kit::b(a, "ready")) { kit::error(ui, kit::s(a, "why")); }
    }

    fn form(&mut self, ui: &mut Ui, net: &mut Net) {
        let groups: Vec<(String, String)> = kit::arr(&self.view, "groups").iter().filter(|g| kit::n(g, "jobs") > 0.0).map(|g| (kit::s(g, "id").to_string(), format!("{} ({} jobs)", kit::s(g, "label"), kit::num_text(&g["jobs"])))).collect();
        heading(ui, "Child");
        let items = self.models(false);
        widgets::setting_row(ui, "Model to teach", "It answers every job, and is the only one trained later.", |ui| source::pick_or(ui, "par-child", &mut self.child, &items, "Pick one"));
        if self.child == "address" { widgets::setting_row(ui, "Its address", "For example http://127.0.0.1:8081/v1", |ui| ui.add(egui::TextEdit::singleline(&mut self.child_url).desired_width(260.0))); }
        let child = self.child.clone();
        self.not_ready(ui, &child);
        widgets::setting_row(ui, "Answers to each job", "More answers give the parents more to compare.", |ui| ui.add(egui::Slider::new(&mut self.answers, 2..=8)));
        ui.label("Kinds of job");
        kit::checks(ui, &groups, &mut self.groups);

        heading(ui, "Parents");
        kit::muted(ui, "Each kind of job has one parent, so two never pull the same answer opposite ways.");
        let picked: Vec<(String, String)> = groups.iter().filter(|(id, _)| self.groups.contains(id)).cloned().collect();
        let items = self.models(true);
        let mut gone = None;
        for i in 0..self.parents.len() {
            let mut p = self.parents[i].clone();
            kit::card(ui, |ui| {
                widgets::setting_row(ui, &format!("Parent {}", i + 1), "", |ui| source::pick_or(ui, &format!("par-who-{i}"), &mut p.who, &items, "Pick one"));
                if p.who == "address" {
                    widgets::setting_row(ui, "Its address", "For example http://127.0.0.1:8081/v1", |ui| ui.add(egui::TextEdit::singleline(&mut p.url).desired_width(260.0)));
                    widgets::setting_row(ui, "Model name", "Only if that server asks for one.", |ui| ui.add(egui::TextEdit::singleline(&mut p.model).desired_width(180.0)));
                }
                self.not_ready(ui, &p.who);
                ui.horizontal_wrapped(|ui| {
                    ui.radio_value(&mut p.check, false, "Ranks answers");
                    ui.radio_value(&mut p.check, true, "Only looks for made-up facts");
                });
                if !p.check { ui.push_id(i, |ui| kit::checks(ui, &picked, &mut p.jobs)); }
                if self.parents.len() > 1 && button(ui, Kind::Ghost, None, &format!("Remove parent {}", i + 1)).clicked() { gone = Some(i); }
            });
            self.parents[i] = p;
        }
        if let Some(i) = gone { self.parents.remove(i); }
        if self.parents.len() < 6 && button(ui, Kind::Secondary, None, "Add a parent").clicked() {
            let free = self.groups.iter().filter(|g| !self.parents.iter().any(|p| !p.check && p.jobs.contains(g))).cloned().collect();
            self.parents.push(Parent { jobs: free, ..Default::default() });
        }
        let closed: Vec<&str> = self.agents().iter().filter(|a| !kit::b(a, "teachOk")).map(|a| kit::s(a, "teachWhy")).collect();
        for (i, w) in closed.iter().enumerate() { if !closed[..i].contains(w) { kit::muted(ui, w); } }

        if self.costs() {
            heading(ui, "Spending");
            let sizes: Vec<i64> = kit::arr(&self.view, "spend").iter().filter_map(Value::as_i64).collect();
            widgets::setting_row(ui, "Most this run may spend", "Parents, a rented child and machine time all count. It stops there.", |ui| {
                ui.horizontal(|ui| for d in &sizes { ui.radio_value(&mut self.cap, *d, format!("${d}")); });
            });
            let mut on = kit::b(&self.view, "allowed");
            widgets::setting_row(ui, "Let the Lab pay parent models", "Spends money on the services picked here, up to the limit, each time you press Start.", |ui| {
                if widgets::switch(ui, &mut on).changed() { self.allow(net, on); }
            });
        }
    }
}

/// What a finished run made (Overview's report line for the kind "council").
pub fn report(r: &Value) -> String {
    let ended = kit::s(r, "ended");
    let skipped = kit::n(r, "skipped");
    format!(
        "Graded {} of {} jobs: {} better-or-worse pairs and {} marked answers{}. Spent ${:.2}.{} Pick this set in the Forge under preference training.",
        kit::num_text(&r["done"]), kit::num_text(&r["jobs"]), kit::num_text(&r["pairs"]), kit::num_text(&r["marked"]),
        if skipped > 0.0 { format!(", {skipped} jobs skipped") } else { String::new() }, kit::n(r, "cost"),
        if ended.is_empty() { String::new() } else { format!(" {ended}") },
    )
}

/// One line for each kind of job, and each parent that couldn't be read.
pub fn details(r: &Value) -> Vec<String> {
    let name = |id: &str| match id { "code" => "Code", "lookup" => "Looking things up", "tools" => "Tools and steps", "chat" => "Plain chat", "3d" => "Blender, Unreal and Godot", x => return x.to_string() }.to_string();
    let mut out: Vec<String> = r["byGroup"].as_object().into_iter().flatten().map(|(g, x)| format!("{}: {} of {} answers passed their check.", name(g), kit::num_text(&x["passed"]), kit::num_text(&x["answers"]))).collect();
    out.extend(r["byParent"].as_object().into_iter().flatten().filter(|(_, x)| kit::n(x, "failed") > 0.0).map(|(p, x)| format!("{p} gave no usable grades {} of {} times: {}", kit::num_text(&x["failed"]), kit::num_text(&x["asked"]), kit::s(x, "why"))));
    out
}

impl Tool for Parents {
    fn id(&self) -> &'static str { "parents" }
    fn title(&self) -> &'static str { "Teach with parents" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "check" }

    fn load(&mut self, net: &mut Net) { self.reload(net); }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        match (tag, kit::settle(r)) {
            ("view", Ok(v)) => self.view = v,
            ("check", Ok(v)) => self.found = v,
            ("check", Err(e)) => self.found = json!({ "ok": false, "problems": [e] }),
            ("allow", Ok(_)) => { self.reload(net); self.check(net); }
            ("start", Ok(_)) => { self.started = true; self.found = Value::Null; net.reload_lab = true; }
            (_, Err(e)) => self.msg = e,
            _ => {}
        }
    }

    fn event(&mut self, ev: &Value, net: &mut Net) {
        if source::run_ended(ev, &["council"]) { self.started = false; self.reload(net); }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        kit::muted(ui, "The child answers each job a few times. Checks go first: code must pass hidden tests, tool calls must be right, lookups must open a page. Then the parent in charge of that kind of job ranks what passed. The best and worst answers become lessons for the Forge's preference training (ORPO, DPO or KTO). Parents only grade; the child is the only one trained. Unproven in our lab, as we have yet to test.");
        if self.view.is_null() {
            if net.busy("view") { kit::muted(ui, "Reading your models..."); }
            kit::error(ui, &self.msg);
            return;
        }
        let before = self.plan();
        self.form(ui, net);
        if self.plan() != before { self.found = Value::Null; }
        ui.add_space(SPACE[1]);
        if !self.found.is_null() {
            let f = self.found.clone();
            kit::card(ui, |ui| {
                if kit::b(&f, "ok") { badge(ui, Status::Ok, "Ready"); } else { badge(ui, Status::Warn, "Not ready"); }
                kit::problems_notes(ui, &f);
            });
        }
        ui.horizontal(|ui| {
            if kit::act(ui, Kind::Secondary, "Check", net.busy("check")) { self.check(net); }
            ui.add_enabled_ui(kit::b(&self.found, "ok"), |ui| { if kit::act(ui, Kind::Primary, "Start", net.busy("start")) { self.start(net); } });
            if self.found.is_null() && !self.started { kit::muted(ui, "Check first: it shows the cost before anything is spent."); }
        });
        kit::error(ui, &self.msg);
        for run in kit::arr(lab, "runs").iter().filter(|r| kit::s(r, "kind") == "council").take(5) {
            kit::run_row(ui, run);
            if run["report"].is_object() { kit::muted(ui, &report(&run["report"])); }
        }
    }
}
