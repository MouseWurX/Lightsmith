// The Playground's fNRI page, its POST half (lab-watch.js watchView with a brain, readRecording, startWatch,
// saveTargets, weightsFor, deleteRecording; public/lab-watch-math.js cleanRecording, specialise, inWords, say,
// cleanDials, targetsOf; lab-weights.js weightMap, changeMap, shade). The view with no brain picked is lab_view.rs
// get_watch.
//
// A scan: a mixture-of-experts brain (or any brain, by its attention heads or groups of neurons) answers a few simple
// questions for each skill on Brain Engine with the expert trace on; which experts it picked for every word read is
// kept as a recording in <lab>/watch/<brain>/rec-<id>.json, the newest 12 per brain. "Again" asks the same questions
// with some experts switched off (/expert-mask) or dials set (/dials), only for that scan.
//
// Group "lab-jobs", cut-over: a scan is a Lab job (one at a time, on the run list, stoppable). The traced answer is
// streamed with a connect timeout and the /health check while the engine is quiet (agent/stream.rs); Node gives it
// five minutes whole.

use crate::agent::stream::{self, Fail, Wait};
use crate::js::{self, get, truthy};
use crate::lab::{lab_dir, lab_on};
use crate::lab_jobs::{slug_of, write_json};
use crate::lab_play::{page_log, Spec};
use crate::lab_run::{card_check, child_env, plain_request, start_server, Serve};
use crate::lab_usage::{trace_built, NO_ENGINE, NO_TRACE};
use crate::lab_view::{brain_engine, inspect};
use crate::Brain;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

const FORMAT: &str = "bob-expert-recording";
const TARGET_FORMAT: &str = "bob-fnri-targets";
const WEIGHTS_FORMAT: &str = "bob-weight-map";
const NAME: &str = "fNRI";
const MAX_CLIPS: usize = 200;
const MAX_WORDS: usize = 400;
const MAX_LAYERS: f64 = 400.0;
const MAX_EXPERTS: f64 = 4096.0;
const MAX_SKILLS: usize = 16;
const WATCH_WORDS: u64 = 48;
const WATCH_WORDS_THINK: u64 = 160;
const PER_CHOICES: [usize; 3] = [2, 4, 6];
const PER_DEFAULT: usize = 4;
const OWN_MAX: usize = 6;
const KEEP_RECORDINGS: usize = 12;
const LEANS: f64 = 0.15;
const MOSTLY: f64 = 0.5;
const EVEN_PICKS: f64 = 4.0;
const DIAL_KINDS: [&str; 4] = ["expert", "head", "attn", "ffn"];
const DIAL_MAX: f64 = 4.0;
const MAX_DIALS: usize = 20000;
const ROWS: usize = 8;
const LETTERS: [&str; 16] = ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J", "K", "L", "M", "N", "O", "P"];
pub const NO_HEADS: &str = "This Brain Engine build can't report attention heads yet. Update it in Settings &gt; Engines: Brain Engine (test build), then scan again.";
pub const NO_DIALS: &str = "This Brain Engine can't turn parts up or down yet. Update it under Settings, Engines (Brain Engine), then try again.";

fn skills_table() -> &'static [Value] {
    crate::lab_view::lv()["watchSkills"].as_array().map(Vec::as_slice).unwrap_or(&[])
}

/// `String(s ?? '').slice(0, n)`.
fn text(v: Option<&Value>, n: usize) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(x) => js::slice(&js::string(Some(x)), n),
    }
}

/// `String(s ?? '').replace(/\s+/g, ' ').trim().slice(0, n)`.
fn one_line(v: Option<&Value>, n: usize) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        Some(x) => js::string(Some(x)),
    };
    js::slice(js::trim(&js::squash_space(&s)), n)
}

/// `Number.isInteger(n) && n >= 0 && n < max`.
fn int_in(n: f64, max: f64) -> bool {
    n.is_finite() && n.fract() == 0.0 && n >= 0.0 && n < max
}

/// `n.toLocaleString()` for a whole number, as en-US writes it.
fn grouped(n: usize) -> String {
    crate::lab_plans::grouped(n as f64)
}

fn read_json(f: &Path) -> Value {
    js::read_json_strict(f).unwrap_or(Value::Null)
}

fn save(f: &Path, v: &Value) -> Result<(), String> {
    write_json(f, v).map_err(|e| e.to_string())
}

pub(crate) fn brain_dir(cfg: &Value, brain: &Value) -> PathBuf {
    let key = if truthy(brain.get("id")) { brain.get("id") } else { brain.get("name") };
    lab_dir(cfg).join("watch").join(slug_of(key))
}

fn rec_file(cfg: &Value, brain: &Value, id: Option<&Value>) -> PathBuf {
    brain_dir(cfg, brain).join(format!("{}.json", slug_of(id)))
}

pub(crate) fn brain_by(b: &Brain, cfg: &Value, id: Option<&Value>) -> Option<Value> {
    let want = js::string_or_empty(id);
    crate::lab::lab_brains(cfg, &b.machine).into_iter().find(|x| js::string(x.get("id")) == want)
}

fn facts(brain: &Value) -> Option<Map<String, Value>> {
    inspect(brain).ok().flatten()
}

fn fnum(f: &Option<Map<String, Value>>, k: &str) -> f64 {
    let n = js::number(f.as_ref().and_then(|f| f.get(k)));
    if n.is_nan() {
        0.0
    } else {
        n
    }
}

fn dir_names(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(d).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.sort();
    v
}

// ---------------------------------------------------------------- recordings (public/lab-watch-math.js)

/// cleanRecording: a recording from anywhere, cleaned (sizes capped, ids checked, text cut), or why not.
pub fn clean_recording(j: &Value) -> Result<Value, String> {
    if !j.is_object() || j.get("format") != Some(&json!(FORMAT)) {
        return Err("That isn't an expert recording from Bob's Lab.".into());
    }
    if js::number(j.get("version")) != 1.0 {
        return Err("That recording was made by a newer Bob. Update this one to play it.".into());
    }
    let experts = js::number(js::at(j, &["brain", "experts"]));
    let layers = js::number(js::at(j, &["brain", "layers"]));
    if !int_in(experts - 1.0, MAX_EXPERTS) || !int_in(layers - 1.0, MAX_LAYERS) {
        return Err("That recording doesn't say how many experts and layers the brain has.".into());
    }
    let (e_n, l_n) = (experts as usize, layers as usize);
    let skills: Vec<Value> = j
        .get("skills")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_SKILLS)
        .map(|s| {
            let id = text(s.get("id"), 40);
            let label = if truthy(s.get("label")) { text(s.get("label"), 60) } else { text(s.get("id"), 60) };
            json!({ "id": id, "label": label })
        })
        .filter(|s| s["id"] != "")
        .collect();
    if skills.is_empty() {
        return Err("That recording has no skills in it.".into());
    }
    let ids: Vec<&Value> = skills.iter().map(|s| &s["id"]).collect();
    let mut clips = vec![];
    for c in j.get("clips").and_then(Value::as_array).into_iter().flatten().take(MAX_CLIPS) {
        let (Some(skill), Some(ce), Some(cw)) = (c.get("skill"), c.get("e").and_then(Value::as_array), c.get("words").and_then(Value::as_array)) else { continue };
        if !ids.contains(&skill) {
            continue;
        }
        let n = ce.len().min(cw.len()).min(MAX_WORDS);
        if n == 0 {
            continue;
        }
        let e: Vec<Value> = ce[..n]
            .iter()
            .map(|row| {
                let row = row.as_array();
                Value::Array(
                    (0..l_n)
                        .map(|l| match row.and_then(|r| r.get(l)).and_then(Value::as_array) {
                            Some(x) => Value::Array(x.iter().filter(|v| v.is_number() && int_in(js::number(Some(v)), experts)).take(64).cloned().collect()),
                            None => json!([]),
                        })
                        .collect(),
                )
            })
            .collect();
        let a = match c.get("a").and_then(Value::as_array) {
            Some(a) if a.len() >= n => Some(Value::Array(
                a[..n]
                    .iter()
                    .map(|row| {
                        Value::Array(
                            (0..l_n)
                                .map(|l| {
                                    let v = js::number(row.as_array().and_then(|r| r.get(l)).or(Some(&json!(0))));
                                    js::num(if v.is_finite() && v > 0.0 { v } else { 0.0 })
                                })
                                .collect(),
                        )
                    })
                    .collect(),
            )),
            _ => None,
        };
        let p = js::number(c.get("prompt"));
        let p = if p.is_nan() { 0.0 } else { p }.min(n as f64).max(0.0);
        let mut clip = json!({
            "skill": skill, "question": text(c.get("question"), 500), "answer": text(c.get("answer"), 4000), "prompt": js::num(p),
            "words": cw[..n].iter().map(|w| json!(text(Some(w), 80))).collect::<Vec<_>>(), "e": e, "last": text(c.get("last"), 80),
        });
        if let Some(a) = a {
            clip["a"] = a;
        }
        clips.push(clip);
    }
    if clips.is_empty() {
        return Err("That recording has no questions in it.".into());
    }
    let used = js::number(js::at(j, &["brain", "used"]));
    let used = if used.is_nan() { 0.0 } else { used }.clamp(0.0, 64.0);
    let kind = match js::at(j, &["brain", "kind"]).and_then(Value::as_str) {
        Some(k @ ("neurons" | "heads")) => k,
        _ => "experts",
    };
    let neurons = js::number(js::at(j, &["brain", "neurons"]));
    let neurons = if neurons.is_nan() { 0.0 } else { neurons.floor() }.clamp(0.0, 1e7);
    let _ = e_n;
    Ok(json!({
        "format": FORMAT, "version": 1, "id": text(j.get("id"), 80), "name": text(j.get("name"), 120), "when": text(j.get("when"), 20), "engine": text(j.get("engine"), 60),
        "brain": { "name": text(js::at(j, &["brain", "name"]), 120), "experts": js::num(experts), "layers": js::num(layers), "used": js::num(used), "kind": kind, "neurons": js::num(neurons) },
        "skills": skills, "clips": clips,
    }))
}

/// What specialise works out that the page's words need.
pub struct Special {
    pub used: usize,
    pub total: usize,
    pub blend: f64,
    pub per: Vec<(usize, usize)>,
    pub words: Vec<usize>,
    pub evens: usize,
    /// The skill each expert's picks lean to most, -1 where it was never picked.
    pub top: Vec<Vec<i64>>,
}

