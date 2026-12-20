//! The model builder's recipe (Bob's `r` in public/lab.js), the jobs and steps, the templates (public/lab-templates.js)
//! and the target devices (public/lab-recipes-list.js). The recipe is sent to the brain as JSON in Bob's exact shape.
use serde_json::{json, Value};

#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    /// "cover", "busiest", "reap" or "file".
    pub how: String,
    /// Experts kept per layer; 0 = automatic (coverage only).
    pub keep: u32,
    pub cover: f64,
    pub strong: Vec<String>,
    pub file: String,
    pub fold: bool,
    /// Cutting in steps: the experts kept at each step before the last (`keep`), largest first. Empty: one cut.
    pub steps: Vec<u32>,
}

impl Cut {
    pub fn cover() -> Self { Cut { how: "cover".into(), keep: 0, cover: 0.95, strong: vec![], file: String::new(), fold: false, steps: vec![] } }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lessons { pub kind: String, pub file: String, pub set: String, pub chunks: u32 }

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Smaller {
    pub sight: bool,
    pub hearing: bool,
    pub cut: Option<Cut>,
    pub files: Vec<String>,
    pub measure: bool,
    pub try_first: bool,
    pub try_stop: bool,
    /// Bits by part: one more running file that fits this many GB (0: off).
    pub fit: f64,
    /// Q2_0 for the odd-shaped parts of 2-bit files.
    pub odd_q2: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recipe {
    pub template: String,
    pub name: String,
    pub from: String,
    pub lessons: Lessons,
    pub smaller: Smaller,
    pub compare: bool,
}

impl Default for Recipe {
    fn default() -> Self {
        Recipe { template: String::new(), name: String::new(), from: String::new(), lessons: Lessons { kind: "none".into(), file: String::new(), set: String::new(), chunks: 200 }, smaller: Smaller { try_stop: true, ..Default::default() }, compare: true }
    }
}

fn st(v: &Value, k: &str) -> String { v.get(k).and_then(Value::as_str).unwrap_or("").to_string() }
fn bo(v: &Value, k: &str) -> bool { v.get(k).and_then(Value::as_bool).unwrap_or(false) }
fn list(v: &Value, k: &str) -> Vec<String> { v.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default() }

impl Recipe {
    /// The recipe as Bob's page sends it (`{ template, name, from, lessons, smaller, test }`).
    pub fn to_json(&self) -> Value {
        let cut = match &self.smaller.cut {
            None => Value::Null,
            Some(c) => {
                let mut o = json!({ "how": c.how, "keep": c.keep, "file": c.file });
                if c.how == "cover" { o["cover"] = json!(c.cover); o["strong"] = json!(c.strong); }
                if c.fold { o["fold"] = json!(true); }
                if !c.steps.is_empty() { o["steps"] = json!(c.steps); }
                o
            }
        };
        let mut lessons = json!({ "kind": self.lessons.kind, "file": self.lessons.file, "chunks": self.lessons.chunks });
        if self.lessons.kind == "set" { lessons["set"] = json!(self.lessons.set); }
        let mut smaller = json!({ "sight": self.smaller.sight, "hearing": self.smaller.hearing, "cut": cut, "files": self.smaller.files, "measure": self.smaller.measure, "try": self.smaller.try_first, "tryStop": self.smaller.try_stop });
        // Lightsmith's own squeeze options go only when set, so a recipe without them keeps Bob's exact shape.
        if self.smaller.fit > 0.0 { smaller["fit"] = json!(self.smaller.fit); }
        if self.smaller.odd_q2 { smaller["oddQ2"] = json!(true); }
        json!({
            "template": self.template, "name": self.name, "from": self.from, "lessons": lessons,
            "smaller": smaller,
            "test": { "compare": self.compare }
        })
    }

    /// Reads a recipe the brain sent (a saved recipe, or one a goal filled in). Missing parts take the defaults.
    pub fn from_json(v: &Value) -> Self {
        let d = Recipe::default();
        let l = v.get("lessons").cloned().unwrap_or(Value::Null);
        let s = v.get("smaller").cloned().unwrap_or(Value::Null);
        let cut = s.get("cut").filter(|c| c.is_object()).map(|c| Cut {
            how: { let h = st(c, "how"); if h.is_empty() { "busiest".into() } else { h } },
            keep: c.get("keep").and_then(Value::as_f64).unwrap_or(0.0).max(0.0) as u32,
            cover: c.get("cover").and_then(Value::as_f64).unwrap_or(0.95),
            strong: list(c, "strong"),
            file: st(c, "file"),
            fold: bo(c, "fold"),
            steps: c.get("steps").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).filter(|x| *x > 0.0).map(|x| x as u32).collect()).unwrap_or_default(),
        });
        Recipe {
            template: st(v, "template"), name: st(v, "name"), from: st(v, "from"),
            lessons: Lessons { kind: { let k = st(&l, "kind"); if k.is_empty() { d.lessons.kind.clone() } else { k } }, file: st(&l, "file"), set: st(&l, "set"), chunks: l.get("chunks").and_then(Value::as_f64).map(|x| x as u32).unwrap_or(d.lessons.chunks) },
            smaller: Smaller { sight: bo(&s, "sight"), hearing: bo(&s, "hearing"), cut, files: list(&s, "files"), measure: bo(&s, "measure"), try_first: bo(&s, "try"), try_stop: s.get("tryStop").and_then(Value::as_bool).unwrap_or(true), fit: s.get("fit").and_then(Value::as_f64).filter(|x| *x > 0.0).unwrap_or(0.0), odd_q2: bo(&s, "oddQ2") },
            compare: v.get("test").and_then(|t| t.get("compare")).and_then(Value::as_bool).unwrap_or(true),
        }
    }
}

