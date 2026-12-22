// The Forge's home ways planned on this computer (lab-home-jobs.js planHome and homeBrain, lab-merge.js planMix,
// canMix, planStack and stackLayers, lab-refusals.js planRefusals and cleanRefusals). The jobs that follow a plan are
// lab_home_run.rs; the writing itself is lab_merge.rs.
//
// Group "lab-plans" (off by default, cut-over with the Lab's other plans). Asked from any device, as in Node.

use crate::config::Machine;
use crate::js::{self, get, truthy};
use crate::lab::lab_models_dir;
use crate::lab_gguf::{brain_facts, read_gguf, Gguf};
use crate::lab_experts::{self, Expert};
use crate::lab_jobs::{body, cannot_read, slug_of};
use crate::lab_merge;
use crate::lab_plans::{basename, brain_by_id, tpl, Facts, Tools};
use crate::lab_view::inspect;
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// lab-playground.js PLAY_MAX_GB: full-size files up to this are made here.
pub(crate) const PLAY_MAX_GB: f64 = 9.0;
const LAYER_CHOICES: [&str; 3] = ["strongest", "middle", "all"];
/// GGUF's array type.
const ARRAY: u32 = 9;

pub(crate) struct HomeBrain {
    pub brain: Option<Value>,
    pub facts: Option<Facts>,
    pub problem: String,
}

/// homeBrain: a full-size brain small enough for this computer, or why not. Err is a throw (a brain the reader
/// gives nothing for, whose facts Node then reads from null).
fn home_brain(cfg: &Value, m: &Machine, id: Option<&Value>, what: &str) -> Result<HomeBrain, Reply> {
    let Some(b) = brain_by_id(cfg, m, Some(&json!(js::string_or_empty(id)))) else {
        return Ok(HomeBrain { brain: None, facts: None, problem: format!("Pick {what}.") });
    };
    let name = tpl(b.get("name"));
    let f = match inspect(&b) {
        Err(e) => return Ok(HomeBrain { brain: Some(b), facts: None, problem: format!("Couldn't read {name}'s file: {e}") }),
        Ok(None) => return Err(Reply::err(400, &cannot_read(&Value::Null, "fullSize"))),
        Ok(Some(f)) => f,
    };
    let problem = if !truthy(f.get("fullSize")) {
        format!("{name} is a running file ({}). This starts from the full-size copy (F16 or BF16).", tpl(f.get("fileType")))
    } else if js::number(f.get("sizeGB")) > PLAY_MAX_GB {
        format!("{name} is {} GB full size. Here it's for brains up to 9 GB; bigger ones go the same way on a rented card.", tpl(f.get("sizeGB")))
    } else {
        String::new()
    };
    Ok(HomeBrain { brain: Some(b), facts: Some(f), problem })
}

fn gguf_of(h: &HomeBrain) -> String {
    h.brain.as_ref().map(|b| js::string(b.get("gguf"))).unwrap_or_default()
}

/// `${dims.join('x')}`.
fn dims_text(d: &[u64]) -> String {
    d.iter().map(|x| x.to_string()).collect::<Vec<_>>().join("x")
}

/// lab-merge.js canMix: '' when the two files can be mixed or stacked from, else why not.
pub(crate) fn can_mix(a: &Gguf, b: &Gguf, name_a: &str, name_b: &str) -> String {
    let (fa, fb) = (brain_facts(a), brain_facts(b));
    if fa.get("arch") != fb.get("arch") {
        let or = |v: Option<&Value>, d: &str| if truthy(v) { js::string(v) } else { d.to_string() };
        return format!("{name_a} is a {} brain and {name_b} is {}. Only brains of the same kind mix.", or(fa.get("arch"), "different"), or(fb.get("arch"), "another kind"));
    }
    if fa.get("layers") != fb.get("layers") {
        return format!("{name_a} has {} layers and {name_b} has {}. Only relatives, from the same parent, mix.", tpl(fa.get("layers")), tpl(fb.get("layers")));
    }
    let (full_a, full_b) = (truthy(fa.get("fullSize")), truthy(fb.get("fullSize")));
    if !full_a || !full_b {
        let (who, ty) = if !full_a { (name_a, tpl(fa.get("fileType"))) } else { (name_b, tpl(fb.get("fileType"))) };
        return format!("Both brains must be full size (F16 or BF16). {who} is {ty}.");
    }
    if a.tensors.len() != b.tensors.len() {
        return format!("{name_a} has {} weight tables and {name_b} has {}. They aren't the same shape of brain.", a.tensors.len(), b.tensors.len());
    }
    for t in &a.tensors {
        // new Map(...): a name given twice is its last table.
        let Some(o) = b.tensors.iter().rev().find(|o| o.name == t.name) else {
            return format!("{name_b} has no {}, so the two aren't the same shape of brain.", t.name);
        };
        if t.dims != o.dims {
            return format!("{} is {} in {name_a} and {} in {name_b}. The two aren't the same shape of brain (different vocabularies, maybe).", t.name, dims_text(&t.dims), dims_text(&o.dims));
        }
    }
    String::new()
}

