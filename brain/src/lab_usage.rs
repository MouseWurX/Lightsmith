// The usage map's reads and the cut recipes (lab-usage.js usageView and usageLists, lab-gguf.js coverageKeep,
// lab-recipes.js applyRecipe with public/lab-recipes-list.js, lab-peek-jobs.js peek and peekKeep with lab-peek.js
// peekView, keepFromLit and traceBuilt, lab-switch.js routerBias and switchState). Nothing here runs a counter or an
// engine: they read the counts the usage map or Peek inside already saved (<lab>/usage/<brain>/peek-counts.json).
//
// Group "lab-plans" (off by default) for the reads; a recipe made from the usage map writes its keep file, and Peek
// inside's Keep only these writes one too ("lab-writes", cut-over with the Lab's other writes). The recipe's keep file
// is compact (lab-recipes.js writeJson); Keep only these spaces its file by one (lab-measure.js writeJson).

use crate::js::{self, get, truthy};
use crate::lab::{lab_dir, lesson_sets};
use crate::lab_gguf::{cut_sizes, read_gguf};
use crate::lab_jobs::{body, cannot_read, clean_recipe, not_local, slug_of, write_json};
use crate::lab_plans::{basename, brain_by_id, plans, rented_estimate, tpl, Facts, Tools};
use crate::lab_view::inspect;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// lab-usage.js and lab-recipes.js writeJson: compact, through a .part file.
pub(crate) fn write_compact(f: &Path, v: &Value) -> std::io::Result<()> {
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    let part = PathBuf::from(format!("{}.part", f.display()));
    std::fs::write(&part, serde_json::to_string(v).unwrap_or_default())?;
    std::fs::rename(&part, f)
}

/// usageFolder: <lab>/usage/<slug of the brain's id, or its name>.
pub(crate) fn usage_folder(cfg: &Value, brain: &Value) -> PathBuf {
    let id = brain.get("id").filter(|v| truthy(Some(v))).or_else(|| brain.get("name"));
    lab_dir(cfg).join("usage").join(slug_of(id))
}

pub(crate) fn keep_file_of(cfg: &Value, brain: &Value) -> PathBuf {
    usage_folder(cfg, brain).join(format!("{}-keep.json", slug_of(brain.get("name"))))
}

/// readPeek: peek-counts.json read with JSON.parse (a byte-order mark makes it missing), or None.
pub(crate) fn read_peek(cfg: &Value, brain: &Value) -> Option<Value> {
    js::read_json_strict(&usage_folder(cfg, brain).join("peek-counts.json")).filter(|v| !v.is_null())
}

/// `peek?.things?.length` is truthy.
fn has_things(peek: &Option<Value>) -> bool {
    peek.as_ref().and_then(|p| p.get("things")).is_some_and(|t| match t {
        Value::Array(a) => !a.is_empty(),
        Value::String(s) => !s.is_empty(),
        Value::Object(o) => o.get("length").is_some_and(|l| truthy(Some(l))),
        _ => false,
    })
}

// ---------------------------------------------------------------- the coverage rule (lab-gguf.js coverageKeep)

/// One count row per layer, or None for a layer without experts.
pub(crate) type Counts = Vec<Option<Vec<f64>>>;

pub(crate) struct Share {
    pub name: Value,
    pub average: f64,
    pub worst: f64,
    pub worst_layer: Value,
}

pub(crate) struct Coverage {
    pub keep: Vec<Option<Vec<usize>>>,
    pub k: f64,
    pub shares: Vec<Share>,
    pub sizes: Vec<usize>,
}

/// counts read as numbers; Err when a row isn't a list of numbers (Node would do arithmetic on whatever is there).
pub(crate) fn counts_of(v: Option<&Value>) -> Result<Counts, Reply> {
    let bad = || Reply::err(501, "Counts that aren't lists of numbers aren't ported to Lightsmith yet.");
    let Some(Value::Array(rows)) = v else { return Err(bad()) };
    rows.iter()
        .map(|r| match r {
            Value::Null => Ok(None),
            Value::Array(a) => a.iter().map(|x| x.as_f64().ok_or_else(bad)).collect::<Result<Vec<f64>, Reply>>().map(Some),
            _ => Err(bad()),
        })
        .collect()
}