/// specialise: which skill each expert leans to, and how strongly (only the totals the words use are kept).
pub fn specialise(rec: &Value) -> Special {
    let skills = rec["skills"].as_array().cloned().unwrap_or_default();
    let s_n = skills.len();
    let l_n = js::number(rec.pointer("/brain/layers")) as usize;
    let e_n = js::number(rec.pointer("/brain/experts")) as usize;
    let mut count = vec![vec![vec![0usize; s_n]; e_n]; l_n];
    let mut words = vec![0usize; s_n];
    for c in rec["clips"].as_array().into_iter().flatten() {
        let Some(s) = skills.iter().position(|x| x["id"] == c["skill"]) else { continue };
        for row in c["e"].as_array().into_iter().flatten() {
            words[s] += 1;
            for l in 0..l_n {
                for x in row.get(l).and_then(Value::as_array).into_iter().flatten() {
                    if let Some(x) = x.as_u64().map(|x| x as usize).filter(|x| *x < e_n) {
                        count[l][x][s] += 1;
                    }
                }
            }
        }
    }
    let mut per = vec![(0usize, 0usize); s_n];
    let (mut used, mut sum_strength, mut sum_picks, mut evens) = (0usize, 0.0f64, 0.0f64, 0usize);
    let sf = s_n as f64;
    let mut top: Vec<Vec<i64>> = vec![];
    for layer in &count {
        let mut tl = vec![];
        for c in layer {
            let rates: Vec<f64> = c.iter().enumerate().map(|(s, n)| if words[s] > 0 { *n as f64 / words[s] as f64 } else { 0.0 }).collect();
            let sum: f64 = rates.iter().sum();
            let n: usize = c.iter().sum();
            if n == 0 || sum == 0.0 {
                tl.push(-1);
                continue;
            }
            let mut best = 0;
            for s in 1..s_n {
                if rates[s] > rates[best] {
                    best = s;
                }
            }
            tl.push(best as i64);
            let sh = rates[best] / sum;
            let raw = if s_n > 1 { ((sh - 1.0 / sf) / (1.0 - 1.0 / sf)).max(0.0) } else { 0.0 };
            let nf = n as f64;
            let st = raw * (nf / (nf + 4.0 * sf));
            if s_n > 1 && raw < LEANS && nf >= EVEN_PICKS * sf {
                evens += 1;
            }
            used += 1;
            sum_strength += st * nf;
            sum_picks += nf;
            if st >= LEANS {
                per[best].0 += 1;
            }
            if st >= MOSTLY {
                per[best].1 += 1;
            }
        }
        top.push(tl);
    }
    let blend = if sum_picks > 0.0 { js::round(100.0 * (1.0 - sum_strength / sum_picks)) } else { 0.0 };
    Special { used, total: l_n * e_n, blend, per, words, evens, top }
}

/// say: a sentence written about experts, said about attention heads or neuron groups when the scan lit those.
pub fn say(rec: &Value, s: &str) -> String {
    let kind = rec.pointer("/brain/kind").and_then(Value::as_str).unwrap_or("");
    let swaps: &[(&str, &str)] = match kind {
        "heads" => &[
            ("Attention, the router, the tuning rows", "The feed-forward layers, the tuning rows"),
            ("attention, the router and the tuning rows", "the feed-forward layers and the tuning rows"),
            ("Not experts", "Other parts"),
            ("not experts", "not attention heads"),
            ("Not an expert", "Not an attention head"),
            ("the router that picks experts", "the router"),
            ("an expert", "an attention head"),
            ("An expert", "An attention head"),
            ("Experts", "Attention heads"),
            ("experts", "attention heads"),
            ("Expert", "Attention head"),
            ("expert", "attention head"),
        ],
        "neurons" => &[
            ("Attention, the router, the tuning rows", "Attention, the tuning rows"),
            ("attention, the router and the tuning rows", "attention and the tuning rows"),
            ("Not experts", "Other parts"),
            ("not experts", "not in the neuron groups"),
            ("Not an expert", "Not a neuron group"),
            ("the router that picks experts", "the router"),
            ("an expert", "a neuron group"),
            ("An expert", "A neuron group"),
            ("Experts", "Neuron groups"),
            ("experts", "neuron groups"),
            ("Expert", "Neuron group"),
            ("expert", "neuron group"),
        ],
        _ => return s.to_string(),
    };
    let mut s = s.to_string();
    for (from, to) in swaps {
        s = crate::agent::jsre::replace(&format!(r"(?<![-\w=.#]){from}(?![-\w=])"), "g", &s, to);
    }
    s
}

/// inWords: what the page says under the picture, so the colours are never the only way to know.
pub fn in_words(rec: &Value, sp: &Special) -> Vec<String> {
    let s_n = rec["skills"].as_array().map_or(0, Vec::len);
    let kind = rec.pointer("/brain/kind").and_then(Value::as_str).unwrap_or("");
    let neurons = kind == "neurons";
    let b = sp.blend;
    let bt = js::num_text(b);
    let mut lines = vec![format!("{} of {} experts were picked at least once; {} never were for these questions.", grouped(sp.used), grouped(sp.total), grouped(sp.total - sp.used))];
    lines.push(if b >= 80.0 {
        if neurons {
            format!("The skills share most of their experts ({bt}% alike), so the colours are faint.")
        } else {
            format!("The skills share most of their experts ({bt}% alike). That's normal: experts split work by word pattern more than by topic, so the colours are faint.")
        }
    } else if b >= 50.0 {
        format!("The skills share a lot of their experts ({bt}% alike), with some that lean to one skill.")
    } else {
        format!("The skills use fairly different experts here ({bt}% alike).")
    });
    for (i, s) in rec["skills"].as_array().into_iter().flatten().enumerate() {
        lines.push(format!(
            "{}, {}: {} experts lean to it, {} of them strongly. {} words read.",
            LETTERS[i % LETTERS.len()],
            js::string(s.get("label")),
            grouped(sp.per[i].0),
            grouped(sp.per[i].1),
            grouped(sp.words[i])
        ));
    }
    if sp.evens > 0 {
        lines.push(format!("{} experts are all-rounders: every skill used them about alike, and often. They have a dashed white outline. A faint expert with no outline was only picked a few times.", grouped(sp.evens)));
    }
    if s_n < 2 {
        lines.push("With one skill there is nothing to compare, so every expert it used gets its colour.".into());
    }
    let e = js::string(rec.pointer("/brain/experts"));
    let u = js::string(rec.pointer("/brain/used"));
    if kind == "heads" {
        let mut out = vec![format!("This scan lights attention heads: the parts of each layer that decide which earlier words to look at. Every layer has {e} of them, and the {u} busiest light up for each word. They are real parts of the brain, so a colour here means that head works hardest for that skill.")];
        out.extend(lines.iter().map(|l| say(rec, l)));
        return out;
    }
    if !neurons {
        return lines;
    }
    let n = js::number(rec.pointer("/brain/neurons"));
    let hidden = if n > 0.0 { format!("{} ", grouped(n as usize)) } else { String::new() };
    let mut out = vec![format!("This brain isn't a mixture-of-experts one, so the scan lights groups of neurons: every layer's {hidden}hidden neurons are cut into {e} equal groups of neighbours, and the {u} busiest light up for each word. The groups are a way of slicing, not parts the brain itself knows about.")];
    out.extend(lines.iter().map(|l| say(rec, l)));
    out
}

/// `dialScale`: 0 to DIAL_MAX in hundredths; 1 when it isn't a number.
fn dial_scale(v: Option<&Value>) -> f64 {
    let n = js::number(v.or(Some(&Value::Null)));
    let n = if v.is_none() { f64::NAN } else { n };
    if n.is_finite() {
        js::round(n.clamp(0.0, DIAL_MAX) * 100.0) / 100.0
    } else {
        1.0
    }
}

/// cleanDials: known kinds, whole numbers in range, one dial for each part (the last wins), nothing left at 1.
pub fn clean_dials(list: &Value, experts: f64, layers: f64) -> Result<Vec<Value>, String> {
    let Some(list) = list.as_array() else { return Err("Dials come as a list.".into()) };
    if list.len() > MAX_DIALS {
        return Err(format!("That's more than {} dials.", grouped(MAX_DIALS)));
    }
    let mut by: Vec<(String, Value)> = vec![];
    for d in list {
        let kind = js::string_or_empty(d.get("kind"));
        let layer = js::number(d.get("layer").or(Some(&Value::Null)));
        let layer = if d.get("layer").is_none() { f64::NAN } else { layer };
        let part = kind == "expert" || kind == "head";
        let index = if part {
            let i = js::number(d.get("index").or(Some(&Value::Null)));
            if d.get("index").is_none() {
                f64::NAN
            } else {
                i
            }
        } else {
            0.0
        };
        if !DIAL_KINDS.contains(&kind.as_str()) {
            return Err("A dial is for an expert, a head, a floor's attention or a floor's feed-forward block.".into());
        }
        if !(layer.is_finite() && layer.fract() == 0.0) || layer < 0.0 || layer >= layers {
            return Err(format!("This brain has floors 1 to {}.", js::num_text(layers)));
        }
        if kind == "expert" && experts == 0.0 {
            return Err("This brain has no experts to dial.".into());
        }
        if !(index.is_finite() && index.fract() == 0.0) || index < 0.0 || (kind == "expert" && index >= experts) || index > 4096.0 {
            return Err(if kind == "expert" { format!("This brain has experts 0 to {}.", js::num_text(experts - 1.0)) } else { "That head number isn't one.".into() });
        }
        let scale = dial_scale(d.get("scale"));
        let key = format!("{kind}:{}:{}", js::num_text(layer), if part { js::num_text(index) } else { "0".into() });
        by.retain(|(k, _)| *k != key);
        if scale != 1.0 {
            by.push((key, json!({ "kind": kind, "layer": js::num(layer), "index": js::num(index), "scale": js::num(scale) })));
        }
    }
    Ok(by.into_iter().map(|(_, v)| v).collect())
}

/// targetsOf: the blocks a training run may change.
fn targets_of(list: &[Value]) -> Vec<Value> {
    list.iter()
        .map(|d| {
            let part = d["kind"] == "expert" || d["kind"] == "head";
            json!({ "kind": d["kind"], "layer": d["layer"], "index": if part { d["index"].clone() } else { json!(0) } })
        })
        .collect()
}

/// cleanKeep: the experts to leave on, a list per layer; None when nothing would be switched off.
pub fn clean_keep(keep: &Value, experts: f64, layers: f64, used: f64) -> Result<Option<Vec<Vec<u64>>>, String> {
    let bad = || "That cut doesn't match this brain's layers.".to_string();
    let list = keep.as_array().filter(|k| k.len() as f64 == layers).ok_or_else(bad)?;
    let min = (if used > 0.0 { used } else { 1.0 }).max(1.0);
    let mut off = 0.0;
    let mut out = vec![];
    for k in list {
        let k = k.as_array().ok_or_else(bad)?;
        let mut ids: Vec<u64> = vec![];
        for x in k {
            if x.is_number() && int_in(js::number(Some(x)), experts) {
                let v = js::number(Some(x)) as u64;
                if !ids.contains(&v) {
                    ids.push(v);
                }
            }
        }
        ids.sort_unstable();
        if (ids.len() as f64) < min {
            return Err(format!("Every layer has to keep at least {} experts on, as many as the brain picks for a word.", js::num_text(min)));
        }
        off += experts - ids.len() as f64;
        out.push(ids);
    }
    Ok(if off != 0.0 { Some(out) } else { None })
}