fn read(file: &str) -> Result<Gguf, String> {
    read_gguf(Path::new(file))
}

/// lab-merge.js planMix: problems, notes and the new file's bytes (the first brain's size).
fn plan_mix(a: &str, b: &str, parent: &str, how: &str, form: &Value) -> (Vec<String>, Vec<String>, f64) {
    let (mut problems, mut notes) = (vec![], vec![]);
    let wants = lab_merge::needs_parent(how);
    if wants && parent.is_empty() {
        problems.push(format!("{} needs the parent brain both came from. Pick it, or choose another way to mix.", lab_merge::mix_label(how)));
    }
    let given = |k: &str| get(form, k).filter(|v| !v.is_null() && **v != json!("")).map(|v| js::number(Some(v)));
    if wants && given("density").is_some_and(|d| !(d > 0.0 && d <= 100.0)) {
        problems.push("Keep between 1% and 100% of the changes.".into());
    }
    if wants && given("strength").is_some_and(|s| !(s > 0.0 && s <= 300.0)) {
        problems.push("Strength goes from 1% to 300%.".into());
    }
    let ga = read(a).map_err(|e| problems.push(format!("The first brain: {e}"))).ok();
    let gb = read(b).map_err(|e| problems.push(format!("The second brain: {e}"))).ok();
    let gp = if wants && !parent.is_empty() { read(parent).map_err(|e| problems.push(format!("The parent brain: {e}"))).ok() } else { None };
    if let (Some(x), Some(y)) = (&ga, &gb) {
        let why = can_mix(x, y, "the first brain", "the second brain");
        if !why.is_empty() {
            problems.push(why);
        }
    }
    if let (Some(x), Some(p)) = (&ga, &gp) {
        let why = can_mix(x, p, "the first brain", "the parent");
        if !why.is_empty() {
            problems.push(why);
        }
    }
    let bytes = ga.as_ref().map(|g| g.size as f64).unwrap_or(0.0);
    let l = js::number(get(form, "lean"));
    if ga.is_some() && how == "even" && (if l.is_nan() { 0.0 } else { l }).abs() >= 100.0 {
        notes.push("A lean all the way to one side is that brain, unchanged.".to_string());
    }
    (problems, notes, bytes)
}

/// lab-merge.js blockOf: the layer a tensor belongs to, or -1.
pub(crate) fn block_of(name: &str) -> i64 {
    let Some(rest) = name.strip_prefix("blk.") else { return -1 };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    if digits.is_empty() || !rest[digits.len()..].starts_with('.') {
        return -1;
    }
    js::str_number(&digits) as i64
}

/// lab-merge.js stackLayers: the ranges checked and expanded to [brain, layer] pairs, or the words of its throw.
pub(crate) fn stack_layers(ranges: &[Value], layers_a: f64, layers_b: f64) -> Result<Vec<(bool, i64)>, String> {
    let mut out = vec![];
    for r in ranges {
        if r.is_null() {
            return Err(cannot_read(r, "brain"));
        }
        let from_b = r.get("brain") == Some(&json!("b"));
        let top = if from_b { layers_b } else { layers_a };
        let s = js::number(r.get("start")).floor();
        let e = js::number(r.get("end")).floor();
        if !s.is_finite() || !e.is_finite() || s < 0.0 || e < s || e >= top {
            return Err(format!(
                "Layers {} to {} of {} aren't a range it has (it has layers 0 to {}).",
                tpl(r.get("start")),
                tpl(r.get("end")),
                if from_b { "the second brain" } else { "the first brain" },
                js::num_text(top - 1.0)
            ));
        }
        let mut i = s as i64;
        while i <= e as i64 {
            out.push((from_b, i));
            i += 1;
        }
    }
    if out.is_empty() {
        return Err("Pick at least one range of layers.".into());
    }
    if out.len() > 200 {
        return Err("That would be more than 200 layers. Stack fewer.".into());
    }
    Ok(out)
}

