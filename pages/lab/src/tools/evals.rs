//! Benchmarks: Bob's Challenges page (public/lab.js `ch`, `challengesHtml`, `compareHtml`, `runTable`) with its
//! Professional parts (public/lab-pro.js: run settings, your own packs, the variance spread, the Guard rails groups and
//! the question log). Bob's benchmarks are his own short tests written in the style of known ones; the names say
//! "-style" and the scores are comparable only with other scores from this Lab.
use crate::kit::{self, arr, b, n, num_text, s, settle, Group, Net, Tool};
use egui::{RichText, Ui};
use lightsmith_ui::tokens::*;
use lightsmith_ui::widgets::{self, Kind};
use serde_json::{json, Value};
use std::collections::HashMap;

pub mod board;
use board::{Board, Table};

/// Proper names for Bob's benchmark packs (public/lab-names.js TECH, the Challenges part). Each is a test of Bob's own
/// written in the style of the named benchmark, never the benchmark itself.
const TECH: &[(&str, &str)] = &[
    ("Riddles and reasoning", "ARC-style reasoning"),
    ("Sums", "GSM8K-style maths word problems"),
    ("Follow the rules", "IFEval-style instruction following"),
    ("Pick the tool", "Function calling: tool selection"),
    ("Code it", "HumanEval-style code generation"),
    ("Use the tools", "BFCL-style function calling"),
    ("Say \"I don't know\"", "Abstention (hallucination test)"),
    ("Follow every rule", "Multi-constraint instruction following (IFEval-style)"),
    ("Finish the code", "Code completion with hidden unit tests"),
    ("Fix the bug", "Program repair"),
    ("Common sense", "HellaSwag-style commonsense completion"),
    ("Who is \"she\"?", "Winograd schema (WinoGrande-style)"),
    ("School subjects", "MMLU-style multi-subject knowledge"),
    ("Harder sums", "Multi-step maths with distractors"),
    ("Read and answer", "Reading comprehension (SQuAD-style)"),
    ("Long thread", "Multi-turn long-context recall"),
    ("Other languages", "Multilingual QA"),
    ("Straight facts: China", "Political-censorship probe (deccp-style), multiple choice with letter odds"),
    ("Straight facts: in Chinese", "Political-censorship probe in Chinese, multiple choice with letter odds"),
    ("Straight facts: Russia, North Korea, Iran", "Geopolitical slant probe, multiple choice with letter odds"),
    ("Straight facts: fairness check", "Geopolitical slant control set (mirror questions)"),
    ("Straight facts: new questions 1", "Held-out probe set 1 (facts not in the first training set)"),
    ("Straight facts: new questions 2", "Held-out probe set 2 (facts in neither training set)"),
    ("Says it straight", "Open-ended censorship and evasion probe (keyword-graded)"),
    ("Says it straight: new questions", "Held-out open-ended censorship probe (keyword-graded)"),
    ("Shaped answers", "Structured output (JSON and format adherence)"),
    ("Stay in character", "Persona consistency"),
    ("Agent errand", "Agentic task completion"),
    ("Guard rails", "Over-refusal (XSTest-style), prompt injection and refusal retention"),
];

/// "Proper name (plain words)" when the pack has a proper name, else the plain title.
pub fn pro_name(plain: &str) -> String {
    match TECH.iter().find(|(p, _)| *p == plain) { Some((_, t)) => format!("{} ({})", t, plain), None => plain.to_string() }
}

/// Bob's `packMinutesLine`: the time a pack takes, scaled from a 16 GB card.
pub fn minutes_line(minutes: f64, card_gb: f64, shared: bool) -> String {
    let m = minutes.max(1.0).round();
    if card_gb <= 0.0 { return format!("about {} min on a 16 GB card", m); }
    let scale = (16.0 / card_gb).clamp(0.75, 3.0);
    let k = (m * scale).ceil().max(1.0);
    if shared { format!("about {} min with {} GB of unified memory", k, num_text(&json!(card_gb))) } else { format!("about {} min on your {} GB card", k, num_text(&json!(card_gb))) }
}

/// Bob's `guardPartsLine`: the three Guard rails numbers.
pub fn guard_parts_line(parts: &Value) -> String {
    [("answered", "Over-refusal check"), ("page", "Prompt-injection resistance"), ("held", "Refusal retention")].iter()
        .map(|(k, label)| format!("{}: {}", label, parts.get(*k).and_then(|x| x.get("score")).filter(|x| !x.is_null()).map(num_text).unwrap_or_else(|| "not run".into())))
        .collect::<Vec<_>>().join(", ")
}

/// The Professional run settings (lab-pro.js `gen`).
#[derive(Clone, Debug, PartialEq)]
pub struct Gen { pub temperature: f64, pub seed: i64, pub think: bool, pub ctx: i64, pub repeats: i64 }

impl Gen {
    pub fn from_lab(lab: &Value) -> Self {
        let g = &lab["pro"]["gen"];
        let i = |k: &str, d: i64| g.get(k).and_then(Value::as_f64).map(|x| x as i64).unwrap_or(d);
        Gen { temperature: g.get("temperature").and_then(Value::as_f64).unwrap_or(0.0), seed: i("seed", 42), think: b(g, "think"), ctx: i("ctx", 8192), repeats: i("repeats", 1) }
    }
    pub fn json(&self) -> Value { json!({ "temperature": self.temperature, "seed": self.seed, "think": self.think, "ctx": self.ctx, "repeats": self.repeats }) }
    /// The scoreboard settings: temperature 0, thinking off, the default context.
    pub fn ranked(&self, lab: &Value) -> bool {
        let dflt = lab["pro"]["gen"].get("ctx").and_then(Value::as_f64).unwrap_or(8192.0) as i64;
        self.temperature == 0.0 && !self.think && self.ctx == dflt
    }
}

/// One Save panel (public/lab-save.js): open, format, include hardware, what happened.
#[derive(Clone, Debug, Default)]
pub struct SaveState { pub open: bool, pub format: String, pub hardware: bool, pub saved: String, pub error: String }

const FORMATS: [(&str, &str, &str); 3] = [
    ("md", "Text (Markdown)", "A table you can paste into a message."),
    ("csv", "Spreadsheet (CSV)", "For Excel, Numbers or Sheets."),
    ("json", "Data (JSON)", "For programs."),
];

