// Structured facts from the knowledge library: a big brain reads each passage of a pack and writes down the facts in
// it as entries (thing, property, value, unit), each pointing back at its passage and source. Entries about the same
// thing and property that disagree are kept side by side and flagged, never silently merged, so a lookup can show
// both with their sources (NIST and a blog disagreeing is worth knowing).
//
// The facts become a pack of their own, `<pack id>-facts`, built like any pack (library.rs): each entry is one short
// piece ("Speed of light in vacuum: value = 299792458 m/s"), so lookup finds it by keyword or meaning next to the
// passages. Beside it, `<home>/knowledge/<pack id>-facts/facts.jsonl` keeps the entries as data and `conflicts.jsonl`
// the disagreements.
//
// The brain is whatever `ask` is: a chat call that takes the prompt and gives back the reply. The Lab job wires it to
// the brain the owner picks (a rented one or a cloud API); tests pass a fake. Nothing here decides to spend money.
//
// Facts reach a model only through lookup, never through training (the owner's rule).

use crate::knowledge::Fact;
use crate::library::Pack;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// The job name its skill (brain/skills/extract-facts.md) carries.
pub const JOB: &str = "extract-facts";

/// The fixed part of every passage's prompt: the reply's format, which `parse` depends on. The rules come from the
/// job's skill; fixed text first and the passage last, so a server's prompt cache can reuse the start.
pub const FORMAT: &str = "You extract facts from reference text for a lookup table. Read the passage and write one JSON object per line, nothing else:\n{\"thing\": \"...\", \"property\": \"...\", \"value\": \"...\", \"unit\": \"...\"}\nRules:\n";

/// The rules: your own extract-facts skill when skills are on and you have one, else the built-in one.
pub fn rules(cfg: &Value, home: &crate::Home) -> String {
    crate::skills::for_job(cfg, home, JOB).or_else(|| crate::skills::all_built_in().into_iter().find(|s| s.job.as_deref() == Some(JOB))).map(|s| s.body).unwrap_or_default()
}

/// Longest passage sent, in characters.
const MAX_PASSAGE: usize = 6000;
/// Most entries kept from one passage (a runaway reply can't flood the pack).
const MAX_PER_PASSAGE: usize = 40;

/// One fact.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub thing: String,
    pub property: String,
    pub value: String,
    pub unit: String,
    /// The passage it came from (pack id and piece id) and that passage's source line.
    pub pack: String,
    pub piece: String,
    pub source: String,
}

impl Entry {
    pub fn to_json(&self) -> Value {
        json!({ "thing": self.thing, "property": self.property, "value": self.value, "unit": self.unit, "pack": self.pack, "piece": self.piece, "source": self.source })
    }
    /// The line lookup finds: "Thing: property = value unit".
    pub fn line(&self) -> String {
        let v = if self.unit.is_empty() { self.value.clone() } else { format!("{} {}", self.value, self.unit) };
        format!("{}: {} = {}", self.thing, self.property, v)
    }
}

/// The whole prompt for one passage.
pub fn prompt_for(rules: &str, title: &str, text: &str) -> String {
    format!("{FORMAT}{}\n\nPassage:\n{}\n{}", rules.trim(), title, crate::js::slice(text, MAX_PASSAGE))
}

fn clean(s: &str, max: usize) -> String {
    crate::js::slice(&s.split_whitespace().collect::<Vec<_>>().join(" "), max)
}

/// The entries in a reply: one JSON object a line (a code fence or chatter around them is ignored); an object with
/// no thing, property or value is dropped.
pub fn parse(reply: &str, pack: &str, piece: &str, source: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    for line in reply.lines() {
        let l = line.trim().trim_end_matches(',');
        if !l.starts_with('{') {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(l) else { continue };
        let g = |k: &str, max: usize| clean(&match &v[k] { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), _ => String::new() }, max);
        let e = Entry { thing: g("thing", 160), property: g("property", 80), value: g("value", 200), unit: g("unit", 40), pack: pack.into(), piece: piece.into(), source: source.into() };
        if e.thing.is_empty() || e.property.is_empty() || e.value.is_empty() {
            continue;
        }
        out.push(e);
        if out.len() >= MAX_PER_PASSAGE {
            break;
        }
    }
    out
}

