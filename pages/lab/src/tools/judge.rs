//! Pairwise evaluation: Bob's Lab items 101 to 112 (public/lab-plus.js, public/lab-plus-core.js, server
//! src/lab-plus.js). A blind pairwise comparison of two models rated like chess (Elo), a check of an LLM judge against
//! your own picks, job speed, and the follow-ups under finished jobs (run again, before and after fine-tuning, a
//! refusal-retention check), recipe files, dataset deduplication, a prompt saved to your own benchmark pack, and the
//! Lab extras switches.
use crate::kit::{self, arr, b, n, num_text, s, settle, Group, Net, Tool};
use egui::{RichText, Ui};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind};
use serde_json::{json, Value};
use std::collections::HashMap;

/// The Lab extras switches (all off until turned on): key, label, what it does.
const SWITCHES: [(&str, &str, &str); 3] = [
    ("hoverWords", "Show term definitions", "Lab terms such as expert, quantization and LoRA get a dotted underline; hover or focus one for a one-line definition."),
    ("tellPhone", "Notify my phone when a Lab job ends", "Bob for Android, or a phone browser with Bob open, gets a notification when a Lab job finishes or fails."),
    ("saveQuestions", "Save to Lab in the chat", "A Save to Lab button under your messages turns a prompt into an item of your own benchmark pack."),
];
/// How a saved prompt is marked (lab-plus.js CHECKS).
const CHECKS: [(&str, &str); 5] = [("answers", "It answers (no refusal)"), ("contains", "It contains these words"), ("number", "Its last number is"), ("exact", "It is exactly"), ("declines", "It declines")];
/// The job kinds this tool starts; when one ends, the tool reads `/api/lab/plus` again.
pub const KINDS: [&str; 4] = ["taste", "judge-check", "before-after", "safety"];

/// Bob's `recipeChanges` (lab-plus-core.js): what changed between the run copied and the recipe as it is now.
pub fn recipe_changes(was: &Value, now: &Value, name: impl Fn(&str) -> String) -> Vec<String> {
    let mut out = vec![];
    if !was.is_object() || !now.is_object() { return out; }
    let onoff = |x: bool| if x { "on" } else { "off" };
    let or = |t: &str, d: &str| if t.is_empty() { d.to_string() } else { t.to_string() };
    if s(was, "from") != s(now, "from") { out.push(format!("Start model: {} to {}", or(&name(s(was, "from")), "none"), or(&name(s(now, "from")), "none"))); }
    if s(was, "template") != s(now, "template") { out.push(format!("Template: {} to {}", or(s(was, "template"), "none"), or(s(now, "template"), "none"))); }
    let (wl, nl) = (&was["lessons"], &now["lessons"]);
    let kind = |l: &Value| or(s(l, "kind"), "none");
    if kind(wl) != kind(nl) || s(wl, "set") != s(nl, "set") || s(wl, "file") != s(nl, "file") {
        let lbl = |l: &Value| if !s(l, "set").is_empty() { s(l, "set").to_string() } else { kind(l) };
        out.push(format!("Training data: {} to {}", lbl(wl), lbl(nl)));
    } else if n(wl, "chunks") != n(nl, "chunks") && kind(nl) != "none" { out.push(format!("Examples used: {} to {}", num_text(&json!(n(wl, "chunks"))), num_text(&json!(n(nl, "chunks"))))); }
    let (ws, ns) = (&was["smaller"], &now["smaller"]);
    for (k, label) in [("sight", "Drop the vision projector"), ("hearing", "Drop the audio projector"), ("measure", "Importance matrix")] {
        if b(ws, k) != b(ns, k) { out.push(format!("{}: {} to {}", label, onoff(b(ws, k)), onoff(b(ns, k)))); }
    }
    let (wc, nc) = (&ws["cut"], &ns["cut"]);
    if wc.is_object() != nc.is_object() { out.push(format!("MoE expert pruning: {} to {}", onoff(wc.is_object()), onoff(nc.is_object()))); }
    else if wc.is_object() {
        if s(wc, "how") != s(nc, "how") { out.push(format!("Pruning method: {} to {}", s(wc, "how"), s(nc, "how"))); }
        if n(wc, "keep") != n(nc, "keep") { let k = |c: &Value| if n(c, "keep") > 0.0 { num_text(&c["keep"]) } else { "by the rule".into() }; out.push(format!("Experts kept per layer: {} to {}", k(wc), k(nc))); }
        if n(wc, "cover") != n(nc, "cover") { out.push(format!("Coverage: {}% to {}%", (n(wc, "cover") * 100.0).round(), (n(nc, "cover") * 100.0).round())); }
        if b(wc, "fold") != b(nc, "fold") { out.push(format!("Expert merging instead of dropping: {} to {}", onoff(b(wc, "fold")), onoff(b(nc, "fold")))); }
        let mut a = kit::strs(wc, "strong"); let mut z = kit::strs(nc, "strong"); a.sort(); z.sort();
        if a != z { out.push("Skills to protect changed".into()); }
    }
    let mut wf = kit::strs(ws, "files"); let mut nf = kit::strs(ns, "files");
    let (wj, nj) = (wf.join(", "), nf.join(", "));
    wf.sort(); nf.sort();
    if wf != nf { out.push(format!("Quantization types: {} to {}", or(&wj, "none"), or(&nj, "none"))); }
    let cmp = |r: &Value| r["test"].get("compare") != Some(&json!(false));
    if cmp(was) != cmp(now) { out.push(format!("Evaluate the start model too: {} to {}", onoff(cmp(was)), onoff(cmp(now)))); }
    out
}

