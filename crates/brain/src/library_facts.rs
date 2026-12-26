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

/// The job name its skill (crates/brain/skills/extract-facts.md) carries.
pub const JOB: &str = "extract-facts";

/// The fixed part of every passage's prompt: the reply's format, which `parse` depends on. The rules come from the
/// job's skill; fixed text first and the passage last, so a server's prompt cache can reuse the start.
pub const FORMAT: &str = "You extract facts from reference text for a lookup table. Read the passage and write one JSON object per line, nothing else:\n{\"thing\": \"...\", \"property\": \"...\", \"value\": \"...\", \"unit\": \"...\", \"scope\": \"...\"}\nRules:\n";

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
    /// When the fact holds, if only sometimes ("at sea level", "for steel under 400 C"); "" when it always does.
    pub scope: String,
    /// Its passage's quality score (passage_quality), 0 to 1; under 0.7 lookup shows it as low confidence.
    pub quality: f64,
}

impl Default for Entry {
    fn default() -> Self {
        Entry { thing: String::new(), property: String::new(), value: String::new(), unit: String::new(), pack: String::new(), piece: String::new(), source: String::new(), scope: String::new(), quality: 1.0 }
    }
}

impl Entry {
    pub fn to_json(&self) -> Value {
        json!({ "thing": self.thing, "property": self.property, "value": self.value, "unit": self.unit, "scope": self.scope, "quality": self.quality, "pack": self.pack, "piece": self.piece, "source": self.source })
    }
    /// The entry a saved line holds; a line from before scope and quality reads as always true and full quality.
    pub fn from_json(v: &Value) -> Entry {
        let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        Entry { thing: s("thing"), property: s("property"), value: s("value"), unit: s("unit"), pack: s("pack"), piece: s("piece"), source: s("source"), scope: s("scope"), quality: v.get("quality").and_then(Value::as_f64).unwrap_or(1.0).clamp(0.0, 1.0) }
    }
    /// The line lookup finds: "Thing: property = value unit (scope)".
    pub fn line(&self) -> String {
        let v = if self.unit.is_empty() { self.value.clone() } else { format!("{} {}", self.value, self.unit) };
        let prop = if self.scope.is_empty() { self.property.clone() } else { format!("{} ({})", self.property, self.scope) };
        format!("{}: {prop} = {v}{}", self.thing, crate::passage_quality::low_note(self.quality))
    }
}

/// The whole prompt for one passage.
pub fn prompt_for(rules: &str, title: &str, text: &str) -> String {
    let all = text.chars().count() <= MAX_PASSAGE;
    let text = if all { text } else { &text[..crate::page_pieces::cut_at(text, MAX_PASSAGE)] };
    format!("{FORMAT}{}\n\nPassage:\n{}\n{}", rules.trim(), title, text)
}

/// Longest value kept. Longer text is shortened; a longer formula drops its fact, since half a formula is wrong.
const MAX_VALUE: usize = 600;

/// The text in one line of at most `max` characters; None when it is maths too long to keep whole.
fn clean(s: &str, max: usize) -> Option<String> {
    let t = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let long = t.chars().count() > max;
    if long && crate::fact_keys::formula_like(&t) {
        return None;
    }
    Some(if long { crate::js::slice(&t, max) } else { t })
}

/// The entries in a reply: one JSON object a line (a code fence or chatter around them is ignored); an object with
/// no thing, property or value is dropped. LaTeX written with single backslashes is read as meant (`fact_keys`).
pub fn parse(reply: &str, pack: &str, piece: &str, source: &str) -> Vec<Entry> {
    let mut out = Vec::new();
    for line in reply.lines() {
        let l = line.trim().trim_end_matches(',');
        if !l.starts_with('{') {
            continue;
        }
        let Some(v) = crate::fact_keys::json_line(l) else { continue };
        let g = |k: &str, max: usize| clean(&match &v[k] { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), _ => String::new() }, max);
        let (Some(thing), Some(property), Some(value), Some(unit), Some(scope)) = (g("thing", 160), g("property", 80), g("value", MAX_VALUE), g("unit", 40), g("scope", 160)) else { continue };
        let e = Entry { thing, property, value, unit, scope, pack: pack.into(), piece: piece.into(), source: source.into(), ..Entry::default() };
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

/// The key two entries share when they are about the same thing and property (spacing and the case of words ignored,
/// see `fact_keys::name_key`). A scope goes with the property, so "boiling point" at sea level and on a mountain never
/// count as a disagreement.
pub fn key(e: &Entry) -> (String, String) {
    use crate::fact_keys::name_key;
    let p = name_key(&e.property);
    (name_key(&e.thing), if e.scope.trim().is_empty() { p } else { format!("{p} ({})", name_key(&e.scope)) })
}

/// A value as compared: numbers as numbers (so 9.81 and 9.810 agree), else its text, with its unit.
pub(crate) fn norm(e: &Entry) -> String {
    crate::fact_keys::value_key(&e.value, &e.unit)
}

/// Entries that disagree: for each thing and property, all its entries when two sources give it different values. One
/// passage giving several values is a list ("isotopes: C-12, C-13"), so two passages disagree only when they have no
/// value in common.
pub fn conflicts(all: &[Entry]) -> Vec<Vec<Entry>> {
    let mut by: BTreeMap<(String, String), Vec<&Entry>> = BTreeMap::new();
    for e in all {
        by.entry(key(e)).or_default().push(e);
    }
    by.into_values().filter(|g| g.len() > 1 && disagree(g)).map(|g| g.into_iter().cloned().collect()).collect()
}

fn disagree(g: &[&Entry]) -> bool {
    use std::collections::BTreeSet;
    let mut by: BTreeMap<(&str, &str, &str, usize), BTreeSet<String>> = BTreeMap::new();
    for (i, e) in g.iter().enumerate() {
        // A fact that doesn't say where it came from counts as a source of its own.
        let own = if e.piece.is_empty() && e.source.is_empty() { i + 1 } else { 0 };
        by.entry((&e.pack, &e.piece, &e.source, own)).or_default().insert(norm(e));
    }
    let sets: BTreeSet<BTreeSet<String>> = by.into_values().collect();
    let sets: Vec<_> = sets.into_iter().collect();
    sets.iter().enumerate().any(|(i, a)| sets[i + 1..].iter().any(|b| a.is_disjoint(b)))
}

/// What a run did.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Done {
    pub passages: usize,
    pub entries: usize,
    pub conflicts: usize,
    pub failed: usize,
    /// Facts left out (made up, or not standing alone), each with its reason in the pack's rejects.jsonl.
    pub rejected: usize,
}

