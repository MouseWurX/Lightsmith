// The Lab's plans: what a job would do and what stands in its way, worked out from the brain files, the lesson sets
// and the Forge before anything runs (lab.js plan, lab-lesson-jobs.js planWrite and planBuild, lab-ladder-jobs.js
// planLadder, lab-step-run.js stepCheck, lab-protocol.js protocolCheck, lab-recipes.js estimateFor and lab-estimate.js).
// Nothing here starts an engine or a tool. A plan never writes a file, except the ladder's plan, which makes the
// Playground's folder for the brain files to check the disk there (fs.mkdirSync), as Node does.
//
// Group "lab-plans" (off by default). They read files Node reads on each call, but the estimate reads the run list
// Node holds in memory (lab.runs), so they switch on at the cut-over with the rest of the Lab's jobs. Everything a
// plan throws answers 400 with its words, as labRoute's catch does. The plan, the lesson writer's plan and the home
// ways' plan may be asked from another device (without the commands or the file); the other plans answer 403 there.
//
// The fixed lists come from Bob's source through crates/brain/tools/rest-tables.mjs (data/rest-tables.json, labPlans).

use crate::config::Machine;
use crate::js::{self, get, truthy};
use crate::lab::{lab_brains, lab_dir, lab_models_dir, lesson_sets};
use crate::lab_jobs::{body, cannot_read, clean_recipe, lesson_card, measures_with_records, not_local, read_jsonl, slug_of};
use crate::lab_view::{brain_engine, inspect, tool};
use crate::{Brain, Call, Reply};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub(crate) fn plans() -> &'static Value {
    &crate::voice::tables()["labPlans"]
}

fn lv() -> &'static Value {
    &crate::voice::tables()["labView"]
}

pub(crate) fn lab_table() -> &'static Value {
    &crate::voice::tables()["lab"]
}

/// `${x}` of a value in a template string.
pub(crate) fn tpl(v: Option<&Value>) -> String {
    match v {
        None => "undefined".into(),
        Some(x) => js::string(Some(x)),
    }
}

pub(crate) type Facts = Map<String, Value>;

fn f_truthy(f: &Facts, k: &str) -> bool {
    truthy(f.get(k))
}

fn f_num(f: &Facts, k: &str) -> f64 {
    js::number(f.get(k))
}

/// path.basename of a path held as text (either slash on Windows, as Node's win32 rules split them).
pub(crate) fn basename(p: &str) -> String {
    let t = p.trim_end_matches(|c| c == '/' || (cfg!(windows) && c == '\\'));
    t.rsplit(|c| c == '/' || (cfg!(windows) && c == '\\')).next().unwrap_or("").to_string()
}

/// lab-plan.js's q: a path with a space in it in double quotes.
fn q(p: &str) -> String {
    if p.chars().any(js::is_js_space) {
        format!("\"{p}\"")
    } else {
        p.to_string()
    }
}

/// The Lab's programs as lab.js tools() lists them, in its order, with Brain Engine's own server last.
pub(crate) struct Tools {
    pub list: Vec<(&'static str, String, bool)>,
}

impl Tools {
    pub fn of(cfg: &Value, m: &Machine) -> Tools {
        let mut list = vec![];
        for (k, n) in [("server", "llama-server"), ("imatrix", "llama-imatrix"), ("quantize", "llama-quantize"), ("perplexity", "llama-perplexity"), ("cvector", "llama-cvector-generator")] {
            let t = tool(cfg, m, n);
            list.push((k, m.path_text(&t.path), t.found));
        }
        let be = brain_engine(cfg, m);
        list.push(("brainEngine", m.path_text(&be.path), be.found));
        Tools { list }
    }
    pub fn get(&self, k: &str) -> (&str, bool) {
        self.list.iter().find(|x| x.0 == k).map(|x| (x.1.as_str(), x.2)).unwrap_or(("", false))
    }
    pub fn path(&self, k: &str) -> &str {
        self.get(k).0
    }
    pub fn found(&self, k: &str) -> bool {
        self.get(k).1
    }
}

/// `this.brains().find((b) => b.id === id)`.
pub(crate) fn brain_by_id(cfg: &Value, m: &Machine, id: Option<&Value>) -> Option<Value> {
    let id = id?;
    lab_brains(cfg, m).into_iter().find(|b| b.get("id") == Some(id))
}

/// lab-plan.js lessonSkillNames: the skills of a lesson file ("skill" or "job" on each lesson), "your chats" for chats.
pub(crate) fn lesson_skill_names(lessons: &Value) -> Vec<String> {
    let kind = js::string_or_empty(get(lessons, "kind"));
    if kind == "chats" {
        return vec!["your chats".into()];
    }
    let file = js::string_or_empty(get(lessons, "file"));
    if kind != "file" || file.is_empty() {
        return vec![];
    }
    let p = Path::new(&file);
    if std::fs::metadata(p).is_err() {
        return vec![];
    }
    let mut names: Vec<String> = vec![];
    if file.to_lowercase().ends_with(".jsonl") {
        let text = std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        for line in text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)) {
            if js::trim(line).is_empty() {
                continue;
            }
            let Ok(mut l) = serde_json::from_str::<Value>(line) else { continue };
            js::normalize(&mut l);
            if l.is_null() {
                continue; // skillOf(null) throws inside the try, so the line counts for nothing
            }
            let n = skill_of(&l);
            if !names.contains(&n) {
                names.push(n);
            }
        }
    } else {
        names.push("lessons".into());
    }
    names
}

/// lab-plan.js skillOf: `String(l.skill || l.job || 'lessons').slice(0, 40)`.
fn skill_of(l: &Value) -> String {
    let v = [get(l, "skill"), get(l, "job")].into_iter().flatten().find(|v| truthy(Some(v))).cloned().unwrap_or(json!("lessons"));
    js::slice(&js::string(Some(&v)), 40)
}

// ---------------------------------------------------------------- POST /api/lab/plan (lab.js plan, lab-plan.js planRecipe)

pub(crate) struct RecipePlan {
    pub recipe: Value,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub steps: Vec<Value>,
    pub slug: Option<String>,
    pub skills: Vec<String>,
    /// None when the plan stopped at a brain file it couldn't read (Node's plan then has no text).
    pub text: Option<String>,
    /// Where the new brain's files go, the running files it ends with and its reader (real paths, for the job).
    pub dir: Option<PathBuf>,
    pub finals: Vec<String>,
    pub reader: Option<String>,
}

fn step(fields: &[(&str, Value)]) -> Value {
    let mut o = Map::new();
    for (k, v) in fields {
        o.insert((*k).into(), v.clone());
    }
    Value::Object(o)
}

/// A 2-bit stock type: its rows must be a multiple of 256, so odd-shaped parts fall back to a bigger type.
pub(crate) fn two_bit(t: &str) -> bool {
    matches!(t, "Q2_K" | "Q2_K_S")
}

fn engine_missing(p: &str) -> String {
    format!("{} isn't in Bob's engine folder. Settings, Engines, Bob's own engine has it; download the engine again if it's missing.", basename(p))
}