/// coverageKeep: per layer, the experts that hold `cover` of every skill's routing (`strong_cover` for the strong
/// skills), padded with the busiest overall to K (the largest such set, or `keep`), then cut to `max` / raised to `min`.
pub(crate) fn coverage_keep(skills: &[(Value, Counts)], cover: f64, strong: &[String], strong_cover: f64, keep: f64, max: f64, min: f64) -> Coverage {
    let l = skills.iter().map(|s| s.1.len()).max().unwrap_or(0);
    let e = skills.iter().flat_map(|s| s.1.iter().flatten().map(|r| r.len())).max().unwrap_or(0);
    let covering = |row: &[f64], c: f64| -> Vec<usize> {
        let t: f64 = row.iter().sum();
        if t == 0.0 {
            return vec![];
        }
        let mut order: Vec<(f64, usize)> = row.iter().copied().zip(0..).collect();
        order.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
        let mut out = vec![];
        let mut s = 0.0;
        for (v, i) in order {
            out.push(i);
            s += v;
            if s / t >= c {
                break;
            }
        }
        out
    };
    let mut expert_layers = vec![];
    let mut overall: Vec<Option<Vec<f64>>> = vec![];
    let mut unions: Vec<Option<Vec<usize>>> = vec![];
    for li in 0..l {
        let rows: Vec<&Vec<f64>> = skills.iter().filter_map(|s| s.1.get(li).and_then(|r| r.as_ref())).filter(|r| !r.is_empty()).collect();
        if rows.is_empty() {
            overall.push(None);
            unions.push(None);
            continue;
        }
        expert_layers.push(li);
        let mut o = vec![0.0; e];
        for r in &rows {
            let t: f64 = r.iter().sum();
            let t = if t == 0.0 { 1.0 } else { t };
            for (i, v) in r.iter().enumerate() {
                o[i] += v / t;
            }
        }
        overall.push(Some(o));
        let mut u: Vec<usize> = vec![];
        for (name, counts) in skills {
            if let Some(Some(r)) = counts.get(li) {
                if r.is_empty() {
                    continue;
                }
                let strong_one = name.as_str().is_some_and(|n| strong.iter().any(|x| x == n));
                for i in covering(r, if strong_one { strong_cover } else { cover }) {
                    if !u.contains(&i) {
                        u.push(i);
                    }
                }
            }
        }
        unions.push(Some(u));
    }
    let sizes: Vec<usize> = expert_layers.iter().map(|li| unions[*li].as_ref().map(Vec::len).unwrap_or(0)).collect();
    let mut k = if keep != 0.0 && !keep.is_nan() { keep } else { sizes.iter().copied().max().map(|m| m as f64).unwrap_or(f64::NEG_INFINITY) };
    if max != 0.0 && k > max {
        k = max;
    }
    if min != 0.0 && k < min {
        k = min;
    }
    let by_use = |li: usize| {
        let o = overall[li].clone().unwrap_or_default();
        move |a: &usize, b: &usize| {
            let d = o.get(*b).copied().unwrap_or(f64::NAN) - o.get(*a).copied().unwrap_or(f64::NAN);
            if d != 0.0 && !d.is_nan() {
                if d > 0.0 {
                    std::cmp::Ordering::Greater
                } else {
                    std::cmp::Ordering::Less
                }
            } else {
                a.cmp(b)
            }
        }
    };
    let mut out: Vec<Option<Vec<usize>>> = vec![];
    for (li, u) in unions.iter().enumerate() {
        let Some(u) = u else {
            out.push(None);
            continue;
        };
        let mut ids = u.clone();
        if (ids.len() as f64) > k {
            ids.sort_by(by_use(li));
            ids.truncate(k.max(0.0) as usize);
        } else {
            let mut all: Vec<usize> = (0..e).collect();
            all.sort_by(by_use(li));
            for x in all {
                if (ids.len() as f64) >= k {
                    break;
                }
                if !u.contains(&x) {
                    ids.push(x);
                }
            }
        }
        ids.sort();
        out.push(Some(ids));
    }
    let shares = skills
        .iter()
        .map(|(name, counts)| {
            let per: Vec<f64> = expert_layers
                .iter()
                .map(|li| match counts.get(*li).and_then(|r| r.as_ref()).filter(|r| !r.is_empty()) {
                    None => 1.0,
                    Some(r) => {
                        let t: f64 = r.iter().sum();
                        let t = if t == 0.0 { 1.0 } else { t };
                        out[*li].as_ref().map(|ids| ids.iter().map(|i| r.get(*i).copied().unwrap_or(f64::NAN)).sum::<f64>()).unwrap_or(0.0) / t
                    }
                })
                .collect();
            let mut worst = 0;
            for (i, v) in per.iter().enumerate() {
                if *v < per[worst] {
                    worst = i;
                }
            }
            Share {
                name: name.clone(),
                average: per.iter().sum::<f64>() / per.len() as f64,
                worst: per.get(worst).copied().unwrap_or(f64::NAN),
                worst_layer: expert_layers.get(worst).map(|x| json!(x)).unwrap_or(Value::Null),
            }
        })
        .collect();
    Coverage { keep: out, k, shares, sizes }
}

fn pct(x: f64) -> Value {
    js::num(js::round(1000.0 * x) / 10.0)
}

pub(crate) fn keep_value(keep: &[Option<Vec<usize>>]) -> Value {
    Value::Array(keep.iter().map(|r| r.as_ref().map(|ids| json!(ids)).unwrap_or(Value::Null)).collect())
}

/// The things of a saved tally with their counts, as coverageKeep takes them.
fn things_of(peek: &Value) -> Result<Vec<(Value, Counts)>, Reply> {
    peek["things"].as_array().into_iter().flatten().map(|t| Ok((t.get("name").cloned().unwrap_or(Value::Null), counts_of(t.get("counts"))?))).collect()
}

// ---------------------------------------------------------------- the usage map's lists (lab-usage.js usageLists)