/// Each passage's quality score (passage_quality; a title marked "(OCR)" came from a page read again by OCR).
fn qualities(pieces: &[(String, String, String, String)]) -> Vec<f64> {
    pieces.iter().map(|(_, title, text, _)| crate::passage_quality::passage_quality(text, title.contains("(OCR)"))).collect()
}

/// A thing that can't stand alone: a pronoun, or a document label ("Chapter 3", "Exercise 7.4.7(a)", "Summary").
fn bad_thing() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"(?i)^(?:it|this|that|these|those|they|them|he|she|its|their|here|there|the\s+(?:above|below|following|former|latter|same|book|chapter|section|paper|table|figure|example|exercise|theorem|lemma|proposition|corollary)|(?:this|that|these|those)\s+\S.*|(?:chapter|section|part|appendix|unit|lecture|exercise|example|problem|figure|table|theorem|lemma|corollary|proposition|remark|equation)\s+[a-z0-9.]+(?:\([a-z0-9]+\))?(?:\s*[:\-–].*)?|\d+(?:\.\d+)+\s+\S.*|introduction|overview|summary|conclusions?|background|preface|foreword|abstract|discussion|methods?|results?|preliminaries|notation|review)$").expect("a fixed pattern"))
}

const QUOTE_STOP: &[&str] = &["a", "an", "the", "of", "in", "on", "at", "to", "for", "and", "or", "is", "are", "was", "were", "be", "by", "with", "what", "which", "who", "whom", "whose", "how", "when", "where", "why", "does", "do", "did", "define", "from", "as", "that", "this", "it", "its", "true", "false", "yes", "no", "none", "null", "all", "any", "each", "every", "some", "many", "most", "few", "more", "less", "other", "another", "such", "same", "different", "only", "both", "either", "neither", "not", "never", "always", "often", "usually", "if", "then", "else", "while", "since", "until", "before", "after", "during", "between", "under", "over", "into", "onto", "out", "up", "down", "off", "about", "against", "through", "per", "via", "than", "so", "but", "yet", "nor", "also", "too", "very", "just", "still", "even", "here", "there"];

fn numbers_in(s: &str) -> Vec<String> {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let r = R.get_or_init(|| regex::Regex::new(r"(?:\d+(?:,\d{3})*(?:\.\d+)?|\.\d+)(?:[eE][+-]?\d+)?").expect("a fixed pattern"));
    r.find_iter(s).map(|m| m.as_str().to_string()).collect()
}

fn canon(n: &str) -> (String, String) {
    let raw = n.replace(',', "").to_lowercase();
    let c = raw.parse::<f64>().ok().filter(|x| x.is_finite()).map(|x| format!("{x}")).unwrap_or_else(|| raw.clone());
    (raw, c)
}

/// Why a fact would be made up, or "" when it is fine: it must stand alone, and every number (with its sign), formula
/// and capitalised name in it must be in the passage (Bob's quote check, PR 493; signs and formulas `fact_keys`). A model filling in a year or a name from memory is caught.
pub fn check_fact(e: &Entry, text: &str, head: &str) -> String {
    if e.thing.trim().is_empty() || e.value.trim().is_empty() {
        return "empty thing or value".into();
    }
    let v = e.value.trim().to_lowercase();
    if bad_thing().is_match(e.thing.trim()) || ["it", "this", "that", "these", "those", "same", "above", "below", "see above", "see below"].contains(&v.as_str()) {
        return "does not stand alone (a pronoun, or a chapter, section or exercise label as its thing)".into();
    }
    let hay = format!("{head}\n{text}");
    let mut nums = std::collections::HashSet::new();
    for n in numbers_in(&hay) {
        let (raw, c) = canon(&n);
        nums.insert(raw);
        nums.insert(c);
    }
    let mut words = std::collections::HashSet::new();
    for w in hay.split(|c: char| !(c.is_alphabetic() || c == '\'' || c == '\u{2019}')).filter(|w| !w.is_empty()) {
        let w = w.to_lowercase();
        words.insert(w.trim_end_matches("'s").trim_end_matches("\u{2019}s").to_string());
        words.insert(w);
    }
    let mut missing: Vec<String> = Vec::new();
    for field in [&e.thing, &e.property, &e.value, &e.scope] {
        for n in numbers_in(field) {
            let (raw, c) = canon(&n);
            if !nums.contains(&raw) && !nums.contains(&c) {
                missing.push(n);
            }
        }
        for (i, w) in field.split(|c: char| !(c.is_alphabetic() || c == '\'' || c == '\u{2019}')).filter(|w| !w.is_empty()).enumerate() {
            // A name: a capital and at least one more letter ("Shannon", "NASA").
            if !(w.chars().next().is_some_and(char::is_uppercase) && w.chars().count() >= 2) {
                continue;
            }
            let base = w.to_lowercase().trim_end_matches("'s").trim_end_matches("\u{2019}s").to_string();
            if base.chars().count() < 2 || (QUOTE_STOP.contains(&base.as_str()) && (i == 0 || w != w.to_uppercase())) {
                continue;
            }
            if !words.contains(&base) {
                missing.push(w.to_string());
            }
        }
    }
    // Signs, formulas, marked symbols and units: 10^3 is not 10^-3, F = m/a is not F = ma.
    missing.extend(crate::fact_keys::not_in(&[&e.thing, &e.property, &e.value, &e.scope], &e.unit, &hay));
    if missing.is_empty() {
        return String::new();
    }
    missing.dedup();
    format!("not in the passage: {}", missing.into_iter().take(6).collect::<Vec<_>>().join(", "))
}