/// lab-plan.js planRecipe for a recipe already cleaned. `facts` is empty when the brain's file isn't there.
fn plan_recipe(r: &Value, brain: Option<&Value>, facts: &Facts, tools: &Tools, out_dir: &Path, m: &Machine) -> RecipePlan {
    let r = clean_recipe(r);
    let mut problems: Vec<String> = vec![];
    let mut notes: Vec<String> = vec![];
    let mut steps: Vec<Value> = vec![];
    let done = |r: Value, problems, notes, steps| RecipePlan { recipe: r, problems, notes, steps, slug: None, skills: vec![], text: Some(String::new()), dir: None, finals: vec![], reader: None };
    let Some(brain) = brain else {
        return done(r, vec!["Pick a brain to start from.".into()], notes, steps);
    };
    let bname = tpl(brain.get("name"));
    let name = js::string(r.get("name"));
    if name.is_empty() {
        problems.push("Give the new brain a name.".into());
    }
    let slug = slug_of(Some(&json!(if name.is_empty() { js::string_or_empty(brain.get("name")) } else { name.clone() })));
    let dir = out_dir.join(&slug);
    let dirp = |f: &str| m.path_text(&dir.join(f));
    // The same paths as the job uses them (the shown ones follow the computer's own way of writing paths).
    let real = |f: &str| js::ps(&dir.join(f));
    let s = &r["smaller"];
    let cut = s.get("cut").filter(|c| !c.is_null());
    let how = cut.map(|c| js::string(c.get("how"))).unwrap_or_default();
    let keep = cut.map(|c| js::number(c.get("keep"))).unwrap_or(f64::NAN);
    let files: Vec<String> = s["files"].as_array().into_iter().flatten().map(|x| js::string(Some(x))).collect();
    let sight = s["sight"] == json!(true);
    let hearing = s["hearing"] == json!(true);
    let tries = s["try"] == json!(true);
    let lkind = js::string(r["lessons"].get("kind"));
    let chunks = js::num_text(js::number(r["lessons"].get("chunks")));
    if !sight && !hearing && cut.is_none() && files.is_empty() && !(js::number(s.get("fit")) > 0.0) {
        problems.push("Pick at least one way to make it smaller in step 3.".into());
    }
    if sight && !f_truthy(facts, "sight") {
        problems.push(format!("{bname} can't see pictures, so there's no sight to take out."));
    }
    if hearing && !f_truthy(facts, "hearing") {
        problems.push(format!("{bname} can't hear sound, so there's no hearing to take out."));
    }
    if cut.is_some() && !f_truthy(facts, "experts") {
        problems.push(format!("{bname} isn't a mixture-of-experts brain, so it has no experts to cut."));
    }
    if cut.is_some() && f_num(facts, "groups") > 1.0 {
        problems.push(format!("{bname} groups its experts, and the Lab can't cut those yet."));
    }
    if cut.is_some() && f_truthy(facts, "experts") && !(how == "cover" && (keep == 0.0 || keep.is_nan())) && (keep < f_num(facts, "used") || keep >= f_num(facts, "experts")) {
        problems.push(format!(
            "Keep between {} and {} experts per layer (this brain picks {} for every word).",
            tpl(facts.get("used")),
            js::num_text(f_num(facts, "experts") - 1.0),
            tpl(facts.get("used"))
        ));
    }
    if !files.is_empty() && !f_truthy(facts, "fullSize") {
        problems.push(format!("{bname}'s file is already a running file ({}). Making running files needs the full-size copy (F16 or BF16). Untick Make the running files, or start from a full-size copy.", tpl(facts.get("fileType"))));
    }
    if files.iter().any(|t| t == "Q3_K_M") {
        notes.push("Q3 is only worth it for brains meant for 8 GB or less.".into());
    }
    if how == "busiest" && lkind == "none" {
        problems.push("Keeping the busiest experts needs lessons to count them on. Pick a lesson set in step 2, or use an expert list you have.".into());
    }
    if how == "cover" && lkind == "none" {
        problems.push("Keeping every skill covered needs lessons to count each skill on. Pick a lesson set in step 2.".into());
    }
    let skills = if how == "cover" && lkind != "none" { lesson_skill_names(&r["lessons"]) } else { vec![] };
    if how == "cover" && lkind != "none" && skills.len() == 1 {
        notes.push(format!("These lessons have one skill ({}), so the coverage cut keeps what that one needs. A lesson set with several skills (a \"job\" or \"skill\" on each lesson) protects each of them.", skills[0]));
    }
    let strong: Vec<String> = cut.and_then(|c| c.get("strong")).and_then(Value::as_array).into_iter().flatten().map(|x| js::string(Some(x))).collect();
    if how == "cover" {
        for x in &strong {
            if !skills.contains(x) {
                problems.push(format!("There's no skill called {x} in these lessons."));
            }
        }
    }
    let cut_file = cut.map(|c| js::string_or_empty(c.get("file"))).unwrap_or_default();
    if how == "file" && cut_file.is_empty() {
        problems.push("Pick the expert list file.".into());
    }
    let fold = cut.is_some_and(|c| truthy(c.get("fold")));
    if fold && f_truthy(facts, "experts") && !f_truthy(facts, "fullSize") {
        problems.push(format!("Folding blends the experts' numbers, so it needs the full-size file (F16 or BF16), and {bname}'s file is a running file ({}). Start from the full-size copy, or untick Fold the rest in.", tpl(facts.get("fileType"))));
    }
    if lkind == "file" && js::string_or_empty(r["lessons"].get("file")).is_empty() {
        problems.push("Pick the lesson file.".into());
    }
    // REAP scoring (lab_reap.rs) reads the lessons through Lamplight with the expert mass on.
    if how == "reap" && lkind == "none" {
        problems.push("Scoring the experts by REAP needs lessons to read. Pick a lesson set in step 2.".into());
    }
    if how == "reap" && !tools.found("brainEngine") {
        problems.push("REAP scoring needs Lamplight's Lab engine (Brain Engine) on this computer, for its expert mass. Get it in Settings > Engines, or keep the busiest experts instead.".into());
    }
    // Cutting in steps: the rungs before the last one, each counted again on the rung before it.
    let rungs: Vec<f64> = cut.and_then(|c| c.get("steps")).and_then(Value::as_array).into_iter().flatten().map(|x| js::number(Some(x))).collect();
    if !rungs.is_empty() {
        if how != "busiest" && how != "reap" {
            problems.push("Cutting in steps works with Keep the busiest experts or Score by REAP. Pick one of those, or cut in one go.".into());
        }
        if tries {
            problems.push("Try it first tests one keep list on the full model, so it can't run with cutting in steps. Untick one of them.".into());
        }
        if rungs.len() > 4 {
            problems.push("Cut in at most 4 steps before the last one.".into());
        }
        let mut above = f_num(facts, "experts");
        for n in &rungs {
            if !(n.is_finite() && *n == n.trunc()) || *n <= keep || *n >= above {
                problems.push(format!(
                    "Each step keeps fewer experts than the one before and more than the last one ({}): for example {}.",
                    js::num_text(keep),
                    js::num_text(((f_num(facts, "experts") + keep) / 2.0).round())
                ));
                break;
            }
            above = *n;
        }
    }
    let fit_gb = js::number(s.get("fit"));
    let fit_gb = if fit_gb.is_finite() && fit_gb > 0.0 { fit_gb } else { 0.0 };
    if fit_gb > 0.0 && !f_truthy(facts, "fullSize") {
        problems.push(format!("Fitting a size needs the full-size copy (F16 or BF16), and {bname}'s file is a running file ({}).", tpl(facts.get("fileType"))));
    }
    if fit_gb > 0.0 && !(s["measure"] == json!(true)) {
        notes.push("Bits by part picks each part's type by how much it changes the model's numbers; with Measure which weights matter most ticked it weighs them by your lessons, which is better.".into());
    }
    let odd_q2 = s["oddQ2"] == json!(true);
    if odd_q2 && !files.iter().any(|t| two_bit(t)) {
        notes.push("Q2_0 for odd shapes only changes 2-bit files (Q2_K). Tick Q2_K too, or it does nothing.".into());
    }
    if files.iter().any(|t| two_bit(t)) {
        notes.push("Q2_K is for models of 35B and up, after a quality check; smaller models stay at Q4.".into());
    }
    for (k, p, found) in &tools.list {
        if !found && ((*k == "imatrix" && how == "busiest") || (*k == "quantize" && (!files.is_empty() || fit_gb > 0.0)) || *k == "server") {
            problems.push(engine_missing(p));
        }
    }

    let gguf = js::string(brain.get("gguf"));
    let mut file = gguf.clone();
    let mut real_file = gguf.clone();
    let imx = tools.path("imatrix").to_string();
    let be_path = { let p = tools.path("brainEngine"); if p.is_empty() { "brain-engine/llama-server".to_string() } else { p.to_string() } };
    // The step that ranks the experts of `src` (shown as `shown`) for a cut to `n`: llama-imatrix's counts, or REAP.
    let score_step = |src_shown: &str, src_real: &str, n: f64, tag: &str, label: String| -> Value {
        let corpus = dirp("lessons.txt");
        if how == "reap" {
            let out = format!("{slug}-reap{tag}.json");
            step(&[
                ("id", json!("reap")),
                ("label", json!(label)),
                ("cmd", json!(format!("{} -m {} -c 8192 --fit on\n# each piece of {} as POST /completion {{\"expert_trace\": true, \"expert_trace_mass\": true, \"cache_prompt\": false}}\n# REAP score = router weight x size of what the expert wrote, averaged per pick; keep the {} highest per layer\n# scores saved as {} (the Forge's counts shape)", q(&be_path), q(src_shown), q(&corpus), js::num_text(n), q(&dirp(&out))))),
                ("card", json!(true)),
                ("run", json!({ "src": src_real, "corpus": real("lessons.txt"), "scores": real(&out), "keep": n, "chunks": js::number(r["lessons"].get("chunks")) })),
            ])
        } else {
            let counts = format!("counts{tag}.gguf");
            step(&[
                ("id", json!("count")),
                ("label", json!(label)),
                ("cmd", json!(format!("{} -m {} -f {} -o {} -c 4096 --chunks {chunks} --fit on", q(&imx), q(src_shown), q(&corpus), q(&dirp(&counts))))),
                ("card", json!(true)),
                ("run", json!({ "src": src_real, "corpus": real("lessons.txt"), "counts": real(&counts), "keep": n })),
            ])
        }
    };
    if how == "busiest" || how == "reap" {
        let corpus = dirp("lessons.txt");
        let label = if lkind == "chats" { "Gather your chats with Bob as lessons" } else { "Read the lesson set" };
        steps.push(step(&[("id", json!("lessons")), ("label", json!(label)), ("cmd", json!(format!("# Bob writes the lessons as one text file: {}", q(&corpus)))), ("corpus", json!(corpus)), ("run", json!({ "corpus": real("lessons.txt") }))]));
        if rungs.is_empty() {
            let label = if how == "reap" { "Score every expert by REAP on the lessons".to_string() } else { "Count which experts the lessons use".to_string() };
            steps.push(score_step(&gguf, &gguf, keep, "", label));
        }
    } else if how == "cover" && !skills.is_empty() {
        let corpus = dirp("lessons.txt");
        let corpora: Vec<Value> = skills.iter().map(|sk| json!({ "skill": sk, "file": real(&format!("lessons-{}.txt", slug_of(Some(&json!(sk))))) })).collect();
        steps.push(step(&[
            ("id", json!("lessons")),
            ("label", json!("Sort the lessons by skill")),
            ("cmd", json!(format!("# Bob writes one text file per skill ({}) and one with them all: {}", skills.join(", "), q(&corpus)))),
            ("run", json!({ "corpus": real("lessons.txt"), "corpora": corpora })),
        ]));
        for sk in &skills {
            let cf = dirp(&format!("lessons-{}.txt", slug_of(Some(&json!(sk)))));
            let counts = dirp(&format!("counts-{}.gguf", slug_of(Some(&json!(sk)))));
            steps.push(step(&[
                ("id", json!("count")),
                ("label", json!(format!("Count which experts {sk} uses"))),
                ("cmd", json!(format!("{} -m {} -f {} -o {} -c 4096 --chunks {chunks} --fit on", q(&imx), q(&gguf), q(&cf), q(&counts)))),
                ("card", json!(true)),
                ("run", json!({ "corpus": real(&format!("lessons-{}.txt", slug_of(Some(&json!(sk))))), "counts": real(&format!("counts-{}.gguf", slug_of(Some(&json!(sk))))), "skill": sk })),
            ]));
        }
    }
    if tries {
        if !tools.found("brainEngine") {
            problems.push("Try it first needs Brain Engine, Bob's Lab engine, on this replicant matrix. Get it in Settings > Engines: Brain Engine, or untick Try it first.".into());
        }
        let be = tools.path("brainEngine");
        let be = if be.is_empty() { "brain-engine/llama-server" } else { be };
        let stop = if s["tryStop"] == json!(true) { "\n# stop here if it scores more than 10 points lower on the Lab test" } else { "" };
        steps.push(step(&[
            ("id", json!("try")),
            ("label", json!("Try it first: test with only the kept experts switched on")),
            ("cmd", json!(format!("{} -m {} -c 8192 --jinja --fit on\n# the Lab test with every expert on, then POST /expert-mask {{\"keep\": <the keep list>}} and the Lab test again{stop}", q(be), q(&gguf)))),
            ("card", json!(true)),
            ("run", json!({ "gguf": gguf })),
        ]));
    }
    let keep_text = if keep != 0.0 && !keep.is_nan() { js::num_text(keep) } else { String::new() };
    if let (Some(_), false) = (cut, rungs.is_empty()) {
        // Cut in steps: every rung is ranked again on the rung before it, then cut (and folded, when asked), so the
        // experts each rung keeps are judged on the model as it is by then. A rung's file goes once the next is cut.
        let all: Vec<f64> = rungs.iter().copied().chain([keep]).collect();
        let total = all.len();
        let mut src_shown = gguf.clone();
        let mut src_real = gguf.clone();
        for (i, n) in all.iter().enumerate() {
            let nt = js::num_text(*n);
            let what = if how == "reap" { "Score the experts by REAP" } else { "Count which experts the lessons use" };
            steps.push(score_step(&src_shown, &src_real, *n, &format!("-{nt}x"), format!("Step {} of {total}: {what}", i + 1)));
            let out = dirp(&format!("{slug}-{nt}x.gguf"));
            let real_out = real(&format!("{slug}-{nt}x.gguf"));
            let fold_text = if fold { "\n#   fold, don't drop: each other expert is blended into the kept expert most like it" } else { "" };
            steps.push(step(&[
                ("id", json!("cut")),
                ("fold", json!(fold)),
                ("label", json!(format!("Step {} of {total}: cut to {nt} experts per layer{}", i + 1, if fold { ", folding the rest in" } else { "" }))),
                ("cmd", json!(format!("# Bob's own cutter: keep {nt} of {} experts per layer{fold_text}\n#   from {}\n#   to   {}", if i == 0 { tpl(facts.get("experts")) } else { js::num_text(all[i - 1]) }, q(&src_shown), q(&out)))),
                ("run", json!({ "src": src_real, "out": real_out, "dropSrc": i > 0 })),
            ]));
            src_shown = out;
            src_real = real_out;
        }
        file = src_shown;
        real_file = src_real;
    } else if let Some(c) = cut {
        let out = dirp(&format!("{slug}-{}x.gguf", if keep_text.is_empty() { "cover".to_string() } else { keep_text.clone() }));
        let real_out = real(&format!("{slug}-{}x.gguf", if keep_text.is_empty() { "cover".to_string() } else { keep_text.clone() }));
        let n = if keep_text.is_empty() { "the coverage number of".to_string() } else { keep_text.clone() };
        let label = format!("{}{}", if keep_text.is_empty() { "Cut to the experts every skill needs".to_string() } else { format!("Cut to {keep_text} experts per layer") }, if fold { ", folding the rest in" } else { "" });
        let fold_text = if fold { "\n#   fold, don't drop: each other expert is blended into the kept expert whose router row is most alike,\n#   neurons lined up first, each weighing what it's used" } else { "" };
        let file_text = if how == "file" { format!("\n#   with the expert list {}", q(&cut_file)) } else { String::new() };
        let cover_text = if how == "cover" {
            let pc = js::round(js::number(c.get("cover")) * 100.0);
            let st = if strong.is_empty() { String::new() } else { format!(" (99% for {})", strong.join(", ")) };
            format!("\n#   coverage rule: every skill keeps {}% of its routing in every layer{st}, the Forge's keep.py rule", js::num_text(pc))
        } else {
            String::new()
        };
        steps.push(step(&[
            ("id", json!("cut")),
            ("fold", json!(fold)),
            ("label", json!(label)),
            ("cmd", json!(format!("# Bob's own cutter (no command-line tool does this yet): keep {n} of {} experts per layer{fold_text}\n#   from {}\n#   to   {}{file_text}{cover_text}", tpl(facts.get("experts")), q(&gguf), q(&out)))),
            ("run", json!({ "src": real_file, "out": real_out })),
        ]));
        file = out;
        real_file = real_out;
    }
    let mmproj = brain.get("mmproj").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v)));
    let mut reader = mmproj.clone();
    let mut real_reader = mmproj.clone();
    let drop_sight = sight && f_truthy(facts, "sight");
    let drop_hearing = hearing && f_truthy(facts, "hearing");
    if let (Some(mm), true) = (&mmproj, drop_sight || drop_hearing) {
        let keeps_one = (f_truthy(facts, "sight") && !drop_sight) || (f_truthy(facts, "hearing") && !drop_hearing);
        if !keeps_one {
            let label = if drop_sight && drop_hearing { "Take out sight and hearing" } else if drop_sight { "Take out sight" } else { "Take out hearing" };
            steps.push(step(&[("id", json!("reader")), ("label", json!(label)), ("cmd", json!(format!("# The new brain leaves the reader file behind: {}", q(mm)))), ("run", json!({ "drop": "all" }))]));
            reader = None;
            real_reader = None;
        } else {
            let out = dirp(&format!("{slug}-reader.gguf"));
            let label = if drop_sight { "Take out sight (hearing stays)" } else { "Take out hearing (sight stays)" };
            steps.push(step(&[
                ("id", json!("reader")),
                ("label", json!(label)),
                ("cmd", json!(format!("# Bob's own cutter: copy the reader without its {} part\n#   from {}\n#   to   {}", if drop_sight { "picture" } else { "sound" }, q(mm), q(&out)))),
                ("run", json!({ "src": mm, "out": real(&format!("{slug}-reader.gguf")), "drop": if drop_sight { "sight" } else { "hearing" } })),
            ]));
            reader = Some(out);
            real_reader = Some(real(&format!("{slug}-reader.gguf")));
        }
    } else if let (Some(mm), true) = (&mmproj, cut.is_some() || !files.is_empty()) {
        let out = dirp(&format!("{slug}-reader.gguf"));
        steps.push(step(&[("id", json!("reader")), ("label", json!("Copy the picture and sound reader")), ("cmd", json!(format!("# copy {} to {}", q(mm), q(&out)))), ("run", json!({ "src": mm, "out": real(&format!("{slug}-reader.gguf")), "drop": "none" }))]));
        reader = Some(out);
        real_reader = Some(real(&format!("{slug}-reader.gguf")));
    }
    let mut imatrix: Option<String> = None;
    let mut real_imatrix: Option<String> = None;
    if s["measure"] == json!(true) && (!files.is_empty() || fit_gb > 0.0) {
        if lkind == "none" {
            problems.push("Measuring before making the running files needs lessons to measure on. Pick a lesson set in step 2, or untick Measure.".into());
        } else {
            let corpus = dirp("lessons.txt");
            if !steps.iter().any(|x| x["id"] == "lessons") {
                let label = if lkind == "chats" { "Gather your chats with Bob as lessons" } else { "Read the lesson set" };
                steps.insert(0, step(&[("id", json!("lessons")), ("label", json!(label)), ("cmd", json!(format!("# Bob writes the lessons as one text file: {}", q(&corpus)))), ("run", json!({ "corpus": real("lessons.txt") }))]));
            }
            let im = dirp("imatrix.gguf");
            steps.push(step(&[
                ("id", json!("imatrix")),
                ("label", json!("Measure which weights matter most")),
                ("cmd", json!(format!("{} -m {} -f {} -o {} -c 4096 --chunks {chunks} --fit on", q(&imx), q(&file), q(&corpus), q(&im)))),
                ("card", json!(true)),
                ("run", json!({ "src": real_file, "corpus": real("lessons.txt"), "out": real("imatrix.gguf") })),
            ]));
            real_imatrix = Some(real("imatrix.gguf"));
            let name = basename(&imx);
            if !tools.found("imatrix") && !problems.iter().any(|x| x.contains(&name)) {
                problems.push(engine_missing(&imx));
            }
            imatrix = Some(im);
        }
    }
    let mut finals: Vec<String> = vec![];
    let mut real_finals: Vec<String> = vec![];
    let qz = tools.path("quantize").to_string();
    for t in &files {
        let out = dirp(&format!("{slug}-{t}.gguf"));
        let im = imatrix.as_ref().map(|i| format!("--imatrix {} ", q(i))).unwrap_or_default();
        let real_out = real(&format!("{slug}-{t}.gguf"));
        let odd = odd_q2 && two_bit(t);
        let odd_text = if odd { format!("--tensor-type-file {} ", q(&dirp(&format!("{slug}-{t}-q2_0.txt")))) } else { String::new() };
        let odd_note = if odd { "\n# parts whose rows aren't a multiple of 256 are listed in that file as q2_0 (rows of 64), so they don't fall back to about 4.5 bits" } else { "" };
        let mut run = json!({ "src": real_file, "out": real_out, "type": t, "imatrix": real_imatrix });
        if odd {
            run["oddQ2"] = json!(real(&format!("{slug}-{t}-q2_0.txt")));
        }
        steps.push(step(&[("id", json!("quantize")), ("label", json!(format!("Make the {t} running file{}", if odd { ", odd shapes at Q2_0" } else { "" }))), ("cmd", json!(format!("{} {im}{odd_text}{} {} {t}{odd_note}", q(&qz), q(&file), q(&out)))), ("run", run)]));
        finals.push(out);
        real_finals.push(real_out);
    }
    if fit_gb > 0.0 {
        // Bits by part: llama-quantize picks a type for each part so the whole file lands on the size, at the lowest
        // measured error (Lamplight 0217, from upstream llama.cpp #15550 by Ed Addario).
        let gbt = js::num_text(fit_gb);
        let name = format!("{slug}-fit-{gbt}GB.gguf");
        let out = dirp(&name);
        let real_out = real(&name);
        let bytes = (fit_gb * 1e9).round() as u64;
        let im = imatrix.as_ref().map(|i| format!("--imatrix {} ", q(i))).unwrap_or_default();
        let state = format!("{slug}-fit-{gbt}GB.state");
        steps.push(step(&[
            ("id", json!("quantize")),
            ("label", json!(format!("Make the running file that fits {gbt} GB (bits by part)"))),
            ("cmd", json!(format!("{} {im}--target-size {bytes} --state-file {} {} {}\n# each part is tried at each type and the cheapest mix that fits is kept; Stop keeps what was measured, and the same job goes on from it", q(&qz), q(&dirp(&state)), q(&file), q(&out)))),
            ("run", json!({ "src": real_file, "out": real_out, "fit": bytes, "state": real(&state), "imatrix": real_imatrix })),
        ]));
        finals.push(out);
        real_finals.push(real_out);
    }
    if finals.is_empty() {
        finals.push(file.clone());
        real_finals.push(real_file.clone());
    }
    let server = tools.path("server").to_string();
    let parts: Vec<String> = plans()["parts"].as_object().into_iter().flatten().map(|(_, v)| js::string(Some(v))).collect();
    let rd = reader.as_ref().map(|r| format!(" --mmproj {}", q(r))).unwrap_or_default();
    steps.push(step(&[("id", json!("test")), ("label", json!("Test the new brain")), ("cmd", json!(format!("{} -m {}{rd} -c 8192 --jinja --fit on\n# then the Lab test: {}", q(&server), q(&finals[0]), parts.join(", ")))), ("card", json!(true)), ("run", json!({ "gguf": real_finals[0], "mmproj": real_reader }))]));
    let compare = r["test"]["compare"] == json!(true);
    if compare && tries {
        notes.push(format!("Try it first already tests {bname} with every expert on, so that's the score to compare with."));
    }
    if compare && !tries {
        steps.push(step(&[("id", json!("compare")), ("label", json!(format!("Test {bname} too, to compare"))), ("cmd", json!(format!("{} -m {} -c 8192 --jinja --fit on", q(&server), q(&gguf)))), ("card", json!(true)), ("run", json!({ "gguf": gguf, "mmproj": null }))]));
    }
    // Drift from the parent (Surprise, KLD, same top word), when a cut or a running file made something new and the
    // parent is a reference worth measuring against (BF16, F16, F32 or Q8_0).
    let parent_type = js::string_or_empty(facts.get("fileType")).to_uppercase();
    if tools.found("perplexity") && (cut.is_some() || !files.is_empty()) && ["BF16", "F16", "F32", "Q8_0"].contains(&parent_type.as_str()) {
        let pp = tools.path("perplexity").to_string();
        steps.push(step(&[
            ("id", json!("drift")),
            ("label", json!(format!("Measure drift from {bname} ({parent_type})"))),
            ("cmd", json!(format!("{} -m {} -f {} -c 512 --kl-divergence-base {} --fit on\n{} -m {} -f {} -c 512 --kl-divergence-base {} --kl-divergence --fit on", q(&pp), q(&gguf), q(&dirp("score.txt")), q(&dirp("reference-odds.kld")), q(&pp), q(&finals[0]), q(&dirp("score.txt")), q(&dirp("reference-odds.kld"))))),
            ("card", json!(true)),
            ("run", json!({ "gguf": real_finals[0], "ref": gguf, "refType": parent_type, "text": real("score.txt"), "odds": real("reference-odds.kld") })),
        ]));
    }
    if finals[0] == gguf && cut.is_none() && files.is_empty() {
        notes.push(format!("The new brain uses {bname}'s own brain file; only the reader changes. Nothing big is copied."));
    }
    RecipePlan { recipe: r, problems, notes, steps, slug: Some(slug), skills: vec![], text: Some(String::new()), dir: Some(dir), finals: real_finals, reader: real_reader }
}