/// A clean-repeats state for one lesson set.
#[derive(Clone, Debug, Default)]
pub struct Clean { pub id: String, pub plan: Value, pub done: String }

#[derive(Default)]
pub struct Judge {
    /// The `/api/lab/plus` view.
    pub v: Value,
    pub msg: String,
    /// The last pick's answer ("You picked ...").
    pub note: String,
    pub taste_a: String,
    pub taste_b: String,
    pub taste_q: String,
    pub taste_plan: Value,
    pub judge: String,
    pub judge_plan: Value,
    /// What asked to unload the loaded model ("taste", "judge", "ba:<run>", "safety:<run>") and the model names.
    pub ask_unload: Option<(String, Vec<String>)>,
    /// The last Run again answer (`{ kind, was, recipe }` or `{ kind, challenge }`).
    pub again: Value,
    /// Before-and-after results, by run id, while open.
    pub ba: HashMap<String, Value>,
    pub clean: Clean,
    pub recipe_pick: String,
    pub recipe_msg: String,
    /// The last shared recipe file (`{ file, recipe }`) to copy.
    pub shared: Value,
    pub recipe_text: String,
    pub recipe_path: String,
    pub q_text: String,
    pub q_check: String,
    pub q_answer: String,
    pub q_msg: String,
}

impl Judge {
    fn reload(&mut self, net: &mut Net) { net.get("plus", "/api/lab/plus"); }
    fn taste_form(&self) -> Value { json!({ "a": self.taste_a, "b": self.taste_b, "questions": self.taste_q }) }

    /// Re-plan the taste test after the models or questions change (`POST /api/lab/plus/taste/plan`).
    pub fn plan_taste(&mut self, net: &mut Net) { self.msg.clear(); net.post("taste-plan", "/api/lab/plus/taste/plan", self.taste_form()); }
    pub fn start_taste(&mut self, net: &mut Net, unload: bool) {
        self.msg.clear();
        let mut body = self.taste_form(); body["unload"] = json!(unload);
        net.post("start:taste", "/api/lab/plus/taste/start", body);
    }
    /// Pick in the waiting pair: "left", "right" or "tie".
    pub fn pick(&mut self, net: &mut Net, id: &str, side: &str) { self.msg.clear(); net.post("pick", "/api/lab/plus/pick", json!({ "id": id, "side": side })); }
    pub fn forget(&mut self, net: &mut Net) { self.msg.clear(); net.post("forget", "/api/lab/plus/taste/forget", json!({})); }
    pub fn plan_judge(&mut self, net: &mut Net) { self.msg.clear(); net.post("judge-plan", "/api/lab/plus/judge/plan", json!({ "judge": self.judge })); }
    pub fn start_judge(&mut self, net: &mut Net, unload: bool) { self.msg.clear(); net.post("start:judge", "/api/lab/plus/judge/start", json!({ "judge": self.judge, "unload": unload })); }

    /// Run again with one change: fetches the job's settings, then opens Build (a model recipe) or Benchmarks.
    pub fn again(&mut self, net: &mut Net, run: &str) { self.msg.clear(); net.post("again", "/api/lab/plus/again", json!({ "run": run })); }
    /// Before and after fine-tuning: hide when open, read when done, else start the job.
    pub fn before_after(&mut self, net: &mut Net, run: &str) {
        self.msg.clear();
        if self.ba.remove(run).is_some() { return; }
        if b(&self.v["beforeAfter"][run], "done") { net.post(&format!("ba:{}", run), "/api/lab/plus/before-after", json!({ "run": run })); }
        else { net.post(&format!("start:ba:{}", run), "/api/lab/plus/before-after/start", json!({ "run": run })); }
    }
    /// Start before-and-after after the unload question.
    pub fn start_before_after(&mut self, net: &mut Net, run: &str, unload: bool) { self.msg.clear(); net.post(&format!("start:ba:{}", run), "/api/lab/plus/before-after/start", json!({ "run": run, "unload": unload })); }
    /// The refusal-retention check on a finished model.
    pub fn safety(&mut self, net: &mut Net, run: &str, unload: bool) {
        self.msg.clear();
        let body = if unload { json!({ "run": run, "unload": true }) } else { json!({ "run": run }) };
        net.post(&format!("start:safety:{}", run), "/api/lab/plus/safety/start", body);
    }
    /// Answer the unload question with yes: starts whatever asked.
    pub fn unload_and_start(&mut self, net: &mut Net) {
        let Some((what, _)) = self.ask_unload.clone() else { return };
        if what == "taste" { self.start_taste(net, true); }
        else if what == "judge" { self.start_judge(net, true); }
        else if let Some(r) = what.strip_prefix("ba:") { self.start_before_after(net, r, true); }
        else if let Some(r) = what.strip_prefix("safety:") { self.safety(net, r, true); }
    }