/// The facts of one passage's reply, each carrying that passage's quality; facts that fail `check_fact` go to
/// `rejects` with the reason instead (the pack's rejects.jsonl), so a rule that loses good facts can be seen.
fn read_reply(reply: &str, src: &Pack, id: &str, title: &str, text: &str, source: &str, quality: f64, rejects: &mut Vec<Value>) -> Vec<Entry> {
    let mut out = Vec::new();
    for mut e in parse(reply, &src.id, id, source) {
        let why = check_fact(&e, text, title);
        if why.is_empty() {
            e.quality = quality;
            out.push(e);
        } else {
            rejects.push(json!({ "piece": id, "fact": e.to_json(), "reason": why }));
        }
    }
    out
}

/// Reads `pieces` of pack `src` with `ask`, then builds the facts pack `<src>-facts` in `lib` and writes its
/// facts.jsonl and conflicts.jsonl. A passage whose ask fails is counted and skipped. `progress(done, of)` after each.
pub fn extract(lib: &Path, src: &Pack, rules: &str, pieces: &[(String, String, String, String)], ask: &mut dyn FnMut(&str) -> Result<String, String>, today: &str, progress: &mut dyn FnMut(usize, usize), stop: &dyn Fn() -> bool) -> Result<Done, String> {
    extract_into(lib, src, &facts_pack(src), rules, pieces, ask, today, progress, stop)
}

/// The same, into the facts pack `into` (a trial keeps to a pack of its own, `trial_pack`).
#[allow(clippy::too_many_arguments)]
fn extract_into(lib: &Path, src: &Pack, into: &Pack, rules: &str, pieces: &[(String, String, String, String)], ask: &mut dyn FnMut(&str) -> Result<String, String>, today: &str, progress: &mut dyn FnMut(usize, usize), stop: &dyn Fn() -> bool) -> Result<Done, String> {
    let mut all = Vec::new();
    let mut d = Done::default();
    let q = qualities(pieces);
    let mut rejects = Vec::new();
    for (i, (id, title, text, source)) in pieces.iter().enumerate() {
        if stop() {
            return Err("stopped".into());
        }
        match ask(&prompt_for(rules, title, text)) {
            Ok(r) => all.extend(read_reply(&r, src, id, title, text, source, q[i], &mut rejects)),
            Err(_) => d.failed += 1,
        }
        d.passages += 1;
        progress(i + 1, pieces.len());
    }
    finish(lib, src, into, all, d, rejects, today)
}

/// Reads passages `slots` at a time (a server started with that many slots answers them side by side); entries keep
/// the passages' order, so the pack comes out the same as one at a time. `ask` must be callable from several threads.
pub fn extract_parallel(lib: &Path, src: &Pack, rules: &str, pieces: &[(String, String, String, String)], checkpoint: Option<&Path>, slots: usize, ask: &(dyn Fn(&str) -> Result<String, String> + Sync), today: &str, progress: &(dyn Fn(usize, usize) + Sync), stop: &(dyn Fn() -> bool + Sync)) -> Result<Done, String> {
    parallel_into(lib, src, &facts_pack(src), rules, pieces, checkpoint, slots, ask, today, progress, stop)
}