/// lab-merge.js planStack: problems, notes, how many layers and the new file's bytes.
fn plan_stack(a: &str, b: &str, ranges: &[Value]) -> (Vec<String>, Vec<String>, usize, f64) {
    let (mut problems, mut notes) = (vec![], vec![]);
    let ga = read(a).map_err(|e| problems.push(format!("The first brain: {e}"))).ok();
    let gb = if b.is_empty() { None } else { read(b).map_err(|e| problems.push(format!("The second brain: {e}"))).ok() };
    if let (Some(x), Some(y)) = (&ga, &gb) {
        let why = can_mix(x, y, "the first brain", "the second brain");
        if !why.is_empty() {
            problems.push(why);
        }
    }
    let fa = ga.as_ref().map(brain_facts);
    let fb = gb.as_ref().map(brain_facts);
    let mut layers = vec![];
    let Some(g) = &ga else { return (problems, notes, 0, 0.0) };
    let fa = fa.unwrap();
    let la = js::number(fa.get("layers"));
    match stack_layers(ranges, la, fb.as_ref().map(|f| js::number(f.get("layers"))).unwrap_or(0.0)) {
        Ok(l) => layers = l,
        Err(e) => problems.push(e),
    }
    if !truthy(fa.get("fullSize")) {
        problems.push(format!("The first brain is {}. Stacking starts from full-size files (F16 or BF16).", tpl(fa.get("fileType"))));
    }
    if layers.iter().any(|x| x.0) && gb.is_none() {
        problems.push("A range is from the second brain, but none is picked.".into());
    }
    for kv in &g.kvs {
        if kv.kind == ARRAY && kv.value.get("array").map(|n| js::number(Some(n))) == Some(la) && !kv.key.starts_with("tokenizer.") {
            problems.push(format!("This brain keeps one setting per layer ({}), and the Lab can't renumber those yet.", kv.key));
        }
    }
    let mut bytes = 0.0;
    if problems.is_empty() {
        let per = |g: &Gguf, li: i64| g.tensors.iter().filter(|t| block_of(&t.name) == li).fold(0.0, |s, t| s + t.bytes);
        let head = g.tensors.iter().filter(|t| block_of(&t.name) < 0).fold(0.0, |s, t| s + t.bytes);
        let tail = layers.iter().fold(0.0, |s, (from_b, li)| s + per(if *from_b { gb.as_ref().unwrap() } else { g }, *li));
        bytes = head + tail;
        let n = layers.len() as f64;
        if n != la {
            notes.push(format!("{} layers, from {}: {}.", layers.len(), tpl(fa.get("layers")), if n > la { "taller, slower and bigger" } else { "shorter and smaller" }));
        }
        notes.push("Stacked brains nearly always ramble until they're taught back. This is for seeing what happens, not for using.".into());
    }
    (problems, notes, layers.len(), bytes)
}