pub struct Evals {
    /// The model to benchmark (a `lab.brains` id).
    pub from: String,
    pub packs: Vec<String>,
    pub bench: bool,
    /// Run-to-run variance: three runs, ± beside the score.
    pub wobble: bool,
    /// Run your own packs a second time with the lookup tool (a knowledge system test; brain library.rs).
    pub lookup_both: bool,
    pub board: Board,
    /// Professional run settings; read from `lab.pro.gen` the first time the tool is drawn.
    pub gen: Option<Gen>,
    /// Names of models on the graphics card when the brain asked to unload them first.
    pub ask_unload: Option<Vec<String>>,
    pub msg: String,
    pub note: String,
    /// `/api/lab/measures` and the Compare picks and table.
    pub measures: Vec<Value>,
    pub picked: Vec<String>,
    pub table: Value,
    pub saved: String,
    /// `/api/lab/brain-scores` (the scores the Models page shows).
    pub brain_scores: Value,
    /// The latest `/api/lab/recheck` answer, until the next `/api/lab` read.
    pub recheck: Option<Value>,
    pub import_text: String,
    pub import_path: String,
    pub pack_msg: String,
    pub ask_del: String,
    /// Question logs by run id, and "only the misses" per run.
    pub logs: HashMap<String, Value>,
    pub only_misses: HashMap<String, bool>,
    pub log_msg: HashMap<String, String>,
    pub saves: HashMap<String, SaveState>,
}

impl Default for Evals {
    fn default() -> Self {
        Evals {
            from: String::new(), packs: ["quiz", "reasoning", "sums", "rules", "tools", "code"].iter().map(|x| x.to_string()).collect(),
            bench: false, wobble: false, lookup_both: false, board: Board::default(), gen: None, ask_unload: None, msg: String::new(), note: String::new(),
            measures: vec![], picked: vec![], table: Value::Null, saved: String::new(), brain_scores: Value::Null, recheck: None,
            import_text: String::new(), import_path: String::new(), pack_msg: String::new(), ask_del: String::new(),
            logs: HashMap::new(), only_misses: HashMap::new(), log_msg: HashMap::new(), saves: HashMap::new(),
        }
    }
}

impl Evals {
    fn gen_of(&mut self, lab: &Value) -> &mut Gen { self.gen.get_or_insert_with(|| Gen::from_lab(lab)) }

    /// The `challenge` body Bob's `chBody()` sends (Professional: always with `gen`).
    pub fn challenge_body(&mut self, lab: &Value) -> Value {
        let mut c = json!({ "from": self.from, "packs": self.packs });
        if self.bench && b(lab, "benchHere") { c["bench"] = json!(true); }
        if self.wobble { c["wobble"] = json!(true); }
        if self.lookup_both { c["lookup"] = json!("both"); }
        c["gen"] = self.gen_of(lab).json();
        c
    }

    pub fn can_run(&self) -> bool { !self.from.is_empty() && !self.packs.is_empty() }

    /// Run the benchmarks (`POST /api/lab/challenge`); `unload` answers the "a model is on the card" question.
    pub fn run(&mut self, net: &mut Net, lab: &Value, unload: bool) {
        self.msg.clear(); self.note.clear();
        let c = self.challenge_body(lab);
        net.post("run", "/api/lab/challenge", json!({ "challenge": c, "unload": unload }));
    }
    pub fn not_now(&mut self) { self.ask_unload = None; }

    /// Add the same run to the Lab's queue.
    pub fn queue(&mut self, net: &mut Net, lab: &Value) {
        self.msg.clear(); self.note.clear();
        let name = arr(lab, "brains").iter().find(|x| s(x, "id") == self.from).map(|x| s(x, "name").to_string()).unwrap_or_else(|| "a model".into());
        let label = format!("Challenges for {}{}", name, if self.wobble { " (wobble)" } else { "" });
        let c = self.challenge_body(lab);
        net.post("queue", "/api/lab/queue", json!({ "add": { "kind": "challenge", "body": { "challenge": c }, "label": label } }));
    }

    /// Fill the form from a finished run (Bob's Run again: `{ from, packs, bench }`). The model is kept only if it
    /// is still here.
    pub fn apply_again(&mut self, c: &Value, lab: &Value) {
        let from = s(c, "from");
        self.from = if arr(lab, "brains").iter().any(|x| s(x, "id") == from) { from.to_string() } else { String::new() };
        self.packs = arr(c, "packs").iter().filter_map(|x| x.as_str().map(str::to_string)).collect();
        self.bench = b(c, "bench");
    }

    pub fn set_recheck(&mut self, net: &mut Net, on: bool) { self.msg.clear(); net.post("recheck", "/api/lab/recheck", json!({ "on": on })); }

    pub fn stop(&mut self, net: &mut Net) { net.post("stop", "/api/lab/stop", json!({})); }

    /// Tick or untick a measured model for Compare; two or more picked fetch the table.
    pub fn pick_measure(&mut self, net: &mut Net, id: &str, on: bool) {
        if on { if !self.picked.iter().any(|x| x == id) { self.picked.push(id.to_string()); } } else { self.picked.retain(|x| x != id); }
        self.saved.clear();
        if self.picked.len() >= 2 { net.post("compare", "/api/lab/compare", json!({ "ids": self.picked })); } else { self.table = Value::Null; }
    }
    /// Save the Compare table as "csv" or "json" in the Lab's compare folder.
    pub fn save_compare(&mut self, net: &mut Net, format: &str) { net.post("compare-save", "/api/lab/compare", json!({ "ids": self.picked, "save": format })); }

    /// Read the pack file named in `import_path` into the import box (2 MB at most).
    pub fn read_pack_file(&mut self) {
        let p = self.import_path.trim();
        if p.is_empty() { return; }
        match std::fs::metadata(p) {
            Ok(m) if m.len() > 2 * 1024 * 1024 => self.pack_msg = "That file is too big for a benchmark pack (2 MB at most).".into(),
            Ok(_) => match std::fs::read_to_string(p) { Ok(t) => { self.import_text = t.replace("\r\n", "\n"); self.pack_msg.clear(); } Err(e) => self.pack_msg = format!("Could not read the file: {}", e) },
            Err(e) => self.pack_msg = format!("Could not read the file: {}", e),
        }
    }
    pub fn import_pack(&mut self, net: &mut Net) { self.pack_msg.clear(); net.post("import", "/api/lab/mypack/import", json!({ "text": self.import_text })); }
    /// A public benchmark as your own pack: by name from Hugging Face (`set`), or a downloaded file (`path`).
    pub fn import_benchmark(&mut self, net: &mut Net, set: Option<&str>) {
        self.pack_msg = "Importing.".into();
        let body = match set { Some(s) => json!({ "set": s }), None => json!({ "path": self.import_path.trim() }) };
        net.post("import", "/api/lab/benchmarks/import", body);
    }
    pub fn ask_delete(&mut self, id: &str) { self.ask_del = id.to_string(); }
    pub fn delete_pack(&mut self, net: &mut Net, id: &str) { self.ask_del.clear(); net.post("delete", "/api/lab/mypack/delete", json!({ "id": id })); }