/// keepBeside: a cut brain's keep list beside its file (bob-keep.json, <name>-keep.json): which of the stock brain's
/// experts each of its experts was. (experts before the cut, layers, file).
pub fn keep_beside(brain: &Value, layers: f64, experts: f64) -> Option<(f64, Value)> {
    let g = js::string_or_empty(brain.get("gguf"));
    if g.is_empty() {
        return None;
    }
    let p = Path::new(&g);
    let dir = p.parent()?;
    let base = p.file_name()?.to_string_lossy().into_owned();
    let stem = regex::Regex::new(r"(?i)\.gguf$").unwrap().replace(&base, "").into_owned();
    let stem = regex::Regex::new(r"(?i)[-.](q\d.*|iq\d.*|f16|bf16|f32)$").unwrap().replace(&stem, "").into_owned();
    let re = regex::Regex::new(r"(?i)(^|-)keep\.json$").unwrap();
    let mut names: Vec<String> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|f| re.is_match(f)).collect();
    names.sort();
    names.sort_by_key(|f| (!f.starts_with(&stem), f != "bob-keep.json"));
    // First a list with as many experts on every layer; else one whose layers kept different numbers, the most of them
    // as many as the file says it has. A layer without experts has no row.
    for (f, uneven) in names.iter().map(|f| (f, false)).chain(names.iter().map(|f| (f, true))) {
        let j = read_json(&dir.join(f));
        let Some(l) = j.get("layers").and_then(Value::as_array) else { continue };
        if uneven && experts != 0.0 && l.iter().map(|k| k.as_array().map_or(0, Vec::len)).max().unwrap_or(0) as f64 != experts {
            continue;
        }
        if layers != 0.0 && l.len() as f64 != layers {
            continue;
        }
        let ok = l.iter().all(|k| {
            (uneven && k.is_null()) || k.as_array().is_some_and(|k| {
                let ints = k.iter().all(|x| x.is_number() && int_in(js::number(Some(x)), f64::INFINITY));
                let mut seen = std::collections::HashSet::new();
                ints && (uneven || experts == 0.0 || k.len() as f64 == experts) && k.iter().all(|x| seen.insert(x.to_string()))
            })
        });
        if !ok {
            continue;
        }
        let eb = js::number(j.get("experts_before"));
        let before = if eb.is_finite() && eb != 0.0 { eb } else { l.iter().flat_map(|k| k.as_array().cloned().unwrap_or_default()).map(|x| js::number(Some(&x))).fold(f64::NEG_INFINITY, f64::max) + 1.0 };
        return Some((before, j["layers"].clone()));
    }
    None
}

/// listRecordings: a brain's scans, newest first.
pub fn list_recordings(cfg: &Value, brain: &Value) -> Vec<Value> {
    let dir = brain_dir(cfg, brain);
    let mut out: Vec<Value> = vec![];
    for f in dir_names(&dir) {
        if !f.ends_with(".json") || f.starts_with("targets-") {
            continue;
        }
        let j = read_json(&dir.join(&f));
        if j.get("format") != Some(&json!(FORMAT)) {
            continue;
        }
        let clips = j.get("clips").and_then(Value::as_array).cloned().unwrap_or_default();
        let words: usize = clips.iter().map(|c| c.get("e").and_then(Value::as_array).map_or(0, Vec::len)).sum();
        let at = js::number(j.get("at"));
        let or_empty = |k: &str| if truthy(j.get(k)) { j[k].clone() } else { json!("") };
        out.push(json!({
            "id": f.strip_suffix(".json").unwrap_or(&f), "name": or_empty("name"), "when": or_empty("when"), "at": js::num(if at.is_nan() { 0.0 } else { at }),
            "skills": j.get("skills").and_then(Value::as_array).into_iter().flatten().map(|s| s.get("label").cloned().unwrap_or(Value::Null)).collect::<Vec<_>>(),
            "clips": clips.len(), "words": words, "saw": or_empty("saw"),
        }));
    }
    out.sort_by(|a, b| js::number(b.get("at")).partial_cmp(&js::number(a.get("at"))).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// readRecording: one scan, cleaned, with its keep list, parts, dials and the scan it was made from.
pub fn read_recording(b: &Brain, c: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    let brain = brain_by(b, &cfg, get(c, "brain")).ok_or("Pick a brain first.")?;
    let j = read_json(&rec_file(&cfg, &brain, get(c, "id")));
    if !truthy(Some(&j)) {
        return Err("That recording isn't here any more.".into());
    }
    let kind = js::at(&j, &["brain", "kind"]);
    let experts_kind = kind == Some(&json!("experts")) || !truthy(kind);
    let n = |k: &str| {
        let v = js::number(js::at(&j, &["brain", k]));
        if v.is_nan() {
            0.0
        } else {
            v
        }
    };
    let dials = match js::at(&j, &["dials", "list"]) {
        Some(l) if l.as_array().is_some_and(|a| !a.is_empty()) => clean_dials(l, if experts_kind { n("experts") } else { 0.0 }, n("layers")).ok(),
        _ => None,
    };
    let from_v = [js::at(&j, &["dials", "from"]), js::at(&j, &["cut", "from"])].into_iter().find(|v| truthy(*v)).flatten();
    let from = from_v.map(|v| js::slice(&js::string(Some(v)), 80)).unwrap_or_default();
    let keep = if experts_kind { keep_beside(&brain, n("layers"), n("experts")) } else { None };
    let mut out = clean_recording(&j)?;
    if let Some((e, l)) = keep {
        out["keep"] = json!({ "experts": js::num(e), "layers": l });
    }
    out["parts"] = if truthy(j.get("parts")) { j["parts"].clone() } else { Value::Null };
    out["saw"] = if truthy(j.get("saw")) { j["saw"].clone() } else { json!("") };
    if truthy(js::at(&j, &["cut", "off"])) {
        let off = js::number(js::at(&j, &["cut", "off"]));
        out["cut"] = json!({ "off": js::num(if off.is_nan() { 0.0 } else { off }) });
    }
    if let Some(d) = dials.filter(|d| !d.is_empty()) {
        out["dials"] = Value::Array(d);
    }
    if !from.is_empty() {
        out["from"] = json!(from);
    }
    Ok(out)
}

/// watchView with a brain picked: its recordings and whether it can be scanned here.
pub fn watch_view(b: &Brain, c: &Value) -> Value {
    let cfg = b.cfg();
    let mut v = crate::lab_view::get_watch(b, &crate::Call::get("/api/lab/watch")).body;
    let Some(brain) = brain_by(b, &cfg, get(c, "brain")) else { return v };
    let f = facts(&brain);
    let be = brain_engine(&cfg, &b.machine);
    let probe = if be.found { trace_built(&be.path) } else { None };
    let layers = fnum(&f, "layers");
    let trace_ok = b.lab.peek_trace_ok().or(probe.map(|p| p.0));
    let live = if layers == 0.0 {
        json!({ "ok": false, "why": format!("Bob can't read how {} is built, so there's nothing to scan.", js::string(brain.get("name"))) })
    } else if !be.found {
        json!({ "ok": false, "why": NO_ENGINE })
    } else if trace_ok == Some(false) {
        json!({ "ok": false, "why": NO_TRACE })
    } else {
        json!({ "ok": true, "why": "" })
    };
    v["brain"] = brain["id"].clone();
    v["headsOk"] = probe.map_or(Value::Null, |p| json!(p.1));
    v["experts"] = js::num(fnum(&f, "experts"));
    v["layers"] = js::num(layers);
    v["live"] = live;
    v["recordings"] = Value::Array(list_recordings(&cfg, &brain));
    v
}

/// saveTargets: "Use these for training", a list of blocks a training run may change, beside the brain's scans.
pub fn save_targets(b: &Brain, c: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    let brain = brain_by(b, &cfg, get(c, "brain")).ok_or("Pick a brain first.")?;
    let f = facts(&brain);
    let layers = fnum(&f, "layers");
    if layers == 0.0 {
        return Err(format!("Bob can't read how {} is built.", js::string(brain.get("name"))));
    }
    let why = js::str_in(get(c, "why"), &["skill", "dials", "moved"]).ok_or("Say where the blocks came from: a skill, the dials, or what moved.")?;
    let experts = fnum(&f, "experts");
    let raw: Vec<Value> = get(c, "targets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|t| {
            let mut o = js::spread(Some(t));
            o.insert("scale".into(), json!(0));
            Value::Object(o)
        })
        .collect();
    let list = targets_of(&clean_dials(&Value::Array(raw), experts, layers)?);
    if list.is_empty() {
        return Err("There are no blocks in that list.".into());
    }
    let at = crate::lab_play::now();
    let id = format!("targets-{}", crate::helpers::base36(at as u64));
    let label = one_line(get(c, "label"), 120);
    let name = if label.is_empty() { format!("{} blocks", list.len()) } else { label };
    let kind = match get(c, "kind").and_then(Value::as_str) {
        Some(k @ ("experts" | "heads" | "neurons")) => k,
        _ if experts != 0.0 => "experts",
        _ => "neurons",
    };
    let from = js::string_or_empty(get(c, "from"));
    let mut rec = json!({
        "format": TARGET_FORMAT, "version": 1, "brain": { "name": brain["name"], "experts": js::num(experts), "layers": js::num(layers), "kind": kind },
        "from": js::slice(&slug_of(Some(&json!(from))), 80), "why": why,
    });
    if truthy(get(c, "skill")) {
        rec["skill"] = json!(js::slice(&js::string(get(c, "skill")), 40));
    }
    rec["label"] = json!(name);
    rec["at"] = js::num(at);
    let count = list.len();
    rec["targets"] = Value::Array(list);
    save(&brain_dir(&cfg, &brain).join(format!("{id}.json")), &rec)?;
    Ok(json!({ "id": id, "count": count, "label": name }))
}

/// deleteRecording.
pub fn delete_recording(b: &Brain, c: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    let brain = brain_by(b, &cfg, get(c, "brain")).ok_or("Pick a brain first.")?;
    let f = rec_file(&cfg, &brain, get(c, "id"));
    if !js::exists(&f) {
        return Err("That recording isn't here any more.".into());
    }
    let _ = std::fs::remove_file(&f);
    Ok(json!({ "deleted": true }))
}

// ---------------------------------------------------------------- a scan (lab-watch.js startWatch)

/// pickSkills: the ticked skills of the Lab's set (or the usual ones), and one of the person's own.
fn pick_skills(c: &Value) -> Vec<(String, String, Vec<String>)> {
    let per = js::number(get(c, "per"));
    let n = PER_CHOICES.iter().copied().find(|p| *p as f64 == per).unwrap_or(PER_DEFAULT);
    let want: Option<Vec<String>> = get(c, "skills").and_then(Value::as_array).filter(|a| !a.is_empty()).map(|a| a.iter().map(|x| js::string(Some(x))).collect());
    let mut out: Vec<(String, String, Vec<String>)> = skills_table()
        .iter()
        .filter(|s| match &want {
            Some(w) => w.contains(&js::string(s.get("id"))),
            None => s.get("extra") != Some(&json!(true)),
        })
        .map(|s| (js::string(s.get("id")), js::string(s.get("label")), s["questions"].as_array().into_iter().flatten().take(n).map(|q| js::string(Some(q))).collect()))
        .collect();
    let own = get(c, "own");
    let name = one_line(own.and_then(|o| o.get("name")), 40);
    let qs: Vec<String> = match own.and_then(|o| o.get("questions")) {
        Some(Value::Array(a)) => a.iter().map(|q| one_line(Some(q), 300)).collect(),
        other => js::string_or_empty(other).split('\n').map(|q| one_line(Some(&json!(q)), 300)).collect(),
    };
    let mut mine: Vec<String> = vec![];
    for q in qs.into_iter().filter(|q| !q.is_empty()) {
        if !mine.contains(&q) {
            mine.push(q);
        }
    }
    mine.truncate(OWN_MAX);
    if !name.is_empty() && !mine.is_empty() {
        out.push(("own".into(), name, mine));
    }
    out
}

/// What one traced answer gave (askTraced with readTrace's read and shape).
struct Got {
    answer: String,
    read: Option<Value>,
    shape: Value,
    trace: Value,
    tokens: Vec<Value>,
}

/// askTraced: one question on Brain Engine with the trace on (heads: attention heads instead), whole.
fn ask_traced(port: u16, question: &str, stop: &crate::lab_cut::Signal, max_words: u64, think: bool, heads: bool) -> Result<Got, String> {
    let t = plain_request(port, "POST", "/apply-template", Some(&json!({ "messages": [{ "role": "user", "content": question }], "chat_template_kwargs": { "enable_thinking": think } })), Duration::from_secs(30));
    let prompt = t.filter(|(s, _)| (200..300).contains(s)).and_then(|(_, b)| serde_json::from_str::<Value>(&b).ok()).and_then(|j| get(&j, "prompt").filter(|p| truthy(Some(p))).map(|p| js::string(Some(p))));
    let prompt = prompt.unwrap_or_else(|| format!("<|im_start|>user\n{question}<|im_end|>\n<|im_start|>assistant\n"));
    let mut req = json!({ "prompt": prompt, "n_predict": max_words, "temperature": 0, "expert_trace": true });
    if heads {
        req["expert_trace_heads"] = json!(true);
    }
    req["return_tokens"] = json!(true);
    req["cache_prompt"] = json!(false);
    req["stream"] = json!(true);
    let mut content = String::new();
    let mut last: Option<Value> = None;
    let got = stream::events(port, "/completion", &req.to_string(), &Wait::default(), stop.flag(), &mut |line| {
        let Some(data) = line.strip_prefix("data:") else { return Ok(()) };
        let Ok(ev) = serde_json::from_str::<Value>(data.trim()) else { return Ok(()) };
        if let Some(e) = ev.get("error") {
            return Err(Fail::Server(e.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| e.to_string())));
        }
        if let Some(c) = ev.get("content").and_then(Value::as_str) {
            content.push_str(c);
        }
        if ev.get("stop") == Some(&json!(true)) || ["expert_trace", "experts_trace", "experts"].iter().any(|k| ev.get(*k).is_some_and(|v| !v.is_null())) {
            last = Some(ev);
        }
        Ok(())
    });
    if stop.aborted() {
        return Err(crate::lab_cut::STOPPED.into());
    }
    let (status, _) = got.map_err(|f| match f {
        Fail::Stopped => crate::lab_cut::STOPPED.to_string(),
        Fail::Lost(m) | Fail::Server(m) => m,
    })?;
    if status != 200 {
        return Err(format!("Brain Engine answered {status}."));
    }
    let j = last.unwrap_or(Value::Null);
    let raw = ["expert_trace", "experts_trace", "experts"].iter().find_map(|k| get(&j, k).filter(|v| !v.is_null())).cloned().unwrap_or(Value::Null);
    if !truthy(Some(&raw)) {
        return Err(NO_TRACE.into());
    }
    let pieces = match (get(&j, "tokens_text"), get(&j, "tokens")) {
        (Some(Value::Array(a)), _) => a.clone(),
        (_, Some(Value::Array(a))) if a.first().is_some_and(Value::is_object) => a.clone(),
        _ => vec![],
    };
    let answer = crate::lab_play::no_think(&content);
    let Some(rows) = get(&raw, "rows").and_then(Value::as_array) else {
        return Ok(Got { answer, read: None, shape: Value::Null, trace: raw, tokens: pieces });
    };
    let t_of = |r: &Value| match get(r, "t") {
        None | Some(Value::Null) => String::new(),
        Some(t) => js::string(Some(t)),
    };
    let e_of = |r: &Value| get(r, "e").filter(|e| e.is_array()).cloned().unwrap_or(json!([]));
    let acts = rows.iter().all(|r| get(r, "a").is_some_and(Value::is_array));
    let p = js::number(get(&raw, "n_prompt"));
    let p = if p.is_nan() { 0.0 } else { p }.min(rows.len() as f64).max(0.0) as usize;
    let last_t = match get(&raw, "last") {
        None | Some(Value::Null) => String::new(),
        Some(l) => js::string(Some(l)),
    };
    let mut read = json!({ "words": rows.iter().map(t_of).collect::<Vec<_>>(), "e": rows.iter().map(e_of).collect::<Vec<_>>(), "prompt": p, "last": last_t });
    if acts {
        read["a"] = Value::Array(rows.iter().map(|r| r["a"].clone()).collect());
    }
    let n = |k: &str| {
        let v = js::number(get(&raw, k));
        js::num(if v.is_nan() { 0.0 } else { v })
    };
    let kind = match get(&raw, "kind").and_then(Value::as_str) {
        Some(k @ ("neurons" | "heads")) => k,
        _ => "experts",
    };
    let shape = json!({ "kind": kind, "experts": n("n_expert"), "used": n("n_expert_used"), "layers": n("n_layer"), "neurons": n("n_ff") });
    Ok(Got { answer, read: Some(read), shape, trace: Value::Null, tokens: vec![] })
}