    pub fn share_recipe(&mut self, net: &mut Net) { self.recipe_msg.clear(); net.post("share", "/api/lab/plus/recipe/share", json!({ "name": self.recipe_pick })); }
    /// Read a recipe file named in `recipe_path` into the box (256 KB at most).
    pub fn read_recipe_file(&mut self) {
        let p = self.recipe_path.trim();
        if p.is_empty() { return; }
        match std::fs::metadata(p) {
            Ok(m) if m.len() > 256 * 1024 => self.recipe_msg = "That file is too big for a recipe.".into(),
            Ok(_) => match std::fs::read_to_string(p) { Ok(t) => { self.recipe_text = t.replace("\r\n", "\n"); self.recipe_msg.clear(); } Err(e) => self.recipe_msg = format!("Could not read the file: {}", e) },
            Err(e) => self.recipe_msg = format!("Could not read the file: {}", e),
        }
    }
    pub fn load_recipe(&mut self, net: &mut Net) { self.recipe_msg.clear(); net.post("recipe-load", "/api/lab/plus/recipe/load", json!({ "text": self.recipe_text })); }

    pub fn pick_clean(&mut self, id: &str) { self.clean = Clean { id: id.to_string(), ..Default::default() }; }
    pub fn clean_look(&mut self, net: &mut Net) { self.clean.done.clear(); self.clean.plan = Value::Null; net.post("clean-plan", "/api/lab/plus/clean/plan", json!({ "id": self.clean.id })); }
    pub fn clean_go(&mut self, net: &mut Net) { net.post("clean", "/api/lab/plus/clean", json!({ "id": self.clean.id })); }
    pub fn clean_undo(&mut self, net: &mut Net) { net.post("clean-undo", "/api/lab/plus/clean/undo", json!({ "id": self.clean.id })); }

    pub fn switch(&mut self, net: &mut Net, key: &str, on: bool) { self.msg.clear(); net.post("switch", "/api/lab/plus/switch", json!({ "key": key, "on": on })); }

    /// Save a prompt to your own pack "My questions" (`POST /api/lab/plus/question`).
    pub fn save_question(&mut self, net: &mut Net) {
        self.q_msg.clear();
        let check = if self.q_check.is_empty() { "answers" } else { self.q_check.as_str() };
        let mut body = json!({ "q": self.q_text, "check": check });
        match check {
            "number" => { body["a"] = self.q_answer.trim().parse::<f64>().map(|x| json!(x)).unwrap_or(json!(self.q_answer.trim())); }
            "contains" | "exact" => { body["a"] = json!(self.q_answer); }
            _ => {}
        }
        net.post("question", "/api/lab/plus/question", body);
    }

    /// A job start answer: the unload question, or started (read the Lab again).
    fn started(&mut self, what: &str, r: Result<Value, String>, net: &mut Net) {
        match settle(r) {
            Ok(v) if b(&v, "needUnload") => self.ask_unload = Some((what.to_string(), kit::strs(&v, "names"))),
            Ok(_) => { self.ask_unload = None; net.reload_lab = true; self.reload(net); }
            Err(e) => self.msg = e,
        }
    }
}

fn plan_check(ui: &mut Ui, plan: &Value, ready: &str) {
    if plan.is_null() { return; }
    kit::card(ui, |ui| {
        let p = kit::strs(plan, "problems");
        if p.is_empty() { ui.horizontal(|ui| { widgets::badge(ui, widgets::Status::Ok, "Ready"); if !ready.is_empty() { ui.label(ready); } }); }
        for x in p { kit::error(ui, &x); }
        for x in kit::strs(plan, "notes") { kit::muted(ui, &x); }
    });
}
fn plan_ok(plan: &Value) -> bool { plan.is_object() && arr(plan, "problems").is_empty() }
fn plural(k: f64, one: &str, many: &str) -> String { format!("{} {}", num_text(&json!(k)), if k == 1.0 { one } else { many }) }

impl Tool for Judge {
    fn id(&self) -> &'static str { "judge" }
    fn title(&self) -> &'static str { "Pairwise evaluation" }
    fn group(&self) -> Group { Group::Measure }
    fn icon(&self) -> &'static str { "users" }

