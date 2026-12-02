//! Best-of-N answers: rejection-sampling fine-tune and DPO with an LLM judge. Bob's Playground page "Best answers"
//! (public/lab-best.js, src/lab-best.js). The smaller model answers each question N times, a bigger model scores the
//! answers, and the smaller one is trained on its best answers, on better-or-worse pairs (DPO), or both; optionally
//! only on the parts an fNRI scan shows a skill uses (sparse fine-tuning).
use crate::kit::{self, Group, Net, Tool};
use crate::tools::finetune::source::{self, Act, Source};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind};
use serde_json::{json, Value};

const WAYS: [(&str, &str, &str); 3] = [
    ("best", "Best-of-N rejection sampling", "Trained on its best answer to each question. Keeps its own voice, and mends what pruning or quantization broke."),
    ("pairs", "DPO (direct preference optimisation)", "Learns to lean toward the better of two of its answers, and away from the worse."),
    ("both", "Both", "The best answers first, then the pairs."),
];

pub struct Best {
    /// The brain's `/api/lab/best` view.
    pub view: Value,
    pub msg: String,
    pub name: String,
    pub learner: String,
    pub judge: String,
    /// "own" (the original its file names) or "source".
    pub weights_pick: String,
    pub weights: Source,
    /// "set" or "source".
    pub q_pick: String,
    pub set_id: String,
    pub questions: Source,
    pub answers: i64,
    pub limit: i64,
    pub way: String,
    pub rescue: bool,
    pub key: bool,
    /// "none", "file" (an fNRI parts list) or "skill" (the experts one skill uses).
    pub t_pick: String,
    pub t_file: String,
    pub t_rec: String,
    pub t_skill: String,
    pub rented: bool,
    pub plan: Value,
    pub done: String,
    pub ask_unload: Vec<String>,
    /// `/api/lab/best/parts` for the learner: fNRI recordings and saved parts lists.
    pub parts: Value,
}

impl Default for Best {
    fn default() -> Self {
        Best {
            view: Value::Null, msg: String::new(), name: String::new(), learner: String::new(), judge: String::new(), weights_pick: "own".into(), weights: Source::default(),
            q_pick: "set".into(), set_id: String::new(), questions: Source::default(), answers: 4, limit: 200, way: "best".into(), rescue: true, key: true,
            t_pick: "none".into(), t_file: String::new(), t_rec: String::new(), t_skill: String::new(), rented: false, plan: Value::Null, done: String::new(), ask_unload: Vec::new(), parts: Value::Null,
        }
    }
}

impl Best {
    fn targets(&self) -> Value {
        if self.t_pick == "file" && !self.t_file.is_empty() { json!({ "kind": "file", "id": self.t_file }) }
        else if self.t_pick == "skill" && !self.t_rec.is_empty() && !self.t_skill.is_empty() { json!({ "kind": "skill", "recording": self.t_rec, "skill": self.t_skill }) }
        else { json!({ "kind": "none" }) }
    }
    /// The form as the brain reads it (Bob's `out()`).
    pub fn body(&self) -> Value {
        let mut o = json!({ "name": self.name, "learner": self.learner, "judge": self.judge, "answers": self.answers, "limit": self.limit, "way": self.way,
            "rescue": self.rescue, "key": self.key, "where": if self.rented { "rented" } else { "" } });
        if self.weights_pick == "source" { o["weights"] = self.weights.out().unwrap_or(json!({})); }
        o["questions"] = if self.q_pick == "set" { json!({ "kind": "set", "id": self.set_id }) } else { self.questions.out().unwrap_or(json!({})) };
        o["targets"] = self.targets();
        o
    }
    pub fn reload(&mut self, net: &mut Net) { net.get("view", "/api/lab/best"); }
    /// Plans only once both models are picked, like Bob.
    pub fn replan(&mut self, net: &mut Net) {
        self.plan = Value::Null; self.done.clear();
        if self.learner.is_empty() || self.judge.is_empty() { return; }
        net.post("plan", "/api/lab/best/plan", self.body());
    }
    /// Picks the learner: the judge and the parts reset, its fNRI parts are read, then it plans again.
    pub fn set_learner(&mut self, net: &mut Net, id: &str) {
        self.learner = id.to_string(); self.judge.clear();
        self.t_pick = "none".into(); self.t_file.clear(); self.t_rec.clear(); self.t_skill.clear();
        self.parts = Value::Null;
        if !self.learner.is_empty() { net.post("parts", "/api/lab/best/parts", json!({ "brain": self.learner })); }
        self.replan(net);
    }
    pub fn start(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        let mut b = self.body(); b["unload"] = json!(unload);
        net.post("start", "/api/lab/best/start", b);
    }
    pub fn use_run(&mut self, net: &mut Net, id: &str) { net.post("use", "/api/lab/best/use", json!({ "id": id })); }
    pub fn look(&mut self, net: &mut Net, which: &str) {
        if which == "weights" { self.weights.look(net, "look-weights", "model") } else { self.questions.look(net, "look-questions", "dataset") }
    }