/// `Number(v.toPrecision(3))`.
fn three_figures(v: f64) -> f64 {
    format!("{v:.2e}").parse().unwrap_or(v)
}

/// clipOf: one traced answer as a clip of the recording: every word read, the question first, then the answer.
fn clip_of(skill: &str, question: &str, got: &Got, experts: f64, layers: usize) -> Value {
    let (words, e, prompt, last, a): (Vec<String>, Vec<Value>, f64, String, Option<Value>) = match &got.read {
        Some(r) => (
            r["words"].as_array().into_iter().flatten().map(|w| js::string(Some(w))).collect(),
            r["e"].as_array().cloned().unwrap_or_default(),
            js::number(r.get("prompt")),
            js::string(r.get("last")),
            r.get("a").cloned(),
        ),
        None => {
            let rows = got.trace.as_array().cloned().unwrap_or_default();
            let e: Vec<Value> = rows
                .iter()
                .map(|r| match r {
                    Value::Array(_) => r.clone(),
                    _ => [get(r, "layers"), get(r, "experts")].into_iter().find(|v| truthy(*v)).flatten().cloned().unwrap_or(json!([])),
                })
                .collect();
            let words = (0..e.len())
                .map(|i| match got.tokens.get(i) {
                    Some(Value::Object(o)) => o.get("piece").filter(|v| !v.is_null()).or_else(|| o.get("text").filter(|v| !v.is_null())).map(|v| js::string(Some(v))).unwrap_or_else(|| "[object Object]".into()),
                    Some(Value::Null) | None => String::new(),
                    Some(v) => js::string(Some(v)),
                })
                .collect();
            (words, e, 0.0, String::new(), None)
        }
    };
    let clean: Vec<Value> = e
        .iter()
        .map(|row| {
            Value::Array(
                (0..layers)
                    .map(|l| match row.get(l).and_then(Value::as_array) {
                        Some(x) => Value::Array(x.iter().map(|v| js::number(Some(v))).filter(|n| int_in(*n, experts)).map(js::num).collect()),
                        None => json!([]),
                    })
                    .collect(),
            )
        })
        .collect();
    let acts = a.as_ref().and_then(Value::as_array).filter(|a| a.len() == clean.len()).map(|a| {
        Value::Array(
            a.iter()
                .map(|row| {
                    Value::Array(
                        (0..layers)
                            .map(|l| {
                                let v = js::number(row.get(l).or(Some(&Value::Null)));
                                let v = if row.get(l).is_none() { f64::NAN } else { v };
                                js::num(if v.is_finite() && v > 0.0 { three_figures(v) } else { 0.0 })
                            })
                            .collect(),
                    )
                })
                .collect(),
        )
    });
    let p = if prompt.is_nan() { 0.0 } else { prompt }.min(clean.len() as f64).max(0.0);
    let mut clip = json!({
        "skill": skill, "question": question, "answer": js::slice(&got.answer, 4000), "prompt": js::num(p),
        "words": words.iter().take(clean.len()).map(|w| json!(js::slice(w, 80))).collect::<Vec<_>>(), "e": clean, "last": js::slice(&last, 80),
    });
    if let Some(a) = acts {
        clip["a"] = a;
    }
    clip
}