/// lab.js plan: a lesson set picked by its name, the brain's facts, the plan, its skills and Show the recipe's text.
/// Err is what Node throws (400).
pub(crate) fn lab_plan(b: &Brain, recipe: Option<&Value>) -> Result<RecipePlan, String> {
    let cfg = b.cfg();
    let m = &b.machine;
    let mut r = match recipe {
        None => clean_recipe(&json!({})),
        Some(Value::Null) => return Err(cannot_read(&Value::Null, "smaller")),
        Some(v) => clean_recipe(v),
    };
    let mut set_missing = false;
    let mut guard: Vec<String> = vec![];
    if r["lessons"]["kind"] == "set" {
        match lesson_sets(&cfg).into_iter().find(|x| x.get("id") == r["lessons"].get("set")) {
            Some(set) => {
                guard = crate::lab_filter::train_problems(&cfg, &tpl(set.get("name")), Path::new(&js::string(set.get("file"))));
                r["lessons"]["kind"] = json!("file");
                r["lessons"]["file"] = set["file"].clone();
            }
            None => {
                set_missing = true;
                r["lessons"]["kind"] = json!("none");
            }
        }
    }
    let brain = brain_by_id(&cfg, m, r.get("from"));
    let mut facts = Facts::new();
    if let Some(br) = &brain {
        match inspect(br) {
            Ok(f) => facts = f.unwrap_or_default(),
            Err(e) => {
                return Ok(RecipePlan { recipe: r, problems: vec![format!("Couldn't read {}'s file: {e}", tpl(br.get("name")))], notes: vec![], steps: vec![], slug: None, skills: vec![], text: None, dir: None, finals: vec![], reader: None });
            }
        }
    }
    let tools = Tools::of(&cfg, m);
    let mut p = plan_recipe(&r, brain.as_ref(), &facts, &tools, &lab_models_dir(&cfg), m);
    p.skills = if r["lessons"]["kind"] == "none" { vec![] } else { lesson_skill_names(&r["lessons"]) };
    if set_missing {
        p.problems.insert(0, "That lesson set isn't here any more. Pick another one in step 2.".into());
    }
    // Lightsmith's guards (lab_filter.rs): a never-train set, or one holding held-out test jobs, isn't taught.
    p.problems.extend(guard);
    if let Some(slug) = &p.slug {
        if crate::catalog::made_brains(&cfg).iter().any(|x| x.get("id") == Some(&json!(format!("lab-{slug}")))) {
            p.problems.push(format!("You already have a Lab brain called {}. Pick another name.", tpl(r.get("name"))));
        }
    }
    let mut text = p.steps.iter().enumerate().map(|(i, s)| format!("# {}. {}\n{}", i + 1, js::string(s.get("label")), js::string(s.get("cmd")))).collect::<Vec<_>>().join("\n\n");
    let tid = r.get("template").cloned().unwrap_or(Value::Null);
    if let Some(t) = plans()["templates"].as_array().into_iter().flatten().find(|t| t.get("template") == Some(&tid)) {
        let forge = match t.get("forge").filter(|f| truthy(Some(f))) {
            Some(f) => {
                let mut o = Map::new();
                o.insert("template".into(), t["template"].clone());
                o.extend(js::spread(Some(f)));
                let lines: Vec<String> = crate::saving::spaced(&Value::Object(o), 1).split('\n').map(|x| format!("#   {x}")).collect();
                format!("\n# The same method as a Forge plan (fill in the <...> parts):\n{}", lines.join("\n"))
            }
            None => String::new(),
        };
        text = format!("# Template: {}{forge}\n\n{text}", js::string(t.get("title")));
    }
    p.text = Some(text);
    Ok(p)
}

