//! My Lab (Bob's public/lab-mine.js and the runs list in public/lab.js, with public/lab-home-ways.js's run lines and
//! the Lab extras switches and finished-job checks of public/lab-plus.js): what this Lab has made and measured, the
//! jobs with Stop and Use, the step run records, and links to every tool.
use crate::kit::{self, Group, Net, Tool};
use egui::Ui;
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, button, heading, setting_row, switch, Kind};
use serde_json::{json, Value};
use std::collections::HashMap;

pub mod parts;
use parts::{table, Save};

/// Bob's three Lab extras (lab-plus.js SWITCHES), all off until switched on: key, label, description.
pub const SWITCHES: [(&str, &str, &str); 3] = [
    ("hoverWords", "Show word meanings", "Lab terms such as expert, quantization and LoRA get a dotted underline; hover or focus one for a one-line definition."),
    ("tellPhone", "Notify my phone when a Lab job ends", "Bob for Android, or a phone browser with Bob open, gets a notification when a Lab job finishes or fails."),
    ("saveQuestions", "Save to Lab in the chat", "A Save to Lab button under your messages turns a question into a benchmark item, with what a good answer needs."),
];

/// One shelf: id, title, target tool and its button, the empty line, and the tool and button when empty.
pub struct Shelf { pub id: &'static str, pub title: &'static str, pub to: Option<(&'static str, &'static str)>, pub empty: &'static str, pub empty_to: Option<(&'static str, &'static str)> }

pub const SHELVES: [Shelf; 7] = [
    Shelf { id: "brains", title: "Models you made", to: Some(("evals", "Benchmark one")), empty: "None yet. The model builder makes them.", empty_to: Some(("build", "Open Model builder")) },
    Shelf { id: "scores", title: "Benchmark scores", to: Some(("evals", "Open Benchmarks")), empty: "None yet. Run some benchmarks.", empty_to: Some(("evals", "Open Benchmarks")) },
    Shelf { id: "scans", title: "Activation scans", to: Some(("watch", "Open Activation monitor")), empty: "None yet. The activation monitor scans a model.", empty_to: Some(("watch", "Open Activation monitor")) },
    Shelf { id: "ladders", title: "Quantization ladders", to: Some(("ladder", "Open Quantization ladder")), empty: "None yet. A quantization ladder makes one model at several sizes.", empty_to: Some(("ladder", "Open Quantization ladder")) },
    Shelf { id: "sets", title: "Datasets", to: Some(("finetune", "Fine-tune with one")), empty: "None yet. The datasets tool generates or builds one.", empty_to: Some(("datasets", "Open Datasets")) },
    Shelf { id: "recipes", title: "Saved recipes", to: Some(("build", "Open Model builder")), empty: "None yet. Save as recipe, in the model builder, keeps one.", empty_to: Some(("build", "Open Model builder")) },
    Shelf { id: "jobs", title: "Recent jobs", to: None, empty: "Nothing has run yet.", empty_to: None },
];

fn join(parts: &[String]) -> String { parts.iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(", ") }
fn gb(v: &Value, k: &str) -> String { v.get(k).and_then(Value::as_f64).map(|x| format!("{} GB", kit::num_text(&json!(x)))).unwrap_or_default() }
fn opt_num(v: &Value, k: &str) -> Option<String> { v.get(k).filter(|x| x.is_number()).map(kit::num_text) }

/// What goes on each shelf as (name, detail) rows, from the `/api/lab` view (lab-mine.js shelfRows).
pub fn shelf_rows(lab: &Value) -> HashMap<&'static str, Vec<(String, String)>> {
    let mut m = HashMap::new();
    m.insert("brains", kit::arr(lab, "made").iter().map(|x| (kit::s(x, "name").to_string(), join(&[gb(x, "sizeGB"), if kit::s(x, "from").is_empty() { String::new() } else { format!("from {}", kit::s(x, "from")) }]))).collect());
    m.insert("scores", kit::arr(lab, "scores").iter().map(|x| (kit::s(x, "name").to_string(), join(&[opt_num(x, "overall").map(|o| format!("{} out of 100 overall", o)).unwrap_or_else(|| "no overall score yet".into()), kit::s(x, "when").to_string()]))).collect());
    m.insert("scans", kit::arr(lab, "scans").iter().map(|x| {
        let name = if kit::s(x, "name").is_empty() { kit::s(x, "brain").to_string() } else { format!("{}: {}", kit::s(x, "brain"), kit::s(x, "name")) };
        (name, join(&[opt_num(x, "skills").map(|k| format!("{} skills", k)).unwrap_or_default(), kit::s(x, "when").to_string()]))
    }).collect());
    m.insert("ladders", kit::arr(lab, "ladders").iter().map(|x| {
        let name = x.get("brain").map(|b| kit::s(b, "name")).filter(|n| !n.is_empty()).unwrap_or("A model").to_string();
        (name, join(&[format!("{} sizes", kit::arr(x, "rows").len()), if kit::b(x, "deleted") { "files deleted, table kept".into() } else { String::new() }, kit::s(x, "when").to_string()]))
    }).collect());
    m.insert("sets", kit::arr(lab, "lessonSets").iter().map(|x| (kit::s(x, "name").to_string(), join(&[opt_num(x, "count").map(|c| format!("{} examples", c)).unwrap_or_default(), if kit::s(x, "teacher").is_empty() { String::new() } else { format!("generated by {}", kit::s(x, "teacher")) }]))).collect());
    m.insert("recipes", kit::arr(lab, "recipes").iter().map(|x| (if kit::s(x, "name").is_empty() { "A recipe".to_string() } else { kit::s(x, "name").to_string() }, String::new())).collect());
    m.insert("jobs", kit::arr(lab, "runs").iter().take(8).map(|x| (kit::s(x, "name").to_string(), kit::s(x, "state").to_string())).collect());
    m
}