/// The key two entries share when they are about the same thing and property (case and spacing ignored).
pub fn key(e: &Entry) -> (String, String) {
    (e.thing.to_lowercase(), e.property.to_lowercase())
}

/// A value as compared: numbers as numbers (so 9.81 and 9.810 agree), else lower-case text, with its unit.
fn norm(e: &Entry) -> String {
    let v = e.value.replace([',', ' '], "");
    let v = v.parse::<f64>().map(|n| format!("{n}")).unwrap_or_else(|_| e.value.to_lowercase());
    format!("{v} {}", e.unit.to_lowercase())
}

/// Entries that disagree: for each thing and property with more than one distinct value, all its entries.
pub fn conflicts(all: &[Entry]) -> Vec<Vec<Entry>> {
    let mut by: BTreeMap<(String, String), Vec<&Entry>> = BTreeMap::new();
    for e in all {
        by.entry(key(e)).or_default().push(e);
    }
    by.into_values()
        .filter(|g| {
            let mut vals: Vec<String> = g.iter().map(|e| norm(e)).collect();
            vals.sort();
            vals.dedup();
            vals.len() > 1
        })
        .map(|g| g.into_iter().cloned().collect())
        .collect()
}

/// What a run did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Done {
    pub passages: usize,
    pub entries: usize,
    pub conflicts: usize,
    pub failed: usize,
}

/// Reads `pieces` of pack `src` with `ask`, then builds the facts pack `<src>-facts` in `lib` and writes its
/// facts.jsonl and conflicts.jsonl. A passage whose ask fails is counted and skipped. `progress(done, of)` after each.
pub fn extract(lib: &Path, src: &Pack, rules: &str, pieces: &[(String, String, String, String)], ask: &mut dyn FnMut(&str) -> Result<String, String>, today: &str, progress: &mut dyn FnMut(usize, usize), stop: &dyn Fn() -> bool) -> Result<Done, String> {
    let mut all = Vec::new();
    let mut d = Done::default();
    for (i, (id, title, text, source)) in pieces.iter().enumerate() {
        if stop() {
            return Err("stopped".into());
        }
        match ask(&prompt_for(rules, title, text)) {
            Ok(r) => all.extend(parse(&r, &src.id, id, source)),
            Err(_) => d.failed += 1,
        }
        d.passages += 1;
        progress(i + 1, pieces.len());
    }
    finish(lib, src, all, d, today)
}

/// Reads passages `slots` at a time (a server started with that many slots answers them side by side); entries keep
/// the passages' order, so the pack comes out the same as one at a time. `ask` must be callable from several threads.
pub fn extract_parallel(lib: &Path, src: &Pack, rules: &str, pieces: &[(String, String, String, String)], slots: usize, ask: &(dyn Fn(&str) -> Result<String, String> + Sync), today: &str, progress: &(dyn Fn(usize, usize) + Sync), stop: &(dyn Fn() -> bool + Sync)) -> Result<Done, String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let out: Vec<std::sync::Mutex<Vec<Entry>>> = pieces.iter().map(|_| std::sync::Mutex::new(Vec::new())).collect();
    std::thread::scope(|s| {
        for _ in 0..slots.clamp(1, MAX_SLOTS) {
            s.spawn(|| loop {
                if stop() {
                    break;
                }
                let i = next.fetch_add(1, Ordering::SeqCst);
                let Some((id, title, text, source)) = pieces.get(i) else { break };
                match ask(&prompt_for(rules, title, text)) {
                    Ok(r) => *out[i].lock().unwrap_or_else(|e| e.into_inner()) = parse(&r, &src.id, id, source),
                    Err(_) => {
                        failed.fetch_add(1, Ordering::SeqCst);
                    }
                }
                progress(done.fetch_add(1, Ordering::SeqCst) + 1, pieces.len());
            });
        }
    });
    if stop() {
        return Err("stopped".into());
    }
    let d = Done { passages: done.into_inner(), failed: failed.into_inner(), ..Done::default() };
    let all: Vec<Entry> = out.into_iter().flat_map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner())).collect();
    finish(lib, src, all, d, today)
}