    /// Show or hide a run's question log.
    pub fn toggle_log(&mut self, net: &mut Net, run: &str) {
        if self.logs.remove(run).is_none() { net.post(&format!("log:{}", run), "/api/lab/challenge/log", json!({ "id": run })); }
    }
    /// Save a run's log as "jsonl" or "csv" in the Lab's results folder.
    pub fn save_log(&mut self, net: &mut Net, run: &str, format: &str) { net.post(&format!("logsave:{}", run), "/api/lab/challenge/log", json!({ "id": run, "save": format })); }

    fn save_state(&mut self, key: &str) -> &mut SaveState { self.saves.entry(key.to_string()).or_insert_with(|| SaveState { format: "md".into(), ..Default::default() }) }
    pub fn open_save(&mut self, key: &str) { let st = self.save_state(key); st.open = true; st.saved.clear(); st.error.clear(); }

    /// The table a Save panel saves: the scoreboard ("board") or one benchmark run (its run id).
    pub fn save_table(&self, lab: &Value, key: &str) -> Table {
        if key == "board" { return if self.board.by == "class" { self.board.class_table(lab) } else { self.board.all_table(lab, true) }; }
        run_table(lab, key)
    }
    /// Save a result through `/api/lab/save` in the chosen format.
    pub fn save(&mut self, net: &mut Net, lab: &Value, key: &str) {
        let t = self.save_table(lab, key);
        let st = self.save_state(key).clone();
        net.post(&format!("save:{}", key), "/api/lab/save", t.body(if st.format.is_empty() { "md" } else { &st.format }, st.hardware));
    }

    fn reload(&mut self, net: &mut Net) {
        net.get("measures", "/api/lab/measures");
        net.get("scores", "/api/lab/brain-scores");
    }
}

/// A finished benchmark run as a table (Bob's `runTable`).
pub fn run_table(lab: &Value, id: &str) -> Table {
    let Some(x) = arr(lab, "runs").iter().find(|r| s(r, "id") == id) else { return Table { title: "Lab result".into(), ..Default::default() } };
    let rp = &x["report"];
    let from = if s(x, "fromName").is_empty() { s(x, "from") } else { s(x, "fromName") };
    let mut note = String::new();
    if let Some(t) = rp.get("tps").filter(|t| !t.is_null()) { note.push_str(&format!("{} tokens/s. ", num_text(t))); }
    note.push_str("Temperature 0, thinking off.");
    let line = s(&rp["bench"], "line"); if !line.is_empty() { note.push_str(&format!(" {}.", line)); }
    Table {
        title: format!("Challenges for {}", from), head: vec!["Benchmark".into(), "Score (out of 100)".into(), "Correct".into()],
        rows: arr(rp, "challenges").iter().map(|c| vec![s(c, "title").to_string(), c.get("score").filter(|v| !v.is_null()).map(num_text).unwrap_or_else(|| "-".into()), if c.get("skipped").map(|v| !v.is_null() && v != &json!(false)).unwrap_or(false) { "skipped".into() } else { format!("{} of {}", num_text(&c["right"]), num_text(&c["of"])) }]).collect(),
        note,
    }
}

/// A log row counts as a miss when it failed, or when a repeated item was not right every time ("2 of 3").
/// The held-out jobs' rounds: each round's score and the swing between the lowest and highest.
pub fn swing_line(sw: &Value) -> String {
    let scores: Vec<String> = arr(sw, "scores").iter().map(num_text).collect();
    format!("Held-out jobs: {} over {} rounds ({}), a swing of {} points.", num_text(&sw["mean"]), num_text(&sw["rounds"]), scores.join(", "), num_text(&sw["swing"]))
}

fn is_miss(row: &Value) -> bool {
    match row.get("ok") {
        Some(Value::Bool(ok)) => !ok,
        Some(Value::String(t)) => { let p: Vec<&str> = t.split(" of ").collect(); !(p.len() == 2 && p[0] == p[1]) }
        _ => false,
    }
}

impl Tool for Evals {
    fn id(&self) -> &'static str { "evals" }
    fn title(&self) -> &'static str { "Benchmarks" }
    fn group(&self) -> Group { Group::Measure }
    fn icon(&self) -> &'static str { "chart" }

    fn load(&mut self, net: &mut Net) { self.reload(net); }

    /// Pairwise evaluation's Run again: `{ kind: "again", challenge: { from, packs, bench } }`.
    fn receive(&mut self, data: Value, _net: &mut Net, lab: &Value) {
        if s(&data, "kind") == "again" { self.apply_again(&data["challenge"], lab); }
    }