/// partsOf: how much of the brain is experts (or what the scan lights) and how much is everything else, by weights.
fn parts_of(gguf: &str, layers: usize, experts: f64, heads: bool) -> Option<Value> {
    let g = crate::lab_gguf::read_gguf(Path::new(gguf)).ok()?;
    let mut lay = vec![(0.0f64, 0.0f64); layers];
    let (mut attention, mut router, mut norms, mut tables, mut rest, mut outside) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let blk = regex::Regex::new(r"^blk\.(\d+)\.(.+)$").unwrap();
    let head = regex::Regex::new(r"^attn_(q|k|v|output|qkv)\.(weight|bias)$").unwrap();
    let ffn = regex::Regex::new(r"^ffn_(up|gate|down)\.weight$").unwrap();
    for t in &g.tensors {
        let n: f64 = t.dims.iter().map(|d| *d as f64).product();
        match blk.captures(&t.name) {
            Some(m) if m[1].parse::<usize>().is_ok_and(|l| l < layers) => {
                let l: usize = m[1].parse().unwrap();
                let part = &m[2];
                let is_router = part.contains("ffn_gate_inp");
                let lit = if heads { head.is_match(part) } else { !is_router && (if experts != 0.0 { crate::lab_gguf::is_expert_tensor(&t.name) } else { ffn.is_match(part) }) };
                if lit {
                    lay[l].0 += n;
                    continue;
                }
                lay[l].1 += n;
                if is_router {
                    router += n;
                } else if part.contains("norm") {
                    norms += n;
                } else if part.contains("attn") || part.contains("ssm") || part.contains("conv") {
                    attention += n;
                } else {
                    rest += n;
                }
            }
            _ => {
                outside += n;
                if t.name.contains("token_embd") || t.name == "output.weight" {
                    tables += n;
                } else {
                    rest += n;
                }
            }
        }
    }
    Some(json!({
        "layers": lay.iter().map(|(e, o)| json!({ "experts": js::num(*e), "other": js::num(*o) })).collect::<Vec<_>>(),
        "outside": js::num(outside), "kinds": { "attention": js::num(attention), "router": js::num(router), "norms": js::num(norms), "tables": js::num(tables), "rest": js::num(rest) },
    }))
}

/// canStart without the room check (a scan runs on Brain Engine, whatever the card).
fn can_start(b: &Brain, cfg: &Value) -> Result<(), String> {
    if !lab_on(cfg) {
        return Err("The Computer Science Lab is off. Turn it on in Settings, How Bob works, Brains.".into());
    }
    if b.lab.busy() {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    if cfg.get("session") == Some(&json!("light")) {
        return Err("Gaming is on, so the Lab waits. Switch the session to Normal to run it.".into());
    }
    Ok(())
}

/// startWatch: a scan of the picked skills (or again, with experts off or dials set), as a Lab job.
pub fn start_watch(b: &Brain, c: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    can_start(b, &cfg)?;
    let brain = brain_by(b, &cfg, get(c, "brain")).ok_or("Pick a brain to record.")?;
    let bname = js::string(brain.get("name"));
    let f = facts(&brain);
    let layers = fnum(&f, "layers");
    if layers == 0.0 {
        return Err(format!("Bob can't read how {bname} is built, so there's nothing to scan."));
    }
    let experts = fnum(&f, "experts");
    let heads = get(c, "what") == Some(&json!("heads"));
    let plain = experts == 0.0;
    let mut shape: Option<Value> = if plain || heads { None } else { Some(json!({ "kind": "experts", "experts": js::num(experts), "layers": js::num(layers), "used": js::num(fnum(&f, "used")) })) };
    let be = brain_engine(&cfg, &b.machine);
    if !be.found {
        return Err(NO_ENGINE.into());
    }
    if b.lab.peek_trace_ok() == Some(false) {
        return Err(NO_TRACE.into());
    }
    if let Some((ex, hd)) = trace_built(&be.path) {
        if !ex {
            return Err(NO_TRACE.into());
        }
        if heads && !hd {
            return Err(NO_HEADS.into());
        }
    }
    let mut keep: Option<Vec<Vec<u64>>> = None;
    let mut dials: Option<Vec<Value>> = None;
    let mut again_rec: Option<Value> = None;
    if truthy(get(c, "again")) {
        if truthy(get(c, "keep")) && (plain || heads) {
            return Err("Only a mixture-of-experts brain has experts to switch off.".into());
        }
        let again = read_recording(b, &json!({ "brain": brain["id"], "id": c["again"] }))?;
        if let Some(d) = get(c, "dials").filter(|d| d.is_array()) {
            dials = Some(clean_dials(d, if plain || heads { 0.0 } else { experts }, layers)?).filter(|d| !d.is_empty());
        }
        if truthy(get(c, "keep")) {
            keep = clean_keep(&c["keep"], experts, layers, fnum(&f, "used"))?;
        }
        if keep.is_none() && dials.is_none() {
            return Err("Nothing is turned off and every dial is as built, so the scan would be the same.".into());
        }
        if (again.pointer("/brain/kind") == Some(&json!("heads"))) != heads {
            return Err("Scan again the same way the first scan was made (experts or attention heads).".into());
        }
        again_rec = Some(again);
    }
    let skills: Vec<(String, String, Vec<String>)> = match &again_rec {
        Some(a) => a["skills"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| {
                let qs = a["clips"].as_array().into_iter().flatten().filter(|x| x["skill"] == s["id"]).map(|x| js::string(x.get("question"))).collect();
                (js::string(s.get("id")), js::string(s.get("label")), qs)
            })
            .filter(|s: &(String, String, Vec<String>)| !s.2.is_empty())
            .collect(),
        None => pick_skills(c),
    };
    let think = get(c, "think") == Some(&json!(true));
    let off_count: usize = keep.as_ref().map_or(0, |k| k.iter().map(|l| experts as usize - l.len()).sum());
    if skills.is_empty() {
        return Err("Tick at least one skill to ask about.".into());
    }
    if skills.len() > MAX_SKILLS {
        return Err(format!("A scan holds up to {MAX_SKILLS} skills, so each keeps its own colour. Untick {}.", skills.len() - MAX_SKILLS));
    }
    b.lab.free_peek();
    if let Some(ask) = card_check(b, get(c, "unload") == Some(&json!(true))) {
        return Ok(ask);
    }
    let total: usize = skills.iter().map(|s| s.2.len()).sum();
    let mut steps = vec![("load".to_string(), format!("Load {bname} on Brain Engine"))];
    steps.extend(skills.iter().map(|(id, label, qs)| (format!("s-{id}"), format!("Ask about {label} ({} questions)", qs.len()))));
    steps.push(("save".into(), "Work out the colours and save".into()));
    let again_id = get(c, "again").map(|a| js::slice(&js::string(Some(a)), 80)).unwrap_or_default();
    let spec = Spec::new("watch", format!("{NAME}: {bname}"), brain["id"].clone(), brain["name"].clone(), steps);
    let exe = be.path.clone();
    crate::lab_play::run_job(b, &cfg, spec, move |x| {
        let log = page_log(&x.cfg, "watch");
        x.set("load", "running", None);
        let gguf = js::string(brain.get("gguf"));
        let srv = start_server(&exe, &gguf, Serve { ctx: Some(4096), ..Serve::default() }, &child_env(x.b), &x.stop, &log)?;
        let mut clips = vec![];
        if let Some(k) = &keep {
            match plain_request(srv.port, "POST", "/expert-mask", Some(&json!({ "keep": k })), Duration::from_secs(30)) {
                Some((s, _)) if (200..300).contains(&s) => {}
                Some((_, body)) => return Err(format!("Brain Engine wouldn't switch the experts: {}", js::slice(&body, 200))),
                None => return Err("Brain Engine wouldn't switch the experts: fetch failed".into()),
            }
        }
        if let Some(d) = &dials {
            match plain_request(srv.port, "POST", "/dials", Some(&json!({ "dials": d })), Duration::from_secs(30)) {
                Some((s, _)) if (200..300).contains(&s) => {}
                Some((404, _)) => return Err(NO_DIALS.into()),
                Some((_, body)) => {
                    let why = serde_json::from_str::<Value>(&body).ok().and_then(|j| j.pointer("/error/message").filter(|m| truthy(Some(m))).map(|m| js::slice(&js::string(Some(m)), 200))).unwrap_or_default();
                    return Err(format!("Brain Engine wouldn't set the dials{}", if why.is_empty() { ".".to_string() } else { format!(": {why}") }));
                }
                None => return Err("Brain Engine wouldn't set the dials.".into()),
            }
        }
        x.set("load", "done", None);
        let mut done = 0usize;
        for (sid, label, qs) in &skills {
            x.set(&format!("s-{sid}"), "running", None);
            for q in qs {
                let got = match ask_traced(srv.port, q, &x.stop, if think { WATCH_WORDS_THINK } else { WATCH_WORDS }, think, heads) {
                    Ok(g) => g,
                    Err(e) => {
                        if e == NO_TRACE {
                            x.b.lab.set_peek_trace_ok(false);
                        }
                        return Err(e);
                    }
                };
                x.b.lab.set_peek_trace_ok(true);
                if shape.is_none() {
                    let want = if heads { "heads" } else { "neurons" };
                    if got.shape.get("kind") != Some(&json!(want)) || !truthy(got.shape.get("experts")) {
                        return Err(if heads { NO_HEADS.into() } else { NO_TRACE.into() });
                    }
                    shape = Some(json!({ "kind": want, "experts": got.shape["experts"], "layers": js::num(layers), "used": got.shape["used"], "neurons": got.shape["neurons"] }));
                }
                let sh = shape.as_ref().unwrap();
                clips.push(clip_of(sid, q, &got, js::number(sh.get("experts")), layers as usize));
                done += 1;
                x.progress((100.0 * done as f64) / (total as f64 + 1.0), Some(&format!("{label}: question {done} of {total}")));
            }
            x.set(&format!("s-{sid}"), "done", None);
        }
        drop(srv);
        x.set("save", "running", None);
        let at = crate::lab_play::now();
        let id = format!("rec-{}", crate::helpers::base36(at as u64));
        let sh = shape.clone().unwrap_or_default();
        let parts = parts_of(&gguf, layers as usize, experts, heads).unwrap_or(Value::Null);
        let n = skills.len();
        let mut name = format!("{bname}, {}{n} skill{}", if heads { "attention heads, " } else { "" }, if n == 1 { "" } else { "s" });
        if off_count > 0 {
            name.push_str(&format!(", {} experts off", grouped(off_count)));
        }
        if let Some(d) = &dials {
            name.push_str(&format!(", {} dial{}", grouped(d.len()), if d.len() == 1 { "" } else { "s" }));
        }
        let neurons = sh.get("neurons").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!(0));
        let raw = json!({
            "format": FORMAT, "version": 1, "id": id, "name": name, "when": crate::lab_play::day(at), "engine": "Brain Engine",
            "brain": { "name": bname, "experts": sh["experts"], "layers": sh["layers"], "used": sh["used"], "kind": sh["kind"], "neurons": neurons },
            "skills": skills.iter().map(|(i, l, _)| json!({ "id": i, "label": l })).collect::<Vec<_>>(), "clips": clips,
        });
        let rec = clean_recording(&raw)?;
        let saw = in_words(&rec, &specialise(&rec)).into_iter().take(2).collect::<Vec<_>>().join(" ");
        let mut out = rec.clone();
        out["at"] = js::num(at);
        out["parts"] = parts;
        out["saw"] = json!(saw);
        if off_count > 0 {
            out["cut"] = json!({ "off": off_count, "from": again_id });
        }
        if let Some(d) = &dials {
            out["dials"] = json!({ "list": d, "from": again_id });
        }
        save(&rec_file(&x.cfg, &brain, Some(&json!(id))), &out)?;
        for old in list_recordings(&x.cfg, &brain).into_iter().skip(KEEP_RECORDINGS) {
            let _ = std::fs::remove_file(rec_file(&x.cfg, &brain, old.get("id")));
        }
        x.set("save", "done", None);
        Ok(json!({ "watch": { "brain": brain["id"], "id": id, "clips": rec["clips"].as_array().map_or(0, Vec::len) }, "saw": saw }))
    })
}