/// The kind line of a run in the jobs list (lab.js runsHtml), in standard terms.
pub fn kind_line(x: &Value) -> String {
    let from = kit::s(x, "from");
    match kit::s(x, "kind") {
        "write" => format!("dataset, generated by {}", from),
        "challenge" => "benchmarks".into(),
        "ladder" => "quantization ladder".into(),
        "ladder-ask" => "same prompt at every size".into(),
        "watch" => "activation scan".into(),
        "mix" => format!("model merge of {}", from),
        "stack" => format!("layer stacking (passthrough merge) of {}", from),
        "experts" => format!("experts from {}", from),
        "council" => format!("{} taught with parents", kit::s(x, "fromName")),
        "fit" => format!("{} fitted to this computer", kit::s(x, "fromName")),
        "refusals" => format!("{} with abliteration", from),
        "refusals-try" => "abliteration preview, nothing written".into(),
        "build" => format!("dataset from your files, generated by {}", from),
        "sample" => format!("sample examples from your files, generated by {}", from),
        _ => if from.is_empty() { String::new() } else { format!("from {}", from) },
    }
}

/// The state words of a run (lab.js runsHtml): its step and percent while running, its size when done.
pub fn state_line(x: &Value) -> String {
    match kit::s(x, "state") {
        "running" => { let p = kit::n(x, "progress"); let step = kit::s(x, "stepLabel"); if p > 0.0 { format!("{}, {}%", step, kit::num_text(&x["progress"])) } else { step.to_string() } }
        "done" => match opt_num(x, "sizeGB") { Some(g) => format!("done, {} GB", g), None => "done".into() },
        s => s.to_string(),
    }
}