/// lab-refusals.js planRefusals with cleanRefusals: problems and notes.
fn plan_refusals(x: &Value, facts: Option<&Facts>, tools: &Tools) -> (Vec<String>, Vec<String>) {
    let (mut problems, mut notes) = (vec![], vec![]);
    let r = clean_refusals(x);
    let strength = r.strength;
    if let Some(f) = facts {
        if !truthy(f.get("fullSize")) {
            problems.push(format!("This brain is a running file ({}). Taking out the habit starts from the full-size copy (F16 or BF16).", tpl(f.get("fileType"))));
        }
        if js::number(f.get("sizeGB")) > 9.0 {
            problems.push(format!("This brain is {} GB full size. Here it's for brains up to 9 GB; bigger ones go the same way on a rented card.", tpl(f.get("sizeGB"))));
        }
    }
    if !tools.found("cvector") {
        problems.push(format!("{} isn't here. It isn't in the built-in engine's download; it comes with Brain Engine, the Lab's engine (Settings > Engines: Brain Engine (test build)), from the build after this one. Until then the Lab can't find the direction.", basename(tools.path("cvector"))));
    }
    if !tools.found("server") {
        problems.push("The built-in engine (llama-server) isn't here, so the result can't be tried or tested.".into());
    }
    if !r.check {
        notes.push("The kept-refusals check is off: the card won't say which of the five the brain still declines.".into());
    }
    if !r.teach_back {
        notes.push("Teaching back the kept refusals is off. This brain may answer anything, including the kinds Bob always declines. Keep it to private use on this replicant matrix.".into());
    }
    if !r.naughty {
        notes.push("The naughty list is off for this brain: it shows in the normal lists, with its plain line.".into());
    }
    notes.push("Fixed, whatever is unticked: the brain stays flagged in the Lab, is never the default, never starred, never picked quietly, and never published by Bob.".into());
    let st = js::num_text(strength);
    if strength < 100.0 {
        notes.push(format!("Strength {st}%: part of the habit stays. Measure, then go lower or higher."));
    }
    if strength > 100.0 {
        notes.push(format!("Strength {st}%: more than the whole direction is taken out; the brain may get odd. Try it first."));
    }
    (problems, notes)
}

/// The refusal habit's choices, cleaned (cleanRefusals).
#[derive(Clone, Debug)]
pub(crate) struct Refusals {
    pub strength: f64,
    pub layers: String,
    pub check: bool,
    pub teach_back: bool,
    pub naughty: bool,
}

pub(crate) fn clean_refusals(x: &Value) -> Refusals {
    let k = js::number(get(x, "strength"));
    let on = |k: &str| get(x, k) != Some(&json!(false));
    Refusals {
        strength: if k.is_finite() { js::round(k).clamp(10.0, 150.0) } else { 100.0 },
        layers: get(x, "layers").and_then(Value::as_str).filter(|l| LAYER_CHOICES.contains(l)).unwrap_or("strongest").to_string(),
        check: on("check"),
        teach_back: on("teachBack"),
        naughty: on("naughty"),
    }
}

/// planHome: what a home way would do and what stands in its way.
pub(crate) struct HomePlan {
    pub name: String,
    pub slug: String,
    pub dir: PathBuf,
    pub out: PathBuf,
    pub a: Option<HomeBrain>,
    pub b: Option<HomeBrain>,
    pub parent: Option<HomeBrain>,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    pub disk_gb: f64,
    pub refusals: Option<Refusals>,
    /// How many layers a stack has (0 for anything else).
    pub layers: usize,
    /// The models that become experts, in order (empty for anything else).
    pub experts: Vec<Expert>,
    /// Their licences, each once.
    pub licences: Vec<String>,
}

/// POST /api/lab/home/plan: planHome. Never writes anything but the Lab's models folder (made to read its free space).
pub fn home_plan(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let kind = js::string_or_empty(get(&bd, "kind"));
    let p = match plan_home(b, &kind, get(&bd, "form")) {
        Ok(p) => p,
        Err(r) => return r,
    };
    Reply::ok(json!({ "problems": p.problems, "notes": p.notes, "diskGB": js::num(p.disk_gb), "layers": p.layers }))
}