/// Where a passage came from, as its facts record it: the pack's source and the passage's title ("Wikipedia:
/// Entropy", "folder: books/concrete: Curing"), which Lightwell turns into the fact's place in the topic tree.
fn source_of(src: &Pack, title: &str) -> String {
    if title.trim().is_empty() { src.source.clone() } else { format!("{}: {}", src.source, title.trim()) }
}

/// Most passages read at once on this computer.
pub const MAX_SLOTS: usize = 8;
/// Passages read at once by default: a 35B-A3B at about 4,000 tokens a slot fits a 32 GB card four times over the
/// model; unproven in our lab, as we have yet to test (the npc trial measures it).
pub const SLOTS: usize = 4;
/// Context each slot gets: a passage (at most 6,000 characters, about 1,500 tokens), the rules and the reply.
const SLOT_CTX: u64 = 4096;

/// Writes the facts pack, its jsonl files and Lightwell's rows for it.
fn finish(lib: &Path, src: &Pack, all: Vec<Entry>, mut d: Done, today: &str) -> Result<Done, String> {
    let bad = conflicts(&all);
    d.entries = all.len();
    d.conflicts = bad.len();
    let disputed: std::collections::HashSet<(String, String)> = bad.iter().filter_map(|g| g.first().map(key)).collect();
    let meta = Pack { id: format!("{}-facts", src.id), name: format!("{}: facts", src.name), kind: src.kind.clone(), licence: src.licence.clone(), source: format!("Facts read from {} by a brain", src.name), facts: 0, built: String::new() };
    let lines: Vec<String> = all
        .iter()
        .enumerate()
        .map(|(n, e)| {
            let note = if disputed.contains(&key(e)) { " (sources disagree on this; check the others)" } else { "" };
            let f = Fact { plugin: meta.id.clone(), id: format!("f{n}"), topic: e.thing.clone(), title: e.thing.clone(), text: format!("{}{note}", e.line()), patch: String::new(), source: format!("{} ({}, {})", e.source, e.pack, e.piece), licence: src.licence.clone() };
            f.to_json(0.0).to_string()
        })
        .collect();
    crate::library::build(lib, &meta, lines.into_iter(), today)?;
    let dir = lib.join(&meta.id);
    let jl = |v: Vec<Value>| v.into_iter().map(|x| x.to_string() + "\n").collect::<String>();
    std::fs::write(dir.join("facts.jsonl"), jl(all.iter().map(Entry::to_json).collect())).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("conflicts.jsonl"), jl(bad.iter().map(|g| json!(g.iter().map(Entry::to_json).collect::<Vec<_>>())).collect())).map_err(|e| e.to_string())?;
    // Lightwell picks the new file up now rather than at the next question; a failure here only delays that.
    let _ = crate::lightwell::sync(lib);
    Ok(d)
}

/// How many passages a trial run reads ("Try 200 passages" in the Library).
pub const TRIAL: usize = 200;

/// The request for one passage, as Lamplight takes it: a doing step, so no thinking (the owner's Qwen 4 rule:
/// `reasoning_effort` is always sent, "off" here; `enable_thinking: false` for other families). Temperature 0 so
/// the same passage gives the same facts.
pub fn body_for(prompt: &str) -> Value {
    json!({
        "messages": [{ "role": "user", "content": prompt }],
        "temperature": 0.0,
        "max_tokens": 2048,
        "stream": true,
        "reasoning_effort": "off",
        "chat_template_kwargs": { "enable_thinking": false }
    })
}

/// One passage through a remote brain (a rented Lamplight endpoint): the reply's text, or why it failed.
pub fn ask_remote(fetch: &dyn crate::outside::Fetch, r: &crate::agent::remote::Remote, prompt: &str, stop: &std::sync::atomic::AtomicBool) -> Result<String, String> {
    use crate::agent::stream::Fail;
    match crate::agent::remote::chat(fetch, r, &body_for(prompt), stop, &mut |_| {}) {
        Ok(out) => Ok(out.content),
        Err(Fail::Stopped) => Err("stopped".into()),
        Err(Fail::Lost(w)) | Err(Fail::Server(w)) => Err(w),
    }
}