/// POST /api/lab/plan.
pub fn plan(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let p = match lab_plan(b, get(&bd, "recipe")) {
        Ok(p) => p,
        Err(e) => return Reply::err(400, &e),
    };
    let mut o = Map::new();
    o.insert("problems".into(), json!(p.problems));
    o.insert("notes".into(), json!(p.notes));
    o.insert("skills".into(), json!(p.skills));
    o.insert("steps".into(), Value::Array(p.steps.iter().map(|s| json!({ "id": s["id"], "label": s["label"] })).collect()));
    if !c.local {
        o.insert("text".into(), json!(""));
    } else if let Some(t) = p.text {
        o.insert("text".into(), json!(t));
    }
    Reply::ok(Value::Object(o))
}

// ---------------------------------------------------------------- POST /api/lab/estimate (lab-recipes.js estimateFor)

fn rates() -> &'static Value {
    &plans()["rentedRates"]
}

fn rate(k: &str) -> f64 {
    js::number(rates().get(k))
}

/// lab-estimate.js round: to the nearest `to`, at least `to`.
fn round_to(x: f64, to: f64) -> f64 {
    to.max(js::round(x / to) * to)
}

fn round_min(m: f64) -> f64 {
    if m < 15.0 {
        round_to(m, 1.0)
    } else if m < 60.0 {
        round_to(m, 5.0)
    } else {
        round_to(m, 15.0)
    }
}