// ---------------------------------------------------------------- the weight map (lab-weights.js)

fn f16(h: u16) -> f32 {
    let s = ((h >> 15) & 1) as u32;
    let e = ((h >> 10) & 0x1f) as i32;
    let m = (h & 0x3ff) as f32;
    let v = if e == 0 {
        m * 2f32.powi(-24)
    } else if e == 31 {
        if m == 0.0 {
            f32::INFINITY
        } else {
            f32::NAN
        }
    } else {
        (1.0 + m / 1024.0) * 2f32.powi(e - 15)
    };
    if s == 1 {
        -v
    } else {
        v
    }
}

pub(crate) fn hb(b: &[u8], o: usize) -> f32 {
    f16(u16::from_le_bytes([b[o], b[o + 1]]))
}

fn scale_min(j: usize, q: &[u8]) -> (f32, f32) {
    if j < 4 {
        ((q[j] & 63) as f32, (q[j + 4] & 63) as f32)
    } else {
        (((q[j + 4] & 0xF) | ((q[j - 4] >> 6) << 4)) as f32, ((q[j + 4] >> 4) | ((q[j] >> 6) << 4)) as f32)
    }
}

/// UNPACK: (values per block, bytes per block) for the block layouts the map reads.
fn layout(t: u32) -> Option<(usize, usize)> {
    Some(match t {
        0 => (1, 4),
        1 | 30 => (1, 2),
        2 => (32, 18),
        3 => (32, 20),
        6 => (32, 22),
        7 => (32, 24),
        8 => (32, 34),
        10 => (256, 84),
        11 => (256, 110),
        12 => (256, 144),
        13 => (256, 176),
        14 => (256, 210),
        // Lightsmith: IQ4_NL and IQ4_XS too (the heal reads running files; lab_fit_heal.rs).
        20 => (32, 18),
        23 => (256, 136),
        // The small types big mixture-of-experts files use (lab_unpack.rs).
        16 => (256, 66),
        17 => (256, 74),
        18 => (256, 98),
        19 => (256, 50),
        21 => (256, 110),
        22 => (256, 82),
        29 => (256, 56),
        39 => (32, 17),
        41 => (128, 18),
        42 => (64, 18),
        _ => return None,
    })
}

pub(crate) fn type_name(t: u32) -> String {
    match t {
        0 => "F32".into(),
        1 => "F16".into(),
        30 => "BF16".into(),
        2 => "Q4_0".into(),
        3 => "Q4_1".into(),
        6 => "Q5_0".into(),
        7 => "Q5_1".into(),
        8 => "Q8_0".into(),
        10 => "Q2_K".into(),
        11 => "Q3_K".into(),
        12 => "Q4_K".into(),
        13 => "Q5_K".into(),
        14 => "Q6_K".into(),
        20 => "IQ4_NL".into(),
        23 => "IQ4_XS".into(),
        16 => "IQ2_XXS".into(),
        17 => "IQ2_XS".into(),
        18 => "IQ3_XXS".into(),
        19 => "IQ1_S".into(),
        21 => "IQ3_S".into(),
        22 => "IQ2_S".into(),
        29 => "IQ1_M".into(),
        39 => "MXFP4".into(),
        41 => "Q1_0".into(),
        42 => "Q2_0".into(),
        _ => format!("type {t}"),
    }
}

/// IQ4_NL and IQ4_XS: the 16 values a 4-bit number stands for.
const IQ4: [f32; 16] = [-127.0, -104.0, -83.0, -65.0, -49.0, -35.0, -22.0, -10.0, 1.0, 13.0, 25.0, 38.0, 53.0, 69.0, 89.0, 113.0];

/// One block's numbers into y[a..].
fn unpack_block(t: u32, b: &[u8], o: usize, y: &mut [f32], a: usize) {
    match t {
        20 => {
            let d = hb(b, o);
            for (j, q) in b[o + 2..o + 18].iter().enumerate() {
                y[a + j] = d * IQ4[(q & 0xF) as usize];
                y[a + j + 16] = d * IQ4[(q >> 4) as usize];
            }
        }
        // Eight runs of 32: a 6-bit scale each (4 low bits, then 2 high bits), then the numbers as IQ4_NL.
        23 => {
            let (d, high) = (hb(b, o), u16::from_le_bytes([b[o + 2], b[o + 3]]));
            for i in 0..8 {
                let low = (b[o + 4 + i / 2] >> (4 * (i % 2))) & 0xF;
                let scale = d * ((low as u16 | (((high >> (2 * i)) & 3) << 4)) as f32 - 32.0);
                for (j, q) in b[o + 8 + i * 16..o + 24 + i * 16].iter().enumerate() {
                    y[a + i * 32 + j] = scale * IQ4[(q & 0xF) as usize];
                    y[a + i * 32 + j + 16] = scale * IQ4[(q >> 4) as usize];
                }
            }
        }
        0 => y[a] = f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]),
        1 => y[a] = hb(b, o),
        30 => y[a] = f32::from_bits((u16::from_le_bytes([b[o], b[o + 1]]) as u32) << 16),
        2 => {
            let d = hb(b, o);
            for j in 0..16 {
                let q = b[o + 2 + j];
                y[a + j] = ((q & 0xF) as f32 - 8.0) * d;
                y[a + j + 16] = ((q >> 4) as f32 - 8.0) * d;
            }
        }
        3 => {
            let (d, m) = (hb(b, o), hb(b, o + 2));
            for j in 0..16 {
                let q = b[o + 4 + j];
                y[a + j] = (q & 0xF) as f32 * d + m;
                y[a + j + 16] = (q >> 4) as f32 * d + m;
            }
        }
        6 => {
            let d = hb(b, o);
            let qh = u32::from_le_bytes([b[o + 2], b[o + 3], b[o + 4], b[o + 5]]);
            for j in 0..16 {
                let q = b[o + 6 + j] as u32;
                y[a + j] = (((q & 0xF) | (((qh >> j) << 4) & 0x10)) as f32 - 16.0) * d;
                y[a + j + 16] = (((q >> 4) | ((qh >> (j + 12)) & 0x10)) as f32 - 16.0) * d;
            }
        }
        7 => {
            let (d, m) = (hb(b, o), hb(b, o + 2));
            let qh = u32::from_le_bytes([b[o + 4], b[o + 5], b[o + 6], b[o + 7]]);
            for j in 0..16 {
                let q = b[o + 8 + j] as u32;
                y[a + j] = ((q & 0xF) | (((qh >> j) << 4) & 0x10)) as f32 * d + m;
                y[a + j + 16] = ((q >> 4) | ((qh >> (j + 12)) & 0x10)) as f32 * d + m;
            }
        }
        8 => {
            let d = hb(b, o);
            for j in 0..32 {
                y[a + j] = (b[o + 2 + j] as i8) as f32 * d;
            }
        }
        10 => {
            let (d, dmin) = (hb(b, o + 80), hb(b, o + 82));
            let (mut is, mut q, mut a) = (0usize, o + 16, a);
            for _ in (0..256).step_by(128) {
                for shift in (0..8).step_by(2) {
                    let sc = b[o + is];
                    is += 1;
                    let (dl, ml) = (d * (sc & 0xF) as f32, dmin * (sc >> 4) as f32);
                    for l in 0..16 {
                        y[a] = dl * ((b[q + l] >> shift) & 3) as f32 - ml;
                        a += 1;
                    }
                    let sc = b[o + is];
                    is += 1;
                    let (dl, ml) = (d * (sc & 0xF) as f32, dmin * (sc >> 4) as f32);
                    for l in 0..16 {
                        y[a] = dl * ((b[q + l + 16] >> shift) & 3) as f32 - ml;
                        a += 1;
                    }
                }
                q += 32;
            }
        }
        11 => {
            let d = hb(b, o + 108);
            let s = &b[o + 96..o + 108];
            let mut sc = [0i8; 16];
            for (k, v) in sc.iter_mut().enumerate() {
                let (gq, i) = (k >> 2, k & 3);
                let lo = match gq {
                    0 => s[i] & 0xF,
                    1 => s[4 + i] & 0xF,
                    2 => s[i] >> 4,
                    _ => s[4 + i] >> 4,
                };
                *v = ((lo | (((s[8 + i] >> (2 * gq)) & 3) << 4)) as i32 - 32) as i8;
            }
            let (mut is, mut q, mut m, mut a) = (0usize, o + 32, 1u8, a);
            for _ in (0..256).step_by(128) {
                for shift in (0..8).step_by(2) {
                    let dl = d * sc[is] as f32;
                    is += 1;
                    for l in 0..16 {
                        y[a] = dl * (((b[q + l] >> shift) & 3) as f32 - if b[o + l] & m != 0 { 0.0 } else { 4.0 });
                        a += 1;
                    }
                    let dl = d * sc[is] as f32;
                    is += 1;
                    for l in 0..16 {
                        y[a] = dl * (((b[q + l + 16] >> shift) & 3) as f32 - if b[o + l + 16] & m != 0 { 0.0 } else { 4.0 });
                        a += 1;
                    }
                    m = m.wrapping_shl(1);
                }
                q += 32;
            }
        }
        12 => {
            let (d, dmin) = (hb(b, o), hb(b, o + 2));
            let s = &b[o + 4..o + 16];
            let (mut q, mut is, mut a) = (o + 16, 0usize, a);
            for _ in (0..256).step_by(64) {
                let ((s1, m1), (s2, m2)) = (scale_min(is, s), scale_min(is + 1, s));
                for l in 0..32 {
                    y[a + l] = d * s1 * (b[q + l] & 0xF) as f32 - dmin * m1;
                    y[a + 32 + l] = d * s2 * (b[q + l] >> 4) as f32 - dmin * m2;
                }
                a += 64;
                q += 32;
                is += 2;
            }
        }
        13 => {
            let (d, dmin) = (hb(b, o), hb(b, o + 2));
            let s = &b[o + 4..o + 16];
            let qh = o + 16;
            let (mut q, mut is, mut u1, mut u2, mut a) = (o + 48, 0usize, 1u8, 2u8, a);
            for _ in (0..256).step_by(64) {
                let ((s1, m1), (s2, m2)) = (scale_min(is, s), scale_min(is + 1, s));
                for l in 0..32 {
                    y[a + l] = d * s1 * ((b[q + l] & 0xF) as f32 + if b[qh + l] & u1 != 0 { 16.0 } else { 0.0 }) - dmin * m1;
                    y[a + 32 + l] = d * s2 * ((b[q + l] >> 4) as f32 + if b[qh + l] & u2 != 0 { 16.0 } else { 0.0 }) - dmin * m2;
                }
                a += 64;
                q += 32;
                is += 2;
                u1 = u1.wrapping_shl(2);
                u2 = u2.wrapping_shl(2);
            }
        }
        14 => {
            let d = hb(b, o + 208);
            let (mut ql, mut qh, mut sc, mut a) = (o, o + 128, o + 192, a);
            for _ in (0..256).step_by(128) {
                for l in 0..32 {
                    let is = l >> 4;
                    let h = b[qh + l];
                    let s = |k: usize| (b[sc + is + k] as i8) as f32;
                    y[a + l] = d * s(0) * (((b[ql + l] & 0xF) | ((h & 3) << 4)) as f32 - 32.0);
                    y[a + l + 32] = d * s(2) * (((b[ql + l + 32] & 0xF) | (((h >> 2) & 3) << 4)) as f32 - 32.0);
                    y[a + l + 64] = d * s(4) * (((b[ql + l] >> 4) | (((h >> 4) & 3) << 4)) as f32 - 32.0);
                    y[a + l + 96] = d * s(6) * (((b[ql + l + 32] >> 4) | (((h >> 6) & 3) << 4)) as f32 - 32.0);
                }
                a += 128;
                ql += 64;
                qh += 32;
                sc += 8;
            }
        }
        _ => crate::lab_unpack::unpack(t, &b[o..], &mut y[a..]),
    }
}