/// planHome for `kind` (mix, stack, experts or refusals) and the page's form. Err is what Node throws (a TypeError).
pub(crate) fn plan_home(b: &Brain, kind: &str, form: Option<&Value>) -> Result<HomePlan, Reply> {
    let cfg = b.cfg();
    let m = &b.machine;
    let form = match form {
        None => json!({}),
        Some(Value::Null) => return Err(Reply::err(400, &cannot_read(&Value::Null, "name"))),
        Some(v) => v.clone(),
    };
    let (mut problems, mut notes): (Vec<String>, Vec<String>) = (vec![], vec![]);
    let name = js::slice(js::trim(&js::string_or_empty(get(&form, "name")).replace(['\r', '\n'], " ")), 60);
    let slug = slug_of(Some(&json!(name)));
    if name.is_empty() {
        problems.push("Give the new brain a name.".into());
    } else if crate::catalog::made_brains(&cfg).iter().any(|x| x.get("id") == Some(&json!(format!("lab-{slug}")))) || b.lab.runs(&cfg).iter().any(|r| r.get("slug") == Some(&json!(slug)) && r.get("state") == Some(&json!("running"))) {
        problems.push(format!("You already have a Lab brain called {name}. Pick another name."));
    }
    let dir = lab_models_dir(&cfg).join(&slug);
    let out = dir.join(format!("{slug}.gguf"));
    if !name.is_empty() && js::exists(&out) {
        problems.push(format!("There's already a file for {name} in the Lab's folder. Pick another name."));
    }
    let tools = Tools::of(&cfg, m);
    let mut bytes = 0.0;
    let mut layers = 0usize;
    let (mut experts, mut licences): (Vec<Expert>, Vec<String>) = (vec![], vec![]);
    let (mut a, mut bb, mut parent, mut refusals) = (None, None, None, None);
    let push = |problems: &mut Vec<String>, h: &HomeBrain| {
        if !h.problem.is_empty() {
            problems.push(h.problem.clone());
        }
    };
    match kind {
        "mix" => {
            let x = home_brain(&cfg, m, get(&form, "a"), "the first brain")?;
            let y = home_brain(&cfg, m, get(&form, "b"), "the second brain")?;
            push(&mut problems, &x);
            push(&mut problems, &y);
            if let (Some(p), Some(q)) = (&x.brain, &y.brain) {
                if p.get("id") == q.get("id") {
                    problems.push("Pick two different brains to mix.".into());
                }
            }
            let how = get(&form, "how").and_then(Value::as_str).filter(|h| lab_merge::is_mix(h)).unwrap_or("slerp").to_string();
            if lab_merge::needs_parent(&how) {
                let h = home_brain(&cfg, m, get(&form, "parent"), "the parent brain")?;
                push(&mut problems, &h);
                parent = Some(h);
            }
            if problems.is_empty() {
                let (pr, no, by) = plan_mix(&gguf_of(&x), &gguf_of(&y), parent.as_ref().map(gguf_of).unwrap_or_default().as_str(), &how, &form);
                problems.extend(pr);
                notes.extend(no);
                bytes = by;
            }
            licence_notes(&x.brain, &y.brain, &mut notes);
            a = Some(x);
            bb = Some(y);
        }
        "stack" => {
            let x = home_brain(&cfg, m, get(&form, "a"), "the first brain")?;
            push(&mut problems, &x);
            if truthy(get(&form, "b")) {
                let h = home_brain(&cfg, m, get(&form, "b"), "the second brain")?;
                push(&mut problems, &h);
                bb = Some(h);
            }
            if problems.is_empty() {
                let ranges = get(&form, "ranges").and_then(Value::as_array).cloned().unwrap_or_default();
                let (pr, no, n, by) = plan_stack(&gguf_of(&x), bb.as_ref().map(gguf_of).unwrap_or_default().as_str(), &ranges);
                problems.extend(pr);
                notes.extend(no);
                layers = n;
                bytes = by;
            }
            a = Some(x);
        }
        "experts" => {
            // Running files are fine here: the experts' tables are copied as they are, so only the disk limits the size.
            let rows = get(&form, "experts").and_then(Value::as_array).cloned().unwrap_or_default();
            let rows: Vec<Value> = rows.into_iter().filter(|x| truthy(get(x, "id"))).collect();
            for x in &rows {
                let id = js::string(get(x, "id"));
                let Some(m) = brain_by_id(&cfg, m, Some(&json!(id))) else {
                    problems.push(format!("There's no model called {} here any more. Pick it again.", js::slice(&id, 60)));
                    continue;
                };
                let l = js::string_or_empty(m.get("license"));
                if !l.is_empty() && !licences.contains(&l) {
                    licences.push(l);
                }
                experts.push(Expert { name: tpl(m.get("name")), gguf: js::string(m.get("gguf")), words: js::slice(&js::string_or_empty(get(x, "words")), 400) });
                if a.is_none() {
                    a = Some(HomeBrain { brain: Some(m), facts: None, problem: String::new() });
                }
            }
            if experts.len() == rows.len() {
                let (pr, no, by) = lab_experts::plan(&experts, used_of(&form));
                problems.extend(pr);
                notes.extend(no);
                bytes = by;
            }
            if licences.len() > 1 {
                notes.push(format!("The new model carries every licence: {}. The strictest one applies.", licences.join(", ")));
            }
        }
        "refusals" => {
            let x = home_brain(&cfg, m, get(&form, "from"), "a brain")?;
            push(&mut problems, &x);
            let (pr, no) = plan_refusals(&form, x.facts.as_ref(), &tools);
            let full_size = regex::Regex::new("full-size|GB full size").unwrap();
            problems.extend(pr.into_iter().filter(|p| x.problem.is_empty() || !full_size.is_match(p)));
            notes.extend(no);
            bytes = x.facts.as_ref().map(|f| js::number(f.get("sizeGB")) * 1e9).unwrap_or(0.0);
            refusals = Some(clean_refusals(&form));
            a = Some(x);
        }
        _ => problems.push("There's no home way by that name.".into()),
    }
    if !tools.found("server") {
        problems.push("The built-in engine (llama-server) isn't here, so the new brain can't be tested. Get it in Settings, Engines.".into());
    }
    let up = dir.parent().map(Path::to_path_buf).unwrap_or_default();
    let free = match std::fs::create_dir_all(&up) {
        Ok(()) => (m.disk_free)(&up).map(|b| js::round(b as f64 / 1e9)),
        Err(_) => None,
    };
    let disk_gb = js::round((bytes / 1e9) * 10.0) / 10.0;
    if let Some(free) = free {
        if bytes != 0.0 && !bytes.is_nan() && free < disk_gb + 2.0 {
            problems.push(format!("The new brain takes about {} GB of disk and there's {} GB free. Free some space first.", js::num_text(disk_gb), js::num_text(free)));
        }
    }
    let mut seen: Vec<String> = vec![];
    for p in problems {
        if !seen.contains(&p) {
            seen.push(p);
        }
    }
    Ok(HomePlan { name, slug, dir, out, a, b: bb, parent, problems: seen, notes, disk_gb, refusals, layers, experts, licences })
}