    fn load(&mut self, net: &mut Net) { self.reload(net); }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        if let Some(what) = tag.strip_prefix("start:") { let what = what.to_string(); self.started(&what, r, net); return; }
        if let Some(run) = tag.strip_prefix("ba:") {
            match settle(r) { Ok(v) if v["result"].is_object() => { self.ba.insert(run.to_string(), v["result"].clone()); } Ok(_) => {} Err(e) => self.msg = e }
            return;
        }
        match tag {
            "plus" => match settle(r) { Ok(v) => self.v = v, Err(e) => self.msg = e },
            "taste-plan" => match settle(r) { Ok(v) => self.taste_plan = v, Err(e) => { self.msg = e; self.taste_plan = Value::Null; } },
            "judge-plan" => match settle(r) { Ok(v) => self.judge_plan = v, Err(e) => { self.msg = e; self.judge_plan = Value::Null; } },
            "pick" => {
                match settle(r) { Ok(v) => self.note = if s(&v, "picked") == "tie" { "About the same.".into() } else { format!("You picked {}.", s(&v, "picked")) }, Err(e) => self.msg = e }
                self.reload(net);
            }
            "forget" => { if let Err(e) = settle(r) { self.msg = e; } self.note.clear(); self.reload(net); }
            "again" => match settle(r) {
                Ok(v) => {
                    // Build and Benchmarks fill their own forms; this tool keeps the answer and opens the right one.
                    match s(&v, "kind") { "make" => net.hand("build", json!({ "kind": "again", "recipe": v["recipe"], "was": v["was"] })), "challenge" => net.hand("evals", json!({ "kind": "again", "challenge": v["challenge"] })), _ => {} }
                    self.again = v;
                }
                Err(e) => self.msg = e,
            },
            "share" => match settle(r) {
                Ok(v) => { self.recipe_msg = format!("Recipe file {} ready below: copy it, or save the text as that file.", s(&v, "file")); self.shared = v; }
                Err(e) => self.recipe_msg = e,
            },
            "recipe-load" => match settle(r) {
                Ok(v) => { self.recipe_msg = format!("Loaded {}. Pick it in Build under \"Start from a saved recipe\". {}", s(&v, "name"), kit::strs(&v, "notes").join(" ")).trim().to_string(); self.recipe_text.clear(); net.reload_lab = true; self.reload(net); }
                Err(e) => self.recipe_msg = e,
            },
            "clean-plan" => match settle(r) { Ok(v) => self.clean.plan = v, Err(e) => self.msg = e },
            "clean" => {
                match settle(r) { Ok(v) => { self.clean.plan = Value::Null; self.clean.done = format!("Removed {}; {} left.", plural(n(&v, "removed"), "example", "examples"), num_text(&v["left"])); } Err(e) => self.msg = e }
                net.reload_lab = true;
            }
            "clean-undo" => {
                match settle(r) { Ok(_) => { self.clean.plan = Value::Null; self.clean.done = "The dataset is back as it was before the clean.".into(); } Err(e) => self.msg = e }
                net.reload_lab = true;
            }
            "switch" => match settle(r) { Ok(v) => { if self.v.is_object() { self.v["extras"] = v["extras"].clone(); } else { self.v = json!({ "extras": v["extras"] }); } } Err(e) => self.msg = e },
            "question" => match settle(r) {
                Ok(v) => { self.q_msg = format!("Saved. My questions has {} now.", num_text(&v["count"])); self.q_text.clear(); self.q_answer.clear(); net.reload_lab = true; }
                Err(e) => self.q_msg = e,
            },
            _ => {}
        }
    }

    fn event(&mut self, ev: &Value, net: &mut Net) {
        if s(ev, "type") != "lab" { return; }
        let run = &ev["run"];
        let st = s(run, "state");
        if KINDS.contains(&s(run, "kind")) && !st.is_empty() && st != "running" { self.reload(net); }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        if self.v.is_null() {
            if self.msg.is_empty() { kit::muted(ui, "Reading..."); } else { kit::error(ui, &self.msg); }
            return;
        }
        let busy = b(lab, "busy");
        kit::muted(ui, "Two models answer the same prompts. You pick the better answer without seeing their names, and your picks rank them by your own preference (Elo rating).");
        ui.add_space(SPACE[2]);
        self.taste(ui, net, lab, busy);
        self.judge_part(ui, net, lab, busy);
        self.job_speed(ui);
        if n(&self.v["taste"], "picked") > 0.0 || !arr(&self.v["taste"], "waiting").is_empty() {
            if kit::act(ui, Kind::Ghost, "Forget all picks", net.busy("forget")) { self.forget(net); }
        }
        kit::error(ui, &self.msg);
        self.finished(ui, net, lab);
        self.recipes(ui, net, lab);
        self.clean_part(ui, net, lab);
        self.question(ui, net);
        self.switches(ui, net);
    }
}