fn tidy_h(h: f64) -> f64 {
    let v = js::round(h * 2.0) / 2.0;
    if v == 0.0 || v.is_nan() {
        0.5
    } else {
        v
    }
}

fn round1(x: f64) -> f64 {
    js::round(x * 10.0) / 10.0
}

/// stepMinutes: minutes one Lab step takes here, from the brain's size alone.
fn step_minutes(id: &str, size_gb: f64, chunks: f64) -> f64 {
    let read_tps = 6000f64.min(300f64.max(40000.0 / size_gb.max(2.0)));
    let read = |n: f64| (n * 4096.0) / read_tps / 60.0;
    match id {
        "lessons" => 0.5,
        "count" | "imatrix" => read(chunks) + 1.0,
        // Every expert's output is copied for its size, and each piece is about half an imatrix chunk.
        "reap" => 2.0 * read(chunks / 2.0) + 2.0 + size_gb / 8.0,
        "cut" => (size_gb * 1024.0) / 400.0 / 60.0 + 0.5,
        "reader" => 0.5,
        "quantize" => size_gb * 0.25 + 0.5,
        "fingerprint" => (size_gb * 1024.0) / 500.0 / 60.0 + 0.2,
        "try" => 2.0 * (4.0 + size_gb / 8.0),
        "test" | "compare" => 4.0 + size_gb / 8.0,
        // Two llama-perplexity runs over the score text: the parent's and the new file's.
        "drift" => 2.0 * (1.0 + size_gb / 10.0),
        _ => 1.0,
    }
}

/// pastMinutes: the median of what this step really took in past Lab jobs here, scaled to this brain's size.
fn past_minutes(runs: &[Value], id: &str, size_gb: f64) -> Option<f64> {
    let mut seen: Vec<f64> = vec![];
    for r in runs {
        let from = js::number(r.get("fromGB"));
        if r.get("state") != Some(&json!("done")) || from == 0.0 || from.is_nan() {
            continue;
        }
        for s in js::concat_list(r.get("steps")) {
            let ms = js::number(s.get("ms"));
            if s.get("id") == Some(&json!(id)) && s.get("state") == Some(&json!("done")) && ms > 0.0 {
                seen.push((ms / 60000.0) * (size_gb / from));
            }
        }
    }
    if seen.is_empty() {
        return None;
    }
    seen.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    Some(seen[seen.len() / 2])
}

fn here_estimate(steps: &[Value], size_gb: f64, chunks: f64, runs: &[Value], out_gb: f64) -> Value {
    let mut learned = false;
    let mut rows = vec![];
    let mut total = 0.0;
    for s in steps {
        let id = js::string(s.get("id"));
        let past = past_minutes(runs, &id, size_gb);
        if past.is_some() {
            learned = true;
        }
        let minutes = past.unwrap_or_else(|| step_minutes(&id, size_gb, chunks));
        total += minutes;
        rows.push(json!({ "id": s["id"], "label": s["label"], "minutes": js::num(round1(minutes)) }));
    }
    json!({
        "steps": rows,
        "minutes": [js::num(round_min(total * 0.7)), js::num(round_min(total * 1.5))],
        "from": if learned { "past" } else { "size" },
        "spaceGB": js::num((out_gb + 1.0).ceil()),
    })
}

/// 27000 as `toLocaleString('en-CA')` writes it.
pub(crate) fn grouped(n: f64) -> String {
    let s = js::num_text(n);
    let (int, frac) = s.split_once('.').map(|(a, b)| (a.to_string(), format!(".{b}"))).unwrap_or((s.clone(), String::new()));
    let mut out = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out + &frac
}

/// rentedEstimate: teaching a cut brain back on a hired card, before anything rents.
pub(crate) fn rented_estimate(lessons: f64, experts: f64, files: usize, card: &str) -> Value {
    let lessons = if lessons == 0.0 || lessons.is_nan() { js::number(plans().get("bobLessons")) } else { lessons };
    let experts = if experts == 0.0 || experts.is_nan() { rate("healAtExperts") } else { experts };
    let cards = &plans()["cards"];
    let c = cards.get(card).unwrap_or(&cards["141"]);
    let ph = js::number(c.get("perHour"));
    let bob = js::number(plans().get("bobLessons"));
    let parts = [
        ("Start the card and fetch the brain".to_string(), rate("setupHours")),
        ("The teacher scores the lessons".to_string(), (rate("scoreHoursPer27000") * lessons) / bob),
        (format!("Teach it back: one full pass over {} lessons", grouped(lessons)), ((rate("healHoursPer1000") * lessons) / 1000.0) * 0.4f64.max(experts / rate("healAtExperts"))),
        ("Measure and make the running files".to_string(), rate("fileHours") * 1f64.max(files as f64)),
        ("Benchmark it on the card".to_string(), rate("benchmarkHours")),
    ];
    let hours: f64 = parts.iter().map(|p| p.1).sum();
    let (lo, hi) = (hours * 0.85, hours * 1.25);
    json!({
        "card": c["name"], "perHour": js::num(ph),
        "parts": parts.iter().map(|(w, h)| json!({ "what": w, "hours": js::num(round1(*h)) })).collect::<Vec<_>>(),
        "hours": [js::num(tidy_h(lo)), js::num(tidy_h(hi))],
        "dollars": [js::num(js::round(lo * ph)), js::num((hi * ph).ceil())],
        "drive": rates()["driveMonthly"],
        "scoresCached": false,
    })
}

/// lastRentedCost: the newest measurement record of a rented run with a cost.
fn last_rented_cost(records: &[Value]) -> Value {
    let mut with: Vec<&Value> = records
        .iter()
        .filter(|r| js::number(js::at(r, &["cost", "dollars"])) > 0.0 && js::at(r, &["where", "place"]) == Some(&json!("rented")))
        .collect();
    with.sort_by_key(|r| std::cmp::Reverse(js::string_or_empty(r.get("when"))));
    match with.first() {
        None => Value::Null,
        Some(r) => {
            let hours = js::number(js::at(r, &["cost", "hours"]));
            json!({
                "name": js::or(js::at(r, &["brain", "name"]), &json!("")),
                "dollars": js::num(js::number(js::at(r, &["cost", "dollars"]))),
                "hours": js::num(if hours.is_nan() { 0.0 } else { hours }),
                "when": js::or(r.get("when"), &json!("")),
            })
        }
    }
}

fn num_word(v: &Value) -> String {
    js::string(Some(v))
}

/// POST /api/lab/estimate.
pub fn estimate(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let cfg = b.cfg();
    let m = &b.machine;
    let p = match lab_plan(b, get(&bd, "recipe")) {
        Ok(p) => p,
        Err(e) => return Reply::err(400, &e),
    };
    let brain = brain_by_id(&cfg, m, p.recipe.get("from"));
    let facts = match &brain {
        Some(br) => match inspect(br) {
            Ok(f) => f.unwrap_or_default(),
            Err(e) => return Reply::err(400, &e),
        },
        None => Facts::new(),
    };
    let cut = p.recipe["smaller"].get("cut").filter(|c| !c.is_null());
    let files = p.recipe["smaller"]["files"].as_array().cloned().unwrap_or_default();
    let size = f_num(&facts, "sizeGB");
    let size0 = if size.is_nan() { 0.0 } else { size };
    let out_gb = (if p.steps.iter().any(|s| s["id"] == "cut") { size * 0.6 } else { 0.0 }) + files.len() as f64 * size0 * 0.3;
    let runs = crate::lab_view::lab_runs(b);
    let here = if p.steps.is_empty() {
        Value::Null
    } else {
        here_estimate(&p.steps, if size == 0.0 || size.is_nan() { 10.0 } else { size }, js::number(p.recipe["lessons"].get("chunks")), &runs, out_gb)
    };
    let experts = f_num(&facts, "experts");
    let has_experts = f_truthy(&facts, "experts");
    let ckeep = cut.map(|c| js::number(c.get("keep"))).unwrap_or(f64::NAN);
    let keep = if ckeep != 0.0 && !ckeep.is_nan() { ckeep } else if has_experts { js::round(experts * 0.7) } else { 0.0 };
    let rent = if cut.is_some() && has_experts { rented_estimate(js::number(plans().get("bobLessons")), js::round((keep / experts) * 256.0), files.len().max(1), "141") } else { Value::Null };
    let records: Vec<Value> = measures_with_records(&cfg).into_iter().map(|(_, r)| r).collect();
    let last = last_rented_cost(&records);
    let mut words: Vec<String> = vec![];
    if !here.is_null() {
        let from = if here["from"] == "past" { "From how long your last Lab jobs took." } else { "A first guess from the brain's size; it gets better after your first Lab job." };
        words.push(format!("Here: about {} to {} minutes on this replicant matrix, free. {from}", num_word(&here["minutes"][0]), num_word(&here["minutes"][1])));
    }
    if !rent.is_null() {
        let l = if last.is_null() { String::new() } else { format!(" The last rented run on record cost ${}.", num_word(&last["dollars"])) };
        words.push(format!(
            "Rented: about {} to {} hours on a {}, about ${} to ${}.{l} The service's bill is the real number.",
            num_word(&rent["hours"][0]),
            num_word(&rent["hours"][1]),
            js::string(rent.get("card")),
            num_word(&rent["dollars"][0]),
            num_word(&rent["dollars"][1])
        ));
        words.push("The teaching back needs a rented card, which the Lab can't start yet. The Forge plan for it is under the table. Its cap starts at $0, and nothing rents until you set one.".into());
    }
    Reply::ok(json!({ "here": here, "rented": rent, "last": last, "recipeId": js::string_or_empty(get(&bd, "id")), "words": words }))
}

