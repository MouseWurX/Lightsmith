//! Self-improvement: the stack of things to work on, a run scheduled each time by hand, what a run found and waits for a
//! yes, and the saved versions of each changed skill.
//! GET /api/improve; POST /api/improve/schedule, /decide, /skill (crates/brain/src/improve.rs).
use crate::kit::{self, Group, Net, Tool};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{badge, heading, strong, Kind, Status};
use serde_json::{json, Value};

pub struct Improve {
    /// `{ model, skillsOn, queue, stack, problem, job, run, proposals, estimate, tries, beside, changed, days, day, folder }`.
    pub info: Value,
    pub day: String,
    pub from: String,
    pub to: String,
    pub msg: String,
    /// When the page was last asked (egui seconds): a running or waiting run is followed every 5 seconds.
    pub last: f64,
}

impl Default for Improve {
    fn default() -> Self { Improve { info: Value::Null, day: String::new(), from: "2".into(), to: "8".into(), msg: String::new(), last: 0.0 } }
}

fn hours() -> Vec<(String, String)> {
    (0..24).map(|h| (h.to_string(), format!("{} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" }))).collect()
}

/// A stack item's state as a dot and a word.
fn state(s: &str) -> (Status, &'static str) {
    match s {
        "next" => (Status::Busy, "To do"),
        "waiting" => (Status::Warn, "Your answer"),
        "done" => (Status::Ok, "Done"),
        "lessons" => (Status::Warn, "Needs lessons"),
        "out" => (Status::Off, "Left out"),
        _ => (Status::Off, "On hold"),
    }
}

/// The hidden test's numbers of one change, folded.
fn hidden(ui: &mut Ui, id: &str, of: &Value) {
    let l = kit::strs(of, "hidden");
    if !l.is_empty() { kit::fold(ui, id, "Hidden test, in numbers (the model never sees these)", |ui| for t in &l { kit::muted(ui, t); }); }
}

impl Improve {
    fn refresh(&mut self, net: &mut Net) { net.get("view", "/api/improve"); }

    pub fn schedule_run(&mut self, net: &mut Net) {
        let n = |s: &str| s.parse::<i64>().unwrap_or(-1);
        net.post("schedule", "/api/improve/schedule", json!({ "days": n(&self.day), "from": n(&self.from), "to": n(&self.to) }));
    }

    fn proposals(&mut self, ui: &mut Ui, net: &mut Net) {
        let list = kit::arr(&self.info, "proposals").to_vec();
        if list.is_empty() { return; }
        heading(ui, "Waiting for your answer");
        for p in &list {
            let id = kit::s(p, "id").to_string();
            kit::card(ui, |ui| {
                ui.label(strong(kit::s(p, "title"), BODY));
                for (n, s) in kit::arr(p, "steps").iter().enumerate() {
                    let says = kit::s(s, "says");
                    kit::muted(ui, &if says.is_empty() { kit::s(s, "point").to_string() } else { format!("{}. Passed both tests. Practice: {says}", kit::s(s, "point")) });
                    kit::mono(ui, kit::s(s, "edit"));
                    hidden(ui, &format!("hidden-{id}-{n}"), s);
                }
                kit::fold(ui, &format!("new-{id}"), "The new version", |ui| kit::mono(ui, kit::s(p, "text").trim()));
                kit::fold(ui, &format!("was-{id}"), "The version it replaces", |ui| kit::mono(ui, kit::s(p, "was").trim()));
                ui.horizontal(|ui| {
                    if kit::act(ui, Kind::Primary, "Use the new version", net.busy("answer")) { net.post("answer", "/api/improve/decide", json!({ "id": id, "install": true })); }
                    if kit::act(ui, Kind::Ghost, "Turn it down", net.busy("answer")) { net.post("answer", "/api/improve/decide", json!({ "id": id, "install": false })); }
                });
            });
        }
        if !kit::b(&self.info, "skillsOn") { kit::muted(ui, "Skills are off in Settings, Tools, so a new version is used only once you switch them on."); }
    }