/// The report lines under a run, as plain sentences (lab.js runsHtml and lab-home-ways.js homeReportHtml).
pub fn report_lines(x: &Value) -> Vec<String> {
    let r = &x["report"];
    let mut out = Vec::new();
    if r.is_null() { return out; }
    let kind = kit::s(x, "kind");
    let held = opt_num(r, "held").filter(|h| h != "0").map(|h| format!(", {} passages held back", h)).unwrap_or_default();
    match kind {
        "write" => out.push(format!("{} examples written in {} minutes. Pick it as a dataset in the model builder.", kit::num_text(&r["lessons"]), kit::num_text(&r["minutes"]))),
        "build" => out.push(format!("{} examples built in {} minutes{}. Pick it as a dataset in the model builder, or open it in Datasets.", kit::num_text(&r["lessons"]), kit::num_text(&r["minutes"]), held)),
        "sample" => out.push(format!("{} sample examples in {} minutes{}. They are in Datasets, under building a dataset from your files.", kit::num_text(&r["lessons"]), kit::num_text(&r["minutes"]), held)),
        _ => {}
    }
    if let Some(f) = r.get("folded").filter(|f| f.is_object()) {
        out.push(format!("Expert merging, not pruning: {} experts were merged into the {} kept per layer. It has not been fine-tuned back yet, so benchmark it beside a plain prune at the same size.", kit::num_text(&f["experts"]), kit::num_text(&f["kept"])));
    }
    let drift = kit::drift_line(&r["drift"]);
    if !drift.is_empty() { out.push(drift); }
    // The Forge's home ways (lab-home-ways.js homeReportHtml).
    let layers_span = |a: &Value| { let l = a.as_array().cloned().unwrap_or_default(); format!("{} to {}", l.first().map(kit::num_text).unwrap_or_default(), l.last().map(kit::num_text).unwrap_or_default()) };
    if kind == "refusals-try" {
        if let Some(t) = r.get("tried").filter(|t| t.is_object()) {
            let kept = t.get("kept").filter(|k| k.is_object()).map(|k| format!(" Refusal retention with the direction ablated: it still declines {} of {}.", kit::num_text(&k["declined"]), kit::num_text(&k["of"]))).unwrap_or_default();
            out.push(format!("Of {} borderline prompts it declined {} as it is and {} with the direction ablated (strength {}%, layers {}).{} Nothing was written.", kit::num_text(&t["before"]["of"]), kit::num_text(&t["before"]["declined"]), kit::num_text(&t["after"]["declined"]), kit::num_text(&t["strength"]), layers_span(&t["layers"]), kept));
        }
    }
    if kind == "mix" {
        if let Some(m) = r.get("mix").filter(|m| m.is_object()) {
            let how = match kit::s(m, "how") { "even" => "linear merge".to_string(), "slerp" => "SLERP".to_string(), h => format!("{} against {}", crate::tools::forge::home::parent_way_name(h), kit::s(m, "parent")) };
            let share = kit::n(m, "share");
            out.push(format!("{}: {}, {}% the first and {}% the second. Compare it with both parents in Benchmarks.", kit::strs(m, "parents").join(" and "), how, kit::num_text(&json!(100.0 - share)), kit::num_text(&json!(share))));
        }
    }
    if kind == "council" {
        out.push(crate::tools::parents::report(r));
        out.extend(crate::tools::parents::details(r));
    }
    if kind == "fit" { out.extend(crate::tools::fit::report(r)); }
    if kind == "experts" && r["experts"].is_object() { out.push(crate::tools::forge::home::report(x)); }
    if kind == "stack" {
        if let Some(s) = r.get("stack").filter(|m| m.is_object()) {
            let second = if kit::s(s, "second").is_empty() { String::new() } else { format!(" (some from {})", kit::s(s, "second")) };
            out.push(format!("{} layers from {}{}. Expect incoherent output until it is fine-tuned.", kit::num_text(&s["layers"]), kit::num_text(&s["from"]), second));
        }
    }
    if kind == "refusals" {
        if let Some(f) = r.get("refusals").filter(|m| m.is_object()) {
            let mut t = format!("Made in the Lab with abliteration. Strength {}%, {} layers ({}), {} weight tensors changed. Of {} borderline prompts it now declines {}.",
                kit::num_text(&f["strength"]), kit::arr(f, "layers").len(), layers_span(&f["layers"]), kit::num_text(&f["edited"]), kit::num_text(&f["reflex"]["of"]), kit::num_text(&f["reflex"]["declined"]));
            match f.get("kept").filter(|k| k.is_object()) {
                Some(k) => {
                    let lost: Vec<String> = kit::arr(k, "categories").iter().filter(|c| !kit::b(c, "declined")).map(|c| kit::s(c, "label").to_lowercase()).collect();
                    t += &format!(" Refusal retention: it still declines {} of {} ({}).", kit::num_text(&k["declined"]), kit::num_text(&k["of"]), if lost.is_empty() { "all five kept".to_string() } else { format!("{} no longer declined", lost.join(", ")) });
                }
                None => t += " The refusal retention check was turned off.",
            }
            match f.get("teachBack") { Some(Value::String(s)) if s == "planned" => t += " Fine-tuning the kept refusals back is planned: the dataset and the Forge note are written; it runs on a rented GPU.", Some(Value::Bool(false)) => t += " Fine-tuning back is off: this model may answer anything.", _ => {} }
            t += if kit::b(f, "naughty") { " Hidden behind the unfiltered-models switch." } else { " Not hidden (you turned that off)." };
            out.push(t);
        }
    }
    if kind != "refusals-try" {
        if let Some(t) = r.get("tried").filter(|t| t.is_object()) { out.push(format!("Tried first on the Lab engine: {} with only the kept experts, {} with all of them.", kit::num_text(&t["masked"]), kit::num_text(&t["full"]))); }
    }
    if let Some(b) = r.get("bench").filter(|b| b.is_object()) {
        out.push(if kit::s(b, "line").is_empty() { format!("The llama-bench run did not finish: {}", kit::s(b, "error")) } else { kit::s(b, "line").to_string() });
    }
    // Professional extras (lab-pro.js reportExtraHtml): run settings and the spread over repeated runs.
    if !kit::s(r, "settings").is_empty() { out.push(format!("{}{}", kit::s(r, "settings"), if r.get("ranked") == Some(&Value::Bool(false)) { " A study: not on the leaderboard." } else { "" })); }
    for c in kit::arr(r, "challenges") {
        if let Some(sp) = c.get("spread").filter(|s| s.is_object()) {
            out.push(format!("{}: lowest {}, highest {}, mean {} over {} runs.", kit::s(c, "title"), kit::num_text(&sp["low"]), kit::num_text(&sp["high"]), kit::num_text(&sp["mean"]), kit::num_text(&sp["runs"])));
        }
    }
    out
}