    fn parts_view(&mut self, ui: &mut Ui) {
        if self.learner.is_empty() { return; }
        let recs = kit::arr(&self.parts, "recordings").to_vec();
        let lists = kit::arr(&self.parts, "lists").to_vec();
        widgets::heading(ui, "Sparse fine-tuning (chosen experts only)");
        ui.radio_value(&mut self.t_pick, "none".to_string(), "The whole model: small changes spread through every layer");
        ui.add_enabled_ui(!lists.is_empty(), |ui| { ui.radio_value(&mut self.t_pick, "file".to_string(), "A parts list saved in fNRI"); });
        kit::muted(ui, if lists.is_empty() { "None yet for this model. In fNRI, Use these for training saves one." } else { "A skill's experts, the blocks you dialled, or the blocks that moved most." });
        if self.t_pick == "file" && !lists.is_empty() {
            let items: Vec<(String, String)> = lists.iter().map(|l| (kit::s(l, "id").to_string(), format!("{} ({} parts)", if kit::s(l, "label").is_empty() { kit::s(l, "id") } else { kit::s(l, "label") }, kit::num_text(&l["count"])))).collect();
            source::pick_or(ui, "bst-tfile", &mut self.t_file, &items, "Pick one");
        }
        ui.add_enabled_ui(!recs.is_empty(), |ui| { ui.radio_value(&mut self.t_pick, "skill".to_string(), "The experts one skill uses"); });
        kit::muted(ui, if recs.is_empty() { "Scan this model in fNRI first (Interpretability, fNRI)." } else { "Read from an fNRI scan: only the experts that lean to that skill learn; everything else stays frozen." });
        if self.t_pick == "skill" && !recs.is_empty() {
            ui.horizontal_wrapped(|ui| {
                let items: Vec<(String, String)> = recs.iter().map(|r| (kit::s(r, "id").to_string(), format!("{}{}", if kit::s(r, "name").is_empty() { kit::s(r, "id") } else { kit::s(r, "name") }, if kit::s(r, "when").is_empty() { String::new() } else { format!(" | {}", kit::s(r, "when")) }))).collect();
                if source::pick_or(ui, "bst-trec", &mut self.t_rec, &items, "Which scan") { self.t_skill.clear(); }
                if let Some(rec) = recs.iter().find(|r| kit::s(r, "id") == self.t_rec) {
                    source::pick_or(ui, "bst-tskill", &mut self.t_skill, &kit::pairs(kit::arr(rec, "skills")), "Which skill");
                }
            });
        }
    }

    fn plan_view(&mut self, ui: &mut Ui, net: &mut Net) {
        if self.plan.is_null() { return; }
        let p = self.plan.clone();
        let here = kit::s(&p, "where") == "here";
        kit::card(ui, |ui| {
            if p["fit"].is_object() {
                ui.horizontal_wrapped(|ui| {
                    widgets::badge(ui, if here { widgets::Status::Ok } else { widgets::Status::Warn }, if here { "Trains here" } else { "Training goes rented" });
                    ui.label(kit::s(&p["fit"], "why"));
                });
                if !here { kit::muted(ui, "Sampling and judging run here; the training goes rented."); }
            }
            let mins = kit::n(&p, "minutes");
            if mins > 0.0 {
                let time = if mins < 60.0 { format!("{} minute{}", mins as i64, if mins as i64 == 1 { "" } else { "s" }) } else { format!("{} hours", (mins / 6.0).round() / 10.0) };
                let teach = if here && kit::n(&p, "teachHours") > 0.0 { format!(" Then training, {}.", source::hours_text(kit::n(&p, "teachHours"))) } else { String::new() };
                let disk = if here && p["disk"].is_object() { format!(" It needs about {} GB of disk while it works.", kit::num_text(&p["disk"]["work"])) } else { String::new() };
                ui.label(format!("Sampling and judging: about {time} for {} questions, {} answers each.{teach}{disk}", kit::num_text(&p["questions"]["count"]), kit::num_text(&p["answers"])));
            }
            source::checks(ui, &p);
        });
        if let Some(go) = source::unload_offer(ui, &self.ask_unload, "This run") { if go { self.start(net, true) } else { self.ask_unload.clear() } }
        let blocked = !kit::strs(&p, "problems").is_empty();
        if kit::act(ui, Kind::Primary, if here { "Start" } else { "Sample and judge here, then save a Forge plan" }, blocked || net.busy("start")) { self.start(net, false); }
        if !self.done.is_empty() { ui.label(&self.done); }
    }