pub(crate) fn usage_lists(peek: &Value, sizes: &[f64]) -> Result<Value, Reply> {
    let Some(brain) = peek.get("brain").filter(|b| !b.is_null()) else {
        // peek.brain.experts on a missing brain reads "undefined", on a null one "null".
        return Err(Reply::err(400, &cannot_read(peek.get("brain").unwrap_or(&json!(false)), "experts")));
    };
    let total = counts_of(peek.get("total"))?;
    let things = things_of(peek)?;
    let be = js::number(brain.get("experts"));
    let e = if be != 0.0 && !be.is_nan() { be } else { total.iter().flatten().map(|r| r.len() as f64).fold(f64::NEG_INFINITY, f64::max) };
    let mut layers = vec![];
    let (mut cold, mut weak, mut count) = (0usize, 0usize, 0usize);
    for (li, row) in total.iter().enumerate() {
        let Some(row) = row else { continue };
        count += 1;
        let t: f64 = row.iter().sum();
        let t = if t == 0.0 { 1.0 } else { t };
        let c: Vec<usize> = row.iter().enumerate().filter(|(_, v)| **v == 0.0).map(|(i, _)| i).collect();
        let mut order: Vec<(f64, usize)> = row.iter().copied().zip(0..).filter(|(v, _)| *v > 0.0).collect();
        order.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
        let mut f = vec![];
        let mut s = 0.0;
        for (v, i) in order {
            if (s + v) / t > 0.05 {
                break;
            }
            s += v;
            f.push(i);
        }
        f.sort();
        cold += c.len();
        weak += f.len();
        layers.push(json!({ "layer": li, "used": js::num(e - c.len() as f64), "cold": c, "faint": f }));
    }
    let only_for: Vec<Value> = if things.len() < 2 {
        vec![]
    } else {
        things
            .iter()
            .enumerate()
            .map(|(ti, (name, counts))| {
                let mut per = vec![];
                let mut sum = 0;
                for li in 0..total.len() {
                    let Some(Some(r)) = counts.get(li) else { continue };
                    let t: f64 = r.iter().sum();
                    let t = if t == 0.0 { 1.0 } else { t };
                    let others: Vec<(&[f64], f64)> = things
                        .iter()
                        .enumerate()
                        .filter(|(j, _)| *j != ti)
                        .map(|(_, (_, oc))| {
                            let x: &[f64] = oc.get(li).and_then(|r| r.as_deref()).unwrap_or(&[]);
                            let ot: f64 = x.iter().sum();
                            (x, if ot == 0.0 { 1.0 } else { ot })
                        })
                        .collect();
                    let ids: Vec<usize> = (0..r.len()).filter(|e| r[*e] / t >= 0.01 && others.iter().all(|(x, ot)| x.get(*e).copied().unwrap_or(0.0) / ot < 0.001)).collect();
                    if !ids.is_empty() {
                        sum += ids.len();
                        per.push(json!({ "layer": li, "experts": ids }));
                    }
                }
                json!({ "name": name, "total": sum, "layers": per })
            })
            .collect()
    };
    let kept: Vec<Value> = sizes
        .iter()
        .filter(|n| **n > 0.0 && **n < e)
        .map(|n| {
            let cov = coverage_keep(&things, 0.0, &[], 0.99, *n, 0.0, 1.0);
            json!({ "keep": js::num(*n), "things": cov.shares.iter().map(|x| json!({ "name": x.name, "average": pct(x.average), "worst": pct(x.worst), "worstLayer": x.worst_layer })).collect::<Vec<_>>() })
        })
        .collect();
    let all = count as f64 * e;
    let all = if all == 0.0 || all.is_nan() { 1.0 } else { all };
    Ok(json!({
        "experts": js::num(e), "layers": count, "cold": cold, "faint": weak,
        "coldShare": js::num(js::round((1000.0 * cold as f64) / all) / 10.0), "faintShare": js::num(js::round((1000.0 * weak as f64) / all) / 10.0),
        "perLayer": layers, "onlyFor": only_for, "kept": kept,
    }))
}

/// `thing.x || d`.
fn or(v: Option<&Value>, d: Value) -> Value {
    v.filter(|x| truthy(Some(x))).cloned().unwrap_or(d)
}

/// POST /api/lab/usage: usageView with the brain's expert count.
pub fn usage(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let cfg = b.cfg();
    let Some(brain) = brain_by_id(&cfg, &b.machine, get(&bd, "brain")) else {
        return Reply::ok(json!({ "have": false }));
    };
    let facts = inspect(&brain).ok().flatten();
    let experts = or(facts.as_ref().and_then(|f| f.get("experts")), json!(0));
    let peek = read_peek(&cfg, &brain);
    if !has_things(&peek) {
        return Reply::ok(json!({ "brain": brain["id"], "have": false, "experts": experts }));
    }
    let peek = peek.unwrap();
    let sizes: Vec<f64> = facts.as_ref().map(|f| cut_sizes(f).iter().map(|c| js::number(c.get("keep"))).take(4).collect()).unwrap_or_default();
    let lists = match usage_lists(&peek, &sizes) {
        Ok(l) => l,
        Err(r) => return r,
    };
    let mut o = Map::new();
    o.insert("brain".into(), brain["id"].clone());
    o.insert("have".into(), json!(true));
    if let Some(w) = peek.get("when") {
        o.insert("when".into(), w.clone());
    }
    if let Some(w) = peek.get("engine") {
        o.insert("engine".into(), w.clone());
    }
    let things: Vec<Value> = peek["things"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|t| {
            let mut x = Map::new();
            x.insert("name".into(), t.get("name").cloned().unwrap_or(Value::Null));
            x.insert("source".into(), or(t.get("source"), json!("imatrix")));
            if let Some(tk) = t.get("tokens") {
                x.insert("tokens".into(), tk.clone());
            }
            Value::Object(x)
        })
        .collect();
    o.insert("things".into(), Value::Array(things));
    o.insert("lists".into(), lists);
    o.insert("files".into(), json!(["peek-counts.json", basename(&keep_file_of(&cfg, &brain).to_string_lossy())]));
    o.insert("tried".into(), or(peek.get("tried"), Value::Null));
    o.insert("experts".into(), experts);
    Reply::ok(Value::Object(o))
}

// ---------------------------------------------------------------- Peek inside (lab-peek-jobs.js peek, lab-peek.js peekView)

/// lab-peek.js scanFor: which of the words are in the file (read in 4 MB pieces). None when it can't be read.
fn scan_for(file: &Path, want: &[&[u8]], found: &mut [bool]) -> bool {
    let Ok(bytes) = std::fs::read(file) else { return false };
    for (i, w) in want.iter().enumerate() {
        if bytes.windows(w.len()).any(|x| x == *w) {
            found[i] = true;
        }
    }
    true
}