/// One passage through a Lamplight server on this computer (the Lab's own, on `port`): the reply's text.
pub fn ask_local(port: u16, prompt: &str, stop: &std::sync::atomic::AtomicBool) -> Result<String, String> {
    use crate::agent::stream::{self, Fail, Wait};
    match stream::chat(port, &body_for(prompt).to_string(), &Wait::default(), stop, &mut |_| {}) {
        Ok(out) => Ok(out.content),
        Err(Fail::Stopped) => Err("stopped".into()),
        Err(Fail::Lost(w)) | Err(Fail::Server(w)) => Err(w),
    }
}

/// The local brain's model file for `here` runs: the chat brain (models.bob) when it is a model on this computer.
fn local_gguf(cfg: &Value, pick: Option<&str>) -> Result<String, String> {
    let model = pick.map(str::to_string).unwrap_or_else(|| cfg["models"]["bob"].as_str().unwrap_or("").to_string()).trim().to_string();
    if model.is_empty() || crate::serverless::is_serverless(&model) || crate::cloud_brains::is_cloud(&model) {
        return Err("Pick a brain on this computer as your main brain first (Models).".into());
    }
    let f = crate::engine::args::resolve(cfg, &model)?;
    if !f.gguf.is_file() {
        return Err(format!("The model file for {model} wasn't found."));
    }
    Ok(f.gguf.to_string_lossy().into_owned())
}

/// The brains on this computer that can read passages ("Pull out facts here"): each catalogue or added brain whose
/// model file is here, as {id, name}, the main brain first.
pub fn brains_here(cfg: &Value, m: &crate::Machine) -> Vec<Value> {
    let main = cfg["models"]["bob"].as_str().unwrap_or("").to_string();
    let mut out: Vec<Value> = crate::models::list(cfg, m)["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| {
            let id = x["id"].as_str()?.to_string();
            local_gguf(cfg, Some(&id)).ok()?;
            Some(json!({ "id": id, "name": x["name"].as_str().unwrap_or(&id) }))
        })
        .collect();
    out.sort_by_key(|x| x["id"] != json!(main));
    out
}