/// The bytes of `n` values stored as `t`: None for a kind that can't be read, or not whole blocks.
pub(crate) fn packed_bytes(t: u32, n: usize) -> Option<usize> {
    layout(t).filter(|(per, _)| n > 0 && n % per == 0).map(|(per, bytes)| n / per * bytes)
}

/// unpackRow: one row's numbers from its bytes.
pub fn unpack_row(buf: &[u8], t: u32, n: usize) -> Vec<f32> {
    let Some((per, bytes)) = layout(t) else { return vec![] };
    let mut out = vec![0f32; n + per];
    let (mut i, mut o) = (0, 0);
    while i < n {
        unpack_block(t, buf, o, &mut out, i);
        i += per;
        o += bytes;
    }
    out.truncate(n);
    out
}

/// sampleRows: ROWS rows of a matrix, evenly spread, the same in every brain of that shape.
pub(crate) fn sample_rows(from: usize, count: usize) -> Vec<usize> {
    let k = ROWS.min(count);
    (0..k).map(|i| from + (((i as f64 + 0.5) * count as f64) / k as f64).floor() as usize).collect()
}

#[derive(Clone)]
struct Part {
    /// The tensor's place in the file's list (lab_maps.rs `Weights`).
    at: usize,
    t: crate::lab_gguf::Tensor,
    rows: Vec<usize>,
}

/// planOf: what to read for each block, per floor. A floor may have fewer experts than `experts` (a cut that kept a
/// different number on each layer); its missing ones have nothing to read.
fn plan_of(g: &crate::lab_maps::Weights, layers: usize, experts: usize, kind: &str) -> Vec<Vec<Vec<Part>>> {
    let re = regex::Regex::new(r"^blk\.(\d+)\.(ffn_(gate|up|down)_exps|ffn_(gate|up))\.weight$").unwrap();
    let mut plan: Vec<Vec<Vec<Part>>> = vec![vec![vec![]; experts]; layers];
    // Floors in the order Node's Map first meets them.
    let mut floors: Vec<(usize, Vec<(usize, &crate::lab_gguf::Tensor)>, Vec<(usize, &crate::lab_gguf::Tensor)>)> = vec![];
    for (at, t) in g.tensors().enumerate() {
        let Some(m) = re.captures(&t.name) else { continue };
        let l: usize = m[1].parse().unwrap_or(usize::MAX);
        let i = match floors.iter().position(|f| f.0 == l) {
            Some(i) => i,
            None => {
                floors.push((l, vec![], vec![]));
                floors.len() - 1
            }
        };
        if m[2].ends_with("_exps") {
            floors[i].1.push((at, t));
        } else {
            floors[i].2.push((at, t));
        }
    }
    for (l, ex, dense) in floors {
        if l >= layers {
            continue;
        }
        if kind == "experts" {
            for (at, t) in ex {
                let rows_per = t.dims.get(1).copied().unwrap_or(0) as usize;
                let own = t.dims.get(2).copied().unwrap_or(0) as usize;
                if own > experts {
                    continue;
                }
                for e in 0..own {
                    plan[l][e].push(Part { at, t: t.clone(), rows: sample_rows(e * rows_per, rows_per) });
                }
            }
        } else {
            for (at, t) in dense {
                let n = t.dims.get(1).copied().unwrap_or(0) as usize;
                for e in 0..experts {
                    let (b0, en) = ((e * n) / experts, ((e + 1) * n) / experts);
                    if en > b0 {
                        plan[l][e].push(Part { at, t: t.clone(), rows: sample_rows(b0, en - b0) });
                    }
                }
            }
        }
    }
    plan
}

pub(crate) fn row_bytes(t: &crate::lab_gguf::Tensor) -> usize {
    layout(t.kind).map_or(0, |(per, bytes)| (t.dims[0] as usize / per) * bytes)
}

fn unread(plan: &[Vec<Vec<Part>>]) -> Vec<u32> {
    let mut bad = vec![];
    for fl in plan {
        for v in fl {
            for p in v {
                let ok = layout(p.t.kind).is_some_and(|(per, _)| p.t.dims[0] as usize % per == 0);
                if !ok && !bad.contains(&p.t.kind) {
                    bad.push(p.t.kind);
                }
            }
        }
    }
    bad
}

/// weightMap: how strong each block's weights are (root mean square of the rows read).
fn weight_map(file: &str, layers: usize, experts: usize, kind: &str) -> Result<Value, String> {
    let mut g = crate::lab_maps::Weights::open(Path::new(file))?;
    let plan = plan_of(&g, layers, experts, kind);
    let bad = unread(&plan);
    if !bad.is_empty() {
        return Err(format!("This brain's file keeps some weights in a way the map can't read yet ({}). F16, BF16 and every packed type from Q8_0 to IQ1_S work.", bad.iter().map(|t| type_name(*t)).collect::<Vec<_>>().join(", ")));
    }
    if !plan.iter().any(|fl| fl.iter().any(|v| !v.is_empty())) {
        return Err("Bob couldn't find the expert or neuron weights in this brain's file.".into());
    }
    let mut read = 0usize;
    let mut out = vec![];
    for fl in &plan {
        let mut row_out = vec![];
        for parts in fl {
            let (mut s, mut n) = (0f64, 0usize);
            for p in parts {
                for r in &p.rows {
                    let y = g.row(p.at, *r)?;
                    s += y.iter().map(|v| (*v as f64) * (*v as f64)).sum::<f64>();
                    n += y.len();
                    read += 1;
                }
            }
            row_out.push(js::num(if n > 0 { (s / n as f64).sqrt() } else { 0.0 }));
        }
        out.push(Value::Array(row_out));
    }
    Ok(json!({ "format": WEIGHTS_FORMAT, "kind": "weights", "layers": out, "read": read }))
}

/// changeMap: how much each block of `file` differs from `base`, as a share of the base's own strength.
fn change_map(file: &str, base: &str, layers: usize, experts: usize, kind: &str, keep: Option<(f64, Value)>) -> Result<Value, String> {
    let mut ga = crate::lab_maps::Weights::open(Path::new(file))?;
    let mut gb = crate::lab_maps::Weights::open(Path::new(base))?;
    let pa = plan_of(&ga, layers, experts, kind);
    let pb = plan_of(&gb, layers, keep.as_ref().map_or(experts, |k| k.0 as usize), kind);
    let mut bad = unread(&pa);
    for t in unread(&pb) {
        if !bad.contains(&t) {
            bad.push(t);
        }
    }
    if !bad.is_empty() {
        return Err(format!("One of these files keeps some weights in a way the map can't read yet ({}). F16, BF16 and every packed type from Q8_0 to IQ1_S work.", bad.iter().map(|t| type_name(*t)).collect::<Vec<_>>().join(", ")));
    }
    // The cutters write the experts they keep in number order, whatever order the list has.
    let sorted: Vec<Vec<usize>> = keep.as_ref().map(|k| crate::lab_maps::keep_rows(&k.1)).unwrap_or_default();
    let (mut read, mut matched) = (0usize, 0usize);
    let mut out = vec![];
    for (l, fl) in pa.iter().enumerate() {
        let mut row_out = vec![];
        for (e, parts) in fl.iter().enumerate() {
            let be = match &keep {
                Some(_) => sorted.get(l).and_then(|r| r.get(e)).copied(),
                None => Some(e),
            };
            let Some(other) = be.and_then(|be| pb.get(l).and_then(|r| r.get(be))) else {
                row_out.push(Value::Null);
                continue;
            };
            let (mut dd, mut ss) = (0f64, 0f64);
            for p in parts {
                let Some(q) = other.iter().find(|x| x.t.name == p.t.name) else { continue };
                if q.t.dims[0] != p.t.dims[0] || q.rows.len() != p.rows.len() {
                    continue;
                }
                for i in 0..p.rows.len() {
                    let ya = ga.row(p.at, p.rows[i])?;
                    let yb = gb.row(q.at, q.rows[i])?;
                    for j in 0..ya.len() {
                        let x = (ya[j] - yb[j]) as f64;
                        dd += x * x;
                        ss += (yb[j] as f64) * (yb[j] as f64);
                    }
                    read += 2;
                }
            }
            if ss == 0.0 {
                row_out.push(Value::Null);
                continue;
            }
            matched += 1;
            row_out.push(js::num((dd / ss).sqrt()));
        }
        out.push(Value::Array(row_out));
    }
    if matched == 0 {
        return Err("These two brains aren't built alike, so there's nothing to compare. Pick the brain this one was made from.".into());
    }
    Ok(json!({ "format": WEIGHTS_FORMAT, "kind": "change", "layers": out, "read": read }))
}