/// lab-peek.js traceBuilt: does this Brain Engine build report its experts (the trace's request fields are in the
/// program, or in the llama libraries beside it, as plain text)? (experts, heads), or None when it can't be read.
pub(crate) fn trace_built(exe: &Path) -> Option<(bool, bool)> {
    let want: [&[u8]; 2] = [b"expert_trace_heads", b"expert_trace"];
    let mut found = [false, false];
    if !scan_for(exe, &want, &mut found) {
        return None;
    }
    let re = regex::Regex::new(r"(?i)^(lib)?llama(-server-impl)?\.(dll|so|dylib)$").unwrap();
    let dir = exe.parent().map(Path::to_path_buf).unwrap_or_default();
    let mut libs: Vec<String> = std::fs::read_dir(&dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| re.is_match(n)).collect()).unwrap_or_default();
    libs.sort();
    for f in libs {
        if found[0] && found[1] {
            break;
        }
        scan_for(&dir.join(f), &want, &mut found);
    }
    Some((found[1], found[0]))
}

/// lab-switch.js routerBias: does the brain carry a router bias (one F32 or F16 row per layer)?
pub(crate) fn router_bias(gguf: &str) -> bool {
    let re = regex::Regex::new(r"^blk\.(\d+)\.ffn_gate_inp\.bias$").unwrap();
    read_gguf(Path::new(gguf)).map(|g| g.tensors.iter().any(|t| re.is_match(&t.name) && (t.kind == 0 || t.kind == 1) && t.dims.len() == 1)).unwrap_or(false)
}

/// lab-switch.js switchState: the experts switched off in the file, from the note beside it.
pub(crate) fn switch_state(gguf: &str) -> Value {
    let Some(j) = js::read_json_strict(Path::new(&format!("{gguf}.experts-off.json"))) else { return Value::Null };
    if j.get("v") != Some(&json!(1)) || !truthy(j.get("off")) {
        return Value::Null;
    }
    let Some(off) = j["off"].as_object() else {
        return Value::Null;
    };
    let mut per = vec![];
    let mut total = 0.0;
    for (layer, ids) in off {
        // ids.length: a list's length, a text's length, else undefined (which makes the sum NaN, null in JSON).
        let n = match ids {
            Value::Array(a) => a.len() as f64,
            Value::String(s) => s.encode_utf16().count() as f64,
            _ => f64::NAN,
        };
        total += n;
        let mut row = Map::new();
        row.insert("layer".into(), js::num(js::str_number(layer)));
        if !n.is_nan() {
            row.insert("off".into(), js::num(n));
        }
        per.push(Value::Object(row));
    }
    json!({ "off": js::num(total), "layers": per.len(), "perLayer": per, "when": or(j.get("when"), json!("")) })
}

pub(crate) const NO_ENGINE: &str = "The live view needs Brain Engine, the Lab's engine. Get it in Settings, Engines: Brain Engine.";
pub(crate) const NO_TRACE: &str = "This Brain Engine build doesn't report which experts it picked yet. The map still shows what the usage map counted; the live view comes with the next Brain Engine build.";

/// POST /api/lab/peek: peekView and the switch card. Asked from any device; another device gets no keep file name.
pub fn peek(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let cfg = b.cfg();
    let m = &b.machine;
    let id = js::string_or_empty(get(&bd, "brain"));
    let Some(brain) = brain_by_id(&cfg, m, Some(&json!(id))) else {
        return Reply::err(400, "Pick a brain to peek inside.");
    };
    let facts = inspect(&brain).ok().flatten();
    let be = crate::lab_view::brain_engine(&cfg, m);
    // this.peekTraceOk ?? this.traceProbe()?.experts ?? null: what the last question found, else the scan.
    let trace_ok = b.lab.peek_trace_ok().or_else(|| if be.found { trace_built(&be.path).map(|t| t.0) } else { None });
    let bname = tpl(brain.get("name"));
    let has_experts = facts.as_ref().is_some_and(|f| truthy(f.get("experts")));
    let live = if !has_experts {
        json!({ "ok": false, "why": format!("{bname} isn't a mixture-of-experts brain, so there's nothing to peek at.") })
    } else if !be.found {
        json!({ "ok": false, "why": NO_ENGINE })
    } else if trace_ok == Some(false) {
        json!({ "ok": false, "why": NO_TRACE })
    } else {
        json!({ "ok": true, "why": "" })
    };
    let peek = read_peek(&cfg, &brain);
    let mut v = if !has_things(&peek) {
        let f = |k: &str| or(facts.as_ref().and_then(|f| f.get(k)), json!(0));
        json!({ "brain": brain["id"], "have": false, "experts": f("experts"), "layers": f("layers"), "live": live })
    } else {
        let peek = peek.unwrap();
        let lists = match usage_lists(&peek, &[]) {
            Ok(l) => l,
            Err(r) => return r,
        };
        let mut o = Map::new();
        o.insert("brain".into(), brain["id"].clone());
        o.insert("have".into(), json!(true));
        if let Some(w) = peek.get("when") {
            o.insert("when".into(), w.clone());
        }
        o.insert("experts".into(), lists["experts"].clone());
        o.insert("layers".into(), lists["layers"].clone());
        o.insert("live".into(), live);
        let things = peek["things"].as_array().cloned().unwrap_or_default();
        o.insert(
            "things".into(),
            Value::Array(
                things
                    .iter()
                    .map(|t| {
                        let mut x = Map::new();
                        x.insert("name".into(), t.get("name").cloned().unwrap_or(Value::Null));
                        x.insert("source".into(), or(t.get("source"), json!("imatrix")));
                        x.insert("tokens".into(), or(t.get("tokens"), json!(0)));
                        if let Some(c) = t.get("counts") {
                            x.insert("counts".into(), c.clone());
                        }
                        Value::Object(x)
                    })
                    .collect(),
            ),
        );
        if let Some(t) = peek.get("total") {
            o.insert("total".into(), t.clone());
        }
        o.insert(
            "perLayer".into(),
            Value::Array(lists["perLayer"].as_array().into_iter().flatten().map(|l| json!({ "layer": l["layer"], "used": l["used"], "cold": l["cold"].as_array().map(Vec::len).unwrap_or(0), "coldIds": l["cold"] })).collect()),
        );
        o.insert("cold".into(), lists["cold"].clone());
        o.insert("coldShare".into(), lists["coldShare"].clone());
        o.insert("keepFile".into(), json!(basename(&keep_file_of(&cfg, &brain).to_string_lossy())));
        o.insert("file".into(), json!(if things.iter().any(|t| t.get("source") == Some(&json!("peek"))) { "peek" } else { "imatrix" }));
        Value::Object(o)
    };
    let gguf = js::string(brain.get("gguf"));
    let can = router_bias(&gguf);
    v["switch"] = json!({ "can": can, "state": if can { switch_state(&gguf) } else { Value::Null } });
    if !c.local {
        v["keepFile"] = json!("");
    }
    Reply::ok(v)
}