#[allow(clippy::too_many_arguments)]
fn parallel_into(lib: &Path, src: &Pack, into: &Pack, rules: &str, pieces: &[(String, String, String, String)], checkpoint: Option<&Path>, slots: usize, ask: &(dyn Fn(&str) -> Result<String, String> + Sync), today: &str, progress: &(dyn Fn(usize, usize) + Sync), stop: &(dyn Fn() -> bool + Sync)) -> Result<Done, String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    let out: Vec<std::sync::Mutex<Vec<Entry>>> = pieces.iter().map(|_| std::sync::Mutex::new(Vec::new())).collect();
    // Resuming: passages a checkpoint already holds are not read again; each passage read now is added to it.
    let before = checkpoint.map(|c| read_checkpoint(c, pieces)).unwrap_or_default();
    let mut todo: Vec<usize> = Vec::new();
    for (i, (id, ..)) in pieces.iter().enumerate() {
        match before.get(id) {
            Some(v) => *out[i].lock().unwrap_or_else(|e| e.into_inner()) = v.clone(),
            None => todo.push(i),
        }
    }
    let q = qualities(pieces);
    let rejects_of: Vec<std::sync::Mutex<Vec<Value>>> = pieces.iter().map(|_| std::sync::Mutex::new(Vec::new())).collect();
    let skipped = pieces.len() - todo.len();
    done.store(skipped, Ordering::SeqCst);
    let file = checkpoint.and_then(|c| std::fs::OpenOptions::new().create(true).append(true).open(c).ok()).map(std::sync::Mutex::new);
    std::thread::scope(|s| {
        for _ in 0..slots.clamp(1, MAX_SLOTS) {
            s.spawn(|| loop {
                if stop() {
                    break;
                }
                let Some(&i) = todo.get(next.fetch_add(1, Ordering::SeqCst)) else { break };
                let (id, title, text, source) = &pieces[i];
                match ask(&prompt_for(rules, title, text)) {
                    Ok(r) => {
                        let mut rj = Vec::new();
                        let got = read_reply(&r, src, id, title, text, source, q[i], &mut rj);
                        *rejects_of[i].lock().unwrap_or_else(|e| e.into_inner()) = rj;
                        if let Some(f) = &file {
                            use std::io::Write;
                            let line = json!({ "piece": id, "text": text_mark(title, text), "entries": got.iter().map(Entry::to_json).collect::<Vec<_>>() }).to_string() + "\n";
                            let _ = f.lock().unwrap_or_else(|e| e.into_inner()).write_all(line.as_bytes());
                        }
                        *out[i].lock().unwrap_or_else(|e| e.into_inner()) = got;
                    }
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
    drop(file);
    let all: Vec<Entry> = out.into_iter().flat_map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner())).collect();
    // Rejects of passages read in an earlier run of a resumed job are not kept; those passages' facts are.
    let rejects: Vec<Value> = rejects_of.into_iter().flat_map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner())).collect();
    finish(lib, src, into, all, d, rejects, today)
}

/// Where a passage came from, as its facts record it: the pack's source and the passage's title ("Wikipedia:
/// Entropy", "folder: books/concrete: Curing"), which Lightwell turns into the fact's place in the topic tree.
fn source_of(src: &Pack, title: &str) -> String {
    // Your own files carry a folder path as their source; the passage title is the useful part.
    if title.trim().is_empty() {
        src.source.clone()
    } else if src.kind == "yours" {
        title.trim().to_string()
    } else {
        format!("{}: {}", src.source, title.trim())
    }
}

/// A passage's text as a short mark (FNV-1a), so progress is only carried over to the same text.
fn text_mark(title: &str, text: &str) -> String {
    let h = title.bytes().chain([0]).chain(text.bytes()).fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{h:016x}")
}

/// The passages of `pieces` an earlier run already read: piece id to its entries. A pack built again gives new text
/// the old ids, so a line counts only while its passage still reads the same; one from before lines carried that mark
/// is read again, and so is a torn last line.
pub fn read_checkpoint(path: &Path, pieces: &[(String, String, String, String)]) -> std::collections::HashMap<String, Vec<Entry>> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut out = std::collections::HashMap::new();
    if text.is_empty() {
        return out;
    }
    let now: std::collections::HashMap<&str, String> = pieces.iter().map(|(id, title, text, _)| (id.as_str(), text_mark(title, text))).collect();
    for v in text.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        let Some(id) = v["piece"].as_str() else { continue };
        if v["text"].as_str().is_none_or(|m| now.get(id).is_none_or(|n| n != m)) {
            continue;
        }
        let entries = v["entries"].as_array().into_iter().flatten().map(Entry::from_json);
        out.insert(id.to_string(), entries.collect());
    }
    out
}

/// The checkpoint of a whole-pack run: `<library>/<id>-facts.progress.jsonl`, one line a passage read, kept until
/// the run finishes so a stopped run (closed app, restart, crash) carries on where it was.
pub fn checkpoint_of(lib: &Path, id: &str) -> std::path::PathBuf {
    lib.join(format!("{id}-facts.progress.jsonl"))
}

/// Most passages read at once on this computer.
pub const MAX_SLOTS: usize = 8;
/// Passages read at once by default: a 35B-A3B at about 4,000 tokens a slot fits a 32 GB card four times over the
/// model; unproven in our lab, as we have yet to test (the npc trial measures it).
pub const SLOTS: usize = 4;
/// Context each slot gets: a passage (at most 6,000 characters, about 1,500 tokens), the rules and the reply.
pub(crate) const SLOT_CTX: u64 = 4096;

/// The pack a whole run's facts go into: `<id>-facts`.
fn facts_pack(src: &Pack) -> Pack {
    Pack { id: format!("{}-facts", src.id), name: format!("{}: facts", src.name), kind: src.kind.clone(), licence: src.licence.clone(), source: format!("Facts read from {} by a brain", src.name), facts: 0, built: String::new() }
}

/// The pack a trial's facts go into, so 200 passages never replace a whole pack's facts: `<id>-trial-facts`. A whole
/// run removes it once its own facts are in place.
fn trial_pack(src: &Pack) -> Pack {
    // A pack id is at most 64 characters.
    let short: String = src.id.chars().take(52).collect();
    Pack { id: format!("{short}-trial-facts"), name: format!("{} (trial): facts", src.name), ..facts_pack(src) }
}