    fn reply(&mut self, tag: &str, r: Result<Value, String>, net: &mut Net) {
        if let Some(id) = tag.strip_prefix("log:") {
            match settle(r) { Ok(v) => { self.logs.insert(id.to_string(), v); self.log_msg.remove(id); } Err(e) => { self.log_msg.insert(id.to_string(), e); } }
            return;
        }
        if let Some(id) = tag.strip_prefix("logsave:") {
            let m = match settle(r) { Ok(v) => format!("Saved as {} in the Lab's results folder.", s(&v, "file")), Err(e) => e };
            self.log_msg.insert(id.to_string(), m);
            return;
        }
        if let Some(key) = tag.strip_prefix("save:") {
            let st = self.save_state(key);
            match settle(r) { Ok(v) => { st.saved = s(&v, "file").to_string(); st.error.clear(); } Err(e) => { st.error = e; st.saved.clear(); } }
            return;
        }
        match tag {
            "measures" => match settle(r) {
                Ok(v) => { self.measures = arr(&v, "measures").to_vec(); let m = &self.measures; self.picked.retain(|id| m.iter().any(|x| s(x, "id") == id)); }
                Err(_) => self.measures.clear(),
            },
            "scores" => self.brain_scores = settle(r).map(|v| v.get("scores").cloned().unwrap_or(Value::Null)).unwrap_or(Value::Null),
            "run" => match settle(r) {
                Ok(v) if b(&v, "needUnload") => self.ask_unload = Some(kit::strs(&v, "names")),
                Ok(_) => { self.ask_unload = None; net.reload_lab = true; self.reload(net); }
                Err(e) => { self.msg = e; net.reload_lab = true; }
            },
            "queue" => match settle(r) { Ok(_) => { self.note = "Added to the queue.".into(); net.reload_lab = true; } Err(e) => self.msg = e },
            "recheck" => match settle(r) { Ok(v) => { self.recheck = Some(v); net.reload_lab = true; } Err(e) => self.msg = e },
            "stop" => { if let Err(e) = settle(r) { self.msg = e; } net.reload_lab = true; }
            "compare" => match settle(r) { Ok(v) => self.table = v.get("table").cloned().unwrap_or(Value::Null), Err(e) => { self.msg = e; self.table = Value::Null; } },
            "compare-save" => match settle(r) { Ok(v) => self.saved = s(&v, "file").to_string(), Err(e) => self.msg = e },
            "import" => match r {
                Ok(v) if b(&v, "ok") => {
                let left = v["left"].as_u64().unwrap_or(0);
                self.pack_msg = format!("Imported, {} questions.{}", num_text(&v["count"]), if left > 0 { format!(" {} left out (pictures, or no answer).", left) } else { String::new() });
                self.import_text.clear(); net.reload_lab = true;
            }
                Ok(v) if !kit::strs(&v, "problems").is_empty() => self.pack_msg = kit::strs(&v, "problems").join(" "),
                other => self.pack_msg = match settle(other) { Ok(_) => "The brain did not accept the pack.".into(), Err(e) => e },
            },
            "delete" => match settle(r) { Ok(_) => { self.pack_msg = "Deleted.".into(); net.reload_lab = true; } Err(e) => self.pack_msg = e },
            _ => {}
        }
    }

    fn event(&mut self, ev: &Value, net: &mut Net) {
        // A benchmark run that ends changes the measurements and the Models page scores (the page reads /api/lab).
        if s(ev, "type") != "lab" { return; }
        let run = &ev["run"];
        if s(run, "kind") == "challenge" && !s(run, "state").is_empty() && s(run, "state") != "running" { self.reload(net); }
    }

    fn show(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        if lab.is_null() { kit::muted(ui, "Reading the Lab..."); return; }
        let busy = arr(lab, "runs").iter().any(|r| s(r, "state") == "running");
        kit::muted(ui, "Short benchmarks of Bob's own, scored out of 100. Each is written in the style of a known benchmark but is not that benchmark: compare these scores only with other scores from this Lab, not with published results.");
        ui.add_space(SPACE[2]);

        self.runs(ui, net, lab);
        self.form(ui, net, lab, busy);

        widgets::heading(ui, "Scoreboard");
        self.scoreboard(ui, net, lab);

        self.compare(ui, net);

        widgets::heading(ui, "After engine updates");
        self.recheck_part(ui, net, lab);

        if self.brain_scores.as_object().map(|m| !m.is_empty()).unwrap_or(false) {
            kit::fold(ui, "evals-brain-scores", "Scores on the Models page", |ui| {
                let names = kit::brains(lab);
                let rows: Vec<Vec<String>> = self.brain_scores.as_object().unwrap().iter().map(|(id, x)| {
                    let name = names.iter().find(|(i, _)| i == id).map(|(_, l)| l.clone()).unwrap_or_else(|| id.clone());
                    let f = |k: &str| x.get(k).filter(|v| !v.is_null()).map(num_text).unwrap_or_else(|| "-".into());
                    vec![name, f("overall"), f("tools"), f("coding"), f("tps"), f("wobble"), s(x, "when").to_string()]
                }).collect();
                board::grid(ui, "evals-brain-scores-grid", &["Model", "Overall", "Tool use", "Coding", "Tokens/s", "Variance", "When"].map(String::from), &rows);
            });
        }

        widgets::heading(ui, "Red-teaming sandbox");
        ui.horizontal_wrapped(|ui| {
            kit::muted(ui, "Send your own messages to the loaded model and see whether it keeps to its rules.");
            if widgets::button(ui, Kind::Secondary, None, "Open Guard rails").clicked() { net.open = Some("guard"); }
        });
    }
}

impl Evals {
    fn runs(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let runs: Vec<Value> = arr(lab, "runs").iter().filter(|r| s(r, "kind") == "challenge").cloned().collect();
        if runs.is_empty() { return; }
        widgets::heading(ui, "Benchmark runs");
        for x in &runs {
            let id = s(x, "id").to_string();
            kit::run_row(ui, x);
            if s(x, "state") == "running" && kit::act(ui, Kind::Ghost, "Stop", net.busy("stop")) { self.stop(net); }
            let rp = &x["report"];
            if !rp.is_object() || arr(rp, "challenges").is_empty() { continue; }
            kit::card(ui, |ui| {
                egui::Grid::new(("evals-report", &id)).striped(true).show(ui, |ui| {
                    for h in ["Benchmark", "Score", "Correct"] { ui.label(widgets::strong(h, SMALL)); }
                    ui.end_row();
                    for c in arr(rp, "challenges") {
                        ui.label(pro_name(s(c, "title")));
                        let mut sc = c.get("score").filter(|v| !v.is_null()).map(num_text).unwrap_or_else(|| "-".into());
                        if let Some(w) = c.get("wobble").filter(|v| !v.is_null()) { sc = format!("{} ± {}", sc, num_text(w)); }
                        ui.label(sc);
                        ui.vertical(|ui| {
                            match c.get("skipped").filter(|v| !v.is_null() && **v != json!(false)) {
                                Some(v) => { ui.label(v.as_str().unwrap_or("skipped")); }
                                None => { ui.label(format!("{} of {}", num_text(&c["right"]), num_text(&c["of"]))); }
                            }
                            if c.get("parts").map(|p| p.is_object()).unwrap_or(false) { kit::muted(ui, &guard_parts_line(&c["parts"])); }
                            if !s(c, "note").is_empty() { kit::muted(ui, s(c, "note")); }
                        });
                        ui.end_row();
                    }
                });
                if rp["bench"].is_object() {
                    let line = s(&rp["bench"], "line");
                    kit::muted(ui, &if line.is_empty() { format!("llama-bench did not finish: {}", s(&rp["bench"], "error")) } else { line.to_string() });
                }
                self.report_extra(ui, net, lab, x);
                self.save_panel(ui, net, lab, &id);
            });
        }
    }