/// POST /api/knowledge/packs/facts {id, all, here, model, slots}: reads a pack's passages with the rented brain (the serverless
/// endpoint in the Rented brain slot), or with `here: true` with your main brain on this computer (a Lab server of its
/// own, like the Lab's tests; free, but it holds the card while it runs), and builds `<id>-facts`. A trial reads the first TRIAL passages; `all: true`
/// reads every one. Using the endpoint bills, so the month's limit is checked first, and the time is added to the
/// rentals ledger. Local callers only.
pub fn post_facts(b: &crate::Brain, c: &crate::Call) -> crate::Reply {
    if !c.local {
        return crate::Reply::err(403, "Only this computer can build knowledge packs.");
    }
    let body = c.body.clone().unwrap_or(Value::Null);
    let id = body.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let all = body.get("all") == Some(&json!(true));
    let here = body.get("here") == Some(&json!(true));
    // On this computer: which brain reads (blank: your main brain) and how many passages at once.
    let model = body.get("model").and_then(Value::as_str).map(str::trim).filter(|m| !m.is_empty()).map(str::to_string);
    let slots = body.get("slots").and_then(Value::as_u64).map(|n| n as usize).unwrap_or(SLOTS).clamp(1, MAX_SLOTS);
    let lib = crate::library::dir(&b.home);
    if !crate::library::valid_id(&id) || !lib.join(&id).join("pack.json").is_file() {
        return crate::Reply::err(400, "no such pack");
    }
    if id.ends_with("-facts") {
        return crate::Reply::ok(json!({ "ok": false, "problems": ["This pack already holds facts."] }));
    }
    let Some(src) = crate::library::packs(&lib).0.into_iter().find(|p| p.id == id) else { return crate::Reply::err(400, "no such pack") };
    if here {
        return facts_here(b, id, all, lib, src, model, slots);
    }
    let (t, remote) = match crate::serverless::job_target(b) {
        Ok(x) => x,
        Err(why) => return crate::Reply::ok(json!({ "ok": false, "problems": [why] })),
    };
    if crate::library_get::busy(&id) {
        return crate::Reply::ok(json!({ "ok": true, "id": id, "already": true }));
    }
    let cfg = b.cfg();
    let rules = rules(&cfg, &b.home);
    crate::library_get::say(&id, "busy", &crate::serverless::waking_line(&t));
    let answer = json!({ "ok": true, "id": id });
    std::thread::spawn(move || {
        let fetch = crate::outside::Curl;
        let stop = std::sync::atomic::AtomicBool::new(false);
        let started = std::time::Instant::now();
        let woke = crate::serverless::wake_with(&mut || crate::serverless::ping_via(&fetch, &t.base, &t.key), crate::serverless::WAKE_LIMIT, &|d| std::thread::sleep(d), &mut |_, _| {});
        crate::serverless::record_chat(&cfg, &t, started.elapsed().as_millis() as f64, true);
        if let crate::serverless::Woke::NotReady { why, .. } = woke {
            crate::library_get::say(&id, "failed", &format!("{} did not start: {why}", t.name));
            return;
        }
        let mut pieces: Vec<(String, String, String, String)> = match crate::library::pieces(&lib.join(&id)) {
            Ok(p) => p.into_iter().map(|(a, b, c)| (a, b.clone(), c, source_of(&src, &b))).collect(),
            Err(e) => {
                crate::library_get::say(&id, "failed", &e);
                return;
            }
        };
        if !all {
            pieces.truncate(TRIAL);
        }
        let busy = std::time::Instant::now();
        let today = crate::agent::run_tools::ymd(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0));
        let mut ask = |p: &str| ask_remote(&fetch, &remote, p, &stop);
        let job = id.clone();
        let r = extract(&lib, &src, &rules, &pieces, &mut ask, &today, &mut |n, of| crate::library_get::say(&job, "busy", &format!("Pulling out facts: passage {n} of {of}.")), &|| false);
        crate::serverless::record_chat(&cfg, &t, busy.elapsed().as_millis() as f64, true);
        match r {
            Ok(d) => {
                let failed = if d.failed > 0 { format!(" {} passages got no answer.", d.failed) } else { String::new() };
                crate::library_get::say(&id, "done", &format!("{} facts from {} passages, {} where sources disagree. They are in the pack {}: facts.{failed}", d.entries, d.passages, d.conflicts, src.name));
            }
            Err(e) => crate::library_get::say(&id, "failed", &e),
        }
    });
    crate::Reply::ok(answer)
}