/// Writes the facts pack `meta`, its jsonl files and Lightwell's rows for it.
fn finish(lib: &Path, src: &Pack, meta: &Pack, all: Vec<Entry>, mut d: Done, rejects: Vec<Value>, today: &str) -> Result<Done, String> {
    let bad = conflicts(&all);
    d.rejected = rejects.len();
    d.entries = all.len();
    d.conflicts = bad.len();
    let disputed: std::collections::HashSet<(String, String)> = bad.iter().filter_map(|g| g.first().map(key)).collect();
    let lines: Vec<String> = all
        .iter()
        .enumerate()
        .map(|(n, e)| {
            let note = if disputed.contains(&key(e)) { " (sources disagree on this; check the others)" } else { "" };
            let f = Fact { plugin: meta.id.clone(), id: format!("f{n}"), topic: e.thing.clone(), title: e.thing.clone(), text: format!("{}{note}", e.line()), patch: String::new(), source: format!("{} ({}, {})", e.source, e.pack, e.piece), date: String::new(), licence: src.licence.clone(), ..Fact::default() };
            f.to_json(0.0).to_string()
        })
        .collect();
    crate::library::build(lib, meta, lines.into_iter(), today)?;
    // Facts are only as good as the passages they were read from, so they carry that pack's reader.
    crate::library::copy_reader(lib, &src.id, &meta.id);
    if meta.id == facts_pack(src).id {
        let _ = crate::library::remove(lib, &trial_pack(src).id);
    }
    let dir = lib.join(&meta.id);
    let jl = |v: Vec<Value>| v.into_iter().map(|x| x.to_string() + "\n").collect::<String>();
    std::fs::write(dir.join("facts.jsonl"), jl(all.iter().map(Entry::to_json).collect())).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("conflicts.jsonl"), jl(bad.iter().map(|g| json!(g.iter().map(Entry::to_json).collect::<Vec<_>>())).collect())).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("rejects.jsonl"), jl(rejects)).map_err(|e| e.to_string())?;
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
pub(crate) fn local_gguf(cfg: &Value, pick: Option<&str>) -> Result<String, String> {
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
/// own, like the Lab's tests; free, but it holds the card while it runs). `all: true` reads every passage into
/// `<id>-facts`; a trial reads the first TRIAL passages into a pack of its own, `<id>-trial-facts`. Using the endpoint bills, so the month's limit is checked first, and the time is added to the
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
    if crate::library::holds_facts(&lib, &id) {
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
        let into = if all { facts_pack(&src) } else { trial_pack(&src) };
        let r = extract_into(&lib, &src, &into, &rules, &pieces, &mut ask, &today, &mut |n, of| crate::library_get::say(&job, "busy", &format!("Pulling out facts: passage {n} of {of}.")), &|| false);
        crate::serverless::record_chat(&cfg, &t, busy.elapsed().as_millis() as f64, true);
        match r {
            Ok(d) => {
                let failed = if d.failed > 0 { format!(" {} passages got no answer.", d.failed) } else { String::new() };
                crate::library_get::say(&id, "done", &format!("{} facts from {} passages, {} where sources disagree. They are in the pack {}.{failed}", d.entries, d.passages, d.conflicts, into.name));
            }
            Err(e) => crate::library_get::say(&id, "failed", &e),
        }
    });
    crate::Reply::ok(answer)
}

/// Pull out facts with the main brain on this computer: a Lab server of its own for the run, stopped after.
/// What a run on this computer needs, gathered on the request's thread.
pub(crate) struct Here {
    pub gguf: String,
    pub rules: String,
    pub exe: std::path::PathBuf,
    pub env: Vec<(String, String)>,
}

pub(crate) fn here_of(b: &crate::Brain, model: Option<&str>) -> Result<Here, String> {
    let cfg = b.cfg();
    let gguf = local_gguf(&cfg, model)?;
    Ok(Here { gguf, rules: rules(&cfg, &b.home), exe: crate::lab_view::tool(&cfg, &b.machine, "llama-server").path, env: crate::lab_run::child_env(b) })
}

/// Stop flags of the runs on this computer, by pack id (Stop in the Library; a stopped whole run resumes).
fn stops() -> &'static std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>> {
    static S: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, std::sync::Arc<std::sync::atomic::AtomicBool>>>> = std::sync::OnceLock::new();
    S.get_or_init(Default::default)
}

fn facts_here(b: &crate::Brain, id: String, all: bool, lib: std::path::PathBuf, src: Pack, model: Option<String>, slots: usize) -> crate::Reply {
    let h = match here_of(b, model.as_deref()) {
        Ok(h) => h,
        Err(why) => return crate::Reply::ok(json!({ "ok": false, "problems": [why] })),
    };
    if crate::library_get::busy(&id) {
        return crate::Reply::ok(json!({ "ok": true, "id": id, "already": true }));
    }
    crate::library_get::say(&id, "busy", "Loading your brain on this computer");
    let answer = json!({ "ok": true, "id": id });
    std::thread::spawn(move || run_here(&h, &id, all, &lib, &src, slots));
    crate::Reply::ok(answer)
}