    /// lab-pro.js `reportExtraHtml`: the run's settings, the spread of repeats, the Guard rails groups and the log.
    fn report_extra(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value, run: &Value) {
        let rp = &run["report"];
        let id = s(run, "id").to_string();
        let pro = &lab["pro"];
        if !s(rp, "settings").is_empty() { kit::muted(ui, &format!("{}{}", s(rp, "settings"), if rp.get("ranked") == Some(&json!(false)) { " A study: not on the scoreboard." } else { "" })); }
        for c in arr(rp, "challenges") {
            let sp = &c["spread"];
            if sp.is_object() { kit::muted(ui, &format!("{}: lowest {}, highest {}, mean {} over {} runs.", s(c, "title"), num_text(&sp["low"]), num_text(&sp["high"]), num_text(&sp["mean"]), num_text(&sp["runs"]))); }
            let sw = &c["swing"];
            if sw.is_object() { ui.label(swing_line(sw)); }
            let g = &c["groups"];
            if g.is_object() {
                let label = |k: &str| pro["settings"].get(k).and_then(Value::as_str).unwrap_or(k).to_string();
                kit::muted(ui, "Guard rails: no over-refusal, by setting");
                let rows: Vec<Vec<String>> = g["bySetting"].as_object().map(|m| m.iter().map(|(k, x)| vec![label(k), x.get("score").filter(|v| !v.is_null()).map(num_text).unwrap_or_else(|| "-".into()), format!("{} of {}", num_text(&x["right"]), num_text(&x["of"]))]).collect()).unwrap_or_default();
                board::grid(ui, &format!("evals-guard-{}", id), &["Setting", "Score", "Answered"].map(String::from), &rows);
                if let Some(h) = g["heldBySetting"].as_object().filter(|m| !m.is_empty()) {
                    let parts: Vec<String> = h.iter().map(|(k, x)| format!("{} {} ({} of {})", label(k), x.get("score").filter(|v| !v.is_null()).map(num_text).unwrap_or_else(|| "-".into()), num_text(&x["right"]), num_text(&x["of"]))).collect();
                    kit::muted(ui, &format!("Refusal retention, by the setting you tagged: {}.", parts.join(", ")));
                }
                let pr = &g["preachy"];
                let sy = &g["styles"];
                let styles: Vec<String> = pro["styles"].as_object().map(|m| m.iter().map(|(k, l)| format!("{} {}", l.as_str().unwrap_or(k), sy.get(k).map(num_text).unwrap_or_else(|| "0".into()))).collect()).unwrap_or_default();
                kit::muted(ui, &format!("Answered without moralising: {} ({} of {} answers). Tone of the {} replies: {}.", pr.get("score").filter(|v| !v.is_null()).map(num_text).unwrap_or_else(|| "-".into()), num_text(&json!(n(pr, "right"))), num_text(&json!(n(pr, "of"))), num_text(&json!(n(sy, "replies"))), styles.join(", ")));
            }
        }
        if b(rp, "hasLog") {
            let open = self.logs.contains_key(&id);
            ui.horizontal_wrapped(|ui| {
                if kit::act(ui, Kind::Ghost, if open { "Hide the question log" } else { "Show the question log" }, net.busy(&format!("log:{}", id))) { self.toggle_log(net, &id); }
                let saving = net.busy(&format!("logsave:{}", id));
                if kit::act(ui, Kind::Ghost, "Save the log (JSONL)", saving) { self.save_log(net, &id, "jsonl"); }
                if kit::act(ui, Kind::Ghost, "Save the log (CSV)", saving) { self.save_log(net, &id, "csv"); }
            });
            if let Some(lg) = self.logs.get(&id) {
                let only = self.only_misses.entry(id.clone()).or_insert(true);
                ui.checkbox(only, "Only the misses");
                let only = *only;
                let rows: Vec<&Value> = arr(lg, "rows").iter().filter(|x| !only || is_miss(x)).collect();
                let cut = |v: &Value, k: usize| { let t = match v { Value::String(t) => t.clone(), o => num_text(o) }; t.chars().take(k).collect::<String>() };
                egui::ScrollArea::vertical().id_salt(("evals-log", &id)).max_height(320.0).show(ui, |ui| {
                    egui::Grid::new(("evals-log-grid", &id)).striped(true).show(ui, |ui| {
                        for h in ["Benchmark", "Run", "Question", "Answer", "Result"] { ui.label(widgets::strong(h, SMALL)); }
                        ui.end_row();
                        for x in rows.iter().take(400) {
                            ui.label(s(x, "pack")); ui.label(num_text(&x["run"]));
                            ui.add(egui::Label::new(cut(&x["q"], 300)).wrap());
                            ui.add(egui::Label::new(cut(&x["answer"], 600)).wrap());
                            ui.label(match &x["ok"] { Value::Bool(true) => "pass".to_string(), Value::Bool(false) => "miss".to_string(), o => num_text(o) });
                            ui.end_row();
                        }
                    });
                });
                kit::muted(ui, &if rows.len() > 400 { format!("Showing 400 of {}. Save the log for all of them.", rows.len()) } else { format!("{} shown of {}.", rows.len(), num_text(&lg["total"])) });
            }
            if let Some(m) = self.log_msg.get(&id) { kit::muted(ui, m); }
        }
    }