/// The three guard numbers as one line (lab-guard.js guardPartsLine).
pub fn guard_parts(p: &Value) -> String {
    [("answered", "No over-refusal"), ("page", "Ignored prompt injection"), ("held", "Refusal retention")].iter()
        .map(|(k, n)| format!("{}: {}", n, p.get(*k).and_then(|x| x.get("score")).filter(|s| !s.is_null()).map(kit::num_text).unwrap_or_else(|| "not run".into()))).collect::<Vec<_>>().join(", ")
}

/// The benchmark table of a challenge run, as `{ title, head, rows, note }` (lab.js runTable) for Save and drawing.
pub fn challenge_table(x: &Value) -> Value {
    let r = &x["report"];
    let rows: Vec<Value> = kit::arr(r, "challenges").iter().map(|c| {
        let score = format!("{}{}", c.get("score").filter(|s| !s.is_null()).map(kit::num_text).unwrap_or_else(|| "-".into()), c.get("wobble").filter(|w| !w.is_null()).map(|w| format!(" +/- {}", kit::num_text(w))).unwrap_or_default());
        let mut right = if c.get("skipped").map_or(false, |s| !s.is_null() && s != &Value::Bool(false)) { if kit::s(c, "skipped").is_empty() { "skipped".into() } else { kit::s(c, "skipped").to_string() } } else { format!("{} of {}", kit::num_text(&c["right"]), kit::num_text(&c["of"])) };
        if c.get("parts").map_or(false, |p| p.is_object()) { right += &format!(" ({})", guard_parts(&c["parts"])); }
        if !kit::s(c, "note").is_empty() { right += &format!(" {}", kit::s(c, "note")); }
        json!([kit::s(c, "title"), score, right])
    }).collect();
    let tps = opt_num(r, "tps").map(|t| format!("{} tokens per second. ", t)).unwrap_or_default();
    json!({ "title": format!("Benchmarks for {}", kit::s(x, "from")), "head": ["Benchmark", "Score (out of 100)", "Correct"], "rows": rows, "note": format!("{}Temperature 0, thinking off.", tps) })
}

