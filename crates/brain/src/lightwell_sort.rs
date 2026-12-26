//! Sort into knowledge (Lab): takes facts that are not sorted yet, from a facts pack (a digest run, or a pack made
//! elsewhere, Bob's included) or from a folder of loose facts, and files them into Lightwell's topic tree.
//!
//! 1. Duplicates (same thing, property and value) become one fact that keeps every source.
//! 2. A brain on this computer files each thing under Topic > Category > Subcategory > Section, reusing the nodes
//!    Lightwell already has and making a new node only when nothing fits. Things go 20 to a request, thinking off.
//! 3. Facts that disagree are kept and flagged for review, never picked between.
//! 4. The result is a pack `<name>-facts` whose facts.jsonl carries each fact's place (`path`), so Lightwell's tree,
//!    links and lookup use it; `report.json` beside it says where everything went.
//!
//! A run keeps `<library>/<name>-facts.sort-progress.jsonl` (each thing's place once filed), so Stop, a closed app or a
//! restart resumes it. Pause holds it between requests with the brain still loaded.
//!
//! Loose facts: `.jsonl`/`.json` lines with thing, property, value (unit, source optional), or text lines
//! "Thing: property = value unit".

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{json, Value};

use crate::library::Pack;
use crate::library_facts::Entry;

/// Things filed per request.
pub const BATCH: usize = 20;
/// Tree nodes shown to the brain so it reuses them.
const SHOWN_NODES: usize = 150;
/// Where a thing goes when the brain gives no place for it.
pub const UNSORTED: &str = "Unsorted";

/// What the brain is told, ahead of the nodes and things.
pub const RULES: &str = "You file facts into a knowledge tree: Topic > Category > Subcategory > Section (2 to 4 levels, \
short plain names in Title Case). Reuse an existing node whenever one fits; make a new node only when nothing fits. \
Put closely related things under the same node. For each thing below, write one JSON line and nothing else:\n\
{\"thing\": \"<the thing, exactly as given>\", \"path\": \"Topic > Category > Subcategory\"}\n";

/// The run's shared state: the job line, the live list and the controls.
#[derive(Default)]
pub struct Run {
    pub job: Value,
    /// The last things filed, newest first: {thing, path, new}.
    pub live: Vec<Value>,
    pub report: Value,
}

fn run() -> &'static Mutex<Run> {
    static R: OnceLock<Mutex<Run>> = OnceLock::new();
    R.get_or_init(Default::default)
}

fn flags() -> &'static (Arc<AtomicBool>, Arc<AtomicBool>) {
    static F: OnceLock<(Arc<AtomicBool>, Arc<AtomicBool>)> = OnceLock::new();
    F.get_or_init(Default::default)
}

fn say(state: &str, words: &str) {
    run().lock().unwrap_or_else(|e| e.into_inner()).job = json!({ "state": state, "says": words });
}

fn busy() -> bool {
    run().lock().unwrap_or_else(|e| e.into_inner()).job["state"] == "busy"
}

/// "Thing: property = value unit" as an entry (the line Lightwell and the facts packs write).
pub fn entry_of_line(line: &str, source: &str) -> Option<Entry> {
    // The first ": " ends the thing, so "std::vector" and "10:1 mix" stay whole; a line without one splits at ':'.
    let (thing, rest) = line.split_once(": ").or_else(|| line.split_once(':'))?;
    // " = " first, for the same reason ("a == b" or "x>=1" in a property).
    let (property, value) = rest.split_once(" = ").or_else(|| rest.split_once('='))?;
    let value = value.trim();
    // A trailing word after a number is its unit ("28 days").
    let (value, unit) = match value.split_once(' ') {
        Some((n, u)) if n.replace([',', '.', '-'], "").chars().all(|c| c.is_ascii_digit()) && !n.is_empty() && !u.contains(' ') => (n.to_string(), u.to_string()),
        _ => (value.to_string(), String::new()),
    };
    let e = Entry { thing: thing.trim().into(), property: property.trim().into(), value, unit, pack: String::new(), piece: String::new(), source: source.into(), ..Entry::default() };
    (!e.thing.is_empty() && !e.property.is_empty() && !e.value.is_empty()).then_some(e)
}