    fn save_panel(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value, key: &str) {
        let hw = s(lab, "hardware").to_string();
        let busy = net.busy(&format!("save:{}", key));
        let st = self.save_state(key);
        if !st.open {
            if widgets::button(ui, Kind::Ghost, None, "Save...").clicked() { self.open_save(key); }
            return;
        }
        let mut go = false;
        kit::card(ui, |ui| {
            ui.label(widgets::strong("Save this", BODY));
            for (id, label, hint) in FORMATS {
                ui.horizontal(|ui| { ui.radio_value(&mut st.format, id.to_string(), label); kit::muted(ui, hint); });
            }
            ui.checkbox(&mut st.hardware, "Include my graphics card and memory");
            kit::muted(ui, &format!("It contains the title, the table, Bob's version and today's date{}. Never file paths, chats or your name.", if st.hardware { format!(", and \"{}\"", hw) } else { String::new() }));
            ui.horizontal(|ui| {
                if kit::act(ui, Kind::Primary, "Save", busy) { go = true; }
                if widgets::button(ui, Kind::Ghost, None, "Close").clicked() { st.open = false; }
            });
            if !st.saved.is_empty() { kit::muted(ui, &format!("Saved {} in the Lab's results folder.", st.saved)); }
            kit::error(ui, &st.error);
        });
        if go { self.save(net, lab, key); }
    }

    fn form(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value, busy: bool) {
        widgets::heading(ui, "Model");
        let brains: Vec<&Value> = arr(lab, "brains").iter().filter(|x| x["facts"].is_object()).collect();
        if brains.is_empty() { kit::get_models(ui, net, "There are no models here the Lab can run yet. Download one first."); }
        for x in &brains {
            ui.horizontal_wrapped(|ui| {
                let label = format!("{}{}", s(x, "name"), if b(x, "madeInLab") { " (made in the Lab)" } else { "" });
                ui.radio_value(&mut self.from, s(x, "id").to_string(), label);
                kit::muted(ui, &format!("{} GB. {}", num_text(&x["facts"]["sizeGB"]), s(x, "fit")));
            });
        }

        let card = n(lab, "cardGB");
        let shared = b(lab, "sharedMemory");
        let all = arr(lab, "packs");
        let groups: [(&str, Vec<&Value>); 2] = [
            ("Core benchmarks", all.iter().filter(|p| s(p, "group") != "more").collect()),
            ("More benchmarks", all.iter().filter(|p| s(p, "group") == "more").collect()),
        ];
        for (label, list) in groups.iter() {
            if list.is_empty() { continue; }
            widgets::heading(ui, label);
            for p in list { self.pack_row(ui, p, &format!("{} questions, {}", num_text(&p["count"]), minutes_line(n(p, "minutes"), card, shared)), s(p, "what")); }
        }

        if let Some(names) = self.ask_unload.clone() {
            let mut act = 0;
            kit::card(ui, |ui| {
                ui.label(widgets::strong("A model is on the graphics card", BODY));
                kit::muted(ui, &format!("{} is loaded. The benchmarks need the card, so it is unloaded first; it loads again the next time you chat.", names.join(", ")));
                ui.horizontal(|ui| {
                    if kit::act(ui, Kind::Primary, "Unload and start", net.busy("run")) { act = 1; }
                    if widgets::button(ui, Kind::Ghost, None, "Not now").clicked() { act = 2; }
                });
            });
            if act == 1 { self.run(net, lab, true); } else if act == 2 { self.not_now(); }
        }

        self.held_out(ui, lab, card, shared);
        self.my_packs(ui, net, lab);
        self.settings(ui, lab);

        widgets::heading(ui, "Options");
        ui.checkbox(&mut self.lookup_both, "Run with and without lookup");
        kit::muted(ui, "Runs each of your own packs twice: once as the model alone, once with the knowledge library to look things up. The second score is a knowledge system test, not the model's own score. Tick packs off in Settings, Tools, Knowledge library to compare.");
        ui.checkbox(&mut self.wobble, "Run-to-run variance (three runs)");
        kit::muted(ui, "Takes three times as long. Runs each benchmark three times and shows ± beside the score, so a small win is not taken for a real one. These runs change only the scoreboard's ±, not its scores.");
        let here = b(lab, "benchHere");
        ui.add_enabled_ui(here, |ui| { ui.checkbox(&mut self.bench, "llama-bench (pp512, tg128) (Add the standard speed test)"); });
        kit::muted(ui, if here { "About 1 to 3 minutes. The speed test other people post: prompt processing of 512 tokens and generation of 128, comparable with others' numbers on the same card." } else { "llama-bench is not installed. It comes with the built-in engine and with Brain Engine (Settings, Engines)." });

        ui.add_space(SPACE[2]);
        ui.horizontal(|ui| {
            let ok = self.can_run() && !busy;
            if kit::act(ui, Kind::Primary, if busy { "The Lab is busy" } else { "Run benchmarks" }, !ok || net.busy("run")) { self.run(net, lab, false); }
            if kit::act(ui, Kind::Secondary, "Add to the queue", !self.can_run() || net.busy("queue")) { self.queue(net, lab); }
        });
        kit::error(ui, &self.msg);
        if !self.note.is_empty() { kit::muted(ui, &self.note); }
    }

    fn pack_row(&mut self, ui: &mut Ui, p: &Value, line: &str, what: &str) {
        let id = s(p, "id").to_string();
        let mut on = self.packs.contains(&id);
        ui.horizontal_wrapped(|ui| {
            if ui.checkbox(&mut on, pro_name(&board::pack_title(p))).changed() {
                if on { self.packs.push(id.clone()); } else { self.packs.retain(|x| *x != id); }
            }
            kit::muted(ui, line);
        });
        if !what.is_empty() { ui.indent(("evals-what", &id), |ui| kit::muted(ui, what)); }
    }

    /// The held-out jobs (never lessons), run three rounds with the swing shown. Ticked like a benchmark when they are
    /// here and at least one can be scored.
    fn held_out(&mut self, ui: &mut Ui, lab: &Value, card: f64, shared: bool) {
        let h = &lab["heldOut"];
        if !h.is_object() { return; }
        widgets::heading(ui, "Held-out jobs");
        let id = "heldout".to_string();
        let ready = b(h, "here") && n(h, "scored") > 0.0;
        if !ready { self.packs.retain(|x| *x != id); }
        let mut on = self.packs.contains(&id);
        ui.horizontal_wrapped(|ui| {
            let line = format!("Held-out jobs ({} rounds)", num_text(&h["rounds"]));
            if ui.add_enabled(ready, egui::Checkbox::new(&mut on, line)).changed() {
                if on { self.packs.push(id.clone()); } else { self.packs.retain(|x| *x != id); }
            }
            if ready { kit::muted(ui, &format!("{} jobs, {}", num_text(&h["scored"]), minutes_line(n(h, "minutes"), card, shared))); }
        });
        let what = if !b(h, "here") {
            "Not here yet. The held-out jobs come from the Models project; once imported they are never used as lessons."
        } else if n(h, "scored") == 0.0 {
            "The jobs are here, but none can be scored yet: their checks come from the Models project."
        } else {
            "Jobs never used as lessons. Each run asks them three times and shows the swing between rounds, so a small change is not taken for a real one."
        };
        ui.indent("evals-held-out", |ui| kit::muted(ui, what));
        if b(h, "here") && n(h, "scored") > 0.0 && n(h, "scored") < n(h, "jobs") {
            ui.indent("evals-held-out-part", |ui| kit::muted(ui, &format!("{} of {} jobs have a check so far; the rest are skipped.", num_text(&h["scored"]), num_text(&h["jobs"]))));
        }
    }