/// lab-peek.js keepFromLit: per layer, the experts the trace lit, padded to one size with the busiest of the rest.
pub(crate) fn keep_from_lit(counts: &Counts, used: f64) -> Vec<Option<Vec<usize>>> {
    let lit = counts.iter().flatten().map(|r| r.iter().filter(|v| **v > 0.0).count() as f64).fold(if used == 0.0 || used.is_nan() { 1.0 } else { used }, f64::max);
    counts
        .iter()
        .map(|r| {
            r.as_ref().map(|r| {
                let mut rows: Vec<(f64, usize)> = r.iter().copied().zip(0..).collect();
                rows.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
                let mut ids: Vec<usize> = rows.into_iter().take(lit as usize).map(|x| x.1).collect();
                ids.sort();
                ids
            })
        })
        .collect()
}

/// POST /api/lab/peek/keep: peekKeep. The lit experts of a trace saved as a keep file, or the usage map's keep file.
pub fn peek_keep(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return not_local();
    }
    let bd = body(c);
    let cfg = b.cfg();
    let m = &b.machine;
    match keep_file_for(&cfg, m, get(&bd, "brain"), get(&bd, "counts")) {
        Ok((file, experts)) => Reply::ok(json!({ "file": m.path_text(&file), "experts": experts })),
        Err(r) => r,
    }
}

/// lab-peek-jobs.js peekKeep: the keep file of a lit-up set (written now), or the tally's. Answers the file and its
/// expert count.
pub(crate) fn keep_file_for(cfg: &Value, m: &crate::Machine, brain_id: Option<&Value>, counts: Option<&Value>) -> Result<(PathBuf, Value), Reply> {
    let id = js::string_or_empty(brain_id);
    let Some(brain) = brain_by_id(cfg, m, Some(&json!(id))) else {
        return Err(Reply::err(400, "Pick a brain first."));
    };
    let facts = inspect(&brain).map_err(|e| Reply::err(400, &e))?;
    if let Some(list) = counts.and_then(Value::as_array).filter(|l| !l.is_empty()) {
        let Some(f) = &facts else {
            return Err(Reply::err(400, &cannot_read(&Value::Null, "used")));
        };
        let counts = counts_of(Some(&Value::Array(list.clone())))?;
        let layers = keep_from_lit(&counts, js::number(f.get("used")));
        let experts = layers.iter().flatten().next().map(Vec::len).unwrap_or(0);
        let bname = tpl(brain.get("name"));
        let file = usage_folder(cfg, &brain).join(format!("{}-lit-keep.json", slug_of(brain.get("name"))));
        let rec = json!({ "name": format!("{bname} (lit experts)"), "experts": experts, "layers": keep_value(&layers), "source": "peek", "brain": { "name": brain.get("name").cloned().unwrap_or(Value::Null) } });
        write_json(&file, &rec).map_err(|e| Reply::err(400, &e.to_string()))?;
        return Ok((file, json!(experts)));
    }
    let file = keep_file_of(cfg, &brain);
    if !js::exists(&file) {
        return Err(Reply::err(400, "There's no tally for this brain yet. Tick Keep count and ask it a few things first, or run the usage map."));
    }
    let j = js::read_json_strict(&file).unwrap_or(json!({}));
    let n = js::number(get(&j, "experts"));
    Ok((file, js::num(if n.is_nan() { 0.0 } else { n })))
}

// ---------------------------------------------------------------- cut recipes (lab-recipes.js applyRecipe)

/// lab-recipes-list.js sizeFor: how many experts per layer fit the device, and the running file's type.
fn size_for(facts: &Facts, budget_gb: f64, q3: bool, tiny: bool) -> Value {
    let full = truthy(facts.get("fullSize"));
    let ty = if full { if q3 && (tiny || budget_gb < 8.0) { "Q3_K_M" } else { "Q4_K_M" } } else { "" };
    let share = if ty.is_empty() { 1.0 } else { js::number(plans()["typeShare"].get(ty)) };
    let n0 = |k: &str| {
        let n = js::number(facts.get(k));
        if n.is_nan() {
            0.0
        } else {
            n
        }
    };
    let s = n0("sizeGB");
    let e = n0("experts");
    let used = {
        let u = n0("used");
        if u == 0.0 {
            1.0
        } else {
            u
        }
    };
    let expert_share = 0.9;
    let at = |n: f64| js::round(s * share * (1.0 - expert_share + (expert_share * n) / (if e == 0.0 { 1.0 } else { e })) * 10.0) / 10.0;
    let out = |keep: f64, gb: f64, whole: bool, too_big: bool| json!({ "keep": js::num(keep), "gb": js::num(gb), "type": ty, "whole": whole, "tooBig": too_big });
    if e == 0.0 {
        let gb = js::round(s * share * 10.0) / 10.0;
        return out(0.0, gb, gb <= budget_gb, gb > budget_gb);
    }
    if at(e) <= budget_gb {
        return out(0.0, at(e), true, false);
    }
    let ss = s * share;
    let raw = ((budget_gb / (if ss == 0.0 { 1.0 } else { ss }) - (1.0 - expert_share)) / expert_share) * e;
    let mut n = (raw / 8.0).floor() * 8.0;
    if n >= e {
        n = e - 8.0;
    }
    if n < used {
        return out(used, at(used), false, true);
    }
    out(n, at(n), false, false)
}