// ---------------------------------------------------------------- the lesson writer and builder (lab-lesson-jobs.js)

fn licence_res() -> &'static (Regex, Regex) {
    static R: OnceLock<(Regex, Regex)> = OnceLock::new();
    R.get_or_init(|| (Regex::new(r"non-?commercial|research only|no derivatives|(?-u:\b)nc(?-u:\b)").unwrap(), Regex::new(r"apache|mit(?-u:\b)|^mit").unwrap()))
}

/// lab-plan.js teacherLicence: (ok, note).
fn teacher_licence(license: Option<&Value>) -> (bool, String) {
    let lic = js::string_or_empty(license);
    let l = lic.to_lowercase();
    if l.is_empty() {
        return (true, "I don't know this teacher's licence. Check its model card says you may train other brains on what it writes.".into());
    }
    let (no, yes) = licence_res();
    if no.is_match(&l) {
        return (false, format!("This teacher's licence ({lic}) doesn't allow it."));
    }
    if yes.is_match(&l) {
        return (true, String::new());
    }
    (true, format!("Check this teacher's licence ({lic}) lets you train other brains on what it writes."))
}

/// `String(v || '').replace(/[\r\n]/g, ' ').trim().slice(0, n)`.
fn one_line(v: Option<&Value>, n: usize) -> String {
    js::slice(js::trim(&js::string_or_empty(v).replace(['\r', '\n'], " ")), n)
}

/// The part of a job's form a plan reads: `{}` when it wasn't sent, Err (Node's TypeError) for null.
pub(crate) fn form_of<'a>(bd: &'a Value, key: &str, field: &str, empty: &'a Value) -> Result<&'a Value, String> {
    match get(bd, key) {
        None => Ok(empty),
        Some(Value::Null) => Err(cannot_read(&Value::Null, field)),
        Some(v) => Ok(v),
    }
}

fn server_missing(tools: &Tools) -> String {
    format!("{} isn't in Bob's engine folder. Settings, Engines, Bob's own engine has it.", basename(tools.path("server")))
}

/// `Math.round(Number(v) || d)`.
pub(crate) fn round_or(v: Option<&Value>, d: f64) -> f64 {
    let n = js::number(v);
    js::round(if n == 0.0 || n.is_nan() { d } else { n })
}

fn hours_for(count: f64) -> f64 {
    1f64.max(js::round((count * js::number(lv().get("secondsPerLesson"))) / 3600.0))
}

fn ids_of(list: &Value) -> Vec<Value> {
    list.as_array().into_iter().flatten().filter_map(|x| x.get("id").cloned()).collect()
}

/// lab-lesson-jobs.js planWrite with lab-plan.js cleanWrite: the cleaned form, the teacher, what stands in the way,
/// and where the set goes.
pub(crate) struct WritePlan {
    /// cleanWrite: { name, teacher, skills, count, mine?, think }.
    pub write: Value,
    pub name: String,
    pub teacher: Option<Value>,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub dir: PathBuf,
    pub slug: String,
    pub out: PathBuf,
    pub hours: f64,
}

pub(crate) fn plan_write(cfg: &Value, m: &Machine, w: &Value) -> WritePlan {
    let name = one_line(get(w, "name"), 60);
    let teacher = js::slice(&js::string_or_empty(get(w, "teacher")), 120);
    let skill_ids = ids_of(&lv()["lessonSkills"]);
    let skills = crate::lab_jobs::unique(js::concat_list(get(w, "skills")).into_iter().filter(|x| skill_ids.contains(x)).collect());
    let mine = get(w, "mine") == Some(&json!(true));
    let count = (if mine { 1f64 } else { 100f64 }).max(20000f64.min(round_or(get(w, "count"), 500.0)));
    let think = match get(w, "think").and_then(Value::as_str) {
        Some(t @ ("on" | "off" | "half")) => t.to_string(),
        _ => "half".into(),
    };
    let mut write = json!({ "name": name, "teacher": teacher, "skills": skills, "count": js::num(count) });
    if mine {
        write["mine"] = json!(true);
    }
    write["think"] = json!(think);
    let mut problems: Vec<String> = vec![];
    let mut notes: Vec<String> = vec![];
    let t = brain_by_id(cfg, m, Some(&json!(teacher)));
    if name.is_empty() {
        problems.push("Give the lesson set a name.".into());
    }
    if t.is_none() {
        problems.push("Pick a teacher.".into());
    }
    if skills.is_empty() {
        problems.push("Tick at least one skill.".into());
    }
    let slug = slug_of(Some(&json!(name)));
    let dir = lab_dir(cfg).join("lessons").join(&slug);
    let old = js::read_json_strict(&dir.join("write.json")).filter(|v| truthy(Some(v)));
    if let Some(old) = &old {
        let same = get(old, "teacher") == Some(&json!(teacher));
        if !same && !mine {
            problems.push(format!("You already have a lesson set called {name}, from another teacher. Pick another name."));
        }
        if same {
            notes.push(format!("There's already a lesson set called {name} from this teacher. Bob carries on with it: the lessons it has stay, and he writes the rest."));
        }
    }
    let tools = Tools::of(cfg, m);
    if let Some(t) = &t {
        let (ok, note) = teacher_licence(t.get("license"));
        if !ok {
            problems.push(note);
        } else if !note.is_empty() {
            notes.push(note);
        }
        if truthy(t.get("naughty")) {
            notes.push(format!("{} is on the naughty list, so its lessons teach its ways too.", tpl(t.get("name"))));
        }
        if !tools.found("server") {
            problems.push(server_missing(&tools));
        }
    }
    notes.push("A teacher teaches best when it's at least as good as the brain you'll teach: the brain you're going to cut is often the best teacher here.".into());
    let out = dir.join("lessons.jsonl");
    WritePlan { write, name, teacher: t, problems, notes, dir, slug, out, hours: hours_for(count) }
}

/// POST /api/lab/write/plan: planWrite with cleanWrite.
pub fn write_plan(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let empty = json!({});
    let w = match form_of(&bd, "write", "name", &empty) {
        Ok(w) => w,
        Err(e) => return Reply::err(400, &e),
    };
    let m = &b.machine;
    let p = plan_write(&b.cfg(), m, w);
    let file = if c.local { m.path_text(&p.out) } else { String::new() };
    Reply::ok(json!({ "problems": p.problems, "notes": p.notes, "hours": js::num(p.hours), "file": file }))
}

/// lab-plan.js skillName.
fn skill_name(v: Option<&Value>) -> String {
    one_line(v, 40)
}

/// lab-plan.js skillFromPath: the folder's or file's name, without its ending, with a capital.
fn skill_from_path(p: &str) -> String {
    static END: OnceLock<Regex> = OnceLock::new();
    static SEP: OnceLock<Regex> = OnceLock::new();
    let t = p.trim_end_matches(['/', '\\']);
    let last = t.rsplit(['/', '\\']).next().unwrap_or("");
    let last = END.get_or_init(|| Regex::new(r"\.[^.]+$").unwrap()).replace(last, "");
    let last = SEP.get_or_init(|| Regex::new(r"[_-]+").unwrap()).replace_all(&last, " ");
    let b = js::trim(&last).to_string();
    let named = if b.is_empty() {
        "My files".to_string()
    } else {
        let mut ch = b.chars();
        let first = ch.next().unwrap();
        format!("{}{}", first.to_uppercase(), ch.as_str())
    };
    skill_name(Some(&json!(named)))
}

/// lab-plan.js cleanBuild, the parts a plan and the survey read.
pub(crate) struct CleanBuild {
    /// (path, skill) for each picked file or folder.
    pub items: Vec<(String, String)>,
    pub name: String,
    pub teacher: String,
    pub kinds: Vec<Value>,
    pub count: f64,
}