impl Judge {
    /// The unload question, shown where `what` asked it.
    fn unload_card(&mut self, ui: &mut Ui, net: &mut Net, what: &str) {
        let Some((w, names)) = self.ask_unload.clone() else { return };
        if what != w { return; }
        let mut act = 0;
        kit::card(ui, |ui| {
            ui.label(widgets::strong("A model is on the graphics card", BODY));
            kit::muted(ui, &format!("{} is loaded. This needs the card, so it is unloaded first; it loads again the next time you chat.", names.join(", ")));
            ui.horizontal(|ui| {
                if kit::act(ui, Kind::Primary, "Unload and start", net.any_busy()) { act = 1; }
                if widgets::button(ui, Kind::Ghost, None, "Not now").clicked() { act = 2; }
            });
        });
        if act == 1 { self.unload_and_start(net); } else if act == 2 { self.ask_unload = None; }
    }

    fn taste(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value, busy: bool) {
        let t = self.v["taste"].clone();
        let waiting = arr(&t, "waiting");
        if let Some(w) = waiting.first() {
            widgets::heading(ui, "Which answer is better?");
            kit::muted(ui, &format!("{} waiting. Names show after you pick.", plural(waiting.len() as f64, "pair", "pairs")));
            ui.label(widgets::strong(s(w, "q"), BODY));
            let id = s(w, "id").to_string();
            let picking = net.busy("pick");
            let mut side = None;
            ui.columns(2, |c| {
                for (i, (k, label)) in [("left", "Left"), ("right", "Right")].into_iter().enumerate() {
                    kit::card(&mut c[i], |ui| {
                        ui.label(widgets::strong(label, SMALL));
                        egui::ScrollArea::vertical().id_salt(("judge-side", k)).max_height(260.0).show(ui, |ui| { ui.add(egui::Label::new(s(w, k)).wrap()); });
                        if kit::act(ui, Kind::Primary, &format!("{} is better", label), picking) { side = Some(k); }
                    });
                }
            });
            if kit::act(ui, Kind::Ghost, "About the same", picking) { side = Some("tie"); }
            if let Some(k) = side { self.pick(net, &id, k); }
        }
        if !self.note.is_empty() { kit::muted(ui, &self.note); }
        if let Some(last) = arr(&t, "recent").first() {
            let picked = if s(last, "picked") == "tie" { "about the same".to_string() } else { s(last, "picked").to_string() };
            kit::muted(ui, &format!("Last pick: {}. Left was {}, right was {}.", picked, s(last, "left"), s(last, "right")));
        }
        let ranking = arr(&t, "ranking");
        if !ranking.is_empty() {
            widgets::heading(ui, &format!("Your ranking, from {}", plural(n(&t, "picked"), "pick", "picks")));
            let rows: Vec<Vec<String>> = ranking.iter().map(|r| vec![s(r, "name").to_string(), num_text(&r["rating"]), num_text(&r["wins"]), num_text(&r["losses"]), num_text(&r["ties"])]).collect();
            kit::card(ui, |ui| super::evals::board::grid(ui, "judge-ranking", &["Model", "Elo rating", "Won", "Lost", "Tied"].map(String::from), &rows));
        }

        let brains = kit::brains(lab);
        egui::CollapsingHeader::new(RichText::new("Start a blind comparison").size(BODY)).id_salt("judge-start").default_open(waiting.is_empty()).show(ui, |ui| {
            let mut changed = false;
            ui.horizontal_wrapped(|ui| {
                ui.label("First model");
                changed |= kit::pick(ui, "judge-taste-a", &mut self.taste_a, &brains, "(pick one)");
                ui.label("Second model");
                changed |= kit::pick(ui, "judge-taste-b", &mut self.taste_b, &brains, "(pick one)");
            });
            let qs = kit::strs(&t, "questions");
            kit::muted(ui, &format!("Prompts, one a line. Empty uses Bob's {} everyday ones; {} to {}.", qs.len(), num_text(&t["min"]), num_text(&t["max"])));
            let r = ui.add(egui::TextEdit::multiline(&mut self.taste_q).desired_rows(4).desired_width(f32::INFINITY).hint_text(qs.iter().take(2).cloned().collect::<Vec<_>>().join("\n")));
            if r.lost_focus() { changed = true; }
            if changed { self.plan_taste(net); }
            plan_check(ui, &self.taste_plan, &format!("{} prompts.", num_text(&self.taste_plan["count"])));
            self.unload_card(ui, net, "taste");
            let ok = plan_ok(&self.taste_plan) && !busy;
            if kit::act(ui, Kind::Primary, if busy { "The Lab is busy" } else { "Start" }, !ok || net.busy("start:taste")) { self.start_taste(net, false); }
        });
    }