    /// Every edit the runs tried, with how it ended.
    fn tries(&mut self, ui: &mut Ui) {
        let list = kit::arr(&self.info, "tries").to_vec();
        if list.is_empty() { return; }
        heading(ui, "What was tried");
        kit::card(ui, |ui| {
            kit::muted(ui, "Active: kept, and it waits for your answer or is in use. Needs a fix: it helped, but made another kind worse, so it is held back until it is mended. Promising: gets more questions first. Uncertain: saved and left alone. Clearly worse: never tried again.");
            if !kit::s(&self.info, "beside").is_empty() { kit::muted(ui, kit::s(&self.info, "beside")); }
            for (n, t) in list.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    let tier = kit::s(t, "tier");
                    badge(ui, match tier { "active" | "mended" => Status::Ok, "promising" | "needs a fix" => Status::Warn, "clearly worse" | "taken back" => Status::Bad, _ => Status::Off }, kit::s(t, "word"));
                    ui.label(strong(kit::s(t, "point"), BODY));
                });
                if !kit::s(t, "says").is_empty() { kit::muted(ui, kit::s(t, "says")); }
                if !kit::s(t, "edit").is_empty() { kit::mono(ui, kit::s(t, "edit")); }
                hidden(ui, &format!("try-{n}"), t);
            }
        });
    }

    fn schedule(&mut self, ui: &mut Ui, net: &mut Net) {
        heading(ui, "Run");
        let job = self.info["job"].clone();
        let live = ["running", "waiting"].contains(&kit::s(&job, "state"));
        kit::card(ui, |ui| {
            if !kit::b(&self.info, "queue") {
                kit::muted(ui, "Runs need the job queue, which stops them the moment you use the PC. It isn't running on this computer (Windows only).");
                return;
            }
            if live {
                ui.horizontal_wrapped(|ui| {
                    if kit::s(&job, "state") == "running" { badge(ui, Status::Busy, "Running"); } else { badge(ui, Status::Warn, "Scheduled"); }
                    ui.label(kit::s(&job, "when"));
                    if kit::act(ui, Kind::Ghost, "Cancel", net.busy("schedule")) { net.post("schedule", "/api/improve/schedule", json!({ "cancel": true })); }
                });
                if !kit::s(&job, "says").is_empty() { kit::muted(ui, &format!("Now: {}", kit::s(&job, "says"))); }
            } else {
                let days: Vec<(String, String)> = kit::strs(&self.info, "days").into_iter().enumerate().map(|(i, d)| (i.to_string(), if i == 0 { format!("Today ({d})") } else { d })).collect();
                ui.horizontal_wrapped(|ui| {
                    kit::pick_wide(ui, "improve-day", &mut self.day, &days, "Day", 150.0);
                    ui.label("from");
                    kit::pick_wide(ui, "improve-from", &mut self.from, &hours(), "Hour", 90.0);
                    ui.label("to");
                    kit::pick_wide(ui, "improve-to", &mut self.to, &hours(), "Hour", 90.0);
                });
                if kit::act(ui, Kind::Primary, "Schedule this run", net.busy("schedule")) {
                    self.schedule_run(net);
                }
            }
            if !kit::s(&self.info, "estimate").is_empty() { kit::muted(ui, kit::s(&self.info, "estimate")); }
            kit::muted(ui, "Nothing runs unless you schedule it. A run starts after 15 minutes without mouse or keyboard, stops when you use the PC or open a game, and carries on after 15 quiet minutes until its hours are over. Other jobs go first.");
        });
        let run = &self.info["run"];
        if !kit::s(run, "says").is_empty() {
            ui.horizontal_wrapped(|ui| {
                kit::muted(ui, if kit::s(run, "state") == "running" { "This run" } else { "Last run" });
                kit::state_badge(ui, kit::s(run, "state"));
                let rate = kit::n(run, "perHour");
                kit::muted(ui, &format!("{}{}", kit::s(run, "says"), if rate > 0.0 { format!(" About {rate:.0} an hour.") } else { String::new() }));
            });
        }
    }

    fn stack(&mut self, ui: &mut Ui, net: &mut Net) {
        heading(ui, "Things to work on");
        kit::card(ui, |ui| {
            for i in kit::arr(&self.info, "stack") {
                let (dot, word) = state(kit::s(i, "state"));
                ui.horizontal_wrapped(|ui| {
                    badge(ui, dot, word);
                    ui.label(strong(kit::s(i, "title"), BODY));
                    let out = kit::s(i, "state") == "out";
                    if kit::s(i, "kind") == "point" && (out || kit::s(i, "state") == "next") && kit::act(ui, Kind::Ghost, if out { "Take back in" } else { "Leave out" }, net.busy("skill")) {
                        net.post("skill", "/api/improve/skill", json!({ "point": kit::s(i, "point"), "out": !out }));
                    }
                });
                kit::muted(ui, kit::s(i, "says"));
            }
            kit::muted(ui, "A run takes the worst weak point first and answers several questions at the same time. A finished one is opened again only if the app, the model or the questions change and its score falls.");
        });
    }

    fn lessons(&mut self, ui: &mut Ui, net: &mut Net) {
        let list = kit::arr(&self.info, "lessons").to_vec();
        if list.is_empty() { return; }
        heading(ui, "Queue of lessons");
        kit::card(ui, |ui| {
            kit::muted(ui, "Questions it gets right only sometimes, each with one of its right answers. They are also in Datasets, as Self-improvement. Nothing trains on them until you start a training.");
            let mut points: Vec<&str> = list.iter().map(|l| kit::s(l, "point")).collect();
            points.dedup();
            for p in points {
                let of: Vec<&Value> = list.iter().filter(|l| kit::s(l, "point") == p).collect();
                kit::fold(ui, &format!("lessons-{p}"), &format!("{p} ({})", of.len()), |ui| for l in of {
                    ui.label(kit::s(l, "question"));
                    kit::muted(ui, &format!("Right {} times. {}", kit::s(l, "right"), kit::strs(l, "tools").join(", ")));
                    kit::muted(ui, kit::s(l, "answer"));
                    if kit::act(ui, Kind::Ghost, "Remove", net.busy("skill")) { net.post("skill", "/api/improve/skill", json!({ "lesson": kit::s(l, "id") })); }
                    ui.separator();
                });
            }
        });
    }

    fn versions(&mut self, ui: &mut Ui, net: &mut Net) {
        let changed = kit::arr(&self.info, "changed").to_vec();
        if changed.is_empty() { return; }
        heading(ui, "Saved versions");
        for c in &changed {
            let (skill, now) = (kit::s(c, "skill"), kit::n(c, "now") as usize);
            kit::card(ui, |ui| {
                ui.label(strong(skill, BODY));
                for (n, v) in kit::arr(c, "versions").iter().enumerate().rev() {
                    ui.horizontal_wrapped(|ui| {
                        if n == now { badge(ui, Status::Ok, "In use"); }
                        else if kit::act(ui, Kind::Ghost, "Use this version", net.busy("skill")) { net.post("skill", "/api/improve/skill", json!({ "skill": skill, "version": n })); }
                        // The last edit is undone by going back; an earlier one can be taken out alone.
                        if n < now && !kit::s(v, "from").is_empty() && kit::act(ui, Kind::Ghost, "Undo only this edit", net.busy("skill")) { net.post("skill", "/api/improve/skill", json!({ "skill": skill, "version": n, "only": true })); }
                        kit::muted(ui, &format!("Version {}. {}", n + 1, kit::s(v, "why")));
                    });
                }
            });
        }
    }
}