// ---- jobs and steps ----

pub struct Job { pub id: &'static str, pub title: &'static str, pub what: &'static str, pub steps: &'static [&'static str], pub parts: &'static [&'static str], pub forge: bool }

pub const JOBS: [Job; 8] = [
    Job { id: "smaller", title: "Quantization", what: "Converts a full-precision model (F16 or BF16) into quantized GGUF files, Q8_0 to Q3_K_M, then evaluates them.", steps: &["brain", "smaller", "test"], parts: &["files"], forge: false },
    Job { id: "cut", title: "MoE expert pruning", what: "Keeps the experts your workload routes to, removes the rest, then evaluates the result.", steps: &["brain", "lessons", "smaller", "where", "test"], parts: &["cut"], forge: false },
    Job { id: "senses", title: "Multimodal projector removal", what: "Drops the vision or audio encoder (mmproj), then evaluates the model.", steps: &["brain", "smaller", "test"], parts: &["senses"], forge: false },
    Job { id: "test", title: "Evaluation", what: "Runs the Lab test on a model as it is, optionally beside its parent.", steps: &["brain", "test"], parts: &[], forge: false },
    Job { id: "full", title: "Full pipeline", what: "All five steps, in order.", steps: &["brain", "lessons", "smaller", "where", "test"], parts: &["senses", "cut", "files", "later"], forge: false },
    Job { id: "wicktrim", title: "WickTrim", what: "Spends one size budget on expert cuts and bits per part, where drift costs least, and writes WQH files.", steps: &[], parts: &[], forge: false },
    Job { id: "wordtable", title: "Train word table", what: "Trains only a Qwen 4 model's word-pair table on lessons and writes it into a copy of the stock file. Everything else stays byte for byte.", steps: &[], parts: &[], forge: false },
    Job { id: "refusals", title: "Abliteration", what: "Removes the reflexive refusal direction and keeps the refusals you choose. Runs in Forge.", steps: &[], parts: &[], forge: true },
];

pub const STEPS: [(&str, &str); 5] = [("brain", "Base model"), ("lessons", "Calibration data"), ("smaller", "Compression"), ("where", "Target hardware"), ("test", "Evaluate and deploy")];

pub fn job(id: &str) -> Option<&'static Job> { JOBS.iter().find(|j| j.id == id) }

/// The steps a job shows (all five with no job picked).
pub fn steps_of(job_id: &str) -> Vec<(&'static str, &'static str)> {
    match job(job_id) { Some(j) => STEPS.iter().filter(|(id, _)| j.steps.contains(id)).copied().collect(), None => STEPS.to_vec() }
}

pub fn has_part(job_id: &str, part: &str) -> bool { job(job_id).map(|j| j.parts.contains(&part)).unwrap_or(true) }

/// Quantization types and their labels (Bob's TYPE_NOTE) and the share of the full-precision size each takes.
pub fn type_label(t: &str) -> String {
    match t { "Q4_K_M" => "Q4_K_M (recommended)".into(), "Q3_K_M" => "Q3_K_M (targets with 8 GB or less)".into(), o => o.to_string() }
}
pub fn type_share(t: &str) -> f64 { match t { "Q4_K_M" => 0.3, "Q5_K_M" => 0.36, "Q6_K" => 0.41, "Q8_0" => 0.53, "Q3_K_M" => 0.25, "Q2_K" => 0.2, _ => 0.3 } }

// ---- templates (public/lab-templates.js) ----

pub struct TemplateLab { pub lessons: &'static str, pub cut: Option<&'static str>, pub fold: bool, pub files: &'static [&'static str], pub measure: bool, pub compare: bool }

pub struct Template { pub id: &'static str, pub title: &'static str, pub place: &'static str, pub needs_experts: bool, pub later: bool, pub help: &'static str, pub lab: Option<TemplateLab> }

pub const TEMPLATES: [Template; 7] = [
    Template { id: "lab-local-cut", title: "Local expert pruning", place: "here", needs_experts: true, later: false,
        help: "Everything the Lab can do on this computer: prune to the experts your chats use, optionally remove encoders, quantize, and evaluate beside the parent model.",
        lab: Some(TemplateLab { lessons: "chats", cut: Some("busiest"), fold: false, files: &["Q4_K_M"], measure: true, compare: true }) },
    Template { id: "plain-cut", title: "Plain expert pruning", place: "either", needs_experts: true, later: false,
        help: "Keeps the most-activated experts in every layer, counted on one dataset, with no healing fine-tune. The quickest way to a smaller model.",
        lab: Some(TemplateLab { lessons: "chats", cut: Some("busiest"), fold: false, files: &[], measure: false, compare: true }) },
    Template { id: "coverage-cut-heal", title: "Coverage pruning and healing", place: "rented", needs_experts: true, later: false,
        help: "Keeps the experts each skill needs (95% of its routing, 99% for tools, coding and formats), prunes, then heals by distillation: 70% teacher logits, 30% tokens, one epoch.",
        lab: None },
    Template { id: "train-teacher", title: "Train the teacher", place: "rented", needs_experts: false, later: false,
        help: "No pruning. The full model is fine-tuned on every example and kept as the teacher for later pruning runs.",
        lab: None },
    Template { id: "outside-traces", title: "Distill from external traces", place: "rented", needs_experts: false, later: false,
        help: "Published reasoning traces from larger teachers, filtered and matched to your dataset size, trained on tokens only (no teacher logits).",
        lab: None },
    Template { id: "merge-experts", title: "Expert merging", place: "either", needs_experts: true, later: false,
        help: "Merges each removed expert into the most similar kept expert instead of dropping it. The merge runs on this computer on a full-precision file; the healing fine-tune needs a rented GPU.",
        lab: Some(TemplateLab { lessons: "chats", cut: Some("cover"), fold: true, files: &[], measure: false, compare: true }) },
    Template { id: "layer-width-cut", title: "Layer or width pruning", place: "rented", needs_experts: false, later: true,
        help: "Fewer layers, or narrower ones. The most damaging method, with the longest healing fine-tune.",
        lab: None },
];

pub fn template(id: &str) -> Option<&'static Template> { TEMPLATES.iter().find(|t| t.id == id) }

/// Why a template can't be used with this model ("" when it can). `experts` = the model's experts per layer.
pub fn template_why_not(t: &Template, experts: f64, name: &str) -> String {
    if t.later { return "Not available yet. It is listed so you can see every method.".into(); }
    if t.place == "rented" { return "Needs a rented GPU, which the Lab cannot start yet. Show the recipe prints it as a Forge plan.".into(); }
    if t.needs_experts && experts == 0.0 { return format!("{} is not a mixture-of-experts model, so there are no experts to prune.", if name.is_empty() { "This model" } else { name }); }
    String::new()
}

/// Fills steps 2 to 5 from a template; the base model stays. Full-precision-only choices drop on a quantized model.
pub fn apply_template(r: &Recipe, t: &Template, keep_default: u32, full_size: bool, brain_name: &str) -> Recipe {
    let mut out = r.clone();
    out.template = t.id.to_string();
    let Some(l) = &t.lab else { return out };
    out.lessons.kind = l.lessons.to_string();
    out.smaller = Smaller {
        sight: false, hearing: false,
        cut: l.cut.map(|how| Cut { how: how.to_string(), keep: keep_default, cover: 0.95, strong: vec![], file: String::new(), fold: l.fold, steps: vec![] }),
        files: if full_size { l.files.iter().map(|x| x.to_string()).collect() } else { vec![] },
        measure: full_size && l.measure && !l.files.is_empty(),
        try_first: false, try_stop: false, fit: 0.0, odd_q2: false,
    };
    out.compare = l.compare;
    if !brain_name.is_empty() { out.name = format!("{} {}", brain_name, t.title).chars().take(60).collect(); }
    out
}

// ---- target devices (public/lab-recipes-list.js) ----

pub const DEVICES: [(&str, &str); 9] = [
    ("here", "This computer"), ("card24", "A 24 GB GPU"), ("card16", "A 16 GB GPU"), ("handheld16", "A 16 GB handheld (unified memory)"), ("card12", "A 12 GB GPU"),
    ("card8", "An 8 GB GPU"), ("card6", "A 6 GB GPU"), ("phone12", "A phone with 12 GB"), ("phone8", "A phone with 8 GB"),
];