    fn runs(&mut self, ui: &mut Ui, net: &mut Net) {
        let runs = kit::arr(&self.view, "runs").to_vec();
        if runs.is_empty() { return; }
        widgets::heading(ui, "Recent runs");
        for r in runs {
            let id = kit::s(&r, "id").to_string();
            kit::card(ui, |ui| {
                source::run_head(ui, &r);
                let t = &r["report"];
                if !t.is_object() { kit::error(ui, kit::s(&r, "error")); return; }
                if !kit::s(t, "saw").is_empty() { ui.label(format!("Summary: {}", kit::s(t, "saw"))); }
                kit::muted(ui, &format!("Held-out questions: never trained on, asked before and after, scored by {} (out of 100).", if kit::s(t, "judgeName").is_empty() { "the judge" } else { kit::s(t, "judgeName") }));
                egui::Grid::new(("bst-rep", id.as_str())).num_columns(3).striped(true).show(ui, |ui| {
                    ui.label(""); ui.label(widgets::strong("Before", SMALL)); ui.label(widgets::strong("After", SMALL)); ui.end_row();
                    ui.label(format!("Held-out questions ({})", kit::num_text(&t["held"]))); ui.label(kit::num_text(&t["before"]["judge"])); ui.label(kit::num_text(&t["after"]["judge"])); ui.end_row();
                    if t["made"].is_object() { ui.label("Quick quiz"); ui.label(kit::num_text(&t["from"]["score"])); ui.label(kit::num_text(&t["made"]["score"])); ui.end_row(); }
                });
                let mut line = format!("{} questions; {} best answers", kit::num_text(&t["asked"]), kit::num_text(&t["taughtBest"]));
                if kit::n(t, "rescued") > 0.0 { line += &format!(" ({} written by the judge, where none of its own was good enough)", kit::num_text(&t["rescued"])); }
                line += &format!(" and {} pairs to learn from. ", kit::num_text(&t["pairs"]));
                if kit::n(t, "checked") > 0.0 { line += &format!("{} had a short exact answer, so a checker scored them instead of the judge. ", kit::num_text(&t["checked"])); }
                let un = kit::n(t, "unreadable") as i64;
                if un > 0 { line += &format!("{un} judgement{} could not be parsed and {} skipped. ", if un == 1 { "" } else { "s" }, if un == 1 { "was" } else { "were" }); }
                if t["parts"].is_object() {
                    line += &format!("{} modules changed", kit::num_text(&t["parts"]["modules"]));
                    if kit::n(&t["parts"], "fellBack") > 0.0 { line += &format!("; {} picked parts could not be trained on their own, so the block around each one learned instead", kit::num_text(&t["parts"]["fellBack"])); }
                    line += ". ";
                }
                if kit::n(t, "sizeGB") > 0.0 { line += &format!("{} GB.", kit::num_text(&t["sizeGB"])); }
                kit::muted(ui, line.trim());
                let ex = kit::arr(t, "examples");
                if !ex.is_empty() {
                    kit::fold(ui, &format!("bst-ex-{id}"), "Best and worst answers, side by side", |ui| {
                        for x in ex {
                            ui.label(widgets::strong(kit::s(x, "question"), SMALL));
                            ui.label(format!("Best ({} of 10): {}", kit::num_text(&x["bestScore"]), kit::s(x, "best")));
                            ui.label(format!("Worst ({} of 10): {}", kit::num_text(&x["worstScore"]), kit::s(x, "worst")));
                            widgets::divider(ui);
                        }
                    });
                }
                if !kit::s(t, "line").is_empty() { ui.label(kit::s(t, "line")); }
                if t["made"].is_object() {
                    kit::muted(ui, &format!("Made here. It never becomes your default model on its own: Use adds it to the model list, and you pick it. To see which blocks moved, scan it and {} in fNRI with the same skill and open Before and after.", kit::s(&r, "from")));
                    let used = kit::b(&r, "used");
                    if kit::act(ui, Kind::Primary, if used { "In use" } else { "Use this model" }, used || net.busy("use")) { self.use_run(net, &id); }
                }
            });
        }
    }
}

