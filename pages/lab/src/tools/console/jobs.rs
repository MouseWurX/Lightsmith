//! The console's Set up: the whole Lab as forms (Bob's public/lab-console-jobs.js). Each job is a small form on the
//! Lab's own calls, the same ones its pages use, so nothing here can do more than those pages can. Free jobs run
//! here, one at a time; a rented run only saves its plan and shows its purchase card, which still needs your press
//! and typed caps.
use crate::kit::{arr, b, n, s};
use serde_json::{json, Map, Value};

/// A job form's values by field key.
pub type Form = Map<String, Value>;
/// A call: the path and its body (always a POST).
pub type Req = (&'static str, Value);

/// What Set up's forms pick from: the Lab view, the Forge, the protocol, pipelines and steps.
#[derive(Default, Clone)]
pub struct Lists { pub lab: Value, pub forge: Value, pub proto: Value, pub pipes: Value, pub steps: Vec<Value> }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ty { Set, Brain, Select, Ticks, Tick, Range, Number, Text, Textarea, Url }

#[derive(Clone, Copy)]
pub enum Opts {
    None,
    Fixed(&'static [(&'static str, &'static str)]),
    Lists(fn(&Lists) -> Vec<(String, String)>),
    /// Which models a model field lists: "" any, "full" full-size only, "moe" mixture-of-experts only.
    Want(&'static str),
    /// min, max, step.
    Span(f64, f64, f64),
    /// A dataset field whose empty choice reads like this.
    NoneLabel(&'static str),
}

#[derive(Clone, Copy)]
pub enum Def { None, Num(f64), Str(&'static str), Bool(bool), List(&'static [&'static str]) }

#[derive(Clone, Copy)]
pub struct Field { pub k: &'static str, pub label: &'static str, pub ty: Ty, pub o: Opts, pub d: Def, pub plain: &'static str, pub show: Option<fn(&Form) -> bool> }

pub struct Job {
    pub id: &'static str,
    pub group: &'static str,
    pub title: &'static str,
    pub what: &'static str,
    pub rented: bool,
    pub fields: Vec<Field>,
    pub check: Option<fn(&Form) -> Req>,
    pub run: fn(&Form) -> Req,
    pub alt: Option<(&'static str, fn(&Form) -> Req)>,
    pub on_change: Option<fn(&str, &mut Form, &Lists)>,
}

const fn f(k: &'static str, label: &'static str, ty: Ty) -> Field { Field { k, label, ty, o: Opts::None, d: Def::None, plain: "", show: None } }
impl Field {
    const fn o(mut self, o: Opts) -> Self { self.o = o; self }
    const fn d(mut self, d: Def) -> Self { self.d = d; self }
    const fn plain(mut self, p: &'static str) -> Self { self.plain = p; self }
    fn show(mut self, s: fn(&Form) -> bool) -> Self { self.show = Some(s); self }
}
const fn yes_no(k: &'static str, label: &'static str, d: bool, plain: &'static str) -> Field { Field { k, label, ty: Ty::Tick, o: Opts::None, d: Def::Bool(d), plain, show: None } }
const UNLOAD: Field = yes_no("unload", "Unload the chat model from the GPU first", false, "The job needs the GPU. The chat model loads again on its next chat.");

// ---- reading a form ----
pub fn fs<'a>(f: &'a Form, k: &str) -> &'a str { f.get(k).and_then(Value::as_str).unwrap_or("") }
/// JavaScript's `Number(x) || 0`.
pub fn fnum(f: &Form, k: &str) -> f64 {
    match f.get(k) { Some(Value::Number(x)) => x.as_f64().unwrap_or(0.0), Some(Value::String(t)) => t.trim().parse().unwrap_or(0.0), Some(Value::Bool(true)) => 1.0, _ => 0.0 }
}
pub fn fyes(f: &Form, k: &str) -> bool { f.get(k) == Some(&Value::Bool(true)) }
fn flist(f: &Form, k: &str) -> Value { match f.get(k) { Some(Value::Array(a)) => Value::Array(a.clone()), _ => json!([]) } }
/// The ways of merging that work against the parent both models came from (lab_merge.rs MIX_WAYS).
fn parent_way(f: &Form) -> bool { !["", "even", "slerp"].contains(&fs(f, "how")) }
fn fall(f: &Form) -> Value { Value::Object(f.clone()) }
fn unload(f: &Form) -> bool { fyes(f, "unload") }

/// The Lab's models, filtered by `want` (Bob's `brainsOf`).
pub fn brains_of(l: &Lists, want: &str) -> Vec<Value> {
    arr(&l.lab, "brains").iter().filter(|x| x.get("error").is_none_or(Value::is_null) && match want { "full" => b(&x["facts"], "fullSize"), "moe" => n(&x["facts"], "experts") > 0.0, _ => true }).cloned().collect()
}

/// Models to make on a rented GPU, typed as "name:keep, name:keep" (keep: experts per layer, or cover).
pub fn parse_rungs(text: &str) -> Value {
    Value::Array(text.split(',').map(str::trim).filter(|x| !x.is_empty()).take(4).map(|x| {
        let mut it = x.split(':').map(str::trim);
        let (name, keep) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
        if keep.eq_ignore_ascii_case("cover") { json!({ "name": name, "nickname": "", "how": "cover", "keep": 0, "keepFile": "" }) }
        else { json!({ "name": name, "nickname": "", "how": "number", "keep": keep.parse::<f64>().unwrap_or(0.0), "keepFile": "" }) }
    }).collect())
}

/// Layers to stack, typed as "a 0-23, b 8-31" (a: the first model, b: the second).
pub fn parse_ranges(text: &str) -> Value {
    Value::Array(text.split(',').map(str::trim).filter(|x| !x.is_empty()).take(20).map(|x| {
        let bad = json!({ "brain": "a", "start": -1, "end": -1 });
        let (brain, rest) = match x.chars().next() { Some(c @ ('a' | 'b' | 'A' | 'B')) => (c.to_ascii_lowercase().to_string(), x[1..].trim()), _ => ("a".to_string(), x) };
        let Some((a, z)) = rest.split_once('-') else { return bad };
        match (a.trim().parse::<u64>(), z.trim().parse::<u64>()) { (Ok(a), Ok(z)) => json!({ "brain": brain, "start": a, "end": z }), _ => bad }
    }).collect())
}

/// A Build recipe from the Prune a model form (Bob's `recipeOf`).
pub fn recipe_of(f: &Form) -> Value {
    let how = fs(f, "how");
    let cut = if how == "none" { Value::Null } else {
        let mut c = json!({ "how": how, "keep": fnum(f, "keep") });
        if fyes(f, "fold") { c["fold"] = json!(true); }
        if how == "cover" { c["cover"] = json!(if fnum(f, "cover") > 0.0 { fnum(f, "cover") } else { 0.95 }); c["strong"] = json!([]); }
        c
    };
    let lessons = if fs(f, "set").is_empty() { json!({ "kind": "none", "file": "", "chunks": 200 }) } else { json!({ "kind": "set", "set": fs(f, "set"), "chunks": 200 }) };
    json!({ "template": "", "name": fs(f, "name"), "from": fs(f, "from"), "lessons": lessons,
            "smaller": { "sight": fyes(f, "sight"), "hearing": fyes(f, "hearing"), "cut": cut, "files": flist(f, "files"), "measure": fyes(f, "measure"), "try": false, "tryStop": true },
            "test": { "compare": f.get("compare") != Some(&Value::Bool(false)) } })
}

/// A Forge form from the rented-run job (Bob's `forgeFormOf`).
pub fn forge_form_of(f: &Form) -> Value {
    let or = |k: &str, d: &str| { let v = fs(f, k); if v.is_empty() { d.to_string() } else { v.to_string() } };
    let quants = match f.get("quants") { Some(Value::Array(a)) if !a.is_empty() => Value::Array(a.clone()), _ => json!(["Q4_K_M"]) };
    let mut o = json!({
        "base": fs(f, "base"), "run": fs(f, "run"), "rungs": parse_rungs(fs(f, "rungs")), "strong": [], "quants": quants,
        "heal": { "experts": or("experts", "lora"), "epochs": if fnum(f, "epochs") > 0.0 { fnum(f, "epochs") } else { 1.0 }, "learn": or("learn", "answer"), "thinking_weight": 0.5, "odds_cover": "answer" },
        "teach": {}, "thinking": { "mode": "blend", "paths": [], "own": "", "ownShare": 0, "personality": {} },
        "hours_max": fnum(f, "hours"), "dollars_max": fnum(f, "dollars"), "note": fs(f, "note"),
        "lessonSets": flist(f, "sets"), "lessonParts": {}, "lessons": [],
        "ways": { "pref": or("pref", "off"), "pairs": fs(f, "pairs"), "onpolicy": fnum(f, "onpolicy"), "grpo": fyes(f, "grpo"), "grpoHours": if fnum(f, "grpoHours") > 0.0 { fnum(f, "grpoHours") } else { 1.5 }, "targets": [], "surgery": fs(f, "surgery") },
    });
    if !fs(f, "brain").is_empty() { o["brain"] = json!({ "pick": fs(f, "brain"), "source": null }); }
    o
}

pub const GROUPS: [(&str, &str, &str); 5] = [
    ("data", "Datasets", "Free, on this computer."),
    ("make", "Prune and make models", "Free, on this computer, for models that fit here. Bigger ones go on a rented run below."),
    ("test", "Benchmarks", "Free, on this computer. Scores go on the Lab's board and into Compare."),
    ("inside", "Expert settings and model surgery", "Live settings change nothing in the model file. Baking an edit in is a rented run, on your go."),
    ("rent", "Rented runs (Forge)", "Saves a plan and shows its purchase card. Nothing is rented until you press it, with the caps you type."),
];

/// Lab pages that are more to look at than a form; they open as their own Lab sub-items.
pub const LAB_PAGES: [(&str, &str, &str); 5] = [
    ("peek", "Router tracing", "Watch the experts as it answers, and switch them live"),
    ("steps", "Steps and runs", "The protocol step by step, every run's record, and Compare"),
    ("datasets", "Datasets", "Pick parts of a dataset, add datasets from anywhere"),
    ("evals", "Evaluations", "The scores, and your own packs"),
    ("forge", "Forge plans", "Every key of a Forge plan, for what is not here"),
];

fn pairs_of(list: &[Value], id: &str, label: impl Fn(&Value) -> String) -> Vec<(String, String)> { list.iter().map(|x| (s(x, id).to_string(), label(x))).collect() }

/// Every job, in Bob's order.
pub fn all() -> Vec<Job> {
    vec![
        // ---- datasets ----
        Job { id: "clean", group: "data", title: "Clean a dataset", what: "Makes a cleaned copy: fixes the light mistakes and keeps the rejected answers apart. The set itself is only read.", rented: false,
            fields: vec![f("set", "Dataset", Ty::Set), f("review", "Hand review", Ty::Select).o(Opts::Fixed(&[("hand", "Use its hand review"), ("none", "No hand review")])), f("lightWeight", "Weight of light fixes", Ty::Range).o(Opts::Span(0.0, 2.0, 0.1)).d(Def::Num(0.5))],
            check: Some(|f| ("/api/lab/protocol/check", json!({ "tool": "clean", "form": fall(f) }))), run: |f| ("/api/lab/protocol/run", json!({ "tool": "clean", "form": fall(f) })), alt: None, on_change: None },
        Job { id: "pairs", group: "data", title: "Make preference pairs", what: "Pairs each chosen answer with a rejected one, for preference training.", rented: false,
            fields: vec![f("set", "Dataset", Ty::Set), f("kind", "For", Ty::Select).o(Opts::Fixed(&[("bob", "The chat model"), ("style", "A style model"), ("distill", "Distilling a teacher")]))],
            check: Some(|f| ("/api/lab/protocol/check", json!({ "tool": "pairs", "form": fall(f) }))), run: |f| ("/api/lab/protocol/run", json!({ "tool": "pairs", "form": fall(f) })), alt: None, on_change: None },
        Job { id: "pii-scrub", group: "data", title: "Scrub personal data (PII)", what: "Makes a copy of a set with names, folders and keys taken out. If anything private is left, it keeps nothing.", rented: false,
            fields: vec![f("set", "Dataset", Ty::Set)],
            check: Some(|f| ("/api/lab/step/check", json!({ "id": "pii-scrub", "form": fall(f) }))), run: |f| ("/api/lab/step/run", json!({ "id": "pii-scrub", "form": fall(f) })), alt: None, on_change: None },
        Job { id: "eval-sets", group: "data", title: "Make evaluation sets", what: "Makes the reward checks from the trained questions. The held-out tests are never used.", rented: false,
            fields: vec![],
            check: Some(|f| ("/api/lab/step/check", json!({ "id": "eval-sets", "form": fall(f) }))), run: |f| ("/api/lab/step/run", json!({ "id": "eval-sets", "form": fall(f) })), alt: None, on_change: None },
        Job { id: "write", group: "data", title: "Synthetic data from a teacher model", what: "A model here writes new lessons, as the chat model would answer, into a dataset of yours.", rented: false,
            fields: vec![f("name", "Name of the dataset", Ty::Text), f("teacher", "Teacher", Ty::Brain),
                f("skills", "Skills", Ty::Ticks).o(Opts::Lists(|l| pairs_of(arr(&l.lab, "lessonSkills"), "id", |x| s(x, "label").to_string()))),
                f("count", "How many lessons", Ty::Range).o(Opts::Span(100.0, 5000.0, 100.0)).d(Def::Num(500.0)),
                f("think", "Reasoning first", Ty::Select).o(Opts::Fixed(&[("half", "In about half of them"), ("on", "In all of them"), ("off", "In none")])), UNLOAD],
            check: Some(|f| ("/api/lab/write/plan", json!({ "write": fall(f) }))), run: |f| ("/api/lab/write", json!({ "write": fall(f), "unload": unload(f) })), alt: None, on_change: None },
        Job { id: "mistakes", group: "data", title: "Train on my saved mistakes", what: "Your saved tests (Save as a test, on a reply that went wrong) answered again by a teacher, as new lessons.", rented: false,
            fields: vec![f("teacher", "Teacher", Ty::Brain), UNLOAD],
            check: None, run: |f| ("/api/lab/mistakes", json!({ "teacher": fs(f, "teacher"), "unload": unload(f) })), alt: None, on_change: None },
        // ---- prune and make ----
        Job { id: "cut", group: "make", title: "Prune a model", what: "A smaller copy: fewer experts per layer, vision or audio projector dropped, quantized files made. The model itself is only read.", rented: false,
            fields: vec![f("name", "Name of the new model", Ty::Text), f("from", "Start from", Ty::Brain),
                f("how", "Experts", Ty::Select).o(Opts::Fixed(&[("busiest", "Keep the busiest (counted on lessons)"), ("cover", "Keep every skill covered"), ("none", "Do not prune experts")])).plain("Busiest: the experts that work most on your lessons stay. Covered: each skill in the lessons keeps what it needs."),
                f("keep", "Experts to keep in each layer", Ty::Number).o(Opts::Span(1.0, 1024.0, 1.0)).d(Def::Num(64.0)).show(|f| fs(f, "how") != "none"),
                f("cover", "How much of each skill to cover", Ty::Select).o(Opts::Fixed(&[("0.95", "95%"), ("0.9", "90%"), ("0.99", "99%")])).show(|f| fs(f, "how") == "cover"),
                yes_no("fold", "Merge the rest in instead of dropping them", false, "Expert merging: each dropped expert is blended into a kept one. Needs the full-size file."),
                f("set", "Lessons to count on", Ty::Set).o(Opts::NoneLabel("None")),
                f("files", "Quantized files to make", Ty::Ticks).o(Opts::Lists(|l| arr(&l.lab, "types").iter().filter_map(|t| t.as_str().map(|t| (t.to_string(), t.to_string()))).collect())),
                yes_no("sight", "Drop the vision projector", false, ""), yes_no("hearing", "Drop the audio projector", false, ""),
                yes_no("measure", "Measure it after", false, "Speed and memory on this computer, for Compare."), yes_no("compare", "Evaluate it against the model it came from", true, ""), UNLOAD],
            check: Some(|f| ("/api/lab/plan", json!({ "recipe": recipe_of(f) }))), run: |f| ("/api/lab/start", json!({ "recipe": recipe_of(f), "unload": unload(f) })), alt: None,
            on_change: Some(|k, f, l| {
                if k != "from" { return; }
                let Some(bm) = brains_of(l, "").into_iter().find(|x| s(x, "id") == fs(f, "from")) else { return };
                let e = n(&bm["facts"], "experts");
                if e > 0.0 { let used = n(&bm["facts"], "used"); f.insert("keep".into(), json!((if used > 0.0 { used } else { 1.0 }).max((e * 0.75).round()))); }
                if fs(f, "name").is_empty() { f.insert("name".into(), json!(format!("{} Lab", s(&bm, "name")))); }
            }) },
        Job { id: "ladder", group: "make", title: "Quantization ladder", what: "From one full-size model, a quantized file of each type you tick, each evaluated, so you can see what each step down costs.", rented: false,
            fields: vec![f("from", "Full-size model", Ty::Brain).o(Opts::Want("full")), f("types", "Types", Ty::Ticks).o(Opts::Lists(|l| pairs_of(arr(&l.lab, "ladderSteps"), "type", |x| s(x, "label").to_string()))), UNLOAD],
            check: Some(|f| ("/api/lab/ladder/plan", json!({ "from": fs(f, "from"), "types": flist(f, "types") }))), run: |f| ("/api/lab/ladder", json!({ "from": fs(f, "from"), "types": flist(f, "types"), "unload": unload(f) })), alt: None, on_change: None },
        Job { id: "mix", group: "make", title: "Model merging", what: "Merges the weights of two models with the same architecture into a new one (linear, SLERP, or one of five ways against the parent both came from).", rented: false,
            fields: vec![f("name", "Name of the new model", Ty::Text), f("a", "First model", Ty::Brain).o(Opts::Want("full")), f("b", "Second model", Ty::Brain).o(Opts::Want("full")),
                f("how", "Method", Ty::Select).o(Opts::Lists(|l| pairs_of(arr(&l.lab, "mixWays"), "id", |x| super::super::forge::ui::proper(s(x, "label"))))),
                f("parent", "The parent both came from", Ty::Brain).o(Opts::Want("full")).show(|f| parent_way(f)),
                f("lean", "Lean: -100 all the first, 100 all the second", Ty::Range).o(Opts::Span(-100.0, 100.0, 5.0)).d(Def::Num(0.0)),
                f("density", "Changes kept, % (empty: the usual)", Ty::Number).o(Opts::Span(1.0, 100.0, 1.0)).d(Def::Str("")).show(|f| parent_way(f) && fs(f, "how") != "task"),
                f("strength", "Strength of the changes, % (empty: 100)", Ty::Number).o(Opts::Span(1.0, 300.0, 5.0)).d(Def::Str("")).show(|f| parent_way(f)), UNLOAD],
            check: Some(|f| ("/api/lab/home/plan", json!({ "kind": "mix", "form": fall(f) }))), run: |f| ("/api/lab/home/start", json!({ "kind": "mix", "form": fall(f), "unload": unload(f) })), alt: None, on_change: None },
        Job { id: "stack", group: "make", title: "Passthrough layer stacking", what: "A new model from ranges of layers, from one model or two with the same architecture.", rented: false,
            fields: vec![f("name", "Name of the new model", Ty::Text), f("a", "First model (a)", Ty::Brain).o(Opts::Want("full")), f("b", "Second model (b), if any", Ty::Brain).o(Opts::Want("full")),
                f("ranges", "Layers, in order", Ty::Text).d(Def::Str("a 0-23, b 8-31")).plain("Each range is a or b, then the first and last layer, counted from 0. Separate them with commas."), UNLOAD],
            check: Some(|f| ("/api/lab/home/plan", json!({ "kind": "stack", "form": stack_body(f) }))), run: |f| ("/api/lab/home/start", json!({ "kind": "stack", "form": stack_body(f), "unload": unload(f) })), alt: None, on_change: None },
        Job { id: "refusals", group: "make", title: "Abliteration", what: "Finds the refusal direction and projects it out of a copy. Try it live first; the copy stays flagged in the Lab.", rented: false,
            fields: vec![f("name", "Name of the new model", Ty::Text), f("from", "Start from", Ty::Brain).o(Opts::Want("full")),
                f("strength", "Strength, %", Ty::Range).o(Opts::Span(10.0, 150.0, 5.0)).d(Def::Num(100.0)),
                f("layers", "Layers", Ty::Select).o(Opts::Lists(|l| pairs_of(arr(&l.lab, "layerChoices"), "id", |x| s(x, "label").to_string()))),
                yes_no("check", "Check which of the kept refusals it still declines", true, ""), yes_no("teachBack", "Fine-tune the kept refusals back in", true, ""), yes_no("naughty", "Put it on the restricted list", true, ""), UNLOAD],
            check: Some(|f| ("/api/lab/home/plan", json!({ "kind": "refusals", "form": fall(f) }))), run: |f| ("/api/lab/home/start", json!({ "kind": "refusals", "form": fall(f), "unload": unload(f) })),
            alt: Some(("Try it live first", |f| ("/api/lab/refusals/try", json!({ "form": fall(f), "unload": unload(f) })))), on_change: None },
        // ---- benchmarks ----
        Job { id: "challenge", group: "test", title: "Benchmark a model", what: "Runs the evaluation packs you tick on a model here, at temperature 0, and puts the scores on the board.", rented: false,
            fields: vec![f("from", "Model", Ty::Brain),
                f("packs", "Packs", Ty::Ticks).o(Opts::Lists(|l| { let mut v = pairs_of(arr(&l.lab, "packs"), "id", |x| s(x, "title").to_string()); v.extend(pairs_of(arr(&l.lab, "myPacks"), "id", |x| format!("{} (yours)", s(x, "title")))); v })),
                yes_no("wobble", "Show the variance (three runs, with a spread beside the score)", false, ""), yes_no("bench", "Also llama-bench (pp512, tg128)", false, "Tokens per second reading and writing, on this computer."), UNLOAD],
            check: None, run: |f| {
                let mut c = json!({ "from": fs(f, "from"), "packs": flist(f, "packs") });
                if fyes(f, "wobble") { c["wobble"] = json!(true); }
                if fyes(f, "bench") { c["bench"] = json!(true); }
                ("/api/lab/challenge", json!({ "challenge": c, "unload": unload(f) }))
            }, alt: None, on_change: None },
        // ---- expert settings ----
        Job { id: "sweep", group: "inside", title: "Expert settings sweep", what: "Tries live settings on the loaded model (experts per token, layers scaled up or down) and scores each on held-out lessons. The model file never changes.", rented: false,
            fields: vec![f("set", "Dataset", Ty::Set), f("url", "The model's address", Ty::Url), f("used", "Experts per token to try", Ty::Text).d(Def::Str("-2,+2,+4")), f("scales", "Scale layers up or down", Ty::Text).d(Def::Str("0.8,1.2")), f("sample", "Chats per kind of lesson", Ty::Range).o(Opts::Span(10.0, 200.0, 10.0)).d(Def::Num(60.0))],
            check: Some(|f| ("/api/lab/protocol/check", json!({ "tool": "sweep", "form": fall(f) }))), run: |f| ("/api/lab/protocol/run", json!({ "tool": "sweep", "form": fall(f) })), alt: None, on_change: None },
        // ---- rented runs ----
        Job { id: "forge", group: "rent", title: "Prune, heal and fine-tune on a rented GPU", what: "A Forge plan: the models to make, how to heal them, the protocol's extra passes, and the caps. Saved, then its purchase card.", rented: true,
            fields: vec![
                f("base", "Start from the Forge plan", Ty::Select).o(Opts::Lists(|l| { let p = arr(&l.forge, "plans"); if p.is_empty() { vec![(String::new(), if l.forge.is_null() { "Loading...".into() } else { "No Forge plans found".into() })] } else { p.iter().map(|x| { let r = crate::kit::strs(x, "rungs"); (s(x, "id").to_string(), if r.is_empty() { s(x, "id").to_string() } else { format!("{} ({})", s(x, "id"), r.join(", ")) }) }).collect() } })),
                f("run", "Name of this run", Ty::Text).plain("Its files, its GPU and its records go by this name."),
                f("brain", "The model it starts from", Ty::Select).o(Opts::Lists(|l| { let mut v = vec![(String::new(), "The plan's own".to_string())]; v.extend(arr(&l.forge, "brains").iter().map(|x| (format!("forge:{}", s(x, "name")), format!("{} (made by the Forge)", s(x, "name"))))); v })),
                f("rungs", "Models to make", Ty::Text).d(Def::Str("")).plain("Name, then the experts to keep in each layer, like model-24b:128, model-20b:96. Write cover instead of a number to keep every skill covered. Up to four."),
                f("quants", "Quantized files", Ty::Ticks).o(Opts::Fixed(&[("Q4_K_M", "Q4_K_M"), ("Q3_K_M", "Q3_K_M"), ("Q5_K_M", "Q5_K_M"), ("Q6_K", "Q6_K"), ("Q8_0", "Q8_0")])).d(Def::List(&["Q4_K_M"])),
                f("experts", "Healing fine-tune", Ty::Select).o(Opts::Fixed(&[("lora", "LoRA on the experts (the usual)"), ("full", "Every weight of the experts"), ("frozen", "Experts frozen, the rest trained")])).plain("Distillation: the pruned model learns to answer as the full one did."),
                f("epochs", "Epochs", Ty::Range).o(Opts::Span(0.25, 3.0, 0.25)).d(Def::Num(1.0)),
                f("learn", "It learns from", Ty::Select).o(Opts::Fixed(&[("answer", "The answers"), ("thinking", "The reasoning"), ("both", "Both")])),
                f("sets", "Your datasets, sent up too", Ty::Ticks).o(Opts::Lists(|l| pairs_of(arr(&l.forge, "lessonSets"), "id", |x| format!("{} ({})", s(x, "name"), crate::kit::num_text(&x["count"]))))),
                f("pref", "Preference pairs", Ty::Select).o(Opts::Fixed(&[("off", "Off"), ("orpo", "ORPO (mixed into the fine-tune)"), ("dpo", "DPO (a short pass after)"), ("kto", "KTO (from marked answers)")])),
                f("pairs", "Pairs to learn from", Ty::Select).o(Opts::Lists(|l| { let mut v = vec![(String::new(), "Pick pairs".to_string())]; v.extend(arr(&l.proto, "pairs").iter().map(|x| (s(x, "id").to_string(), format!("{} ({} pairs)", s(x, "id"), crate::kit::num_text(&x["pairs"]))))); v })).show(|f| !fs(f, "pref").is_empty() && fs(f, "pref") != "off"),
                f("onpolicy", "On-policy distillation, % of lessons", Ty::Range).o(Opts::Span(0.0, 50.0, 5.0)).d(Def::Num(0.0)).plain("The student writes its own answers and the teacher grades them."),
                yes_no("grpo", "GRPO reward pass on tool calls", false, "Kept for a model only if its held-out grade is no worse and no target drops."),
                f("grpoHours", "Reward pass hours, each model", Ty::Range).o(Opts::Span(0.25, 6.0, 0.25)).d(Def::Num(1.5)).show(|f| fyes(f, "grpo")),
                f("surgery", "Model surgery edits to bake in", Ty::Textarea).plain("From an expert settings sweep: a list like [{\"layer\": 12, \"expert\": 37, \"scale\": 0.8}]. Empty: none."),
                f("note", "A note for the plan", Ty::Text),
                f("hours", "Caps: hours", Ty::Number).o(Opts::Span(0.0, 72.0, 0.5)).d(Def::Str("")), f("dollars", "Caps: dollars", Ty::Number).o(Opts::Span(0.0, 500.0, 0.5)).d(Def::Str(""))],
            check: Some(|f| ("/api/lab/forge/plan", json!({ "form": forge_form_of(f) }))), run: |f| ("/api/lab/forge/save", json!({ "form": forge_form_of(f) })), alt: None, on_change: None },
    ]
}

fn stack_body(f: &Form) -> Value { let mut o = f.clone(); o.insert("ranges".into(), parse_ranges(fs(f, "ranges"))); Value::Object(o) }

/// A field's options (fixed, or from the lists).
pub fn options(fd: &Field, l: &Lists) -> Vec<(String, String)> {
    match fd.o { Opts::Fixed(o) => o.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect(), Opts::Lists(g) => g(l), _ => vec![] }
}

/// A field's value before it is touched (Bob's `fieldDefault`).
pub fn field_default(fd: &Field, l: &Lists) -> Value {
    match fd.d {
        Def::Num(x) => return json!(x),
        Def::Str(t) => return json!(t),
        Def::Bool(x) => return json!(x),
        Def::List(a) => return json!(a),
        Def::None => {}
    }
    match fd.ty {
        Ty::Ticks => json!([]),
        Ty::Tick => json!(false),
        Ty::Range | Ty::Number => match fd.o { Opts::Span(lo, _, _) => json!(lo), _ => json!(0) },
        Ty::Select => json!(options(fd, l).first().map(|x| x.0.clone()).unwrap_or_default()),
        _ => json!(""),
    }
}

/// The answer to a Check, as lines (Bob's `checkMsg`).
pub fn check_msg(r: &Value) -> (Vec<String>, Vec<String>, String, String) {
    let mut notes = crate::kit::strs(r, "notes");
    let h = n(r, "hours");
    if h > 0.0 { notes.push(format!("About {} hour{}.", crate::kit::num_text(&r["hours"]), if h == 1.0 { "" } else { "s" })); }
    if n(r, "diskGB") > 0.0 { notes.push(format!("About {} GB of disk.", crate::kit::num_text(&r["diskGB"]))); }
    let steps: Vec<String> = arr(r, "steps").iter().map(|x| if x.is_string() { x.as_str().unwrap_or("").to_string() } else { s(x, "label").to_string() }).collect();
    if !steps.is_empty() { notes.push(format!("Steps: {}.", steps.join(", "))); }
    let problems = crate::kit::strs(r, "problems");
    let ok = if problems.is_empty() { "Nothing stops it.".to_string() } else { String::new() };
    (problems, notes, ok, s(r, "text").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rungs_and_ranges_parse_like_bob() {
        assert_eq!(parse_rungs("24Bob:128, 20Bob:cover"), json!([{ "name": "24Bob", "nickname": "", "how": "number", "keep": 128.0, "keepFile": "" }, { "name": "20Bob", "nickname": "", "how": "cover", "keep": 0, "keepFile": "" }]));
        assert_eq!(parse_ranges("a 0-23, b 8-31, 4-5, x"), json!([{ "brain": "a", "start": 0, "end": 23 }, { "brain": "b", "start": 8, "end": 31 }, { "brain": "a", "start": 4, "end": 5 }, { "brain": "a", "start": -1, "end": -1 }]));
    }
    #[test]
    fn every_job_has_a_unique_id_and_a_known_group() {
        let jobs = all();
        let mut seen = std::collections::HashSet::new();
        for j in &jobs { assert!(seen.insert(j.id)); assert!(GROUPS.iter().any(|g| g.0 == j.group)); }
        assert_eq!(jobs.len(), 14);
    }
}