/// shade: the map as 0..1 for colouring, per floor for strength and across the brain for change, 2% clipped.
pub fn shade(map: &Value) -> Value {
    let per = map["kind"] == "weights";
    let clip = |vals: Vec<f64>| -> (f64, f64) {
        let mut v: Vec<f64> = vals.into_iter().filter(|x| x.is_finite()).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        if v.is_empty() {
            return (0.0, 1.0);
        }
        let lo = v[(v.len() as f64 * 0.02).floor() as usize];
        let hi = v[(v.len() - 1).min((v.len() as f64 * 0.98).floor() as usize)];
        (lo, if hi > lo { hi } else { lo + 1e-9 })
    };
    let nums = |fl: &Value| fl.as_array().into_iter().flatten().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect::<Vec<_>>();
    let layers = map["layers"].as_array().cloned().unwrap_or_default();
    let all = if per { None } else { Some(clip(layers.iter().flat_map(nums).collect())) };
    Value::Array(
        layers
            .iter()
            .map(|fl| {
                let (lo, hi) = all.unwrap_or_else(|| clip(nums(fl)));
                Value::Array(nums(fl).into_iter().map(|x| if x.is_finite() { js::num(((x - lo) / (hi - lo)).clamp(0.0, 1.0)) } else { Value::Null }).collect())
            })
            .collect(),
    )
}

fn weight_busy() -> &'static std::sync::Mutex<std::collections::HashSet<PathBuf>> {
    static B: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> = std::sync::OnceLock::new();
    B.get_or_init(Default::default)
}

/// weightsFor: the weight map (or the difference map against another brain), kept beside the scans.
pub fn weights_for(b: &Brain, c: &Value) -> Result<Value, String> {
    let cfg = b.cfg();
    let t0 = js::now_ms();
    let brain = brain_by(b, &cfg, get(c, "brain")).filter(|x| truthy(x.get("gguf"))).ok_or("This scan's brain isn't in the Lab here, so Bob can't read its weights. Open the scan from the Lab on the Bob that has the brain.")?;
    let kind = js::string_or_empty(get(c, "kind"));
    let kind = if kind.is_empty() { "experts".to_string() } else { kind };
    if kind == "heads" {
        return Err("The weight map colours experts and neuron groups. Open an expert or neuron scan of this brain for it.".into());
    }
    let skind = if kind == "neurons" { "neurons" } else { "experts" };
    let num = |k: &str| {
        let n = js::number(get(c, k));
        if n.is_finite() {
            n
        } else {
            0.0
        }
    };
    let (experts, layers) = (num("experts"), num("layers"));
    if experts == 0.0 || layers == 0.0 {
        return Err("This scan doesn't say how the brain is built.".into());
    }
    let vs = js::string_or_empty(get(c, "vs"));
    let other = if vs.is_empty() { None } else { brain_by(b, &cfg, Some(&json!(vs))) };
    if !vs.is_empty() && !other.as_ref().is_some_and(|o| truthy(o.get("gguf"))) {
        return Err("Pick the brain to compare with from the list.".into());
    }
    if other.as_ref().is_some_and(|o| o["id"] == brain["id"]) {
        return Err("Pick a different brain to compare with: a brain is always the same as itself.".into());
    }
    let stamp = |f: &str| -> String {
        std::fs::metadata(f)
            .map(|m| {
                let ms = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0.0, |d| d.as_secs_f64() * 1000.0);
                format!("{}:{}", m.len(), js::num_text(js::round(ms)))
            })
            .unwrap_or_default()
    };
    let gguf = js::string(brain.get("gguf"));
    let file = brain_dir(&cfg, &brain).join(format!("weightmap-{}-{skind}.json", other.as_ref().map_or("self".to_string(), |o| slug_of(o.get("id")))));
    let key = format!("{}|{}|{}x{}", stamp(&gguf), other.as_ref().map_or(String::new(), |o| stamp(&js::string(o.get("gguf")))), js::num_text(experts), js::num_text(layers));
    let hit = read_json(&file);
    let mut map = if hit.get("format") == Some(&json!(WEIGHTS_FORMAT)) && hit.get("key") == Some(&json!(key)) { Some(hit) } else { None };
    if map.is_none() {
        if !weight_busy().lock().unwrap_or_else(|e| e.into_inner()).insert(file.clone()) {
            return Err("Bob is already reading these weights. Give it a moment and try again.".into());
        }
        let made = (|| -> Result<Value, String> {
            match &other {
                None => weight_map(&gguf, layers as usize, experts as usize, skind),
                Some(o) => {
                    let mut keep = None;
                    if skind == "experts" {
                        let fo = facts(o);
                        let oe = fnum(&fo, "experts");
                        if oe != 0.0 && oe != experts {
                            let k = keep_beside(&brain, layers, experts).filter(|k| k.0 == oe);
                            if k.is_none() {
                                return Err(format!(
                                    "{} has {} experts on a floor and {} has {}, and there's no keep list beside {} saying which of them it kept. Pick the brain it was made from, or put its keep list beside it.",
                                    js::string(brain.get("name")), js::num_text(experts), js::string(o.get("name")), js::num_text(oe), js::string(brain.get("name"))
                                ));
                            }
                            keep = k;
                        }
                    }
                    change_map(&gguf, &js::string(o.get("gguf")), layers as usize, experts as usize, skind, keep)
                }
            }
        })();
        weight_busy().lock().unwrap_or_else(|e| e.into_inner()).remove(&file);
        let mut m = made?;
        m["key"] = json!(key);
        let _ = save(&file, &m);
        map = Some(m);
    }
    let map = map.unwrap_or_default();
    Ok(json!({ "kind": map["kind"], "vals": shade(&map), "raw": map["layers"], "vs": other.map_or(json!(""), |o| o["name"].clone()), "ms": js::num(js::round(js::now_ms() - t0)) }))
}

// ---------------------------------------------------------------- the route

/// The POST half of watchRoute (lab-pages.js has checked the Lab is on and read the body): reading from this Bob's own
/// pages; scanning, saving blocks, the weight map and deleting only on this computer.
pub fn post(b: &Brain, what: &str, c: &Value, local: bool) -> Option<Result<Value, (u16, String)>> {
    let r = match what {
        "view" => Ok(watch_view(b, c)),
        "read" => read_recording(b, c),
        _ if !local => return Some(Err((403, "Lab jobs can only be started on this replicant matrix itself for now.".into()))),
        "start" => start_watch(b, c),
        "targets" => save_targets(b, c),
        "weights" => weights_for(b, c),
        "delete" => delete_recording(b, c),
        _ => return None,
    };
    Some(r.map_err(|e| (400, e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dials_keeps_and_rows() {
        let d = clean_dials(&json!([{ "kind": "expert", "layer": 0, "index": 2, "scale": 0.5 }, { "kind": "attn", "layer": 1, "scale": 1 }, { "kind": "expert", "layer": 0, "index": 2, "scale": 2.345 }]), 4.0, 2.0).unwrap();
        assert_eq!(d, vec![json!({ "kind": "expert", "layer": 0, "index": 2, "scale": 2.35 })]);
        assert_eq!(clean_dials(&json!([{ "kind": "expert", "layer": 3, "index": 0 }]), 4.0, 2.0).unwrap_err(), "This brain has floors 1 to 2.");
        assert_eq!(clean_dials(&json!([{ "kind": "expert", "layer": 0, "index": 9 }]), 4.0, 2.0).unwrap_err(), "This brain has experts 0 to 3.");
        assert_eq!(clean_keep(&json!([[0, 1, 1, 9], [0, 1, 2, 3]]), 4.0, 2.0, 2.0).unwrap(), Some(vec![vec![0, 1], vec![0, 1, 2, 3]]));
        assert_eq!(clean_keep(&json!([[0, 1, 2, 3], [0, 1, 2, 3]]), 4.0, 2.0, 2.0).unwrap(), None);
        assert!(clean_keep(&json!([[0]]), 4.0, 1.0, 2.0).unwrap_err().starts_with("Every layer has to keep at least 2"));
        assert_eq!(sample_rows(0, 4), vec![0, 1, 2, 3]);
        assert_eq!(sample_rows(16, 64), vec![20, 28, 36, 44, 52, 60, 68, 76]);
        assert_eq!(f16(0x3c00), 1.0);
        assert_eq!(f16(0xc000), -2.0);
        assert_eq!(three_figures(0.123456), 0.123);
        assert_eq!(shade(&json!({ "kind": "weights", "layers": [[1.0, 2.0, 3.0]] })), json!([[0, 0.5, 1]]));
    }

    /// Every block reader against lab-weights.js unpackRow on the same bytes (tests/golden/weights-unpack.json, made
    /// with Bob 4ac3ae6 from seeded bytes whose half-float scales are kept finite).
    #[test]
    fn block_readers_match_bob() {
        let cases: Value = serde_json::from_str(include_str!("../tests/golden/weights-unpack.json")).unwrap();
        for c in cases.as_array().unwrap() {
            let hex = c["hex"].as_str().unwrap();
            let buf: Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
            let y = unpack_row(&buf, c["t"].as_u64().unwrap() as u32, c["n"].as_u64().unwrap() as usize);
            let want: Vec<f64> = c["y"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
            assert_eq!(y.len(), want.len());
            for (i, (a, b)) in y.iter().zip(&want).enumerate() {
                assert!((*a as f64 - b).abs() <= 1e-6 * b.abs().max(1.0), "type {} value {i}: {a} vs {b}", c["t"]);
            }
        }
    }

    #[test]
    fn a_recording_cleaned_and_said_in_words() {
        let rec = clean_recording(&json!({
            "format": FORMAT, "version": 1, "brain": { "experts": 4, "layers": 2, "used": 2 },
            "skills": [{ "id": "a", "label": "Maths" }, { "id": "b" }],
            "clips": [
                { "skill": "a", "e": [[[0, 1, 9], [2]], [[0], [2, 3]]], "words": ["x", "y"], "prompt": 5 },
                { "skill": "b", "e": [[[3], [1]]], "words": ["z"] },
                { "skill": "c", "e": [[[0]]], "words": ["q"] },
            ],
        }))
        .unwrap();
        assert_eq!(rec["clips"].as_array().unwrap().len(), 2);
        assert_eq!(rec["clips"][0]["e"][0], json!([[0, 1], [2]]));
        assert_eq!(rec["clips"][0]["prompt"], 2);
        assert_eq!(rec["skills"][1], json!({ "id": "b", "label": "b" }));
        let sp = specialise(&rec);
        assert_eq!((sp.used, sp.total, sp.words.clone()), (6, 8, vec![2, 1]));
        let w = in_words(&rec, &sp);
        assert_eq!(w[0], "6 of 8 experts were picked at least once; 2 never were for these questions.");
        assert!(w[2].starts_with("A, Maths: "), "{w:?}");
        let mut heads = rec.clone();
        heads["brain"]["kind"] = json!("heads");
        assert_eq!(say(&heads, "An expert and the experts, not expert-x"), "An attention head and the attention heads, not expert-x");
        assert!(clean_recording(&json!({ "format": FORMAT, "version": 2 })).unwrap_err().contains("newer Bob"));
    }
}