impl Tool for Best {
    fn id(&self) -> &'static str { "best" }
    fn title(&self) -> &'static str { "Best-of-N answers" }
    fn group(&self) -> Group { Group::Make }
    fn icon(&self) -> &'static str { "check" }

    fn load(&mut self, net: &mut Net) { self.reload(net); }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        match tag {
            "view" => match kit::settle(r) {
                Ok(v) => { if self.answers == 0 { self.answers = kit::n(&v, "answersDefault") as i64; } self.view = v; }
                Err(e) => self.msg = e,
            },
            "parts" => self.parts = kit::settle(r).unwrap_or_else(|_| json!({ "recordings": [], "lists": [] })),
            "plan" => self.plan = kit::settle(r).unwrap_or_else(|e| json!({ "problems": [e], "notes": [] })),
            "start" => {
                match kit::settle(r) { Ok(v) => self.ask_unload = source::need_unload(&v), Err(e) => self.msg = e }
                self.reload(net); net.reload_lab = true;
            }
            "use" => match kit::settle(r) {
                Ok(_) => { self.done = "It is in the model list now. Pick it when you want it.".into(); self.reload(net); net.reload_lab = true; }
                Err(e) => self.msg = e,
            },
            "look-weights" => { self.weights.looked(r); self.replan(net); }
            "look-questions" => { self.questions.looked(r); self.replan(net); }
            _ => {}
        }
    }

    fn event(&mut self, ev: &Value, net: &mut Net) {
        if !self.view.is_null() && source::run_ended(ev, &["best"]) { self.reload(net); }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, _lab: &Value) {
        kit::muted(ui, "Rejection-sampling fine-tune and DPO, with an LLM judge. The smaller model answers each question several times, a bigger model scores the answers, and the smaller one learns from its best. Free here; if it is too big to train on this graphics card, it is saved as a Forge plan.");
        if self.view.is_null() {
            if net.busy("view") { kit::muted(ui, "Reading your models..."); }
            kit::error(ui, &self.msg);
            return;
        }
        let v = self.view.clone();
        if !kit::b(&v["trainer"], "ok") { kit::muted(ui, &format!("Training here needs the Trainer pack (about {} GB); Fine-tuning installs it.", kit::num_text(&v["trainer"]["sizeGB"]))); }

        widgets::setting_row(ui, "Name for the new model", "", |ui| ui.add(egui::TextEdit::singleline(&mut self.name).char_limit(40).desired_width(220.0)));
        let brains = kit::arr(&v, "brains").to_vec();
        let label = |b: &Value| format!("{}{}", kit::s(b, "name"), if kit::n(b, "paramsB") > 0.0 { format!(" | {}B", kit::num_text(&b["paramsB"])) } else { String::new() });
        let all: Vec<(String, String)> = brains.iter().map(|b| (kit::s(b, "id").to_string(), label(b))).collect();
        let mut learner = self.learner.clone();
        widgets::setting_row(ui, "Policy model (learns)", "", |ui| source::pick_or(ui, "bst-learner", &mut learner, &all, "Pick one"));
        if learner != self.learner { self.set_learner(net, &learner); }
        let l = brains.iter().find(|b| kit::s(b, "id") == self.learner).cloned();
        let lp = l.as_ref().map(|b| kit::n(b, "paramsB")).unwrap_or(-1.0);
        let judges: Vec<(String, String)> = brains.iter().filter(|b| kit::s(b, "id") != self.learner && (l.is_none() || kit::n(b, "paramsB") > lp)).map(|b| {
            let same = l.as_ref().map(|x| !kit::s(b, "family").is_empty() && kit::s(b, "family") == kit::s(x, "family")).unwrap_or(false);
            (kit::s(b, "id").to_string(), format!("{}{}", label(b), if same { " | same family" } else { "" }))
        }).collect();
        let mut judge = self.judge.clone();
        widgets::setting_row(ui, "Judge model (bigger)", "", |ui| ui.add_enabled_ui(!self.learner.is_empty(), |ui| source::pick_or(ui, "bst-judge", &mut judge, &judges, if !self.learner.is_empty() && judges.is_empty() { "None here is bigger" } else { "Pick one" })).inner);
        let mut replan = false;
        if judge != self.judge { self.judge = judge; replan = true; }

        let before = (self.set_id.clone(), self.answers, self.limit, self.way.clone(), self.rescue, self.key, self.t_pick.clone(), self.t_file.clone(), self.t_skill.clone(), self.rented);
        let picks = (self.weights_pick.clone(), self.q_pick.clone(), self.t_rec.clone());

        widgets::heading(ui, "Full weights, for training");
        ui.radio_value(&mut self.weights_pick, "own".to_string(), "The original its file names (for a model that was only quantized)");
        ui.radio_value(&mut self.weights_pick, "source".to_string(), "From elsewhere (for a pruned model: its own full-size folder, Hugging Face, or a link)");
        if self.weights_pick == "source" { match self.weights.show(ui, "bst-src-weights", "Where they are", "model") { Act::Look => self.look(net, "weights"), Act::Changed => self.plan = Value::Null, Act::None => {} } }

        widgets::heading(ui, "Questions");
        ui.radio_value(&mut self.q_pick, "set".to_string(), "A dataset from the Lab");
        if self.q_pick == "set" {
            kit::muted(ui, "Only the questions are used; each example's own answer helps the judge, and checks short exact answers.");
            let sets: Vec<(String, String)> = kit::arr(&v, "sets").iter().map(|x| (kit::s(x, "id").to_string(), format!("{} ({})", kit::s(x, "name"), kit::num_text(&x["count"])))).collect();
            if sets.is_empty() { kit::muted(ui, "No datasets yet. Datasets, Synthetic data or Dataset building, makes one."); } else { source::pick_or(ui, "bst-set", &mut self.set_id, &sets, "Pick one"); }
        }
        ui.radio_value(&mut self.q_pick, "source".to_string(), "From elsewhere: a .jsonl file, a Hugging Face dataset file, or a link");
        if self.q_pick == "source" { match self.questions.show(ui, "bst-src-questions", "Where they are", "dataset") { Act::Look => self.look(net, "questions"), Act::Changed => self.plan = Value::Null, Act::None => {} } }

        let nums = |k: &str| -> Vec<(String, String)> { kit::arr(&v, k).iter().map(|x| (kit::num_text(x), kit::num_text(x))).collect() };
        let mut limit = self.limit.to_string(); let shown = limit.clone();
        widgets::setting_row(ui, "Questions", "How many are read from the dataset.", |ui| kit::pick(ui, "bst-limit", &mut limit, &nums("limits"), &shown));
        self.limit = limit.parse().unwrap_or(self.limit);
        let mut answers = self.answers.to_string(); let shown = answers.clone();
        widgets::setting_row(ui, "Samples per question (N)", "", |ui| kit::pick(ui, "bst-answers", &mut answers, &nums("answers"), &shown));
        self.answers = answers.parse().unwrap_or(self.answers);

        widgets::heading(ui, "Method");
        for (id, l, hint) in WAYS { ui.radio_value(&mut self.way, id.to_string(), l); kit::muted(ui, hint); }
        widgets::setting_row(ui, "Let the judge answer when none is good enough", &format!("Otherwise a question where every answer scored under {} out of 10 is skipped.", kit::num_text(&v["good"])), |ui| widgets::switch(ui, &mut self.rescue));
        widgets::setting_row(ui, "Use each example's own answer as a reference", "The judge sees it as a known good answer, and short exact answers are checked against it.", |ui| widgets::switch(ui, &mut self.key));
        self.parts_view(ui);
        widgets::setting_row(ui, "Train on rented GPUs anyway", "Sampling and judging still run here; the best answers are saved as a Forge plan with the caps at 0.", |ui| widgets::switch(ui, &mut self.rented));

        let after = (self.set_id.clone(), self.answers, self.limit, self.way.clone(), self.rescue, self.key, self.t_pick.clone(), self.t_file.clone(), self.t_skill.clone(), self.rented);
        if after != before { replan = true; }
        if picks.0 != self.weights_pick || picks.1 != self.q_pick || picks.2 != self.t_rec { self.plan = Value::Null; }
        if replan { self.replan(net); }
        source::gap(ui);
        if kit::act(ui, Kind::Secondary, "Check it", net.busy("plan")) { self.replan(net); }
        self.plan_view(ui, net);
        kit::error(ui, &self.msg);
        self.runs(ui, net);
    }
}