/// POST /api/lab/recipes/apply: a recipe filled for a goal and a device.
pub fn recipes_apply(b: &Brain, c: &Call) -> Reply {
    let bd = body(c);
    let cfg = b.cfg();
    let m = &b.machine;
    let lp = plans();
    let recipe_id = js::string_or_empty(get(&bd, "id"));
    let Some(rc) = lp["recipes"].as_array().into_iter().flatten().find(|r| r.get("id") == Some(&json!(recipe_id))) else {
        return Reply::err(400, "There is no recipe by that name.");
    };
    if truthy(rc.get("later")) {
        return Reply::err(400, &format!("{} isn't built yet.", tpl(rc.get("title"))));
    }
    let r = match get(&bd, "recipe") {
        None => json!({}),
        Some(Value::Null) => return Reply::err(400, &cannot_read(&Value::Null, "from")),
        Some(v) => v.clone(),
    };
    let Some(brain) = brain_by_id(&cfg, m, get(&r, "from")) else {
        return Reply::err(400, "Pick a brain first, then a recipe.");
    };
    let facts = match inspect(&brain) {
        Ok(f) => f.unwrap_or_default(),
        Err(e) => return Reply::err(400, &e),
    };
    let device_id = {
        let d = get(&bd, "device").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "here".into());
        d
    };
    let devices = lp["devices"].as_array().cloned().unwrap_or_default();
    let device = devices.iter().find(|d| d.get("id") == Some(&json!(device_id))).unwrap_or(&devices[0]).clone();
    let here = truthy(device.get("here"));
    let (budget_gb, q3) = if here {
        let card = crate::painter::card_gb(&cfg);
        let cg = if card == 0.0 || card.is_nan() { 16.0 } else { card };
        (2f64.max(cg - 1.5), cg <= 8.0)
    } else {
        (js::number(device.get("gb")), truthy(device.get("q3")))
    };
    let tiny = truthy(rc.get("tiny"));
    let mut size = size_for(&facts, budget_gb, q3, tiny);
    let mut notes: Vec<String> = vec![];
    let mut out = clean_recipe(&r);
    let bname = tpl(brain.get("name"));
    let title = tpl(rc.get("title"));
    out["template"] = json!("");
    out["name"] = json!(js::slice(&format!("{bname} {title}"), 60));
    if out["lessons"]["kind"] == "none" {
        let sets: Vec<Value> = lesson_sets(&cfg).into_iter().filter(|s| js::number(s.get("count")) > 0.0).collect();
        match sets.last() {
            Some(s) => {
                out["lessons"]["kind"] = json!("set");
                out["lessons"]["set"] = s["id"].clone();
            }
            None => out["lessons"]["kind"] = json!("chats"),
        }
    }
    let for_skills = if out["lessons"]["kind"] == "set" {
        match lesson_sets(&cfg).into_iter().find(|x| x.get("id") == out["lessons"].get("set")) {
            Some(s) => json!({ "kind": "file", "file": s["file"] }),
            None => json!({ "kind": "none" }),
        }
    } else {
        out["lessons"].clone()
    };
    let skills = if for_skills["kind"] == "none" { vec![] } else { crate::lab_plans::lesson_skill_names(&for_skills) };
    let protect: Vec<String> = rc["protect"].as_array().into_iter().flatten().map(|x| js::string(Some(x))).collect();
    let protected = |n: &str| protect.iter().any(|p| p.to_lowercase() == n.to_lowercase());
    let has_experts = truthy(facts.get("experts"));
    let whole = size["whole"] == json!(true);
    let label = if here { "this replicant matrix".to_string() } else { js::string(device.get("label")).to_lowercase() };
    let cover = rc.get("cover").cloned().unwrap_or(Value::Null);
    let mut source = "none";
    if has_experts && !whole {
        let peek = if c.local { read_peek(&cfg, &brain) } else { None };
        if has_things(&peek) {
            let peek = peek.unwrap();
            source = "usage";
            let things = match things_of(&peek) {
                Ok(t) => t,
                Err(r) => return r,
            };
            let names: Vec<Value> = things.iter().map(|t| t.0.clone()).collect();
            let strong: Vec<String> = names.iter().map(|n| js::string(Some(n))).filter(|n| protected(n)).collect();
            let cov = coverage_keep(&things, js::number(Some(&cover)), &strong, 0.99, js::number(size.get("keep")), 0.0, js::number(facts.get("used")));
            let k = cov.k;
            let file = usage_folder(&cfg, &brain).join(format!("recipe-{}-{}-keep.json", tpl(rc.get("id")), js::num_text(k)));
            let sha = or(peek.get("brain").and_then(|b| b.get("sha256")), json!(""));
            let rec = json!({
                "name": out["name"], "experts": js::num(k), "cover": cover, "strong": strong, "strong_cover": 0.99,
                "skills": names, "layers": keep_value(&cov.keep), "source": "imatrix", "recipe": rc["id"],
                "brain": { "name": brain.get("name").cloned().unwrap_or(Value::Null), "sha256": sha },
            });
            if let Err(e) = write_compact(&file, &rec) {
                return Reply::err(400, &e.to_string());
            }
            out["smaller"]["cut"] = json!({ "how": "file", "keep": js::num(k), "file": m.path_text(&file) });
            let low: Vec<String> = cov.shares.iter().filter(|x| x.worst < 0.85).map(|x| js::string(Some(&x.name))).collect();
            let lw = if low.is_empty() {
                String::new()
            } else {
                let one = low.len() == 1;
                format!(" At this size {} keep{} under 85% of {} work in the worst layer.", low.join(", "), if one { "s" } else { "" }, if one { "its" } else { "their" })
            };
            let st = if strong.is_empty() { String::new() } else { format!(", protecting {} most", strong.join(", ")) };
            notes.push(format!("Built from the usage map of {bname} ({} things tested){st}.{lw}", things.len()));
        } else {
            source = "lessons";
            let strong: Vec<String> = skills.iter().filter(|s| protected(s)).cloned().collect();
            out["smaller"]["cut"] = json!({ "how": "cover", "keep": size["keep"], "cover": cover, "strong": strong, "file": "" });
            if skills.len() <= 1 {
                notes.push("These lessons have one skill, so there's nothing to protect more than the rest. A lesson set with several skills, or the usage map below, makes the recipe count.".into());
            } else {
                let st = if strong.is_empty() { String::new() } else { format!(", protecting {} most", strong.join(", ")) };
                notes.push(format!("Counted on the lessons from step 2, skill by skill{st}."));
            }
        }
    } else if !has_experts {
        notes.push(format!("{bname} isn't a mixture-of-experts brain, so the recipe can't cut experts. It only makes the running file{}.", if whole { "" } else { ", and that won't fit this device" }));
    } else {
        out["smaller"]["cut"] = Value::Null;
        notes.push(format!("{bname} already fits {label} without a cut."));
    }
    if size["tooBig"] == json!(true) {
        notes.push(format!("Even the smallest cut ({} experts, about {} GB) is too big for {label}. Pick a bigger device, or start from a smaller brain.", tpl(size.get("keep")), tpl(size.get("gb"))));
    }
    if tiny && truthy(facts.get("sight")) {
        out["smaller"]["sight"] = json!(true);
    }
    if tiny && truthy(facts.get("hearing")) {
        out["smaller"]["hearing"] = json!(true);
    }
    let has_cut = !out["smaller"]["cut"].is_null();
    if truthy(rc.get("fold")) && has_cut {
        out["smaller"]["cut"]["fold"] = json!(true);
        if truthy(facts.get("fullSize")) {
            notes.push("Folding: each expert that isn't kept is blended into the kept expert most like it. Nobody has shown yet that this beats dropping once the brain is taught back, so test it beside a plain cut at the same size.".into());
        } else {
            notes.push(format!("{bname}'s file is a running file ({}), and folding blends the experts' numbers, so it needs the full-size copy (F16 or BF16). Bring that in first.", tpl(facts.get("fileType"))));
        }
    }
    let ty = js::string(size.get("type"));
    out["smaller"]["files"] = if ty.is_empty() { json!([]) } else { json!([ty]) };
    out["smaller"]["measure"] = json!(!ty.is_empty());
    let tries = has_cut && Tools::of(&cfg, m).found("brainEngine");
    out["smaller"]["try"] = json!(tries);
    out["smaller"]["tryStop"] = json!(tries);
    out["test"] = json!({ "compare": true });
    if !truthy(facts.get("fullSize")) && has_cut {
        notes.push(format!("{bname}'s file is already a running file ({}), so the cut brain stays at that type. Start from the full-size copy for the smallest file.", tpl(facts.get("fileType"))));
    }
    notes.push("Every goal at the same device size is about the same size: most experts work on every kind of job. What changes is what it protects and what it relearns when it's taught back.".into());
    let forge = if has_cut {
        let ct = &out["smaller"]["cut"];
        let ck = js::number(ct.get("keep"));
        let experts = js::number(facts.get("experts"));
        let ex = if ck != 0.0 && !ck.is_nan() && has_experts { js::round((ck / experts) * 256.0) } else { f64::NAN };
        let est = rented_estimate(js::number(lp.get("bobLessons")), ex, 1, "141");
        let heal_h = est["parts"].as_array().into_iter().flatten().find(|p| js::string(p.get("what")).starts_with("Teach it back")).map(|p| js::number(p.get("hours"))).unwrap_or(f64::NAN);
        let heal_h = if heal_h == 0.0 || heal_h.is_nan() { 16.0 } else { heal_h };
        let mut rung = Map::new();
        rung.insert("name".into(), out["name"].clone());
        rung.insert("from".into(), json!("teacher"));
        rung.insert("keep".into(), if truthy(ct.get("keep")) { ct["keep"].clone() } else { json!("cover") });
        rung.insert("cover".into(), cover.clone());
        if truthy(ct.get("fold")) {
            rung.insert("fold".into(), json!(true));
        }
        if ct["how"] == "file" && truthy(ct.get("file")) {
            rung.insert("keep_file".into(), ct["file"].clone());
        }
        let strong: Vec<&String> = protect.iter().filter(|p| !p.is_empty() && p.chars().all(|ch| ch.is_ascii_lowercase())).collect();
        json!({
            "rungs": [Value::Object(rung)], "strong": strong, "strong_cover": 0.99,
            "heal": { "experts": "lora", "epochs": 1, "hours": js::num((heal_h * 1.3).ceil()) },
            "hours_max": 0, "dollars_max": 0, "note": rc.get("heal").cloned().unwrap_or(Value::Null),
        })
    } else {
        Value::Null
    };
    size["device"] = device.get("label").cloned().unwrap_or(Value::Null);
    if !c.local && truthy(out["smaller"]["cut"].get("file")) {
        out["smaller"]["cut"]["file"] = json!("");
    }
    Reply::ok(json!({ "recipe": out, "notes": notes, "size": size, "source": source, "forge": forge, "recipeId": rc["id"] }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lab_gguf::{write_fixture, TensorSpec, W};

    fn n(rows: &[&[f64]]) -> Counts {
        rows.iter().map(|r| Some(r.to_vec())).collect()
    }

    #[test]
    fn the_coverage_rule_and_the_lit_experts_as_node_counts_them() {
        let skills = vec![(json!("a"), n(&[&[5.0, 3.0, 0.0, 2.0]])), (json!("b"), n(&[&[0.0, 1.0, 6.0, 1.0]]))];
        let c = coverage_keep(&skills, 0.5, &[], 0.99, 0.0, 0.0, 0.0);
        assert_eq!((c.k, keep_value(&c.keep)), (2.0, json!([[0, 2]])));
        assert_eq!((c.shares[0].average, c.shares[0].worst, c.shares[1].worst), (0.5, 0.5, 0.75));
        // Padded to three with the busiest overall (each skill weighed the same), then sorted.
        assert_eq!(keep_value(&coverage_keep(&skills, 0.5, &[], 0.99, 3.0, 0.0, 0.0).keep), json!([[0, 1, 2]]));
        // A strong skill is kept at its own share.
        assert_eq!(keep_value(&coverage_keep(&skills, 0.5, &["a".into()], 0.99, 0.0, 0.0, 0.0).keep), json!([[0, 1, 2, 3]]));
        let lit = keep_from_lit(&vec![Some(vec![0.0, 3.0, 0.0, 1.0]), None, Some(vec![2.0, 0.0, 0.0, 0.0, 5.0])], 1.0);
        assert_eq!(keep_value(&lit), json!([[1, 3], null, [0, 4]]));
    }

    #[test]
    fn another_device_gets_no_keep_file_and_keeps_nothing() {
        let root = std::env::temp_dir().join(format!("ls-lab-usage-remote-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let kv = |arch: &str, experts: u32| {
            let mut v = vec![("general.architecture".to_string(), W::Str(arch.into())), ("general.file_type".to_string(), W::U32(15)), (format!("{arch}.block_count"), W::U32(2))];
            if experts > 0 {
                v.push((format!("{arch}.expert_count"), W::U32(experts)));
                v.push((format!("{arch}.expert_used_count"), W::U32(2)));
            }
            v
        };
        let t = |name: &str| TensorSpec { name: name.into(), dims: vec![32, 32], kind: 0, offset: 0 };
        write_fixture(&root.join("own").join("dense.gguf"), &kv("qwen3", 0), &[t("token_embd.weight")], 4096).unwrap();
        write_fixture(&root.join("own").join("experts.gguf"), &kv("qwen3moe", 16), &[t("token_embd.weight")], 40_000_000_000).unwrap();
        let usage = root.join("inn").join("bob").join("lab").join("usage").join("own-experts");
        std::fs::create_dir_all(&usage).unwrap();
        std::fs::write(usage.join("peek-counts.json"), r#"{"brain":{"experts":16},"things":[{"name":"chat","counts":[[1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16]]}],"total":[[1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16]]}"#).unwrap();
        let p = |f: &str| js::ps(&root.join("own").join(f));
        let cfg = json!({ "gpuVramGB": 16, "ownModels": [
            { "id": "own-dense", "name": "Dense", "gguf": p("dense.gguf") }, { "id": "own-experts", "name": "Experts", "gguf": p("experts.gguf") } ] });
        std::fs::write(root.join("config.json"), cfg.to_string()).unwrap();
        let b = Brain::with_machine(crate::Home::new(root.join("config.json"), Some(root.clone()), &Value::Null), crate::Machine::test());
        let remote = |path: &str, body: Value| {
            let mut c = Call::post(path, body);
            c.local = false;
            c
        };
        // The dense brain keeps the page's cut, file and all, but another device doesn't see where it is.
        let a = recipes_apply(&b, &remote("/api/lab/recipes/apply", json!({ "id": "chat", "recipe": { "from": "own-dense", "smaller": { "cut": { "how": "file", "keep": 4, "file": "/k.json" } } } })));
        assert_eq!((a.status, a.body["recipe"]["smaller"]["cut"]["file"].clone()), (200, json!("")));
        // The brain made of experts is counted on its lessons: the usage map stays on this computer and nothing is written.
        let a = recipes_apply(&b, &remote("/api/lab/recipes/apply", json!({ "id": "chat", "recipe": { "from": "own-experts" } })));
        assert_eq!((a.status, a.body["source"].clone()), (200, json!("lessons")));
        assert_eq!(std::fs::read_dir(&usage).unwrap().count(), 1);
        let v = peek(&b, &remote("/api/lab/peek", json!({ "brain": "own-experts" })));
        assert_eq!((v.body["have"].clone(), v.body["keepFile"].clone()), (json!(true), json!("")));
        let v = peek(&b, &remote("/api/lab/peek", json!({ "brain": "own-dense" })));
        assert_eq!((v.body["have"].clone(), v.body["keepFile"].clone()), (json!(false), json!("")));
        assert_eq!(super::usage(&b, &remote("/api/lab/usage", json!({ "brain": "own-experts" }))).body["have"], json!(true));
        assert_eq!(peek_keep(&b, &remote("/api/lab/peek/keep", json!({ "brain": "own-experts" }))).status, 403);
        let _ = std::fs::remove_dir_all(&root);
    }
}