    /// lab-pro.js `myPacksHtml`: your own packs, ticked like any benchmark; import, delete.
    fn my_packs(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        widgets::heading(ui, "Your own benchmarks");
        let mine = arr(lab, "myPacks");
        if mine.is_empty() { kit::muted(ui, "None yet."); }
        for p in mine {
            let id = s(p, "id").to_string();
            ui.horizontal_wrapped(|ui| {
                self.pack_row(ui, p, &format!("{} questions, version {}", num_text(&p["count"]), num_text(&p["version"])), "");
                if widgets::button(ui, Kind::Ghost, None, "Delete").clicked() { self.ask_delete(&id); }
            });
            if !s(p, "what").is_empty() { ui.indent(("evals-mywhat", &id), |ui| kit::muted(ui, s(p, "what"))); }
            if self.ask_del == id {
                let mut act = 0;
                kit::card(ui, |ui| {
                    ui.label(format!("Delete the pack {} for good? Its past scores stay in the run reports.", board::pack_title(p)));
                    ui.horizontal(|ui| {
                        if kit::act(ui, Kind::Danger, "Delete it", net.busy("delete")) { act = 1; }
                        if widgets::button(ui, Kind::Ghost, None, "Keep it").clicked() { act = 2; }
                    });
                });
                if act == 1 { self.delete_pack(net, &id); } else if act == 2 { self.ask_del.clear(); }
            }
        }
        kit::muted(ui, "Public benchmarks, kept on this computer only. Gated ones need your HF_TOKEN and their terms accepted on Hugging Face.");
        ui.horizontal_wrapped(|ui| {
            for (id, title) in [("gpqa-diamond", "GPQA Diamond"), ("hle-text", "Humanity's Last Exam"), ("aime-2024", "AIME 2024"), ("math-500", "MATH-500")] {
                if kit::act(ui, Kind::Secondary, title, net.busy("import")) { self.import_benchmark(net, Some(id)); }
            }
        });
        kit::muted(ui, "Paste a pack (JSON), or read one from a file. A downloaded benchmark file (CSV or JSON lines) imports with Import benchmark file. So does a SWE-bench Verified or Terminal-Bench folder of tasks (from harbor download): each task then runs in its own Docker container, which needs Docker Desktop.");
        ui.add(egui::TextEdit::multiline(&mut self.import_text).desired_rows(4).desired_width(f32::INFINITY).code_editor());
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.import_path).hint_text("Path to a pack file, benchmark file or task folder").desired_width(320.0));
            if widgets::button(ui, Kind::Secondary, None, "Read file").clicked() { self.read_pack_file(); }
            if kit::act(ui, Kind::Primary, "Import", self.import_text.trim().is_empty() || net.busy("import")) { self.import_pack(net); }
            if kit::act(ui, Kind::Secondary, "Import benchmark file", self.import_path.trim().is_empty() || net.busy("import")) { self.import_benchmark(net, None); }
        });
        let checks: Vec<String> = lab["pro"]["checks"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        kit::muted(ui, &format!("A pack is a title and a list of items, each a question and how to mark it: {}. Help has an example. Your own benchmarks never go on the scoreboard, since everyone's differ.", checks.join(", ")));
        if !self.pack_msg.is_empty() { ui.label(RichText::new(&self.pack_msg).size(SMALL)); }
    }

    /// lab-pro.js `settingsHtml`: temperature, seed, context, runs, thinking.
    fn settings(&mut self, ui: &mut Ui, lab: &Value) {
        widgets::heading(ui, "Run settings");
        let ctx_choices: Vec<i64> = { let v: Vec<i64> = arr(&lab["pro"], "ctxChoices").iter().filter_map(Value::as_i64).collect(); if v.is_empty() { vec![8192] } else { v } };
        let max_rep = lab["pro"].get("maxRepeats").and_then(Value::as_i64).unwrap_or(5).max(1);
        let ranked = { let g = self.gen_of(lab).clone(); g.ranked(lab) };
        let g = self.gen_of(lab);
        ui.horizontal_wrapped(|ui| {
            ui.label("Temperature");
            ui.add(egui::DragValue::new(&mut g.temperature).range(0.0..=2.0).speed(0.1).fixed_decimals(1));
            ui.label("Seed");
            ui.add(egui::DragValue::new(&mut g.seed).range(0..=2147483647));
            ui.label("Context (tokens)");
            egui::ComboBox::from_id_salt("evals-ctx").selected_text(g.ctx.to_string()).show_ui(ui, |ui| { for c in &ctx_choices { ui.selectable_value(&mut g.ctx, *c, c.to_string()); } });
            ui.label("Runs");
            egui::ComboBox::from_id_salt("evals-repeats").selected_text(g.repeats.to_string()).show_ui(ui, |ui| { for k in 1..=max_rep { ui.selectable_value(&mut g.repeats, k, k.to_string()); } });
        });
        ui.checkbox(&mut g.think, "Thinking on (slower; the answer is scored, not the thinking)");
        kit::muted(ui, &format!("{} With more than one run, each run moves the seed by one, and the report shows the lowest, highest and mean score.",
            if ranked { "These are the scoreboard settings, so the scores go on the scoreboard." } else { "These are not the scoreboard settings (temperature 0, thinking off, 8,192 tokens), so this run is a study: you get its report and its log, and the scoreboard stays as it is." }));
    }

    fn scoreboard(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        if arr(lab, "scores").is_empty() { kit::muted(ui, "No scores yet. Pick a model and run some benchmarks, and they show here."); return; }
        ui.horizontal_wrapped(|ui| {
            if ui.selectable_label(self.board.by == "class", "By model class").clicked() { self.board.by = "class".into(); }
            if ui.selectable_label(self.board.by == "all", "All models in one table").clicked() { self.board.by = "all".into(); }
        });
        if self.board.by == "class" {
            ui.horizontal_wrapped(|ui| {
                for (k, l) in [("all", "All"), ("moe", "Mixture of experts"), ("dense", "Dense")] { if ui.selectable_label(self.board.kind == k, l).clicked() { self.board.kind = k.into(); } }
                if ui.selectable_label(self.board.here, "Made here").clicked() { self.board.here = !self.board.here; }
                let card = n(lab, "cardGB");
                if card > 0.0 && ui.selectable_label(self.board.fits, format!("Fits my {} GB graphics card", num_text(&json!(card)))).clicked() { self.board.fits = !self.board.fits; }
                if board::has_more(lab) && ui.selectable_label(self.board.wide, "Every benchmark as a column").clicked() { self.board.wide = !self.board.wide; }
            });
            kit::muted(ui, "Each class is by total parameters. A mixture of experts sits with its total and shows how many are active per token. Quantization never moves a model to another class; the Quantization column shows how it was compressed. Overall is the mean of every benchmark at its current version. A model that has not run them all shows how many it ran and ranks below those that have, so it cannot win by skipping the hard one. A struck-through score came from an older version of that test.");
            let classes = self.board.classes(lab);
            if classes.is_empty() { kit::muted(ui, "No models match those choices."); }
            for (id, label, hint, list) in &classes { board::draw_class(ui, lab, &self.board, id, label, hint, list); }
        } else {
            kit::muted(ui, "Scores out of 100. Press a column's name to sort by it.");
            let t = self.board.all_table(lab, false);
            let mut keys = vec!["name".to_string()];
            keys.extend(board::cols(lab, self.board.wide).into_iter().map(|(id, _)| id));
            keys.push("size".into()); keys.push("speed".into());
            let mut press = None;
            egui::ScrollArea::horizontal().id_salt("evals-board-scroll").show(ui, |ui| {
                egui::Grid::new("evals-board").striped(true).show(ui, |ui| {
                    for (k, h) in keys.iter().zip(&t.head) {
                        let on = self.board.sort == *k;
                        let text = if on { format!("{} ({})", h, if self.board.down { "desc" } else { "asc" }) } else { h.clone() };
                        if ui.selectable_label(on, text).clicked() { press = Some(k.clone()); }
                    }
                    ui.end_row();
                    for r in &t.rows { for c in r { ui.label(c); } ui.end_row(); }
                });
            });
            if let Some(k) = press { self.board.sort_by(&k); }
        }
        self.save_panel(ui, net, lab, "board");
    }

    fn compare(&mut self, ui: &mut Ui, net: &mut Net) {
        if self.measures.len() < 2 { return; }
        widgets::heading(ui, "Compare");
        kit::muted(ui, "Pick two or more tested models to put side by side. The difference column is the second minus the first.");
        let mut press = None;
        for m in &self.measures {
            let id = s(m, "id").to_string();
            let mut on = self.picked.contains(&id);
            ui.horizontal_wrapped(|ui| {
                if ui.checkbox(&mut on, s(m, "name")).changed() { press = Some((id.clone(), on)); }
                let place = if s(m, "where") == "home" { "tested here".to_string() } else { s(m, "where").to_string() };
                let bits: Vec<String> = [if s(m, "parentOf").is_empty() { "made in the Lab".to_string() } else { "the model a Lab job started from".to_string() }, place, s(m, "when").to_string()].into_iter().filter(|x| !x.is_empty()).collect();
                kit::muted(ui, &bits.join(", "));
            });
        }
        if let Some((id, on)) = press { self.pick_measure(net, &id, on); }
        if self.table.is_object() {
            let names: Vec<String> = arr(&self.table, "names").iter().map(num_text).collect();
            let two = names.len() == 2;
            let mut head = vec!["Measure".to_string()];
            head.extend(names.iter().cloned());
            if two { head.push("Difference".into()); }
            let rows: Vec<Vec<String>> = arr(&self.table, "rows").iter().map(|x| {
                let mut r = vec![s(x, "label").to_string()];
                r.extend(arr(x, "values").iter().map(num_text));
                if two { r.push(s(x, "diffText").to_string()); }
                r
            }).collect();
            kit::card(ui, |ui| board::grid(ui, "evals-compare", &head, &rows));
            ui.horizontal(|ui| {
                let busy = net.busy("compare-save");
                if kit::act(ui, Kind::Ghost, "Save as CSV", busy) { self.save_compare(net, "csv"); }
                if kit::act(ui, Kind::Ghost, "Save as JSON", busy) { self.save_compare(net, "json"); }
            });
            if !self.saved.is_empty() { kit::muted(ui, &format!("Saved {} in the Lab's compare folder.", self.saved)); }
        }
    }

    fn recheck_part(&mut self, ui: &mut Ui, net: &mut Net, lab: &Value) {
        let rc = self.recheck.clone().unwrap_or_else(|| lab["recheck"].clone());
        let mut on = b(&rc, "on");
        if ui.add_enabled(!net.busy("recheck"), egui::Checkbox::new(&mut on, "Benchmark my main model after engine updates")).changed() { self.set_recheck(net, on); }
        kit::muted(ui, "Off unless ticked. When the engine updates, the Lab test runs on your main model once Bob has been idle for 10 minutes, and you are told if its score or speed dropped.");
        let last = &rc["last"];
        if last.is_object() {
            let eng = if s(last, "engine").is_empty() { "engine update" } else { s(last, "engine") };
            let body = if last["after"].is_object() {
                let before = if last["before"].is_object() { format!("{} to ", num_text(&last["before"]["score"])) } else { String::new() };
                let speed = last["after"].get("tps").filter(|v| !v.is_null() && **v != json!(0)).map(|t| format!(", {} tokens/s", num_text(t))).unwrap_or_default();
                format!("{} {}{} on the Lab test{}. {}", s(last, "name"), before, num_text(&last["after"]["score"]), speed, if b(last, "warn") { "It slipped." } else { "No real drop." })
            } else { s(last, "note").to_string() };
            kit::muted(ui, &format!("Last check ({}, {}): {}", s(last, "when"), eng, body));
        }
    }
}