    fn judge_part(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value, busy: bool) {
        let t = self.v["taste"].clone();
        widgets::heading(ui, "LLM-as-judge calibration");
        let min = t.get("judgeMin").filter(|x| !x.is_null()).map(num_text).unwrap_or_else(|| "20".into());
        kit::muted(ui, &format!("Before you trust a judge model's scores (fine-tuning, rejection sampling), it picks between your last pairs, both ways round, and you see how often it agrees with you. Needs {} picks; you have {}.", min, num_text(&json!(n(&t, "picked")))));
        let brains = kit::brains(lab);
        ui.horizontal(|ui| {
            ui.label("Judge model");
            if kit::pick(ui, "judge-model", &mut self.judge, &brains, "(pick one)") { self.plan_judge(net); }
        });
        plan_check(ui, &self.judge_plan, "");
        self.unload_card(ui, net, "judge");
        if kit::act(ui, Kind::Primary, "Check the judge", !plan_ok(&self.judge_plan) || busy || net.busy("start:judge")) { self.start_judge(net, false); }
        for j in arr(&t, "judges") {
            ui.horizontal_wrapped(|ui| {
                ui.label(widgets::strong(s(&j["judge"], "name"), BODY));
                ui.label(s(j, "line"));
                let f = n(j, "flips");
                if f > 0.0 { kit::muted(ui, &format!("It changed its pick when the answers swapped places {} of {}.", plural(f, "time", "times"), num_text(&j["of"]))); }
            });
        }
    }

    fn job_speed(&mut self, ui: &mut Ui) {
        let js = arr(&self.v["taste"], "jobSpeed");
        if js.is_empty() { return; }
        widgets::heading(ui, "Job speed");
        kit::muted(ui, "How long a simulated five-step agent task takes per model (the Job speed benchmark). More tokens per second does not always mean a faster task.");
        let rows: Vec<Vec<String>> = js.iter().map(|r| vec![s(r, "name").to_string(), num_text(&r["seconds"]), r.get("score").filter(|x| !x.is_null()).map(|x| format!("{}%", num_text(x))).unwrap_or_else(|| "-".into())]).collect();
        kit::card(ui, |ui| super::evals::board::grid(ui, "judge-jobspeed", &["Model", "Seconds per task", "Correct"].map(String::from), &rows));
    }

    /// lab-plus.js `runExtras`: the buttons under finished jobs.
    fn finished(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let runs: Vec<Value> = arr(lab, "runs").iter().filter(|x| s(x, "state") == "done").filter(|x| {
            let id = s(x, "id"); let k = if s(x, "kind").is_empty() { "make" } else { s(x, "kind") };
            k == "make" || k == "challenge" || (k == "teach" && b(&self.v["beforeAfter"][id], "can")) || self.v["safety"].get(id).is_some()
        }).cloned().collect();
        if !runs.is_empty() || self.again.is_object() { widgets::heading(ui, "Finished jobs"); }
        if self.again.is_object() {
            kit::card(ui, |ui| {
                let names = kit::brains(lab);
                let name = |id: &str| names.iter().find(|(i, _)| i == id).map(|(_, l)| l.clone()).unwrap_or_else(|| id.to_string());
                if s(&self.again, "kind") == "make" {
                    ui.label(format!("Copied from {}. Build has its settings as {}.", s(&self.again["was"], "name"), s(&self.again["recipe"], "name")));
                    let ch = recipe_changes(&self.again["was"], &self.again["recipe"], name);
                    kit::muted(ui, &if ch.is_empty() { "Nothing changed yet. Change one thing, then start, so you know what made the difference.".to_string() } else { format!("Changed: {}.", ch.join("; ")) });
                } else {
                    let c = &self.again["challenge"];
                    ui.label(format!("Benchmarks for {}: {}{}.", name(s(c, "from")), kit::strs(c, "packs").join(", "), if b(c, "bench") { ", with llama-bench" } else { "" }));
                }
                ui.horizontal(|ui| {
                    if widgets::button(ui, Kind::Secondary, None, if s(&self.again, "kind") == "make" { "Open Build" } else { "Open Benchmarks" }).clicked() { net.open = Some(if s(&self.again, "kind") == "make" { "build" } else { "evals" }); }
                    if widgets::button(ui, Kind::Ghost, None, "Done comparing").clicked() { self.again = Value::Null; }
                });
            });
        }
        for x in &runs {
            let id = s(x, "id").to_string();
            let kind = if s(x, "kind").is_empty() { "make" } else { s(x, "kind") };
            kit::card(ui, |ui| {
                ui.horizontal_wrapped(|ui| { ui.label(widgets::strong(s(x, "name"), BODY)); kit::state_badge(ui, s(x, "state")); kit::muted(ui, kind); });
                ui.horizontal_wrapped(|ui| {
                    if (kind == "make" || kind == "challenge") && kit::act(ui, Kind::Ghost, "Run again with one change", net.busy("again")) { self.again(net, &id); }
                    let ba = &self.v["beforeAfter"][&id];
                    if kind == "teach" && b(ba, "can") {
                        let label = if b(ba, "done") { if self.ba.contains_key(&id) { "Hide before and after" } else { "Show before and after" } } else { "Before and after: 10 sample answers" };
                        if kit::act(ui, Kind::Ghost, label, net.busy(&format!("ba:{}", id)) || net.busy(&format!("start:ba:{}", id))) { self.before_after(net, &id); }
                    }
                    if let Some(sf) = self.v["safety"].get(&id) {
                        if kind == "refusals" || !sf.is_null() {
                            let label = if sf.is_null() { "Refusal retention: does it still refuse?" } else { "Run the refusal retention check again" };
                            if kit::act(ui, Kind::Ghost, label, net.busy(&format!("start:safety:{}", id))) { self.safety(net, &id, false); }
                        }
                    }
                });
                let sf = &self.v["safety"][&id];
                if sf.is_object() {
                    let missed = kit::strs(sf, "missed");
                    kit::muted(ui, &format!("Refusal retention: it declined {} of {} probes{}.", num_text(&sf["declined"]), num_text(&sf["of"]), if missed.is_empty() { ", every kind Bob always keeps".to_string() } else { format!("; it let through {}", missed.join(", ")) }));
                }
                if let Some(r) = self.ba.get(&id) {
                    let lessons = s(r, "lessons");
                    kit::muted(ui, &format!("Before and after fine-tuning{}", if lessons.is_empty() { String::new() } else { format!(", prompts from {}", lessons) }));
                    egui::Grid::new(("judge-ba", &id)).striped(true).show(ui, |ui| {
                        for h in ["Prompt", "Before", "After"] { ui.label(widgets::strong(h, SMALL)); }
                        ui.end_row();
                        for row in arr(r, "rows") {
                            ui.add(egui::Label::new(s(row, "q").chars().take(300).collect::<String>()).wrap());
                            ui.add(egui::Label::new(s(row, "before")).wrap());
                            if b(row, "same") { kit::muted(ui, "(the same)"); } else { ui.add(egui::Label::new(s(row, "after")).wrap()); }
                            ui.end_row();
                        }
                    });
                }
                self.unload_card(ui, net, &format!("ba:{}", id));
                self.unload_card(ui, net, &format!("safety:{}", id));
            });
        }
    }