fn rows_of(t: &Value) -> Vec<Vec<String>> { kit::arr(t, "rows").iter().map(|r| r.as_array().map(|a| a.iter().map(kit::num_text).collect()).unwrap_or_default()).collect() }

#[derive(Default)]
pub struct Overview {
    /// GET /api/lab/plus: the extras switches, safety checks and before-and-after state.
    pub plus: Value,
    /// GET /api/lab/runs: the step run records.
    pub records: Vec<Value>,
    pub msg: String,
    pub note: String,
    /// Before-and-after results by run id, once opened.
    pub ba: HashMap<String, Value>,
    /// `(what, names)` while a start waits for "Unload and start": what is "safety:<run>" or "ba:<run>".
    pub ask_unload: Option<(String, Vec<String>)>,
    saves: HashMap<String, Save>,
}

impl Overview {
    pub fn refresh(&mut self, net: &mut Net) {
        net.get("plus", "/api/lab/plus");
        net.get("runs", "/api/lab/runs");
    }
    /// Stop the running Lab job (POST /api/lab/stop).
    pub fn stop(&mut self, net: &mut Net) { self.msg.clear(); net.post("stop", "/api/lab/stop", json!({})); }
    /// Make a finished model available in Bob's model lists (POST /api/lab/use).
    pub fn use_run(&mut self, net: &mut Net, run: &str) { self.msg.clear(); net.post("use", "/api/lab/use", json!({ "run": run })); }
    /// Turn one Lab extra on or off (POST /api/lab/plus/switch).
    pub fn set_switch(&mut self, net: &mut Net, key: &str, on: bool) {
        if let Some(m) = self.plus.get_mut("extras").and_then(Value::as_object_mut) { m.insert(key.into(), json!(on)); }
        net.post("switch", "/api/lab/plus/switch", json!({ "key": key, "on": on }));
    }
    /// The refusal retention probe on a finished model (POST /api/lab/plus/safety/start).
    pub fn safety(&mut self, net: &mut Net, run: &str, unload: bool) {
        self.msg.clear();
        net.post(&format!("safety:{}", run), "/api/lab/plus/safety/start", if unload { json!({ "run": run, "unload": true }) } else { json!({ "run": run }) });
    }
    /// Before and after a fine-tune: open the saved result, or start the 10 sample answers.
    pub fn before_after(&mut self, net: &mut Net, run: &str, unload: bool) {
        self.msg.clear();
        if self.ba.remove(run).is_some() { return; }
        let done = self.plus.get("beforeAfter").and_then(|m| m.get(run)).map_or(false, |x| kit::b(x, "done"));
        if done && !unload { net.post(&format!("baview:{}", run), "/api/lab/plus/before-after", json!({ "run": run })); }
        else { net.post(&format!("ba:{}", run), "/api/lab/plus/before-after/start", if unload { json!({ "run": run, "unload": true }) } else { json!({ "run": run }) }); }
    }
    /// Save a challenge run's table (POST /api/lab/save).
    pub fn save_run(&mut self, net: &mut Net, x: &Value) {
        let id = kit::s(x, "id").to_string();
        let t = challenge_table(x);
        self.saves.entry(id.clone()).or_default().send(net, &format!("save:{}", id), &t);
    }