/// Loose facts from a folder (its .jsonl, .json, .txt and .md files, folders inside included).
pub fn read_loose(dir: &Path) -> (Vec<Entry>, Vec<String>) {
    let mut out = Vec::new();
    let mut problems = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    let mut files = Vec::new();
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if ["jsonl", "json", "txt", "md"].contains(&p.extension().map(|x| x.to_string_lossy().to_ascii_lowercase()).unwrap_or_default().as_str()) {
                files.push(p);
            }
        }
    }
    files.sort();
    for f in files {
        let name = f.strip_prefix(dir).unwrap_or(&f).to_string_lossy().replace('\\', "/");
        let Ok(text) = std::fs::read_to_string(&f) else {
            problems.push(format!("{name}: not readable as text"));
            continue;
        };
        let before = out.len();
        for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let e = if l.starts_with('{') {
                crate::fact_keys::json_line(l).and_then(|v| crate::lightwell::entry_of(&v)).map(|mut e| {
                    if e.source.is_empty() {
                        e.source = name.clone();
                    }
                    e
                })
            } else {
                entry_of_line(l.trim_start_matches(['-', '*', ' ']), &name)
            };
            out.extend(e);
        }
        if out.len() == before {
            problems.push(format!("{name}: no facts found"));
        }
    }
    (out, problems)
}

/// One fact per thing, property and value, compared so that symbols count (`fact_keys`: MW is not mW, C is not C++); the sources of the copies are kept, joined with "; ".
pub fn merge(all: Vec<Entry>) -> (Vec<Entry>, usize) {
    let mut by: BTreeMap<((String, String), String), Entry> = BTreeMap::new();
    let mut order = Vec::new();
    let n = all.len();
    for e in all {
        let k = (crate::library_facts::key(&e), crate::library_facts::norm(&e));
        match by.get_mut(&k) {
            Some(kept) => {
                // A fact seen in several places is as good as its best copy.
                kept.quality = kept.quality.max(e.quality);
                if !e.source.is_empty() && !kept.source.split("; ").any(|s| s == e.source) {
                    kept.source = if kept.source.is_empty() { e.source } else { format!("{}; {}", kept.source, e.source) };
                }
            }
            None => {
                order.push(k.clone());
                by.insert(k, e);
            }
        }
    }
    let out: Vec<Entry> = order.into_iter().filter_map(|k| by.remove(&k)).collect();
    let merged = n - out.len();
    (out, merged)
}

/// The request for one batch of things: the rules, the nodes there are, and each thing with one of its facts.
pub fn prompt_for(nodes: &[String], things: &[(String, String)]) -> String {
    let mut p = String::from(RULES);
    p.push_str("\nExisting nodes:\n");
    if nodes.is_empty() {
        p.push_str("(none yet)\n");
    }
    for n in nodes {
        p.push_str(n);
        p.push('\n');
    }
    p.push_str("\nThings:\n");
    for (t, sample) in things {
        p.push_str(&format!("- {t} ({sample})\n"));
    }
    p
}

/// The places in a reply, by thing key; lines that aren't JSON, name a thing not asked about or give no path are
/// left out (those things go under `UNSORTED`). Paths are cut to 4 levels.
pub fn parse(reply: &str, asked: &HashSet<String>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for l in reply.lines().map(str::trim).filter(|l| l.starts_with('{')) {
        let Some(v) = crate::fact_keys::json_line(l) else { continue };
        let k = crate::lightwell::key_of(v["thing"].as_str().unwrap_or(""));
        let path: Vec<String> = v["path"].as_str().unwrap_or("").split('>').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).take(4).collect();
        if asked.contains(&k) && !path.is_empty() {
            out.insert(k, path.join(" > "));
        }
    }
    out
}