impl Tool for Improve {
    fn id(&self) -> &'static str { "improve" }
    fn title(&self) -> &'static str { "Self-improvement" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "flask" }
    fn load(&mut self, net: &mut Net) { self.refresh(net); }
    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        match (tag, kit::settle(r)) {
            ("view", Ok(v)) => {
                if self.day.is_empty() { self.day = kit::num_text(&v["day"]); }
                self.info = v;
            }
            (_, Ok(_)) => { self.msg.clear(); self.refresh(net); }
            (_, Err(e)) => self.msg = e,
        }
    }
    fn show(&mut self, ui: &mut Ui, net: &mut Net, _lab: &Value) {
        kit::muted(ui, "Your model works on its own weak points while you are away: it reads what it got wrong, makes a small edit to its skill, and tests the new version against the old one. Nothing goes into use without your yes, and any change can be undone. It all stays on this computer.");
        let now = ui.ctx().input(|i| i.time);
        if !self.info["job"].is_null() {
            if now - self.last > 5.0 && !net.busy("view") { self.last = now; self.refresh(net); }
            ui.ctx().request_repaint_after(std::time::Duration::from_secs(5));
        }
        if self.info.is_null() { kit::muted(ui, "Loading."); kit::error(ui, &self.msg); return; }
        kit::error(ui, &self.msg);
        self.proposals(ui, net);
        self.schedule(ui, net);
        self.stack(ui, net);
        let problem = kit::s(&self.info, "problem");
        if !problem.is_empty() { kit::muted(ui, problem); kit::mono(ui, kit::s(&self.info, "folder")); }
        self.tries(ui);
        self.lessons(ui, net);
        self.versions(ui, net);
    }
}