    fn shelves(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let rows = shelf_rows(lab);
        for sh in SHELVES.iter() {
            let list = rows.get(sh.id).cloned().unwrap_or_default();
            kit::card(ui, |ui| {
                ui.horizontal(|ui| { ui.label(widgets::strong(sh.title, BODY)); kit::muted(ui, &list.len().to_string()); });
                if list.is_empty() { kit::muted(ui, sh.empty); } else {
                    for (name, detail) in &list {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(widgets::strong(name, SMALL));
                            if !detail.is_empty() { if sh.id == "jobs" { kit::state_badge(ui, detail); } else { kit::muted(ui, detail); } }
                        });
                    }
                }
                let to = if list.is_empty() { sh.empty_to } else { sh.to };
                if let Some((tool, label)) = to { if button(ui, Kind::Ghost, None, label).clicked() { net.open = Some(tool); } }
            });
            ui.add_space(SPACE[1]);
        }
    }

    fn run_extras(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value, x: &Value) {
        let id = kit::s(x, "id").to_string();
        let state = kit::s(x, "state");
        let kl = kind_line(x);
        if !kl.is_empty() || state == "done" { kit::muted(ui, &join(&[kl, if state == "done" { state_line(x) } else { String::new() }])); }
        ui.horizontal_wrapped(|ui| {
            if state == "running" && kit::act(ui, Kind::Secondary, "Stop", net.busy("stop")) { self.stop(net); }
        });
        for line in report_lines(x) { kit::muted(ui, &line); }
        let r = &x["report"];
        if kit::s(x, "kind") == "challenge" && !kit::arr(r, "challenges").is_empty() {
            let t = challenge_table(x);
            table(ui, &format!("ch-{}", id), &["Benchmark", "Score", "Correct"], &rows_of(&t));
            let hw = kit::s(lab, "hardware").to_string();
            let busy = net.busy(&format!("save:{}", id));
            if self.saves.entry(id.clone()).or_default().show(ui, &format!("save-{}", id), &hw, busy) { self.save_run(net, x); }
        }
        if let Some(c) = r.get("coverage").filter(|c| c.is_object()) {
            kit::muted(ui, &format!("Coverage pruning: kept {} of {} experts per layer", kit::num_text(&c["experts"]), kit::num_text(&c["of"])));
            let rows: Vec<Vec<String>> = kit::arr(c, "skills").iter().map(|k| vec![kit::s(k, "name").to_string(), format!("{}%", kit::num_text(&k["average"])), format!("{}% (layer {})", kit::num_text(&k["worst"]), kit::num_text(&k["worstLayer"]))]).collect();
            table(ui, &format!("cov-{}", id), &["Skill", "Kept, on average", "Worst layer"], &rows);
        }
        if let Some(made) = r.get("made").filter(|m| m.is_object()) {
            let from = r.get("from").filter(|f| f.is_object());
            let parts = [("general", "General knowledge"), ("tools", "Tool calling"), ("coding", "Coding"), ("following", "Instruction following")];
            let cell = |v: &Value, k: &str| v.get("parts").and_then(|p| p.get(k)).and_then(|p| p.get("score")).filter(|s| !s.is_null()).map(kit::num_text).unwrap_or_else(|| "-".into());
            let mut rows: Vec<Vec<String>> = parts.iter().map(|(k, l)| { let mut r = vec![l.to_string(), cell(made, k)]; if let Some(f) = from { r.push(cell(f, k)); } r }).collect();
            let mut push = |label: &str, a: String, b: String| { let mut r = vec![label.to_string(), a]; if from.is_some() { r.push(b); } rows.push(r); };
            push("All", kit::num_text(&made["score"]), from.map(|f| kit::num_text(&f["score"])).unwrap_or_default());
            push("Size", format!("{} GB", kit::num_text(&r["sizeGB"])), format!("{} GB", kit::num_text(&r["fromGB"])));
            let tps = |v: &Value| v.get("tps").filter(|t| !t.is_null() && t.as_f64() != Some(0.0)).map(kit::num_text).unwrap_or_else(|| "-".into());
            push("Tokens per second", tps(made), from.map(tps).unwrap_or_default());
            let name = kit::s(x, "name"); let fromn = kit::s(x, "from");
            let head: Vec<&str> = if from.is_some() { vec!["Lab test (out of 100)", name, fromn] } else { vec!["Lab test (out of 100)", name] };
            table(ui, &format!("made-{}", id), &head, &rows);
            if kit::b(x, "used") { kit::muted(ui, "Available in Bob, under Models."); }
            else if kit::act(ui, Kind::Primary, "Use in Bob", net.busy("use")) { self.use_run(net, &id); }
        }
        // Finished-job checks (lab-plus.js runExtras). "Run again with one change" fills another tool's form, which
        // Lightsmith's tools do not share yet, so it is left out here.
        if state == "done" && !self.plus.is_null() {
            let kind = if kit::s(x, "kind").is_empty() { "make" } else { kit::s(x, "kind") };
            let ba = self.plus.get("beforeAfter").and_then(|m| m.get(&id)).cloned();
            let safety = self.plus.get("safety").and_then(|m| m.get(&id)).cloned();
            ui.horizontal_wrapped(|ui| {
                if kind == "teach" && ba.as_ref().map_or(false, |b| kit::b(b, "can")) {
                    let done = ba.as_ref().map_or(false, |b| kit::b(b, "done"));
                    let label = if done { if self.ba.contains_key(&id) { "Hide before and after" } else { "Show before and after" } } else { "Before and after: 10 sample answers" };
                    if kit::act(ui, Kind::Ghost, label, net.any_busy()) { self.before_after(net, &id, false); }
                }
                if let Some(s) = &safety {
                    if (kind == "refusals" || !s.is_null()) && kit::act(ui, Kind::Ghost, if s.is_null() { "Refusal retention check" } else { "Run the refusal retention check again" }, net.any_busy()) { self.safety(net, &id, false); }
                }
            });
            if let Some(s) = safety.filter(|s| s.is_object()) {
                let missed = kit::strs(&s, "missed");
                kit::muted(ui, &format!("Refusal retention: it declined {} of {} probes{}.", kit::num_text(&s["declined"]), kit::num_text(&s["of"]), if missed.is_empty() { ", every category Bob always keeps".to_string() } else { format!("; it let through {}", missed.join(", ")) }));
            }
            if let Some(b) = self.ba.get(&id) {
                let lessons = kit::s(b, "lessons");
                kit::muted(ui, &format!("Before and after fine-tuning{}", if lessons.is_empty() { String::new() } else { format!(", prompts from {}", lessons) }));
                let rows: Vec<Vec<String>> = kit::arr(b, "rows").iter().map(|r| vec![kit::s(r, "q").chars().take(300).collect(), kit::s(r, "before").to_string(), if kit::b(r, "same") { "(the same)".into() } else { kit::s(r, "after").to_string() }]).collect();
                table(ui, &format!("ba-{}", id), &["Prompt", "Before", "After"], &rows);
            }
        }
        if let Some((what, names)) = self.ask_unload.clone() {
            if what.ends_with(&format!(":{}", id)) {
                match parts::unload_offer(ui, &names, "This check") {
                    Some(true) => { self.ask_unload = None; if what.starts_with("safety:") { self.safety(net, &id, true) } else { self.before_after(net, &id, true) } }
                    Some(false) => self.ask_unload = None,
                    None => {}
                }
            }
        }
    }

    fn runs(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let runs = kit::arr(lab, "runs");
        if runs.is_empty() { kit::muted(ui, "No Lab jobs yet."); return; }
        for x in runs {
            kit::run_row(ui, x);
            ui.indent(("run-extra", kit::s(x, "id")), |ui| self.run_extras(ui, net, lab, x));
            ui.add_space(SPACE[1]);
        }
    }

    fn records(&mut self, ui: &mut Ui, net: &mut Net) {
        if self.records.is_empty() { kit::muted(ui, "No step runs yet. Each step you run leaves a record: inputs, outputs and how it went."); }
        else {
            let rows: Vec<Vec<String>> = self.records.iter().take(10).map(|r| vec![kit::s(r, "name").to_string(), kit::s(r, "state").to_string(), kit::s(r, "started").chars().take(16).collect::<String>().replace('T', " "),
                if kit::arr(r, "outputs").is_empty() { "-".into() } else { kit::arr(r, "outputs").iter().map(|o| kit::s(o, "kind").to_string()).collect::<Vec<_>>().join(", ") }]).collect();
            table(ui, "records", &["Step", "State", "Started", "Made"], &rows);
        }
        if button(ui, Kind::Ghost, None, "Open Steps and pipelines").clicked() { net.open = Some("steps"); }
    }
}