/// Files every thing: batches of `BATCH` through `ask`, resuming from and adding to `checkpoint`. Returns each thing
/// key's place. `pause` holds between batches; `stop` ends the run (the checkpoint keeps what was filed).
#[allow(clippy::too_many_arguments)]
pub fn file_things(entries: &[Entry], start_nodes: &[String], checkpoint: Option<&Path>, ask: &mut dyn FnMut(&str) -> Result<String, String>, pause: &dyn Fn() -> bool, stop: &dyn Fn() -> bool, landed: &mut dyn FnMut(&str, &str, bool, usize, usize)) -> Result<HashMap<String, String>, String> {
    let mut placed: HashMap<String, String> = HashMap::new();
    if let Some(cp) = checkpoint {
        for v in std::fs::read_to_string(cp).unwrap_or_default().lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
            if let (Some(k), Some(p)) = (v["thing"].as_str(), v["path"].as_str()) {
                placed.insert(k.to_string(), p.to_string());
            }
        }
    }
    // Each thing once, in first-seen order, with one of its facts as a hint.
    let mut things: Vec<(String, String, String)> = Vec::new();
    let mut seen = HashSet::new();
    for e in entries {
        let k = crate::lightwell::key_of(&e.thing);
        if !k.is_empty() && seen.insert(k.clone()) {
            things.push((k, e.thing.trim().to_string(), format!("{}: {}", e.property, e.value)));
        }
    }
    let total = things.len();
    let mut nodes: Vec<String> = start_nodes.to_vec();
    let known: HashSet<String> = start_nodes.iter().cloned().collect();
    let mut made: HashSet<String> = placed.values().cloned().collect();
    let mut file = checkpoint.and_then(|c| std::fs::OpenOptions::new().create(true).append(true).open(c).ok());
    let todo: Vec<&(String, String, String)> = things.iter().filter(|t| !placed.contains_key(&t.0)).collect();
    for batch in todo.chunks(BATCH) {
        while pause() && !stop() {
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        if stop() {
            return Err("stopped".into());
        }
        // The nodes it sees: what Lightwell had, then what this run made, most recent last.
        let mut shown: Vec<String> = nodes.iter().take(SHOWN_NODES).cloned().collect();
        let mut fresh: Vec<String> = made.iter().filter(|m| !known.contains(*m)).cloned().collect();
        fresh.sort();
        shown.extend(fresh.into_iter().take(SHOWN_NODES));
        let asked: HashSet<String> = batch.iter().map(|t| t.0.clone()).collect();
        let reply = ask(&prompt_for(&shown, &batch.iter().map(|t| (t.1.clone(), t.2.clone())).collect::<Vec<_>>()))?;
        let got = parse(&reply, &asked);
        for (k, name, _) in batch.iter() {
            let path = got.get(k).cloned().unwrap_or_else(|| UNSORTED.to_string());
            let new = !known.contains(&path) && !made.contains(&path);
            if new {
                nodes.push(path.clone());
            }
            made.insert(path.clone());
            if let Some(f) = file.as_mut() {
                use std::io::Write;
                let _ = writeln!(f, "{}", json!({ "thing": k, "path": path }));
            }
            placed.insert(k.clone(), path.clone());
            landed(name, &path, new, placed.len(), total);
        }
    }
    Ok(placed)
}

/// What a finished run reports.
pub fn report(facts_in: usize, merged: usize, entries: &[Entry], placed: &HashMap<String, String>, known: &HashSet<String>, conflicts: usize) -> Value {
    let mut per: HashMap<&str, usize> = HashMap::new();
    for e in entries {
        *per.entry(placed.get(&crate::lightwell::key_of(&e.thing)).map(String::as_str).unwrap_or(UNSORTED)).or_default() += 1;
    }
    let mut top: Vec<(&str, usize)> = per.iter().map(|(k, v)| (*k, *v)).collect();
    top.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let new_nodes = placed.values().collect::<HashSet<_>>().into_iter().filter(|p| !known.contains(*p)).count();
    json!({
        "factsIn": facts_in, "duplicatesMerged": merged, "facts": entries.len(), "things": placed.len(),
        "newNodes": new_nodes, "conflicts": conflicts, "unsorted": per.get(UNSORTED).copied().unwrap_or(0),
        "where": top.iter().take(15).map(|(p, n)| json!({ "path": p, "facts": n })).collect::<Vec<_>>()
    })
}