/// Reads a pack's passages with a brain on this computer, in a server of its own for the run; a whole run keeps a
/// checkpoint and carries on from it. Reports through the pack's job line.
fn run_here(h: &Here, id: &str, all: bool, lib: &Path, src: &Pack, slots: usize) {
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    stops().lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), flag.clone());
    let stopped = || flag.load(std::sync::atomic::Ordering::SeqCst);
    let sig = crate::lab_cut::Signal::default();
    let log = |_: &str| {};
    let srv = match crate::lab_run::start_server(&h.exe, &h.gguf, crate::lab_run::Serve { ctx: Some(SLOT_CTX * slots as u64), args: vec!["-np".into(), slots.to_string()], ..Default::default() }, &h.env, &sig, &log) {
        Ok(s) => s,
        Err(e) => {
            crate::library_get::say(id, "failed", &format!("Your brain didn't load: {e}"));
            return;
        }
    };
    let mut pieces: Vec<(String, String, String, String)> = match crate::library::pieces(&lib.join(id)) {
        Ok(p) => p.into_iter().map(|(a, b, c)| (a, b.clone(), c, source_of(src, &b))).collect(),
        Err(e) => {
            crate::library_get::say(id, "failed", &e);
            return;
        }
    };
    if !all {
        pieces.truncate(TRIAL);
    }
    let started = std::time::Instant::now();
    let today = crate::agent::run_tools::ymd(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0));
    let port = srv.port;
    let ask = |p: &str| ask_local(port, p, &flag);
    let progress = |n: usize, of: usize| crate::library_get::say(id, "busy", &format!("Pulling out facts on this computer, {slots} at a time: passage {n} of {of}."));
    let cp = checkpoint_of(lib, id);
    // Before a whole pack (not a resumed one), the brain must read the golden set right; a brain that misreads
    // would fill the pack with wrong facts.
    if all && read_checkpoint(&cp, &pieces).is_empty() {
        crate::library_get::say(id, "busy", "Checking this brain reads facts right before it reads the whole pack");
        let s = crate::facts_fidelity::check(&h.rules, &ask);
        if !s.passes() && !stopped() {
            drop(srv);
            stops().lock().unwrap_or_else(|e| e.into_inner()).remove(id);
            crate::library_get::say(id, "failed", &format!("This brain read {} of {} known facts right ({:.0}%, {} wrong), under the {:.0}% bar, so the pack was not read. Pick a stronger brain under Read with.", s.found, s.expected, s.fidelity() * 100.0, s.wrong, crate::facts_fidelity::GATE * 100.0));
            return;
        }
    }
    let into = if all { facts_pack(src) } else { trial_pack(src) };
    let r = parallel_into(lib, src, &into, &h.rules, &pieces, all.then_some(cp.as_path()), slots, &ask, &today, &progress, &stopped);
    drop(srv);
    stops().lock().unwrap_or_else(|e| e.into_inner()).remove(id);
    let mins = started.elapsed().as_secs_f64() / 60.0;
    match r {
        Ok(d) => {
            let failed = if d.failed > 0 { format!(" {} passages got no answer; run it again to read just those.", d.failed) } else { String::new() };
            // A whole run that read every passage needs its checkpoint no more.
            if all && d.failed == 0 {
                let _ = std::fs::remove_file(&cp);
            }
            let rejected = if d.rejected > 0 { format!(" {} facts were left out as not in their passage; see rejects.jsonl in the facts pack.", d.rejected) } else { String::new() };
            crate::library_get::say(id, "done", &format!("{} facts from {} passages in {mins:.0} minutes, {} where sources disagree. They are in the pack {}.{failed}{rejected}", d.entries, d.passages, d.conflicts, into.name));
        }
        Err(e) if stopped() => {
            let kept = read_checkpoint(&cp, &pieces).len();
            crate::library_get::say(id, "stopped", &format!("Stopped after {kept} of {} passages. Resume carries on from there.", pieces.len()));
            let _ = e;
        }
        Err(e) => crate::library_get::say(id, "failed", &e),
    }
}

/// POST /api/knowledge/packs/facts/stop {id}: stops a run on this computer; a whole run resumes from where it was.
pub fn post_stop(_b: &crate::Brain, c: &crate::Call) -> crate::Reply {
    let id = c.body.as_ref().and_then(|v| v.get("id")).and_then(Value::as_str).unwrap_or("").to_string();
    match stops().lock().unwrap_or_else(|e| e.into_inner()).get(&id) {
        Some(f) => {
            f.store(true, std::sync::atomic::Ordering::SeqCst);
            crate::library_get::say(&id, "busy", "Stopping after the passages being read");
            crate::Reply::ok(json!({ "ok": true }))
        }
        None => crate::Reply::ok(json!({ "ok": false, "problems": ["Nothing is running for that pack."] })),
    }
}

/// A pack id from a name: lower case letters, digits and dashes.
pub fn id_from(name: &str) -> String {
    let k = crate::lightwell::key_of(name).replace(' ', "-");
    let k: String = k.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(56).collect();
    if k.is_empty() { "digest".into() } else { k }
}

/// The pack a digested folder goes in. "Dog facts" becomes dog-files: `<name>-facts` is where the facts read from the
/// pack `<name>` go, and one would replace the other. A pack digested under such a name before keeps it.
fn digest_id(lib: &Path, name: &str) -> String {
    let id = id_from(name);
    match id.strip_suffix("-facts") {
        Some(base) if crate::library::holds_facts(lib, &id) || !lib.join(&id).join("pack.json").is_file() => format!("{base}-files"),
        _ => id,
    }
}