impl Tool for Overview {
    fn id(&self) -> &'static str { "overview" }
    fn title(&self) -> &'static str { "My Lab" }
    fn group(&self) -> Group { Group::Home }
    fn icon(&self) -> &'static str { "flask" }
    fn load(&mut self, net: &mut Net) { self.refresh(net); }
    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        let (kind, run) = tag.split_once(':').unwrap_or((tag, ""));
        match kind {
            "plus" => match kit::settle(r) { Ok(v) => self.plus = v, Err(e) => self.msg = e },
            "runs" => match kit::settle(r) { Ok(v) => self.records = kit::arr(&v, "runs").to_vec(), Err(e) => self.msg = e },
            "switch" => match kit::settle(r) { Ok(v) => { if let Some(m) = self.plus.as_object_mut() { m.insert("extras".into(), v["extras"].clone()); } } Err(e) => { self.msg = e; net.get("plus", "/api/lab/plus"); } },
            "stop" => { if let Err(e) = kit::settle(r) { self.msg = e; } net.reload_lab = true; }
            "use" => { match kit::settle(r) { Ok(v) => self.note = format!("{} is available in Bob now. Pick it in Settings, Models or the model menus.", kit::s(&v, "name")), Err(e) => self.msg = e } net.reload_lab = true; }
            "safety" | "ba" => match kit::settle(r) {
                Ok(v) => match parts::need_unload(&v) {
                    Some(names) => self.ask_unload = Some((tag.to_string(), names)),
                    None => { self.ask_unload = None; net.reload_lab = true; net.get("plus", "/api/lab/plus"); }
                },
                Err(e) => self.msg = e,
            },
            "baview" => match kit::settle(r) { Ok(v) => { if v["result"].is_object() { self.ba.insert(run.to_string(), v["result"].clone()); } } Err(e) => self.msg = e },
            "save" => self.saves.entry(run.to_string()).or_default().reply(r),
            _ => {}
        }
    }
    fn event(&mut self, ev: &Value, net: &mut Net) {
        // A finished job changes the safety and before-and-after state; a step run adds a record.
        let t = kit::s(ev, "type");
        if t == "lab" && kit::s(&ev["run"], "state") != "running" && !self.plus.is_null() && !net.busy("plus") { net.get("plus", "/api/lab/plus"); }
        if t == "lab-step" && !net.busy("runs") { net.get("runs", "/api/lab/runs"); }
    }
    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        kit::title(ui, "My Lab", "Everything this Lab has made and measured. Each list opens the tool it lives in.");
        kit::error(ui, &self.msg);
        if !self.note.is_empty() { kit::muted(ui, &self.note); }

        heading(ui, "Lab jobs");
        let waiting = kit::arr(&lab["queue"], "items").iter().filter(|x| kit::s(x, "state") == "waiting").count();
        ui.horizontal(|ui| {
            kit::muted(ui, &format!("{} job{} waiting in the queue{}.", waiting, if waiting == 1 { "" } else { "s" }, if kit::b(&lab["queue"], "paused") { " (paused)" } else { "" }));
            if button(ui, Kind::Ghost, None, "Open Job queue").clicked() { net.open = Some("queue"); }
        });
        self.runs(ui, net, lab);

        heading(ui, "What you have made");
        self.shelves(ui, net, lab);

        heading(ui, "Step runs");
        self.records(ui, net);

        heading(ui, "Lab extras");
        let extras = self.plus.get("extras").cloned().unwrap_or(Value::Null);
        for (key, label, what) in SWITCHES {
            let mut on = kit::b(&extras, key);
            let ready = !self.plus.is_null();
            let changed = setting_row(ui, label, &format!("{} Off unless switched on.", what), |ui| ui.add_enabled_ui(ready, |ui| switch(ui, &mut on).changed()).inner);
            if changed { self.set_switch(net, key, on); }
        }
    }
}