/// How many experts work on each word (2 unless the form says).
pub(crate) fn used_of(form: &Value) -> f64 {
    match get(form, "used").filter(|v| !v.is_null()) {
        Some(v) => js::number(Some(v)),
        None => 2.0,
    }
}

/// The mix's licence notes and its reminder to test, after planMix's own notes.
fn licence_notes(a: &Option<Value>, b: &Option<Value>, notes: &mut Vec<String>) {
    let lic = |x: &Option<Value>| x.as_ref().map(|b| js::string_or_empty(b.get("license"))).unwrap_or_default();
    if a.is_some() && b.is_some() && !lic(a).is_empty() && !lic(b).is_empty() && lic(a) != lic(b) {
        notes.push(format!("The mix carries both licences: {} and {}. The stricter one applies.", lic(a), lic(b)));
    }
    let nc = regex::Regex::new(r"(?i)non-?commercial|\bnc\b").unwrap();
    if [a, b].iter().any(|x| x.is_some() && nc.is_match(&lic(x))) {
        notes.push("One parent is non-commercial, so the mix is too.".into());
    }
    notes.push("Test the mix against both parents in Challenges and Compare; a mix can't know anything neither parent knew.".into());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_device_gets_the_home_plan_but_saves_no_guard_lesson() {
        let root = std::env::temp_dir().join(format!("ls-lab-home-remote-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("inn").join("bob")).unwrap();
        std::fs::write(root.join("config.json"), "{}").unwrap();
        let b = Brain::with_machine(crate::Home::new(root.join("config.json"), Some(root.clone()), &Value::Null), crate::Machine::test());
        let mut c = Call::post("/api/lab/home/plan", json!({ "kind": "stack", "form": { "name": "Tall" } }));
        c.local = false;
        let r = home_plan(&b, &c);
        assert_eq!((r.status, r.body["problems"][0].clone()), (200, json!("Pick the first brain.")));
        let mut g = Call::post("/api/lab/guard/save", json!({ "messages": [{ "role": "user", "content": "Hi" }], "want": "x" }));
        g.local = false;
        assert_eq!(crate::lab_guard::guard_save(&b, &g).status, 403);
        assert!(!root.join("inn").join("bob").join("lab").join("lessons").exists());
        assert_eq!((block_of("blk.12.ffn_up.weight"), block_of("blk.x.a"), block_of("token_embd.weight")), (12, -1, -1));
        let _ = std::fs::remove_dir_all(&root);
    }
}