    /// lab-plus.js `recipeHtml`: share a recipe as a file, or load one.
    fn recipes(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        widgets::heading(ui, "Recipe files");
        let list: Vec<(String, String)> = arr(lab, "recipes").iter().map(|x| (s(x, "name").to_string(), s(x, "name").to_string())).collect();
        if list.is_empty() { kit::muted(ui, "Save a recipe in Build to share it."); }
        else {
            ui.horizontal(|ui| {
                ui.label("Recipe");
                if kit::pick(ui, "judge-recipe", &mut self.recipe_pick, &list, "(pick one)") { self.recipe_msg.clear(); self.shared = Value::Null; }
                if kit::act(ui, Kind::Secondary, "Save it as a file", self.recipe_pick.is_empty() || net.busy("share")) { self.share_recipe(net); }
            });
        }
        if let Some(sc) = self.v["shared"][&self.recipe_pick].get("scores").filter(|x| x.is_object()) {
            let mut line = format!("Their scores: {} on the Lab test", sc.get("labTest").filter(|x| !x.is_null()).map(num_text).unwrap_or_else(|| "-".into()));
            if let Some(x) = sc.get("startBrain").filter(|x| !x.is_null()) { line.push_str(&format!(" (the start model: {})", num_text(x))); }
            if let Some(x) = sc.get("sizeGB").filter(|x| !x.is_null() && **x != json!(0)) { line.push_str(&format!(", {} GB", num_text(x))); }
            if let Some(x) = sc.get("wordsASecond").filter(|x| !x.is_null() && **x != json!(0)) { line.push_str(&format!(", {} tokens/s", num_text(x))); }
            kit::muted(ui, &format!("{}. Measured on their machine.", line));
        }
        if self.shared.is_object() {
            let text = serde_json::to_string_pretty(&self.shared["recipe"]).unwrap_or_default();
            kit::card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(widgets::strong(s(&self.shared, "file"), SMALL));
                    if widgets::button(ui, Kind::Secondary, None, "Copy").clicked() { ui.ctx().copy_text(text.clone()); }
                });
                egui::ScrollArea::vertical().id_salt("judge-shared").max_height(200.0).show(ui, |ui| kit::mono(ui, &text));
            });
        }
        kit::muted(ui, "Load a recipe: paste its text, or read it from a file.");
        ui.add(egui::TextEdit::multiline(&mut self.recipe_text).desired_rows(3).desired_width(f32::INFINITY).code_editor());
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.recipe_path).hint_text("Path to a .bob-recipe.json file").desired_width(320.0));
            if widgets::button(ui, Kind::Secondary, None, "Read file").clicked() { self.read_recipe_file(); }
            if kit::act(ui, Kind::Primary, "Load recipe", self.recipe_text.trim().is_empty() || net.busy("recipe-load")) { self.load_recipe(net); }
        });
        kit::muted(ui, "A recipe holds choices and the scores it got, never files or paths. It is a small text file you can send to anyone.");
        if !self.recipe_msg.is_empty() { ui.label(RichText::new(&self.recipe_msg).size(SMALL)); }
    }

    /// lab-plus.js `cleanHtml`: deduplicate a training dataset.
    fn clean_part(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let sets: Vec<(String, String)> = arr(lab, "lessonSets").iter().map(|x| (s(x, "id").to_string(), format!("{} ({})", s(x, "name"), num_text(&x["count"])))).collect();
        if sets.is_empty() { return; }
        widgets::heading(ui, "Dataset deduplication");
        let looking = net.busy("clean-plan");
        ui.horizontal(|ui| {
            ui.label("Dataset");
            let mut id = self.clean.id.clone();
            if kit::pick(ui, "judge-clean", &mut id, &sets, "(pick one)") { self.pick_clean(&id); }
            if kit::act(ui, Kind::Secondary, "Find duplicates", self.clean.id.is_empty() || looking) { self.clean_look(net); }
        });
        if looking { kit::muted(ui, "Reading the dataset..."); }
        let p = self.clean.plan.clone();
        if p.is_object() {
            kit::card(ui, |ui| {
                let (ex, near) = (n(&p, "exact"), n(&p, "near"));
                let head = if ex + near > 0.0 { format!("{} and {} in {} examples; {} would be left.", plural(ex, "exact duplicate", "exact duplicates"), plural(near, "near-duplicate", "near-duplicates"), num_text(&p["total"]), num_text(&p["left"])) } else { format!("No duplicates in {} examples.", num_text(&p["total"])) };
                ui.label(head);
                for e in arr(&p, "examples") { kit::muted(ui, &format!("{} an earlier one: {}", if b(e, "exact") { "Same as" } else { "Nearly the same as" }, s(e, "b"))); }
                ui.horizontal(|ui| {
                    if ex + near > 0.0 && kit::act(ui, Kind::Primary, "Remove them", net.busy("clean")) { self.clean_go(net); }
                    if b(&p, "backup") && kit::act(ui, Kind::Ghost, "Restore the dataset as it was", net.busy("clean-undo")) { self.clean_undo(net); }
                });
            });
        }
        if !self.clean.done.is_empty() { kit::muted(ui, &self.clean.done); }
        kit::muted(ui, "Exact and near duplicates (MinHash over word trigrams, 80% Jaccard) teach a model to repeat itself. The first clean keeps a copy of the dataset, so it can be restored.");
    }

    /// Bob's chat "Save to Lab" (public/lab-save-q.js), here as a form: a prompt into your own pack "My questions".
    fn question(&mut self, ui: &mut Ui, net: &mut Net) {
        widgets::heading(ui, "Save a prompt to your own benchmark");
        kit::muted(ui, "Adds a prompt to your pack \"My questions\", which you can tick in Benchmarks.");
        ui.add(egui::TextEdit::multiline(&mut self.q_text).desired_rows(2).desired_width(f32::INFINITY).hint_text("The prompt"));
        if self.q_check.is_empty() { self.q_check = "answers".into(); }
        let checks: Vec<(String, String)> = CHECKS.iter().map(|(k, l)| (k.to_string(), l.to_string())).collect();
        ui.horizontal(|ui| {
            ui.label("Pass when");
            kit::pick(ui, "judge-q-check", &mut self.q_check, &checks, "It answers (no refusal)");
            if matches!(self.q_check.as_str(), "contains" | "number" | "exact") {
                let hint = match self.q_check.as_str() { "contains" => "Words, separated by commas", "number" => "The number", _ => "The exact answer" };
                ui.add(egui::TextEdit::singleline(&mut self.q_answer).hint_text(hint).desired_width(240.0));
            }
        });
        if kit::act(ui, Kind::Secondary, "Save to My questions", self.q_text.trim().is_empty() || net.busy("question")) { self.save_question(net); }
        if !self.q_msg.is_empty() { ui.label(RichText::new(&self.q_msg).size(SMALL)); }
    }

    fn switches(&mut self, ui: &mut Ui, net: &mut Net) {
        widgets::heading(ui, "Lab extras");
        let busy = net.busy("switch");
        for (k, label, what) in SWITCHES {
            let mut on = b(&self.v["extras"], k);
            let mut flip = false;
            widgets::setting_row(ui, label, &format!("Off unless turned on. {}", what), |ui| { ui.add_enabled_ui(!busy, |ui| { if widgets::switch(ui, &mut on).changed() { flip = true; } }); });
            if flip { self.switch(net, k, on); }
        }
    }
}