/// POST /api/knowledge/digest {path, name, model, slots}: Digest into knowledge. Reads a folder of your files into a
/// pack (once; the pack is kept), then pulls the facts out of every passage with a brain on this computer, resuming
/// where an earlier run stopped, into Lightwell. Stop with /api/knowledge/packs/facts/stop; Start again resumes.
pub fn post_digest(b: &crate::Brain, c: &crate::Call) -> crate::Reply {
    if !c.local {
        return crate::Reply::err(403, "Only this computer can add knowledge.");
    }
    let body = c.body.clone().unwrap_or(Value::Null);
    let s = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let dir = std::path::PathBuf::from(s("path"));
    if !dir.is_dir() {
        return crate::Reply::ok(json!({ "ok": false, "problems": ["That folder isn't there."] }));
    }
    let name = if s("name").is_empty() { dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Digested".into()) } else { s("name") };
    let lib = crate::library::dir(&b.home);
    let id = digest_id(&lib, &name);
    let model = Some(s("model")).filter(|m| !m.is_empty());
    let slots = body.get("slots").and_then(Value::as_u64).map(|n| n as usize).unwrap_or(SLOTS).clamp(1, MAX_SLOTS);
    let h = match here_of(b, model.as_deref()) {
        Ok(h) => h,
        Err(why) => return crate::Reply::ok(json!({ "ok": false, "problems": [why] })),
    };
    if crate::library_get::busy(&id) {
        return crate::Reply::ok(json!({ "ok": true, "id": id, "already": true }));
    }
    let licence = "Your own files; kept on this computer".to_string();
    let meta = Pack { id: id.clone(), name: name.clone(), kind: "yours".into(), licence: licence.clone(), source: "your files".into(), facts: 0, built: String::new() };
    // A pack an older reader made is read from the folder again: its equations and tables may be broken.
    let have = crate::library::packs(&lib).0.into_iter().find(|p| p.id == id && !crate::library::stale(&lib, p));
    crate::library_get::say(&id, "busy", if have.is_some() { "Loading your brain on this computer" } else { "Reading the folder" });
    let answer = json!({ "ok": true, "id": id });
    let reading = b.twin();
    std::thread::spawn(move || {
        let src = match have {
            Some(p) => p,
            None => {
                let today = crate::agent::run_tools::ymd(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0));
                let r = crate::library::build_from(&lib, &meta, &today, &mut |add: &mut dyn FnMut(crate::knowledge::Fact)| {
                    crate::equation_reader_run::during(&reading, &id, || crate::library_get::read_folder(&dir, false, &licence, add));
                    Ok(())
                });
                if let Err(e) = r {
                    crate::library_get::say(&id, "failed", &e);
                    return;
                }
                meta
            }
        };
        run_here(&h, &id, true, &lib, &src, slots);
    });
    crate::Reply::ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(thing: &str, prop: &str, value: &str, unit: &str, piece: &str) -> Entry {
        Entry { thing: thing.into(), property: prop.into(), value: value.into(), unit: unit.into(), pack: "p".into(), piece: piece.into(), source: "s".into(), ..Entry::default() }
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
        let b = extract_parallel(&many, &src, "", &pieces, None, 4, &reply, "2026-12-08", &|_, _| {}, &|| false).unwrap();
        assert_eq!((a.entries, a.passages, b.entries, b.passages), (23, 23, 23, 23));
        let read = |d: &std::path::Path| std::fs::read_to_string(d.join("p-facts").join("facts.jsonl")).unwrap();
        assert_eq!(read(&one), read(&many));
        assert!(read(&many).contains("\"source\":\"folder: Doc 7\""));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_stopped_run_carries_on_from_its_checkpoint() {
        let lib = std::env::temp_dir().join(format!("facts-resume-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        std::fs::create_dir_all(&lib).unwrap();
        let src = Pack { id: "p".into(), name: "P".into(), kind: "yours".into(), licence: "yours".into(), source: "folder".into(), facts: 0, built: String::new() };
        let pieces: Vec<(String, String, String, String)> = (0..10).map(|i| (format!("p-{i}"), format!("Doc {i}"), format!("Item {i} weighs {i} kg."), "folder".to_string())).collect();
        let asked = std::sync::atomic::AtomicUsize::new(0);
        let reply = |p: &str| {
            asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let n: String = p.rsplit("Item ").next().unwrap_or("").chars().take_while(char::is_ascii_digit).collect();
            Ok::<_, String>(format!("{{\"thing\":\"Item {n}\",\"property\":\"mass\",\"value\":\"{n}\",\"unit\":\"kg\"}}"))
        };
        let cp = checkpoint_of(&lib, "p");
        // The first run stops after 4 passages (as a closed app would).
        let first = extract_parallel(&lib, &src, "", &pieces, Some(&cp), 1, &reply, "2026-12-08", &|_, _| {}, &|| asked.load(std::sync::atomic::Ordering::SeqCst) >= 4);
        assert!(first.is_err());
        assert_eq!(read_checkpoint(&cp, &pieces).len(), 4);
        let d = extract_parallel(&lib, &src, "", &pieces, Some(&cp), 3, &reply, "2026-12-08", &|_, _| {}, &|| false).unwrap();
        assert_eq!((d.passages, d.entries), (10, 10));
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 10, "no passage read twice");
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn progress_from_other_text_is_not_carried_over_and_a_trial_leaves_whole_facts_alone() {
        let lib = std::env::temp_dir().join(format!("facts-trial-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        std::fs::create_dir_all(&lib).unwrap();
        let src = Pack { id: "p".into(), name: "P".into(), kind: "yours".into(), licence: "yours".into(), source: "folder".into(), facts: 0, built: String::new() };
        let at = |n: &str| vec![("p-0".to_string(), "Doc".to_string(), format!("Item A weighs {n} kg."), "folder".to_string())];
        let reply = |p: &str| {
            let n: String = p.rsplit("weighs ").next().unwrap_or("").chars().take_while(char::is_ascii_digit).collect();
            Ok::<_, String>(format!("{{\"thing\":\"Item A\",\"property\":\"mass\",\"value\":\"{n}\",\"unit\":\"kg\"}}"))
        };
        let facts = |id: &str| std::fs::read_to_string(lib.join(id).join("facts.jsonl")).unwrap_or_default();
        let cp = checkpoint_of(&lib, "p");
        // Left by an older version: no mark of the text it was read from.
        std::fs::write(&cp, "{\"piece\":\"p-0\",\"entries\":[{\"thing\":\"Item A\",\"property\":\"mass\",\"value\":\"1\"}]}\n").unwrap();
        extract_parallel(&lib, &src, "", &at("5"), Some(&cp), 1, &reply, "2026-12-23", &|_, _| {}, &|| false).unwrap();
        assert!(facts("p-facts").contains("\"value\":\"5\""), "{}", facts("p-facts"));
        // The pack was built again with other text under the same id.
        extract_parallel(&lib, &src, "", &at("7"), Some(&cp), 1, &reply, "2026-12-23", &|_, _| {}, &|| false).unwrap();
        assert!(facts("p-facts").contains("\"value\":\"7\""));
        assert_eq!(read_checkpoint(&cp, &at("7")).len(), 1);
        // A trial has its own pack; the next whole run clears it away.
        parallel_into(&lib, &src, &trial_pack(&src), "", &at("9"), None, 1, &reply, "2026-12-23", &|_, _| {}, &|| false).unwrap();
        assert!(facts("p-facts").contains("\"value\":\"7\"") && facts("p-trial-facts").contains("\"value\":\"9\""));
        extract_parallel(&lib, &src, "", &at("7"), None, 1, &reply, "2026-12-23", &|_, _| {}, &|| false).unwrap();
        assert!(!lib.join("p-trial-facts").exists());
        assert!(crate::library::valid_id(&trial_pack(&Pack { id: "x".repeat(58), ..src }).id));
        let _ = std::fs::remove_dir_all(&lib);
    }

    #[test]
    fn formulas_reach_the_pack_whole_or_not_at_all() {
        let text = "Newton's second law is $F = ma$. Planck's constant is $6.626 \\times 10^{-34}$ J s. The ratio is $\\frac{a}{b}$.";
        let src = Pack { id: "p".into(), name: "P".into(), kind: "yours".into(), licence: String::new(), source: String::new(), facts: 0, built: String::new() };
        let line = |v: &str| format!("{{\"thing\":\"law\",\"property\":\"form\",\"value\":\"{v}\"}}\n");
        let good = [r"$F = ma$", r"$6.626 \times 10^{-34}$", r"\frac{a}{b}", r"\\frac{a}{b}"].map(line).concat();
        let bad = ["F = m/a", r"6.626 \times 10^{34}", r"\frac{b}{a}"].map(line).concat();
        let mut rejects = Vec::new();
        let got = read_reply(&(good + &bad), &src, "p-0", "Laws", text, "s", 1.0, &mut rejects);
        assert_eq!(got.iter().map(|e| e.value.as_str()).collect::<Vec<_>>(), [r"$F = ma$", r"$6.626 \times 10^{-34}$", r"\frac{a}{b}", r"\frac{a}{b}"]);
        assert_eq!(rejects.len(), 3, "{rejects:?}");
        // Too long to keep whole: left out, not cut.
        assert!(parse(&line(&format!("x = {}1", "a + ".repeat(200))), "p", "p-0", "s").is_empty());
    }

    #[test]
    fn a_list_in_one_passage_is_not_a_disagreement() {
        let iso = |v: &str, piece: &str| e("Carbon", "isotope", v, "", piece);
        assert!(conflicts(&[iso("C-12", "a"), iso("C-13", "a")]).is_empty());
        assert!(conflicts(&[iso("C-12", "a"), iso("C-13", "a"), iso("C-12", "b")]).is_empty());
        assert_eq!(conflicts(&[iso("C-12", "a"), iso("C-13", "a"), iso("C-14", "b")]).len(), 1);
        assert_eq!(conflicts(&[e("Plant", "output", "5", "MW", "a"), e("Plant", "output", "5", "mW", "b")]).len(), 1);
    }

    #[test]
    fn digest_names_become_pack_ids_and_own_files_keep_titles_only() {
        assert_eq!(id_from("Techniques papers"), "techniques-papers");
        assert_eq!(id_from("  MIT: 8.01 Mechanics!"), "mit-8-01-mechanics");
        assert_eq!(id_from("???"), "digest");
        let lib = std::env::temp_dir().join(format!("ls-digest-id-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&lib);
        assert_eq!((digest_id(&lib, "Dog facts").as_str(), digest_id(&lib, "Dogs").as_str(), digest_id(&lib, "Facts").as_str()), ("dog-files", "dogs", "facts"));
        std::fs::create_dir_all(lib.join("dog-facts")).unwrap();
        std::fs::write(lib.join("dog-facts/pack.json"), "{}").unwrap();
        assert_eq!(digest_id(&lib, "Dog facts"), "dog-facts", "digested before");
        std::fs::write(lib.join("dog-facts/facts.jsonl"), "").unwrap();
        assert_eq!(digest_id(&lib, "Dog facts"), "dog-files", "the facts read from the pack dog");
        let _ = std::fs::remove_dir_all(&lib);
        let mine = Pack { id: "x".into(), name: "X".into(), kind: "yours".into(), licence: String::new(), source: "your files".into(), facts: 0, built: String::new() };
        assert_eq!(source_of(&mine, "moe-cut/2510.13999: Method"), "moe-cut/2510.13999: Method");
        let wp = Pack { kind: "reference".into(), source: "Wikipedia".into(), ..mine };
        assert_eq!(source_of(&wp, "Entropy"), "Wikipedia: Entropy");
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
            // The second fact's 40 is in no passage: a made-up fact, left out and logged.
            if p.contains("RCC cures in 28 days") { Ok("{\"thing\":\"RCC\",\"property\":\"curing time\",\"value\":\"28\",\"unit\":\"days\"}\n{\"thing\":\"RCC\",\"property\":\"strength\",\"value\":\"40\",\"unit\":\"MPa\"}".into()) }
            else if p.contains("RCC cure time is 25 days") { Ok("{\"thing\":\"RCC\",\"property\":\"curing time\",\"value\":\"25\",\"unit\":\"days\"}".into()) }
            else { Err("the brain didn't answer".into()) }
        };
        let mut seen = 0;
        let rules = crate::skills::all_built_in().into_iter().find(|s| s.name == "extract-facts").unwrap().body;
        let d = extract(&lib, &src, &rules, &pieces, &mut ask, "2026-12-07", &mut |n, _| seen = n, &|| false).unwrap();
        assert_eq!(d, Done { passages: 3, entries: 2, conflicts: 1, failed: 1, rejected: 1 });
        assert!(std::fs::read_to_string(lib.join("civil-facts").join("rejects.jsonl")).unwrap().contains("not in the passage: 40"), "the made-up fact is logged with its reason");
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