pub(crate) fn clean_build(x: &Value) -> CleanBuild {
    static QUOTES: OnceLock<Regex> = OnceLock::new();
    let quotes = QUOTES.get_or_init(|| Regex::new(r#"^"|"$"#).unwrap());
    let items: Vec<(String, String)> = js::concat_list(get(x, "items"))
        .into_iter()
        .filter(|i| truthy(Some(i)) && get(i, "path").and_then(Value::as_str).is_some_and(|p| !js::trim(p).is_empty()))
        .take(200)
        .map(|i| {
            let p = quotes.replace_all(js::trim(i["path"].as_str().unwrap_or("")), "").into_owned();
            let sk = skill_name(get(&i, "skill"));
            let sk = if sk.is_empty() { skill_from_path(&p) } else { sk };
            (p, sk)
        })
        .collect();
    let name = one_line(get(x, "name"), 60);
    let teacher = js::slice(&js::string_or_empty(get(x, "teacher")), 120);
    let kind_ids = ids_of(&lv()["lessonKinds"]);
    let kinds = crate::lab_jobs::unique(js::concat_list(get(x, "kinds")).into_iter().filter(|k| kind_ids.contains(k)).collect());
    let count = 20f64.max(5000f64.min(round_or(get(x, "count"), 300.0)));
    CleanBuild { items, name, teacher, kinds, count }
}

/// lab-lesson-jobs.js planBuild with the whole of cleanBuild (think, resay and feedback too).
pub(crate) struct BuildPlan {
    /// cleanBuild: { name, teacher, items: [{ path, skill }], kinds, count, think, resay, feedback }.
    pub build: Value,
    pub name: String,
    pub teacher: Option<Value>,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub dir: PathBuf,
    pub slug: String,
    pub out: PathBuf,
    pub hours: f64,
    pub skills: Vec<String>,
    /// sample.jsonl's lessons as cards; Err is what lessonCard throws.
    pub sample: Result<Vec<Value>, String>,
}

/// cleanBuild's feedback: { dropFiles, notKinds, badIdeas }.
fn clean_feedback(x: &Value) -> Value {
    let fb = get(x, "feedback").filter(|f| truthy(Some(f))).cloned().unwrap_or(json!({}));
    let strs = |k: &str| -> Vec<Value> { js::concat_list(get(&fb, k).filter(|v| truthy(Some(v)))).into_iter().take(500).map(|v| json!(js::string(Some(&v)))).collect() };
    let kind_ids = ids_of(&lv()["lessonKinds"]);
    let mut not = Map::new();
    if let Some(o) = get(&fb, "notKinds").and_then(Value::as_object) {
        for (k, v) in o.iter().take(500) {
            not.insert(k.clone(), Value::Array(js::concat_list(Some(v)).into_iter().filter(|x| kind_ids.contains(x)).collect()));
        }
    }
    json!({ "dropFiles": strs("dropFiles"), "notKinds": not, "badIdeas": strs("badIdeas") })
}

pub(crate) fn plan_build(cfg: &Value, m: &Machine, x: &Value) -> BuildPlan {
    let CleanBuild { items, name, teacher, kinds, count } = clean_build(x);
    let think = match get(x, "think").and_then(Value::as_str) {
        Some(t @ ("on" | "off" | "half")) => t.to_string(),
        _ => "half".into(),
    };
    let build = json!({
        "name": name, "teacher": teacher, "items": items.iter().map(|(p, s)| json!({ "path": p, "skill": s })).collect::<Vec<_>>(),
        "kinds": kinds, "count": js::num(count), "think": think, "resay": get(x, "resay") != Some(&json!(false)), "feedback": clean_feedback(x),
    });
    let mut problems: Vec<String> = vec![];
    let mut notes: Vec<String> = vec![];
    let t = brain_by_id(cfg, m, Some(&json!(teacher)));
    if name.is_empty() {
        problems.push("Give the lesson set a name.".into());
    }
    if items.is_empty() {
        problems.push("Add at least one file or folder.".into());
    }
    if kinds.is_empty() {
        problems.push("Tick at least one kind of lesson.".into());
    }
    if t.is_none() {
        problems.push("Pick a teacher.".into());
    }
    let slug = slug_of(Some(&json!(name)));
    let dir = lab_dir(cfg).join("lessons").join(&slug);
    let old = js::read_json_strict(&dir.join("build.json")).filter(|v| truthy(Some(v)));
    if js::exists(&dir.join("write.json")) {
        problems.push(format!("You already have a lesson set called {name} that Bob wrote. Pick another name."));
    }
    if let Some(old) = &old {
        let same = get(old, "teacher") == Some(&json!(teacher));
        if !same {
            problems.push(format!("You already have a lesson set called {name}, from another teacher. Pick another name."));
        }
        if same && truthy(get(old, "done")) {
            notes.push(format!("There's already a set called {name} from these files. Bob carries on with it: the lessons it has stay, and he builds the rest."));
        }
    }
    let tools = Tools::of(cfg, m);
    if let Some(t) = &t {
        let (ok, note) = teacher_licence(t.get("license"));
        if !ok {
            problems.push(note);
        } else if !note.is_empty() {
            notes.push(note);
        }
        if !tools.found("server") {
            problems.push(server_missing(&tools));
        }
    }
    let mut skills: Vec<String> = vec![];
    for (_, s) in &items {
        if !skills.contains(s) {
            skills.push(s.clone());
        }
    }
    if skills.len() > 12 {
        problems.push(format!("That's {} skills. Keep it to 12 or fewer, or the coverage cut has nothing to protect: give files that belong together the same skill name.", skills.len()));
    }
    notes.push("Your files are read in place and never copied. Only the passages that become lessons are kept, here, in the Lab folder.".into());
    let sample = read_jsonl(&dir.join("sample.jsonl")).iter().map(lesson_card).collect::<Result<Vec<_>, _>>();
    let out = dir.join("lessons.jsonl");
    BuildPlan { build, name, teacher: t, problems, notes, dir, slug, out, hours: hours_for(count), skills, sample }
}

/// POST /api/lab/build/plan: planBuild with cleanBuild.
pub fn build_plan(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let empty = json!({});
    let x = match form_of(&bd, "build", "items", &empty) {
        Ok(w) => w,
        Err(e) => return Reply::err(400, &e),
    };
    let m = &b.machine;
    let p = plan_build(&b.cfg(), m, x);
    let sample = match p.sample {
        Ok(v) => v,
        Err(e) => return Reply::err(400, &e),
    };
    Reply::ok(json!({ "problems": p.problems, "notes": p.notes, "hours": js::num(p.hours), "skills": p.skills, "sample": sample, "file": m.path_text(&p.out) }))
}

// ---------------------------------------------------------------- the ladder (lab-ladder-jobs.js planLadder)

/// lab-ladder-jobs.js planLadder: the sizes to make, what stands in the way, the disk it takes and where it goes.
pub(crate) struct LadderPlan {
    pub brain: Option<Value>,
    pub facts: Option<Map<String, Value>>,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub disk_gb: f64,
    pub out: PathBuf,
    pub slug: String,
    pub steps: Vec<Value>,
}

pub(crate) fn plan_ladder(cfg: &Value, m: &Machine, from: Option<&Value>, types: Option<&Value>) -> LadderPlan {
    let ladder = lv()["ladder"].as_array().cloned().unwrap_or_default();
    let mut problems: Vec<String> = vec![];
    let mut notes: Vec<String> = vec![];
    let types = types.and_then(Value::as_array).filter(|t| !t.is_empty());
    let steps: Vec<Value> = match types {
        Some(t) => ladder.iter().filter(|x| x.get("type").is_some_and(|ty| t.contains(ty))).cloned().collect(),
        None => ladder.clone(),
    };
    if types.is_some() && steps.is_empty() {
        problems.push("None of those sizes is on the ladder. Pick from Q8 down to Q2.".into());
    }
    let from = js::string_or_empty(from);
    let Some(brain) = brain_by_id(cfg, m, Some(&json!(from))) else {
        return LadderPlan { brain: None, facts: None, problems: vec!["Pick a brain for the ladder.".into()], notes, disk_gb: 0.0, out: PathBuf::new(), slug: String::new(), steps: vec![] };
    };
    let bname = tpl(brain.get("name"));
    let f = match inspect(&brain) {
        Ok(f) => f,
        Err(e) => {
            problems.push(e);
            None
        }
    };
    let max = js::number(lv().get("playMaxGB"));
    if let Some(f) = &f {
        if !f_truthy(f, "fullSize") {
            problems.push(format!("{bname} is already a running file ({}). The ladder starts from the full-size copy (F16 or BF16).", tpl(f.get("fileType"))));
        }
        if f_num(f, "sizeGB") > max {
            problems.push(format!("{bname} is {} GB. The ladder is for small brains, up to {} GB full size, so it fits in an evening and on the disk.", tpl(f.get("sizeGB")), js::num_text(max)));
        }
    }
    let tools = Tools::of(cfg, m);
    for k in ["quantize", "imatrix", "server"] {
        if !tools.found(k) {
            problems.push(format!("{} isn't in the built-in engine's folder. Settings > Engines: the built-in engine has it; download the engine again if it's missing.", basename(tools.path(k))));
        }
    }
    if !tools.found("perplexity") {
        notes.push(format!("{} isn't in the built-in engine's folder, so the ladder skips the surprise score and uses the Lab test alone.", basename(tools.path("perplexity"))));
    }
    let disk_gb = match &f {
        Some(f) => {
            let gb = f_num(f, "sizeGB");
            round1(steps.iter().map(|x| gb * js::number(x.get("share"))).sum::<f64>() + 0.1)
        }
        None => 0.0,
    };
    let slug = slug_of(brain.get("name"));
    let out = lab_models_dir(cfg).join("playground").join(&slug);
    let parent = lab_models_dir(cfg).join("playground");
    let free = match std::fs::create_dir_all(&parent) {
        Ok(()) => (m.disk_free)(&parent).map(|b| js::round(b as f64 / 1e9)),
        Err(_) => None,
    };
    if let Some(free) = free {
        if free < disk_gb + 5.0 {
            problems.push(format!("The ladder needs about {} GB of disk and there's {} GB free. Free some space first.", js::num_text(disk_gb), js::num_text(free)));
        }
    }
    LadderPlan { brain: Some(brain), facts: f, problems, notes, disk_gb, out, slug, steps }
}

/// POST /api/lab/ladder/plan.
pub fn ladder_plan(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let p = plan_ladder(&b.cfg(), &b.machine, get(&bd, "from"), get(&bd, "types"));
    if p.brain.is_none() {
        return Reply::ok(json!({ "problems": p.problems, "notes": p.notes, "steps": [] }));
    }
    Reply::ok(json!({ "problems": p.problems, "notes": p.notes, "diskGB": js::num(p.disk_gb), "steps": p.steps.iter().map(|x| x["label"].clone()).collect::<Vec<_>>() }))
}

// ---------------------------------------------------------------- the Steps tab (lab-step-run.js stepCheck)

/// The names every JavaScript object answers to through its prototype: `{}[name]` is truthy for them.
pub(crate) fn proto_name(k: &str) -> bool {
    matches!(
        k,
        "constructor" | "__proto__" | "toString" | "toLocaleString" | "valueOf" | "hasOwnProperty" | "isPrototypeOf" | "propertyIsEnumerable" | "__defineGetter__" | "__defineSetter__" | "__lookupGetter__" | "__lookupSetter__"
    )
}

pub(crate) fn forge(cfg: &Value, m: &Machine) -> String {
    crate::lab_pages::forge_dir(cfg, m)
}

/// POST /api/lab/step/check.
pub fn step_check(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    match crate::lab_steps::step_plan(&b.cfg(), &b.machine, &js::string_or_empty(get(&bd, "id")), get(&bd, "form")) {
        Ok(p) => Reply::ok(json!({ "problems": p.problems, "notes": p.notes })),
        Err(r) => r,
    }
}

// ---------------------------------------------------------------- the training protocol (lab-protocol.js planProtocol)

pub(crate) fn local_url() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^http://(127\.0\.0\.1|localhost|\[::1\]):\d{2,5}$").unwrap())
}

/// lab-protocol.js nums: the text without spaces when it matches, else ''.
pub(crate) fn nums(v: Option<&Value>, re: &Regex) -> String {
    let t: String = js::string_or_empty(v).chars().filter(|c| !js::is_js_space(*c)).collect();
    if !t.is_empty() && re.is_match(&t) {
        t
    } else {
        String::new()
    }
}

/// `obj[key]` is truthy, prototype names included.
fn has_truthy(o: &Value, key: &str) -> bool {
    match o {
        Value::Object(m) => m.get(key).map(|v| truthy(Some(v))).unwrap_or_else(|| proto_name(key)),
        Value::Array(a) => match key.parse::<usize>() {
            Ok(i) if i.to_string() == key => a.get(i).is_some_and(|v| truthy(Some(v))),
            _ => proto_name(key) || (key == "length" && !a.is_empty()) || ARRAY_METHODS.contains(&key),
        },
        _ => false,
    }
}

const ARRAY_METHODS: [&str; 37] = [
    "at", "concat", "copyWithin", "entries", "every", "fill", "filter", "find", "findIndex", "findLast", "findLastIndex", "flat", "flatMap", "forEach", "includes", "indexOf", "join", "keys", "lastIndexOf", "map", "pop", "push", "reduce", "reduceRight", "reverse", "shift", "slice", "some", "sort", "splice", "toLocaleString", "toReversed", "toSorted", "toSpliced", "unshift", "values", "with",
];

/// lab-protocol.js sweepReadiness: Err is a problem to show; Ok the held-out lessons to score. A lesson Node can't
/// read the way it expects answers 501.
pub(crate) fn sweep_readiness(dir: &Path) -> Result<Result<usize, String>, Reply> {
    let sets = match std::fs::read(dir.join("toolsets.json")) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Err("This set has no toolsets.json (Bob's prompt and tools for each lesson), so the sweep can't ask the brain anything. Pick a set written by the Lab's lesson writer, or a cleaned copy of one.".into())),
        Err(_) => return Ok(Err("This set's toolsets.json can't be read. Write the set again, or clean a copy of it.".into())),
        Ok(b) => match serde_json::from_str::<Value>(&String::from_utf8_lossy(&b)) {
            Ok(v) => v,
            Err(_) => return Ok(Err("This set's toolsets.json can't be read. Write the set again, or clean a copy of it.".into())),
        },
    };
    let empty = match &sets {
        Value::Object(o) => o.is_empty(),
        Value::Array(a) => a.is_empty(),
        _ => true,
    };
    if empty {
        return Ok(Err("This set's toolsets.json is empty, so the sweep can't ask the brain anything. Write the set again, or clean a copy of it.".into()));
    }
    let Ok(text) = std::fs::read(dir.join("lessons.jsonl")) else {
        return Ok(Err("This set has no lessons.jsonl.".into()));
    };
    let text = String::from_utf8_lossy(&text).replace("\r\n", "\n");
    let mut held = 0;
    for line in text.split('\n') {
        if js::trim(line).is_empty() {
            continue;
        }
        let Ok(l) = serde_json::from_str::<Value>(line) else { continue };
        if l.is_null() {
            return Err(Reply::err(400, &cannot_read(&Value::Null, "idea")));
        }
        let Some(idea) = l.get("idea") else { continue };
        let h = crate::hash::md5_hex(js::string(Some(idea)).as_bytes());
        let n = u32::from_str_radix(&h[..8], 16).unwrap_or(0) as f64;
        if n / 4_294_967_295.0 >= 0.05 {
            continue;
        }
        let msgs = match l.get("messages").filter(|m| truthy(Some(m))) {
            None => continue,
            Some(Value::Array(a)) => a,
            Some(_) => return Err(Reply::err(501, "A held-out lesson whose messages aren't a list isn't ported to Lightsmith yet.")),
        };
        let mut at = None;
        for (i, m) in msgs.iter().enumerate() {
            if m.is_null() {
                return Err(Reply::err(400, &cannot_read(m, "role")));
            }
            if m.get("role") == Some(&json!("assistant")) {
                at = Some(i);
                break;
            }
        }
        let Some(i) = at else { continue };
        if i >= 1 && has_truthy(&sets, &tpl(msgs[i].get("set"))) {
            held += 1;
        }
    }
    if held == 0 {
        return Ok(Err("This set has no held-out tool lessons (about 1 in 20 ideas is kept back for checks), so there's nothing fair to score. Pick a bigger set.".into()));
    }
    Ok(Ok(held))
}