/// Writes the sorted pack: facts (with their place) into `<name>-facts`, its conflicts and report, then Lightwell.
pub fn write_pack(lib: &Path, id: &str, name: &str, entries: &[Entry], placed: &HashMap<String, String>, rep: &Value, today: &str) -> Result<(), String> {
    let bad = crate::library_facts::conflicts(entries);
    let disputed: HashSet<(String, String)> = bad.iter().filter_map(|g| g.first().map(crate::library_facts::key)).collect();
    let meta = Pack { id: id.into(), name: format!("{name}: facts"), kind: "yours".into(), licence: "As each source states; kept on this computer".into(), source: format!("Facts sorted into Lightwell ({name})"), facts: 0, built: String::new() };
    let path_of = |e: &Entry| placed.get(&crate::lightwell::key_of(&e.thing)).cloned().unwrap_or_else(|| UNSORTED.into());
    let lines: Vec<String> = entries
        .iter()
        .enumerate()
        .map(|(n, e)| {
            let note = if disputed.contains(&crate::library_facts::key(e)) { " (sources disagree on this; check the others)" } else { "" };
            let f = crate::knowledge::Fact { plugin: id.into(), id: format!("s{n}"), topic: path_of(e), title: e.thing.clone(), text: format!("{}{note}", e.line()), patch: String::new(), source: e.source.clone(), date: String::new(), licence: meta.licence.clone(), ..Default::default() };
            f.to_json(0.0).to_string()
        })
        .collect();
    crate::library::build(lib, &meta, lines.into_iter(), today)?;
    let dir = lib.join(id);
    let mut jl = String::new();
    for e in entries {
        let mut v = e.to_json();
        v["path"] = json!(path_of(e));
        jl.push_str(&(v.to_string() + "\n"));
    }
    std::fs::write(dir.join("facts.jsonl"), jl).map_err(|e| e.to_string())?;
    let cj: String = bad.iter().map(|g| json!(g.iter().map(Entry::to_json).collect::<Vec<_>>()).to_string() + "\n").collect();
    std::fs::write(dir.join("conflicts.jsonl"), cj).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("report.json"), serde_json::to_string_pretty(rep).unwrap_or_default()).map_err(|e| e.to_string())?;
    let _ = crate::lightwell::sync(lib);
    Ok(())
}

/// Facts packs that can be sorted: every `<library>/<id>-facts/` with a facts.jsonl, indexed or not (a pack Bob's
/// Digest into knowledge wrote has no index until Lightsmith imports it), as {id, name}.
pub fn inputs(lib: &Path) -> Vec<Value> {
    let mut out: Vec<Value> = std::fs::read_dir(lib)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|d| d.join("facts.jsonl").is_file())
        .filter_map(|d| {
            let id = d.file_name()?.to_string_lossy().into_owned();
            let meta = std::fs::read_to_string(d.join("pack.json")).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok());
            let name = meta.as_ref().and_then(|m| m["name"].as_str()).unwrap_or(&id).to_string();
            Some(json!({ "id": id, "name": name }))
        })
        .collect();
    out.sort_by(|a, b| a["id"].as_str().cmp(&b["id"].as_str()));
    out
}

/// GET /api/lab/sort: inputs (facts packs), brains on this computer, the job, the live list and the last report.
pub fn get_sort(b: &crate::Brain, _c: &crate::Call) -> crate::Reply {
    let cfg = b.cfg();
    let lib = crate::library::dir(&b.home);
    let packs = inputs(&lib);
    let r = run().lock().unwrap_or_else(|e| e.into_inner());
    crate::Reply::ok(json!({ "packs": packs, "brains": crate::library_facts::brains_here(&cfg, &b.machine), "job": r.job, "live": r.live, "report": r.report, "paused": flags().0.load(Ordering::SeqCst) }))
}