/// Pull out facts with the main brain on this computer: a Lab server of its own for the run, stopped after.
fn facts_here(b: &crate::Brain, id: String, all: bool, lib: std::path::PathBuf, src: Pack, model: Option<String>, slots: usize) -> crate::Reply {
    let cfg = b.cfg();
    let gguf = match local_gguf(&cfg, model.as_deref()) {
        Ok(g) => g,
        Err(why) => return crate::Reply::ok(json!({ "ok": false, "problems": [why] })),
    };
    if crate::library_get::busy(&id) {
        return crate::Reply::ok(json!({ "ok": true, "id": id, "already": true }));
    }
    let rules = rules(&cfg, &b.home);
    let exe = crate::lab_view::tool(&cfg, &b.machine, "llama-server").path;
    let env = crate::lab_run::child_env(b);
    crate::library_get::say(&id, "busy", "Loading your brain on this computer");
    let answer = json!({ "ok": true, "id": id });
    std::thread::spawn(move || {
        let stop = crate::lab_cut::Signal::default();
        let log = |_: &str| {};
        let srv = match crate::lab_run::start_server(&exe, &gguf, crate::lab_run::Serve { ctx: Some(SLOT_CTX * slots as u64), args: vec!["-np".into(), slots.to_string()], ..Default::default() }, &env, &stop, &log) {
            Ok(s) => s,
            Err(e) => {
                crate::library_get::say(&id, "failed", &format!("Your brain didn't load: {e}"));
                return;
            }
        };
        let mut pieces: Vec<(String, String, String, String)> = match crate::library::pieces(&lib.join(&id)) {
            Ok(p) => p.into_iter().map(|(a, b, c)| (a, b.clone(), c, source_of(&src, &b))).collect(),
            Err(e) => {
                crate::library_get::say(&id, "failed", &e);
                return;
            }
        };
        if !all {
            pieces.truncate(TRIAL);
        }
        let started = std::time::Instant::now();
        let today = crate::agent::run_tools::ymd(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0));
        let port = srv.port;
        let ask = |p: &str| ask_local(port, p, stop.flag());
        let job = id.clone();
        let progress = |n: usize, of: usize| crate::library_get::say(&job, "busy", &format!("Pulling out facts on this computer, {slots} at a time: passage {n} of {of}."));
        let r = extract_parallel(&lib, &src, &rules, &pieces, slots, &ask, &today, &progress, &|| false);
        drop(srv);
        let mins = started.elapsed().as_secs_f64() / 60.0;
        match r {
            Ok(d) => {
                let failed = if d.failed > 0 { format!(" {} passages got no answer.", d.failed) } else { String::new() };
                crate::library_get::say(&id, "done", &format!("{} facts from {} passages in {mins:.0} minutes, {} where sources disagree. They are in the pack {}: facts.{failed}", d.entries, d.passages, d.conflicts, src.name));
            }
            Err(e) => crate::library_get::say(&id, "failed", &e),
        }
    });
    crate::Reply::ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(thing: &str, prop: &str, value: &str, unit: &str, piece: &str) -> Entry {
        Entry { thing: thing.into(), property: prop.into(), value: value.into(), unit: unit.into(), pack: "p".into(), piece: piece.into(), source: "s".into() }
    }

    #[test]
    fn reading_several_at_once_gives_the_same_pack_as_one_at_a_time() {
        let base = std::env::temp_dir().join(format!("facts-par-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let src = Pack { id: "p".into(), name: "P".into(), kind: "yours".into(), licence: "yours".into(), source: "folder".into(), facts: 0, built: String::new() };
        let pieces: Vec<(String, String, String, String)> = (0..23).map(|i| (format!("p-{i}"), format!("Doc {i}"), format!("Item {i} weighs {i} kg."), format!("folder: Doc {i}"))).collect();
        let reply = |p: &str| {
            let n: String = p.rsplit("Item ").next().unwrap_or("").chars().take_while(char::is_ascii_digit).collect();
            Ok::<_, String>(format!("{{\"thing\":\"Item {n}\",\"property\":\"mass\",\"value\":\"{n}\",\"unit\":\"kg\"}}"))
        };
        let one = base.join("one");
        let mut serial = |p: &str| reply(p);
        let a = extract(&one, &src, "", &pieces, &mut serial, "2026-12-08", &mut |_, _| {}, &|| false).unwrap();
        let many = base.join("many");
        let b = extract_parallel(&many, &src, "", &pieces, 4, &reply, "2026-12-08", &|_, _| {}, &|| false).unwrap();
        assert_eq!((a.entries, a.passages, b.entries, b.passages), (23, 23, 23, 23));
        let read = |d: &std::path::Path| std::fs::read_to_string(d.join("p-facts").join("facts.jsonl")).unwrap();
        assert_eq!(read(&one), read(&many));
        assert!(read(&many).contains("\"source\":\"folder: Doc 7\""));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn here_needs_a_brain_on_this_computer() {
        for m in ["", "serverless:abc", "cloud:deepseek-chat"] {
            let cfg = serde_json::json!({ "models": { "bob": m } });
            assert!(super::local_gguf(&cfg, None).unwrap_err().contains("brain on this computer"), "{m}");
        }
    }

    #[test]
    fn each_passage_is_a_doing_step_with_thinking_off() {
        let b = body_for("x");
        assert_eq!(b["reasoning_effort"], "off");
        assert_eq!(b["chat_template_kwargs"]["enable_thinking"], false);
        assert_eq!(b["temperature"], 0.0);
    }

    #[test]
    fn a_reply_becomes_entries_and_chatter_is_ignored() {
        let r = "Here you go:\n```json\n{\"thing\": \"Water at 25 C\", \"property\": \"density\", \"value\": 997, \"unit\": \"kg/m3\"},\n{\"thing\": \"\", \"property\": \"x\", \"value\": \"1\"}\nnot json\n{\"thing\": \"Iron\", \"property\": \"symbol\", \"value\": \"Fe\", \"unit\": \"\"}\n```";
        let got = parse(r, "chem", "c1", "OpenStax");
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].line(), "Water at 25 C: density = 997 kg/m3");
        assert_eq!(got[1].line(), "Iron: symbol = Fe");
        assert_eq!((got[0].pack.as_str(), got[0].piece.as_str()), ("chem", "c1"));
    }

    #[test]
    fn disagreements_are_kept_and_flagged_but_equal_numbers_agree() {
        let all = vec![
            e("RCC", "curing time", "28", "days", "a"),
            e("rcc", "Curing time", "25", "days", "b"),
            e("g", "value", "9.81", "m/s2", "c"),
            e("g", "value", "9.810", "m/s2", "d"),
        ];
        let c = conflicts(&all);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].len(), 2);
        assert_eq!(c[0][0].thing, "RCC");
    }

    #[test]
    fn a_pack_of_facts_is_built_and_searchable() {
        let lib = std::env::temp_dir().join(format!("ls-facts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        let src = Pack { id: "civil".into(), name: "Civil".into(), kind: "yours".into(), licence: "yours".into(), source: "folder".into(), facts: 0, built: String::new() };
        let pieces = vec![
            ("a".to_string(), "Curing".to_string(), "RCC cures in 28 days.".to_string(), "site one".to_string()),
            ("b".to_string(), "FAQ".to_string(), "RCC cure time is 25 days.".to_string(), "site two".to_string()),
            ("c".to_string(), "Broken".to_string(), "x".to_string(), "x".to_string()),
        ];
        let mut ask = |p: &str| -> Result<String, String> {
            assert!(p.starts_with(FORMAT), "the fixed format comes first");
            assert!(p.contains("Never add what you know"), "the skill's rules follow");
            if p.contains("RCC cures in 28 days") { Ok("{\"thing\":\"RCC\",\"property\":\"curing time\",\"value\":\"28\",\"unit\":\"days\"}".into()) }
            else if p.contains("RCC cure time is 25 days") { Ok("{\"thing\":\"RCC\",\"property\":\"curing time\",\"value\":\"25\",\"unit\":\"days\"}".into()) }
            else { Err("the brain didn't answer".into()) }
        };
        let mut seen = 0;
        let rules = crate::skills::all_built_in().into_iter().find(|s| s.name == "extract-facts").unwrap().body;
        let d = extract(&lib, &src, &rules, &pieces, &mut ask, "2026-12-07", &mut |n, _| seen = n, &|| false).unwrap();
        assert_eq!(d, Done { passages: 3, entries: 2, conflicts: 1, failed: 1 });
        assert_eq!(seen, 3);
        let dir = lib.join("civil-facts");
        assert_eq!(std::fs::read_to_string(dir.join("facts.jsonl")).unwrap().lines().count(), 2);
        assert_eq!(std::fs::read_to_string(dir.join("conflicts.jsonl")).unwrap().lines().count(), 1);
        let hits = crate::library::search(&lib, &json!({ "knowledgeLookup": true }), "RCC curing time", 5);
        assert_eq!(hits.len(), 2);
        assert!(hits.iter().all(|h| h.fact.text.contains("sources disagree")), "{:?}", hits.iter().map(|h| &h.fact.text).collect::<Vec<_>>());
        assert!(hits.iter().any(|h| h.fact.source.contains("site one")));
        let _ = std::fs::remove_dir_all(&lib);
    }
}