/// POST /api/lab/protocol/check: protocolCheck with planProtocol.
pub fn protocol_check(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    match crate::lab_steps::protocol_plan(&b.cfg(), &b.machine, &js::string_or_empty(get(&bd, "tool")), get(&bd, "form")) {
        Ok(p) => Reply::ok(json!({ "problems": p.problems, "notes": p.notes })),
        Err(r) => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn home(tag: &str) -> (PathBuf, Brain) {
        let root = std::env::temp_dir().join(format!("ls-lab-plans-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("inn").join("bob")).unwrap();
        std::fs::write(root.join("config.json"), "{}").unwrap();
        let b = Brain::with_machine(crate::Home::new(root.join("config.json"), Some(root.clone()), &Value::Null), crate::Machine::test());
        (root, b)
    }

    #[test]
    fn another_device_gets_the_plan_without_its_text_and_no_other_plans() {
        let (root, b) = home("remote");
        let mut c = Call::post("/api/lab/plan", json!({}));
        c.local = false;
        assert_eq!(plan(&b, &c).body, json!({ "problems": ["Pick a brain to start from."], "notes": [], "skills": [], "steps": [], "text": "" }));
        let mut w = Call::post("/api/lab/write/plan", json!({ "write": { "name": "x" } }));
        w.local = false;
        assert_eq!(write_plan(&b, &w).body["file"], "");
        let others: [fn(&Brain, &Call) -> Reply; 4] = [build_plan, ladder_plan, step_check, protocol_check];
        for f in others {
            let mut c = Call::post("/api/lab/x", json!({}));
            c.local = false;
            assert_eq!(f(&b, &c).status, 403);
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn names_and_numbers_as_node_writes_them() {
        assert_eq!(grouped(27000.0), "27,000");
        assert_eq!(grouped(1234567.5), "1,234,567.5");
        assert_eq!(skill_from_path("C:\\Docs\\wood_work-plans.txt"), "Wood work plans");
        assert_eq!(skill_from_path("/"), "My files");
        assert_eq!(basename("/a/b c/llama-server"), "llama-server");
        assert_eq!(q("/a b/c"), "\"/a b/c\"");
        assert!(!teacher_licence(Some(&json!("CC-BY-NC-4.0"))).0);
        assert_eq!(teacher_licence(Some(&json!("MIT"))), (true, String::new()));
        assert_eq!(round_or(Some(&json!(0.3)), 500.0), 0.0);
        assert_eq!(round_or(Some(&json!("x")), 500.0), 500.0);
    }
}