/// POST /api/lab/sort {pack | folder, name, model}: starts (or resumes) a sort. POST /api/lab/sort/control
/// {do: pause | resume | stop}.
pub fn post_sort(b: &crate::Brain, c: &crate::Call) -> crate::Reply {
    if !c.local {
        return crate::Reply::err(403, "Only this computer can sort knowledge.");
    }
    let body = c.body.clone().unwrap_or(Value::Null);
    let s = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    if busy() {
        return crate::Reply::ok(json!({ "ok": false, "problems": ["A sort is running. Stop it first."] }));
    }
    let lib = crate::library::dir(&b.home);
    let (pack, folder) = (s("pack"), s("folder"));
    let (input, entries, mut problems): (String, Vec<Entry>, Vec<String>) = if !pack.is_empty() {
        let f = lib.join(&pack).join("facts.jsonl");
        let text = std::fs::read_to_string(&f).unwrap_or_default();
        let e: Vec<Entry> = text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).filter_map(|v| crate::lightwell::entry_of(&v)).collect();
        (pack.trim_end_matches("-facts").to_string(), e, Vec::new())
    } else if !folder.is_empty() && Path::new(&folder).is_dir() {
        let (e, p) = read_loose(Path::new(&folder));
        (Path::new(&folder).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "sorted".into()), e, p)
    } else {
        return crate::Reply::ok(json!({ "ok": false, "problems": ["Pick a facts pack, or type the path of a folder of facts."] }));
    };
    if entries.is_empty() {
        problems.insert(0, "No facts found there.".into());
        return crate::Reply::ok(json!({ "ok": false, "problems": problems }));
    }
    let name = if s("name").is_empty() { format!("{input} sorted") } else { s("name") };
    let id = format!("{}-facts", crate::library_facts::id_from(&name));
    if id == pack {
        return crate::Reply::ok(json!({ "ok": false, "problems": ["Give the sorted pack a different name from the one it reads."] }));
    }
    let model = Some(s("model")).filter(|m| !m.is_empty());
    let h = match crate::library_facts::here_of(b, model.as_deref()) {
        Ok(h) => h,
        Err(why) => return crate::Reply::ok(json!({ "ok": false, "problems": [why] })),
    };
    let (pause, stop) = flags();
    pause.store(false, Ordering::SeqCst);
    stop.store(false, Ordering::SeqCst);
    {
        let mut r = run().lock().unwrap_or_else(|e| e.into_inner());
        r.live.clear();
        r.report = Value::Null;
    }
    say("busy", "Loading your brain on this computer");
    let answer = json!({ "ok": true, "id": id });
    std::thread::spawn(move || sort_run(&h, &lib, &id, &name, entries, problems));
    crate::Reply::ok(answer)
}

fn sort_run(h: &crate::library_facts::Here, lib: &Path, id: &str, name: &str, entries: Vec<Entry>, problems: Vec<String>) {
    let (pause, stop) = flags();
    let facts_in = entries.len();
    let (entries, merged) = merge(entries);
    let known: Vec<String> = crate::lightwell::sync(lib).map(|c| crate::lightwell::nodes(&c, 3, SHOWN_NODES).into_iter().map(|(p, _)| p).collect()).unwrap_or_default();
    let sig = crate::lab_cut::Signal::default();
    let log = |_: &str| {};
    let srv = match crate::lab_run::start_server(&h.exe, &h.gguf, crate::lab_run::Serve { ctx: Some(crate::library_facts::SLOT_CTX * 2), args: vec!["-np".into(), "1".into()], ..Default::default() }, &h.env, &sig, &log) {
        Ok(s) => s,
        Err(e) => return say("failed", &format!("Your brain didn't load: {e}")),
    };
    let port = srv.port;
    let mut ask = |p: &str| crate::library_facts::ask_local(port, p, stop);
    let cp: PathBuf = lib.join(format!("{id}.sort-progress.jsonl"));
    let mut landed = |thing: &str, path: &str, new: bool, n: usize, of: usize| {
        let mut r = run().lock().unwrap_or_else(|e| e.into_inner());
        r.live.insert(0, json!({ "thing": thing, "path": path, "new": new }));
        r.live.truncate(40);
        r.job = json!({ "state": "busy", "says": format!("Filing things into the tree: {n} of {of}.") });
    };
    let placed = file_things(&entries, &known, Some(&cp), &mut ask, &|| pause.load(Ordering::SeqCst), &|| stop.load(Ordering::SeqCst), &mut landed);
    drop(srv);
    match placed {
        Ok(placed) => {
            let known: HashSet<String> = known.into_iter().collect();
            let conflicts = crate::library_facts::conflicts(&entries).len();
            let mut rep = report(facts_in, merged, &entries, &placed, &known, conflicts);
            rep["skipped"] = json!(problems);
            let today = crate::agent::run_tools::ymd(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0));
            match write_pack(lib, id, name, &entries, &placed, &rep, &today) {
                Ok(()) => {
                    let _ = std::fs::remove_file(&cp);
                    let said = format!(
                        "{} facts in ({} duplicates merged into one), {} things filed, {} new tree nodes, {} conflicts flagged for review, {} unsorted. In the pack {name}: facts.",
                        facts_in, merged, placed.len(), rep["newNodes"], conflicts, rep["unsorted"]
                    );
                    run().lock().unwrap_or_else(|e| e.into_inner()).report = rep;
                    say("done", &said);
                }
                Err(e) => say("failed", &e),
            }
        }
        Err(_) if stop.load(Ordering::SeqCst) => say("stopped", "Stopped. Start again with the same input and name to carry on where it stopped."),
        Err(e) => say("failed", &e),
    }
}

pub fn post_control(_b: &crate::Brain, c: &crate::Call) -> crate::Reply {
    let what = c.body.as_ref().and_then(|v| v.get("do")).and_then(Value::as_str).unwrap_or("").to_string();
    let (pause, stop) = flags();
    match what.as_str() {
        "pause" => pause.store(true, Ordering::SeqCst),
        "resume" => pause.store(false, Ordering::SeqCst),
        "stop" => {
            stop.store(true, Ordering::SeqCst);
            pause.store(false, Ordering::SeqCst);
        }
        _ => return crate::Reply::err(400, "do is pause, resume or stop"),
    }
    crate::Reply::ok(json!({ "ok": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(thing: &str, property: &str, value: &str, source: &str) -> Entry {
        Entry { thing: thing.into(), property: property.into(), value: value.into(), unit: String::new(), pack: String::new(), piece: String::new(), source: source.into(), ..Entry::default() }
    }

    #[test]
    fn loose_lines_and_duplicates() {
        let x = entry_of_line("RCC: cure time = 28 days", "notes.md").unwrap();
        assert_eq!((x.thing.as_str(), x.property.as_str(), x.value.as_str(), x.unit.as_str()), ("RCC", "cure time", "28", "days"));
        assert_eq!(entry_of_line("Water: colour = pale blue", "").unwrap().value, "pale blue");
        assert!(entry_of_line("no fact here", "").is_none());
        let (m, n) = merge(vec![e("Water", "boils at", "100", "a"), e("water", "Boils at", "100.0", "b"), e("Water", "boils at", "99", "c")]);
        assert_eq!(n, 1);
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].source, "a; b");
    }

    #[test]
    fn facts_that_differ_by_a_symbol_or_case_stay_apart() {
        let with = |v: &str, u: &str| Entry { unit: u.into(), ..e("X", "p", v, "s") };
        for (a, b) in [(with("5", "MW"), with("5", "mW")), (e("C", "typing", "static", "s"), e("C++", "typing", "static", "s")), (with("p > 1", ""), with("p < 1", "")), (with("1, 2", ""), with("12", "")), (with("V=IR", ""), with("v=ir", "")), (e("Na+", "charge", "one", "s"), e("Na-", "charge", "one", "s"))] {
            let (m, n) = merge(vec![a.clone(), b.clone()]);
            assert_eq!((m.len(), n), (2, 0), "{} / {}", a.line(), b.line());
        }
        let x = entry_of_line("std::vector: insert cost = O(n)", "").unwrap();
        assert_eq!((x.thing.as_str(), x.property.as_str(), x.value.as_str()), ("std::vector", "insert cost", "O(n)"));
    }

    #[test]
    fn a_folder_of_loose_facts_is_read() {
        let d = std::env::temp_dir().join(format!("sort-loose-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("inner")).unwrap();
        std::fs::write(d.join("a.md"), "# notes\n- Gladius: role = light fighter\n").unwrap();
        std::fs::write(d.join("inner").join("b.jsonl"), "{\"thing\":\"Aegis\",\"property\":\"home\",\"value\":\"Terra\"}\n").unwrap();
        std::fs::write(d.join("c.txt"), "nothing useful\n").unwrap();
        let (v, problems) = read_loose(&d);
        assert_eq!(v.len(), 2);
        assert!(v.iter().any(|x| x.source == "inner/b.jsonl"));
        assert_eq!(problems, vec!["c.txt: no facts found".to_string()]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn things_are_filed_in_batches_reusing_nodes_and_a_stopped_run_resumes() {
        let entries: Vec<Entry> = (0..45).map(|i| e(&format!("Ship {i}"), "role", "fighter", "s")).chain([e("Ship 3", "crew", "1", "s")]).collect();
        let asked = std::cell::Cell::new(0);
        let mut ask = |p: &str| {
            asked.set(asked.get() + 1);
            assert!(p.contains("Existing nodes:\nGames > Star Citizen"), "the tree it has is shown");
            // Files every thing it was asked about, except one it ignores.
            Ok::<_, String>(p.lines().filter_map(|l| l.strip_prefix("- ")).map(|l| l.split(" (").next().unwrap()).filter(|t| *t != "Ship 7").map(|t| format!("{{\"thing\":\"{t}\",\"path\":\"Games > Star Citizen > Ships > Fighters > Extra\"}}")).collect::<Vec<_>>().join("\n"))
        };
        let cp = std::env::temp_dir().join(format!("sort-cp-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&cp);
        let start = vec!["Games > Star Citizen".to_string()];
        let mut seen = Vec::new();
        // Stops after the first batch.
        let first = file_things(&entries, &start, Some(&cp), &mut ask, &|| false, &|| asked.get() >= 1, &mut |t, p, new, _, _| seen.push((t.to_string(), p.to_string(), new)));
        assert!(first.is_err());
        assert_eq!(seen.len(), BATCH);
        assert!(seen[0].1 == "Games > Star Citizen > Ships > Fighters" && seen[0].2 && !seen[1].2, "cut to 4 levels; new once");
        let placed = file_things(&entries, &start, Some(&cp), &mut ask, &|| false, &|| false, &mut |_, _, _, _, _| {}).unwrap();
        assert_eq!(placed.len(), 45, "each thing once, the repeated one too");
        assert_eq!(asked.get(), 3, "the first batch is not asked again: 20 + 20 + 5");
        assert_eq!(placed["ship 7"], UNSORTED);
        let rep = report(46, 0, &entries, &placed, &start.into_iter().collect(), 0);
        assert_eq!(rep["unsorted"], 1);
        assert_eq!(rep["newNodes"], 2);
        let _ = std::fs::remove_file(&cp);
    }

    #[test]
    fn a_sorted_pack_carries_its_places_into_lightwell() {
        let lib = std::env::temp_dir().join(format!("sort-pack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        let entries = vec![e("Gladius", "maker", "Aegis", "a"), e("Aegis", "home", "Terra", "b")];
        let placed: HashMap<String, String> = [("gladius".to_string(), "Games > Ships".to_string()), ("aegis".to_string(), "Games > Makers".to_string())].into();
        write_pack(&lib, "games-facts", "Games", &entries, &placed, &json!({}), "2026-12-08").unwrap();
        let c = crate::lightwell::sync(&lib).unwrap();
        let r = crate::lightwell::lookup(&c, &|_| true, "Where is the Gladius maker home?", 1, 8).unwrap();
        assert_eq!(r[0].0.path, "Games > Ships");
        assert!(r.iter().any(|(x, _)| x.path == "Games > Makers"), "linked through the tree's facts");
        let _ = std::fs::remove_dir_all(&lib);
    }
}
