//! The activation monitor's sums (Bob's public/lab-watch-math.js), as pure functions over a recording.
//!
//! A recording (format "bob-expert-recording", version 1) is what a model's routers picked while it read a few simple
//! questions per skill and wrote the answers: for every word, for every layer, the experts (or neuron groups, or
//! attention heads) it picked. The first `prompt` words of a clip are the question; the rest are its own answer read
//! back. Everything the viewer shows is worked out here from that, with no round trip.
//!
//! Left out on purpose (they only serve Bob's 3D block and the chat cube): the load-in/load-out voxel orders,
//! the live-trace helpers, the cube's skill map, and the video file name.
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const NAME: &str = "fNRI";
pub const LONG_NAME: &str = "Functional Neural Response Imager";
pub const FORMAT: &str = "bob-expert-recording";
pub const VERSION: i64 = 1;
pub const MAX_CLIPS: usize = 200;
pub const MAX_WORDS: usize = 400;
pub const MAX_LAYERS: usize = 400;
pub const MAX_EXPERTS: usize = 4096;
pub const MAX_SKILLS: usize = 16;

/// An expert leans to a skill from this strength; it is mostly that skill's from `MOSTLY`.
pub const LEANS: f64 = 0.15;
pub const MOSTLY: f64 = 0.5;
/// An all-rounder was picked at least this many times per skill.
pub const EVEN_PICKS: u32 = 4;
/// The coverage cuts the Lab offers ("keep what every skill needs").
pub const COVERS: [f64; 3] = [0.99, 0.95, 0.9];
pub const PATTERN_CHOICES: [usize; 4] = [6, 8, 12, 16];
pub const PATTERN_DEFAULT: usize = 8;
pub const PATTERN_SAMPLE: usize = 6000;
pub const PATTERN_ROUNDS: usize = 10;
pub const DIAL_MAX: f64 = 4.0;
pub const MAX_DIALS: usize = 20000;

/// One letter per skill, so the colours are never the only way to tell skills apart.
pub fn letter(i: usize) -> char { (b'A' + (i % 16) as u8) as char }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skill { pub id: String, pub label: String }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    pub name: String,
    pub experts: usize,
    pub layers: usize,
    pub used: usize,
    /// "experts", "neurons" (neuron groups of a dense model) or "heads" (attention heads).
    pub kind: String,
    pub neurons: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clip {
    pub skill: String,
    pub question: String,
    pub answer: String,
    pub prompt: usize,
    pub words: Vec<String>,
    /// e[word][layer] = the ids picked.
    pub e: Vec<Vec<Vec<usize>>>,
    pub last: String,
    /// How hard each layer worked for each word (neuron-group and head scans), for the per-layer strip.
    pub a: Option<Vec<Vec<f64>>>,
    /// A skill index for every word instead of one for the clip (the patterns found use it).
    pub by: Option<Vec<usize>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recording {
    pub id: String,
    pub name: String,
    pub when: String,
    pub engine: String,
    pub brain: Shape,
    pub skills: Vec<Skill>,
    pub clips: Vec<Clip>,
    /// Patterns found: (label, words in it), when the skills are patterns.
    pub patterns: Vec<(String, usize)>,
}

fn cut(s: &str, n: usize) -> String { s.chars().take(n).collect() }
fn text(v: Option<&Value>, n: usize) -> String {
    match v { Some(Value::String(s)) => cut(s, n), Some(Value::Null) | None => String::new(), Some(o) => cut(&o.to_string(), n) }
}
fn num(v: Option<&Value>) -> f64 {
    match v { Some(Value::Number(x)) => x.as_f64().unwrap_or(f64::NAN), Some(Value::String(s)) => s.trim().parse().unwrap_or(f64::NAN), Some(Value::Bool(b)) => *b as u8 as f64, _ => f64::NAN }
}
fn idx(v: &Value, max: usize) -> Option<usize> {
    let f = v.as_f64()?;
    if f.fract() == 0.0 && f >= 0.0 && (f as usize) < max { Some(f as usize) } else { None }
}

/// Reads a recording from any JSON into a clean one, or says in words why it is not one. Nothing is trusted: sizes
/// are capped, ids checked, text cut to length.
pub fn clean_recording(j: &Value) -> Result<Recording, String> {
    if j.get("format").and_then(Value::as_str) != Some(FORMAT) { return Err("This is not an expert recording from the Lab.".into()); }
    if num(j.get("version")) != VERSION as f64 { return Err("This recording was made by a newer version. Update to open it.".into()); }
    let b = j.get("brain").cloned().unwrap_or(Value::Null);
    let (experts, layers) = (num(b.get("experts")), num(b.get("layers")));
    let ok = |n: f64, max: usize| n.fract() == 0.0 && n >= 1.0 && n <= max as f64;
    if !ok(experts, MAX_EXPERTS) || !ok(layers, MAX_LAYERS) { return Err("This recording does not say how many experts and layers the model has.".into()); }
    let (experts, layers) = (experts as usize, layers as usize);
    let skills: Vec<Skill> = j.get("skills").and_then(Value::as_array).map(|a| a.as_slice()).unwrap_or(&[]).iter().take(MAX_SKILLS)
        .map(|s| { let id = text(s.get("id"), 40); let lab = s.get("label").filter(|x| !x.is_null() && x.as_str() != Some("")).or(s.get("id")); Skill { label: text(lab, 60), id } })
        .filter(|s| !s.id.is_empty()).collect();
    if skills.is_empty() { return Err("This recording has no skills in it.".into()); }
    let ids: HashSet<&str> = skills.iter().map(|s| s.id.as_str()).collect();
    let mut clips = vec![];
    for c in j.get("clips").and_then(Value::as_array).map(|a| a.as_slice()).unwrap_or(&[]).iter().take(MAX_CLIPS) {
        let skill = c.get("skill").and_then(Value::as_str).unwrap_or("");
        let (Some(e), Some(words)) = (c.get("e").and_then(Value::as_array), c.get("words").and_then(Value::as_array)) else { continue };
        if !ids.contains(skill) { continue; }
        let n = e.len().min(words.len()).min(MAX_WORDS);
        if n == 0 { continue; }
        let rows: Vec<Vec<Vec<usize>>> = e[..n].iter().map(|row| (0..layers).map(|l| {
            row.get(l).and_then(Value::as_array).map(|ids| ids.iter().filter_map(|x| idx(x, experts)).take(64).collect()).unwrap_or_default()
        }).collect()).collect();
        let a = c.get("a").and_then(Value::as_array).filter(|a| a.len() >= n).map(|a| a[..n].iter().map(|row| (0..layers).map(|l| {
            let v = row.get(l).and_then(Value::as_f64).unwrap_or(0.0); if v.is_finite() && v > 0.0 { v } else { 0.0 }
        }).collect()).collect());
        let p = num(c.get("prompt")); let p = if p.is_finite() { p.trunc().max(0.0) as usize } else { 0 };
        clips.push(Clip {
            skill: skill.to_string(), question: text(c.get("question"), 500), answer: text(c.get("answer"), 4000), prompt: p.min(n),
            words: words[..n].iter().map(|w| text(Some(w), 80)).collect(), e: rows, last: text(c.get("last"), 80), a, by: None,
        });
    }
    if clips.is_empty() { return Err("This recording has no questions in it.".into()); }
    let kind = match b.get("kind").and_then(Value::as_str) { Some("neurons") => "neurons", Some("heads") => "heads", _ => "experts" };
    let used = num(b.get("used")); let used = if used.is_finite() { used.clamp(0.0, 64.0) as usize } else { 0 };
    let neurons = num(b.get("neurons")); let neurons = if neurons.is_finite() { neurons.floor().clamp(0.0, 1e7) as u64 } else { 0 };
    Ok(Recording {
        id: text(j.get("id"), 80), name: text(j.get("name"), 120), when: text(j.get("when"), 20), engine: text(j.get("engine"), 60),
        brain: Shape { name: text(b.get("name"), 120), experts, layers, used, kind: kind.into(), neurons }, skills, clips, patterns: vec![],
    })
}

pub fn is_neurons(r: &Recording) -> bool { r.brain.kind == "neurons" }
pub fn is_heads(r: &Recording) -> bool { r.brain.kind == "heads" }

/// Which skill each expert leans to, how strongly, and the totals the viewer shows.
#[derive(Clone, Debug, Default)]
pub struct Spec {
    /// top[l][e] = skill index, or -1 when never picked.
    pub top: Vec<Vec<i32>>,
    /// 0 = every skill uses it alike, 1 = only this skill did (and often enough to trust that).
    pub strength: Vec<Vec<f64>>,
    pub share: Vec<Vec<Option<Vec<f64>>>>,
    pub picks: Vec<Vec<u32>>,
    /// Words read per skill.
    pub words: Vec<u64>,
    /// Per skill: (experts that lean to it, experts mostly its own).
    pub per: Vec<(u32, u32)>,
    /// 0-100: how alike the skills' experts are.
    pub blend: i64,
    pub used: usize,
    pub total: usize,
    /// All-rounders: every skill uses it about alike, and often.
    pub even: Vec<Vec<bool>>,
    pub evens: usize,
    /// count[l][e][s] = picks of expert e on layer l while reading skill s.
    pub count: Vec<Vec<Vec<u32>>>,
}

fn skill_index(r: &Recording) -> HashMap<&str, usize> { r.skills.iter().enumerate().map(|(i, s)| (s.id.as_str(), i)).collect() }

pub fn specialise(r: &Recording) -> Spec {
    let (s_n, l_n, e_n) = (r.skills.len(), r.brain.layers, r.brain.experts);
    let at = skill_index(r);
    let mut count = vec![vec![vec![0u32; s_n]; e_n]; l_n];
    let mut words = vec![0u64; s_n];
    for c in &r.clips {
        let Some(&s0) = at.get(c.skill.as_str()) else { continue };
        for (w, row) in c.e.iter().enumerate() {
            let s = c.by.as_ref().and_then(|b| b.get(w).copied()).unwrap_or(s0).min(s_n.saturating_sub(1));
            words[s] += 1;
            for l in 0..l_n { for &x in row.get(l).map(|v| v.as_slice()).unwrap_or(&[]) { if x < e_n { count[l][x][s] += 1; } } }
        }
    }
    let mut sp = Spec { per: vec![(0, 0); s_n], total: l_n * e_n, words: words.clone(), ..Default::default() };
    let (mut sum_strength, mut sum_picks) = (0.0, 0.0);
    for l in 0..l_n {
        let (mut tl, mut sl, mut shl, mut pl, mut el) = (vec![], vec![], vec![], vec![], vec![]);
        for e in 0..e_n {
            let c = &count[l][e];
            let rates: Vec<f64> = c.iter().enumerate().map(|(s, &n)| if words[s] > 0 { n as f64 / words[s] as f64 } else { 0.0 }).collect();
            let sum: f64 = rates.iter().sum();
            let n: u32 = c.iter().sum();
            if n == 0 || sum == 0.0 { tl.push(-1); sl.push(0.0); shl.push(None); pl.push(0); el.push(false); continue; }
            let mut best = 0; for s in 1..s_n { if rates[s] > rates[best] { best = s; } }
            let sh: Vec<f64> = rates.iter().map(|x| x / sum).collect();
            let sf = s_n as f64;
            let raw = if s_n > 1 { ((sh[best] - 1.0 / sf) / (1.0 - 1.0 / sf)).max(0.0) } else { 0.0 };
            let st = raw * (n as f64 / (n as f64 + 4.0 * sf));
            let ev = s_n > 1 && raw < LEANS && n >= EVEN_PICKS * s_n as u32;
            el.push(ev); if ev { sp.evens += 1; }
            tl.push(best as i32); sl.push(st); shl.push(Some(sh)); pl.push(n);
            sp.used += 1; sum_strength += st * n as f64; sum_picks += n as f64;
            if st >= LEANS { sp.per[best].0 += 1; }
            if st >= MOSTLY { sp.per[best].1 += 1; }
        }
        sp.top.push(tl); sp.strength.push(sl); sp.share.push(shl); sp.picks.push(pl); sp.even.push(el);
    }
    sp.blend = if sum_picks > 0.0 { (100.0 * (1.0 - sum_strength / sum_picks)).round() as i64 } else { 0 };
    sp.count = count;
    sp
}

/// The recording as one line of time: (clip, word) for every word of every clip, optionally of one skill only.
pub fn timeline(r: &Recording, only: Option<&str>) -> Vec<(usize, usize)> {
    let mut f = vec![];
    for (ci, c) in r.clips.iter().enumerate() {
        if let Some(o) = only { if c.skill != o { continue; } }
        for w in 0..c.e.len() { f.push((ci, w)); }
    }
    f
}

/// A whole number with thousands separators ("12,345").
pub fn thousands(n: impl Into<i128>) -> String {
    let n: i128 = n.into();
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 { out.push(','); } out.push(ch); }
    if n < 0 { format!("-{}", out) } else { out }
}

/// Replaces `from` with `to` as a whole word: never inside an id, a hyphenated word or an attribute.
fn word_swap(s: &str, from: &str, to: &str) -> String {
    let before_ok = |c: Option<char>| !matches!(c, Some(c) if c.is_alphanumeric() || c == '_' || c == '-' || c == '=' || c == '.' || c == '#');
    let after_ok = |c: Option<char>| !matches!(c, Some(c) if c.is_alphanumeric() || c == '_' || c == '-' || c == '=');
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i..].starts_with(from) && before_ok(s[..i].chars().last()) && after_ok(s[i + from.len()..].chars().next()) {
            out.push_str(to); i += from.len();
        } else {
            let ch = s[i..].chars().next().unwrap(); out.push(ch); i += ch.len_utf8();
        }
    }
    out
}

/// A sentence written about experts, said for what this scan lights: neuron groups or attention heads.
pub fn say(r: &Recording, s: &str) -> String {
    let swaps: &[(&str, &str)] = if is_heads(r) {
        &[("Not experts", "Other parts"), ("not experts", "not attention heads"), ("Not an expert", "Not an attention head"), ("an expert", "an attention head"), ("An expert", "An attention head"),
          ("Experts", "Attention heads"), ("experts", "attention heads"), ("Expert", "Attention head"), ("expert", "attention head")]
    } else if is_neurons(r) {
        &[("Not experts", "Other parts"), ("not experts", "not in the neuron groups"), ("Not an expert", "Not a neuron group"), ("an expert", "a neuron group"), ("An expert", "A neuron group"),
          ("Experts", "Neuron groups"), ("experts", "neuron groups"), ("Expert", "Neuron group"), ("expert", "neuron group")]
    } else { return s.to_string() };
    let mut out = s.to_string();
    for (a, b) in swaps { out = word_swap(&out, a, b); }
    out
}

/// What the viewer says under the map, so colour is never the only way to read it.
pub fn in_words(r: &Recording, sp: &Spec) -> Vec<String> {
    let mut lines = vec![format!("{} of {} experts were picked at least once; {} were never picked for these questions.", thousands(sp.used as i128), thousands(sp.total as i128), thousands((sp.total - sp.used) as i128))];
    lines.push(if sp.blend >= 80 {
        format!("The skills share most of their experts ({}% alike). This is expected: experts specialise by token pattern more than by topic, so the colours are faint.", sp.blend)
    } else if sp.blend >= 50 {
        format!("The skills share many of their experts ({}% alike), with some that lean to one skill.", sp.blend)
    } else { format!("The skills use fairly different experts ({}% alike).", sp.blend) });
    for (i, s) in r.skills.iter().enumerate() {
        lines.push(format!("{}, {}: {} experts lean to it, {} of them strongly. {} tokens read.", letter(i), s.label, thousands(sp.per[i].0 as i128), thousands(sp.per[i].1 as i128), thousands(sp.words[i] as i128)));
    }
    if sp.evens > 0 { lines.push(format!("{} experts are all-rounders: every skill used them about equally, and often. They are outlined.", thousands(sp.evens as i128))); }
    if r.skills.len() < 2 { lines.push("With one skill there is nothing to compare, so every expert it used takes its colour.".into()); }
    if is_heads(r) {
        let mut out = vec![format!("This scan records attention heads: {} per layer, the {} busiest lit for each token. A colour means that head works hardest for that skill.", r.brain.experts, r.brain.used)];
        out.extend(lines.iter().map(|l| say(r, l)));
        return out;
    }
    if !is_neurons(r) { return lines; }
    let n = if r.brain.neurons > 0 { format!("{} ", thousands(r.brain.neurons as i128)) } else { String::new() };
    let mut out = vec![format!("This model is dense, so the scan records neuron groups: each layer's {}hidden neurons cut into {} equal groups, the {} busiest lit for each token. The groups are a way of slicing, not parts the model itself has.", n, r.brain.experts, r.brain.used)];
    out.extend(lines.iter().map(|l| say(r, l)));
    out
}

/// One expert up close.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Detail { pub layer: usize, pub expert: usize, pub picks: u32, pub top: i32, pub strength: f64, pub shares: Vec<(usize, i64)>, pub words: Vec<(String, u32)> }

pub fn expert_detail(r: &Recording, sp: &Spec, l: usize, e: usize, max: usize) -> Detail {
    let mut seen: HashMap<String, u32> = HashMap::new();
    for c in &r.clips {
        for (w, row) in c.e.iter().enumerate() {
            if row.get(l).is_some_and(|ids| ids.contains(&e)) {
                let raw = &c.words[w]; let t = if raw.trim().is_empty() { raw.clone() } else { raw.trim().to_string() };
                *seen.entry(t).or_default() += 1;
            }
        }
    }
    let mut words: Vec<(String, u32)> = seen.into_iter().collect();
    words.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    words.truncate(max);
    let mut shares: Vec<(usize, i64)> = sp.share.get(l).and_then(|r| r.get(e)).and_then(|x| x.as_ref())
        .map(|sh| sh.iter().enumerate().map(|(s, v)| (s, (100.0 * v).round() as i64)).collect()).unwrap_or_default();
    shares.sort_by(|a, b| b.1.cmp(&a.1));
    Detail {
        layer: l, expert: e, picks: sp.picks.get(l).and_then(|r| r.get(e)).copied().unwrap_or(0), top: sp.top.get(l).and_then(|r| r.get(e)).copied().unwrap_or(-1),
        strength: sp.strength.get(l).and_then(|r| r.get(e)).copied().unwrap_or(0.0), shares, words,
    }
}

/// Experts along one edge of a layer's square grid.
pub fn side_of(experts: usize) -> usize { (experts as f64).sqrt().ceil() as usize }

/// Which part of a clip a word belongs to: "question", "thinking" or "answer", and the first word of that part.
pub fn part_of(c: &Clip, w: usize) -> (&'static str, usize) {
    if w < c.prompt { return ("question", 0); }
    let (mut part, mut from) = ("answer", c.prompt);
    let mut i = c.prompt;
    while i <= w && i < c.words.len() {
        let low = c.words[i].to_ascii_lowercase();
        if low.contains("</think>") { part = "answer"; from = i + 1; if i == w { return ("thinking", w); } }
        else if low.contains("<think>") { part = "thinking"; from = i + 1; }
        i += 1;
    }
    (part, from.min(w))
}

pub fn part_label(p: &str) -> &'static str { match p { "question" => "Question", "thinking" => "Thinking", _ => "Answer" } }

/// The experts turned off on each layer when trying a cut: the ones whose skill is hidden, the never-picked ones,
/// all but the busiest `keep_n`, or the Lab's coverage cut. A layer always keeps at least as many as the model picks.
pub fn cut_of(r: &Recording, sp: &Spec, skills: &HashSet<usize>, never: bool, keep_n: usize, cover: f64) -> Vec<HashSet<usize>> {
    let e_n = r.brain.experts; let min = r.brain.used.max(1);
    let kept = if cover > 0.0 { Some(cover_keep(r, sp, cover).0) } else { None };
    sp.picks.iter().enumerate().map(|(l, pl)| {
        if let Some(k) = &kept { return (0..e_n).filter(|e| !k[l].contains(e)).collect(); }
        let mut by_use: Vec<usize> = (0..e_n).collect();
        by_use.sort_by(|&a, &b| pl[b].cmp(&pl[a]).then(a.cmp(&b)));
        let mut off = HashSet::new();
        for e in 0..e_n { let top = sp.top[l][e]; if if top < 0 { never } else { skills.contains(&(top as usize)) } { off.insert(e); } }
        if keep_n > 0 { for &e in by_use.iter().skip(min.max(keep_n)) { off.insert(e); } }
        for &e in &by_use { if e_n - off.len() >= min { break; } off.remove(&e); }
        off
    }).collect()
}

/// The Lab's own coverage cut, worked out on this scan: per layer, per skill, the busiest experts that carry `cover`
/// of that skill's picks; all skills' lists together; every layer brought to one size K by overall use.
pub fn cover_keep(r: &Recording, sp: &Spec, cover: f64) -> (Vec<HashSet<usize>>, usize) {
    let (s_n, e_n, l_n) = (r.skills.len(), r.brain.experts, r.brain.layers); let min = r.brain.used.max(1);
    let (mut unions, mut overall) = (vec![], vec![]);
    for l in 0..l_n {
        let mut u = HashSet::new(); let mut o = vec![0.0f64; e_n];
        for s in 0..s_n {
            let t: u32 = (0..e_n).map(|e| sp.count[l][e][s]).sum();
            if t == 0 { continue; }
            let mut order: Vec<(u32, usize)> = (0..e_n).map(|e| { let v = sp.count[l][e][s]; o[e] += v as f64 / t as f64; (v, e) }).collect();
            order.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            let mut sum = 0u32;
            for (v, e) in order { u.insert(e); sum += v; if sum as f64 / t as f64 >= cover { break; } }
        }
        unions.push(u); overall.push(o);
    }
    let k = e_n.min(unions.iter().map(|u| u.len()).max().unwrap_or(0).max(min));
    let keep = unions.iter().enumerate().map(|(l, u)| {
        let by_use = |a: &usize, b: &usize| overall[l][*b].partial_cmp(&overall[l][*a]).unwrap_or(std::cmp::Ordering::Equal).then(a.cmp(b));
        let mut ids: Vec<usize> = u.iter().copied().collect();
        if ids.len() > k { ids.sort_by(by_use); ids.truncate(k); }
        else { let mut all: Vec<usize> = (0..e_n).collect(); all.sort_by(by_use); for e in all { if ids.len() >= k { break; } if !u.contains(&e) { ids.push(e); } } }
        ids.into_iter().collect()
    }).collect();
    (keep, k)
}

/// The plain cut sizes the Lab offers: how many experts to keep on each layer.
pub fn cut_steps(experts: usize, used: usize) -> Vec<usize> {
    let mut out: Vec<usize> = vec![];
    for x in [0.75, 0.6, 0.5, 0.4, 0.3, 0.25] {
        let n = used.max(1).max(((experts as f64 * x) / 8.0).round() as usize * 8);
        if n < experts && !out.contains(&n) { out.push(n); }
    }
    out
}

/// What a cut takes away, counted on this recording.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Effect { pub off: usize, pub total: usize, pub picks: u64, pub lost: u64, pub pct: i64, pub per: Vec<(u64, u64, i64)> }

pub fn cut_effect(r: &Recording, off: &[HashSet<usize>]) -> Effect {
    let at = skill_index(r);
    let mut per = vec![(0u64, 0u64, 0i64); r.skills.len()];
    let (mut picks, mut lost) = (0u64, 0u64);
    for c in &r.clips {
        let Some(&p0) = at.get(c.skill.as_str()) else { continue };
        for (w, row) in c.e.iter().enumerate() {
            let p = c.by.as_ref().and_then(|b| b.get(w).copied()).unwrap_or(p0).min(per.len() - 1);
            for (l, ids) in row.iter().enumerate() { for x in ids { per[p].0 += 1; picks += 1; if off.get(l).is_some_and(|s| s.contains(x)) { per[p].1 += 1; lost += 1; } } }
        }
    }
    for p in per.iter_mut() { p.2 = if p.0 > 0 { (100.0 * p.1 as f64 / p.0 as f64).round() as i64 } else { 0 }; }
    Effect { off: off.iter().map(|s| s.len()).sum(), total: r.brain.layers * r.brain.experts, picks, lost, pct: if picks > 0 { (100.0 * lost as f64 / picks as f64).round() as i64 } else { 0 }, per }
}

/// A cut as the engine takes it: the experts kept on each layer.
pub fn keep_list(r: &Recording, off: &[HashSet<usize>]) -> Vec<Vec<usize>> {
    off.iter().map(|s| (0..r.brain.experts).filter(|e| !s.contains(e)).collect()).collect()
}

/// True when every clip carries per-layer activity (neuron-group and head scans).
pub fn has_floors(r: &Recording) -> bool { !r.clips.is_empty() && r.clips.iter().all(|c| c.a.is_some()) }

/// Each layer's usual range of activity (5th and 95th percentile), so a loud layer does not drown the rest.
pub fn floor_scale(r: &Recording) -> Option<(Vec<f64>, Vec<f64>)> {
    if !has_floors(r) { return None; }
    let (mut lo, mut hi) = (vec![], vec![]);
    for l in 0..r.brain.layers {
        let mut v: Vec<f64> = r.clips.iter().flat_map(|c| c.a.as_ref().unwrap().iter().map(move |row| row[l])).filter(|x| *x > 0.0).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let n = v.len();
        lo.push(if n > 0 { v[(n as f64 * 0.05).floor() as usize] } else { 0.0 });
        hi.push(if n > 0 { v[(n - 1).min((n as f64 * 0.95).floor() as usize)] } else { 0.0 });
    }
    Some((lo, hi))
}

/// How hard each layer worked for one word, 0 to 1 against its own range.
pub fn floors_at(r: &Recording, scale: &(Vec<f64>, Vec<f64>), clip: usize, word: usize) -> Option<Vec<f64>> {
    let row = r.clips.get(clip)?.a.as_ref()?.get(word)?;
    Some(row.iter().enumerate().map(|(l, &v)| {
        let (lo, hi) = (scale.0[l], scale.1[l]);
        if hi > lo { ((v - lo) / (hi - lo)).clamp(0.0, 1.0) } else if v > 0.0 { 0.5 } else { 0.0 }
    }).collect())
}

/// Unsupervised patterns: tokens that light the same experts are grouped (k-means over the sets they lit, rarer
/// experts weighing more) and each group is named by the tokens most its own. The answer is a copy of the recording
/// whose skills are the patterns, with a pattern for every word, so the rest of the viewer works on it unchanged.
pub fn find_patterns(r: &Recording, k: usize) -> Recording {
    let (l_n, e_n) = (r.brain.layers, r.brain.experts); let u_n = l_n * e_n;
    let all: Vec<(usize, usize)> = r.clips.iter().enumerate().flat_map(|(ci, c)| (0..c.e.len()).map(move |w| (ci, w))).collect();
    let n = all.len();
    let k = k.min(MAX_SKILLS).min(n).max(2);
    let units = |ci: usize, w: usize| -> Vec<usize> { let row = &r.clips[ci].e[w]; let mut o = vec![]; for l in 0..l_n { for &x in &row[l] { o.push(l * e_n + x); } } o };
    let mut df = vec![0f32; u_n];
    for &(ci, w) in &all { for u in units(ci, w) { df[u] += 1.0; } }
    let idf: Vec<f32> = df.iter().map(|&d| if d > 0.0 { (1.0 + n as f64 / d as f64).ln() as f32 } else { 0.0 }).collect();
    let step = 1.max(n.div_ceil(PATTERN_SAMPLE));
    let sample: Vec<(usize, usize)> = all.iter().step_by(step).copied().collect();
    let su: Vec<Vec<usize>> = sample.iter().map(|&(ci, w)| units(ci, w)).collect();
    let norm_of = |us: &[usize]| { let s: f64 = us.iter().map(|&u| (idf[u] * idf[u]) as f64).sum(); let s = s.sqrt(); if s > 0.0 { s } else { 1.0 } };
    let norm: Vec<f64> = su.iter().map(|us| norm_of(us)).collect();
    let sim = |c: &[f32], us: &[usize], nn: f64| -> f64 { let mut s = 0.0; for &u in us { s += c[u] as f64 * idf[u] as f64; } s / nn };
    let cent_of = |members: &[usize]| -> Vec<f32> {
        let mut c = vec![0f32; u_n];
        for &i in members { for &u in &su[i] { c[u] += (idf[u] as f64 / norm[i]) as f32; } }
        let mut nn = 0f64; for &x in &c { nn += (x * x) as f64; } let nn = if nn.sqrt() > 0.0 { nn.sqrt() } else { 1.0 };
        for x in c.iter_mut() { *x = (*x as f64 / nn) as f32; }
        c
    };
    let mut cents = vec![cent_of(&[0])];
    let mut best = vec![-1f64; sample.len()];
    while cents.len() < k {
        let c = cents.last().unwrap().clone(); let mut far = 0;
        for i in 0..sample.len() { best[i] = best[i].max(sim(&c, &su[i], norm[i])); if best[i] < best[far] { far = i; } }
        cents.push(cent_of(&[far]));
    }
    let mut assign = vec![usize::MAX; sample.len()];
    for round in 0..PATTERN_ROUNDS {
        let mut moved = 0; let mut groups: Vec<Vec<usize>> = vec![vec![]; k];
        for i in 0..sample.len() {
            let (mut b, mut bs) = (0, -1.0);
            for (j, cj) in cents.iter().enumerate() { let s = sim(cj, &su[i], norm[i]); if s > bs { bs = s; b = j; } }
            if assign[i] != b { moved += 1; } assign[i] = b; groups[b].push(i);
        }
        for j in 0..k { if !groups[j].is_empty() { cents[j] = cent_of(&groups[j]); } }
        if moved == 0 && round > 0 { break; }
    }
    let mut by: Vec<Vec<usize>> = r.clips.iter().map(|c| vec![0; c.e.len()]).collect();
    let mut size = vec![0usize; k];
    for &(ci, w) in &all {
        let us = units(ci, w); let nn = norm_of(&us);
        let (mut b, mut bs) = (0, -1.0);
        for (j, cj) in cents.iter().enumerate() { let s = sim(cj, &us, nn); if s > bs { bs = s; b = j; } }
        by[ci][w] = b; size[b] += 1;
    }
    let mut order: Vec<usize> = (0..k).filter(|&j| size[j] > 0).collect();
    order.sort_by(|&a, &b| size[b].cmp(&size[a]).then(a.cmp(&b)));
    let rank: HashMap<usize, usize> = order.iter().enumerate().map(|(i, &j)| (j, i)).collect();
    let tidy = |t: &str| -> String { cut(&t.split_whitespace().collect::<Vec<_>>().join(" "), 16) };
    let mut total: HashMap<String, u32> = HashMap::new();
    let mut per: Vec<HashMap<String, u32>> = vec![HashMap::new(); order.len()];
    for &(ci, w) in &all {
        let t = tidy(&r.clips[ci].words[w]); if t.is_empty() { continue; }
        *total.entry(t.clone()).or_default() += 1; *per[rank[&by[ci][w]]].entry(t).or_default() += 1;
    }
    let mut patterns = vec![];
    let skills: Vec<Skill> = order.iter().enumerate().map(|(i, &j)| {
        let mut top: Vec<(f64, String)> = per[i].iter().map(|(t, &c)| (c as f64 * (c as f64 / total[t] as f64), t.clone())).collect();
        top.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
        let names: Vec<String> = top.into_iter().take(3).map(|x| x.1).collect();
        let label = cut(&if names.is_empty() { format!("Pattern {}", i + 1) } else { format!("Pattern {}: {}", i + 1, names.join(" / ")) }, 60);
        patterns.push((label.clone(), size[j]));
        Skill { id: format!("p{}", i), label }
    }).collect();
    let clips = r.clips.iter().enumerate().map(|(ci, c)| {
        let b: Vec<usize> = by[ci].iter().map(|j| rank[j]).collect();
        let mut nn = vec![0usize; skills.len()]; for &x in &b { nn[x] += 1; }
        let mut m = 0; for i in 1..nn.len() { if nn[i] > nn[m] { m = i; } }
        Clip { skill: skills[m].id.clone(), by: Some(b), ..c.clone() }
    }).collect();
    Recording { skills, clips, patterns, ..r.clone() }
}

// ---- dials: turn a part up or down ----

/// A dial on one part: kind "expert", "head", "attn" or "ffn"; `index` is 0 for the layer-wide kinds.
#[derive(Clone, Debug, PartialEq)]
pub struct Dial { pub kind: String, pub layer: usize, pub index: usize, pub scale: f64 }

impl Dial {
    pub fn key(&self) -> String { format!("{}:{}:{}", self.kind, self.layer, if self.kind == "expert" || self.kind == "head" { self.index } else { 0 }) }
    pub fn to_json(&self) -> Value { json!({ "kind": self.kind, "layer": self.layer, "index": self.index, "scale": self.scale }) }
    pub fn target(&self) -> Value { json!({ "kind": self.kind, "layer": self.layer, "index": if self.kind == "expert" || self.kind == "head" { self.index } else { 0 } }) }
}

pub fn dial_scale(v: f64) -> f64 { if v.is_finite() { (v.clamp(0.0, DIAL_MAX) * 100.0).round() / 100.0 } else { 1.0 } }

/// Checked and tidied: one dial per part (the last one wins), nothing left at 1. `experts` 0 refuses expert dials.
pub fn clean_dials(list: &[Dial], experts: usize, layers: usize) -> Result<Vec<Dial>, String> {
    if list.len() > MAX_DIALS { return Err(format!("That is more than {} dials.", thousands(MAX_DIALS as i128))); }
    let mut order: Vec<String> = vec![]; let mut by: HashMap<String, Dial> = HashMap::new();
    for d in list {
        if !["expert", "head", "attn", "ffn"].contains(&d.kind.as_str()) { return Err("A dial is for an expert, a head, a layer's attention or a layer's feed-forward block.".into()); }
        if d.layer >= layers { return Err(format!("This model has layers 1 to {}.", layers)); }
        if d.kind == "expert" && experts == 0 { return Err("This model has no experts to dial.".into()); }
        let part = d.kind == "expert" || d.kind == "head";
        let index = if part { d.index } else { 0 };
        if (d.kind == "expert" && index >= experts) || index > 4096 { return Err(if d.kind == "expert" { format!("This model has experts 0 to {}.", experts - 1) } else { "That head number is out of range.".into() }); }
        let x = Dial { kind: d.kind.clone(), layer: d.layer, index, scale: dial_scale(d.scale) };
        let k = x.key();
        order.retain(|o| o != &k); by.remove(&k);
        if x.scale != 1.0 { order.push(k.clone()); by.insert(k, x); }
    }
    Ok(order.into_iter().filter_map(|k| by.remove(&k)).collect())
}

/// Every expert that leans to one skill, all on one setting.
pub fn skill_dials(sp: &Spec, skill: usize, scale: f64, kind: &str) -> Vec<Dial> {
    let mut out = vec![];
    for (layer, row) in sp.top.iter().enumerate() { for (index, &t) in row.iter().enumerate() { if t == skill as i32 { out.push(Dial { kind: kind.into(), layer, index, scale: dial_scale(scale) }); } } }
    out
}

/// The dials in one sentence.
pub fn dial_words(dials: &[Dial]) -> String {
    if dials.is_empty() { return "Every part is as built.".into(); }
    let n = |k: &str| dials.iter().filter(|d| d.kind == k).count();
    let many = |c: usize, one: &str| format!("{} {}{}", thousands(c as i128), one, if c == 1 { "" } else { "s" });
    let mut bits = vec![];
    if n("expert") > 0 { bits.push(many(n("expert"), "expert")); }
    if n("head") > 0 { bits.push(many(n("head"), "attention head")); }
    if n("attn") > 0 { bits.push(format!("the attention of {}", many(n("attn"), "layer"))); }
    if n("ffn") > 0 { bits.push(format!("the feed-forward block of {}", many(n("ffn"), "layer"))); }
    let up = dials.iter().filter(|d| d.scale > 1.0).count(); let down = dials.len() - up;
    let mut tail = String::new();
    if up > 0 { tail.push_str(&format!("{} turned up", thousands(up as i128))); }
    if up > 0 && down > 0 { tail.push_str(", "); }
    if down > 0 { tail.push_str(&format!("{} turned down", thousands(down as i128))); }
    format!("{} dial{} set ({}): {}.", thousands(dials.len() as i128), if dials.len() == 1 { "" } else { "s" }, bits.join(", "), tail)
}

/// Dials from a recording's JSON (`dials` as the brain returns them).
pub fn dials_from(v: &Value) -> Vec<Dial> {
    v.as_array().map(|a| a.iter().filter_map(|d| Some(Dial {
        kind: d.get("kind")?.as_str()?.to_string(), layer: d.get("layer")?.as_u64()? as usize, index: d.get("index").and_then(Value::as_u64).unwrap_or(0) as usize, scale: d.get("scale").and_then(Value::as_f64).unwrap_or(1.0),
    })).collect()).unwrap_or_default()
}

// ---- before and after ----

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipCmp { pub before: usize, pub after: usize, pub skill: String, pub question: String, pub moved: f64, pub same_answer: bool }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SkillCmp { pub id: String, pub label: String, pub same: usize, pub changed: usize, pub moved: f64, pub n: usize }
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cmp { pub clips: Vec<ClipCmp>, pub per: Vec<SkillCmp>, pub same: usize, pub changed: usize, pub moved: f64 }

fn clip_key(c: &Clip) -> String { format!("{}\n{}", c.skill, c.question) }

/// Two scans with the same questions, compared word for word over the question's tokens.
pub fn compare_scans(before: &Recording, after: &Recording) -> Cmp {
    let old: HashMap<String, usize> = before.clips.iter().enumerate().map(|(i, c)| (clip_key(c), i)).collect();
    let mut out = Cmp { per: after.skills.iter().map(|s| SkillCmp { id: s.id.clone(), label: s.label.clone(), ..Default::default() }).collect(), ..Default::default() };
    let mut moved_sum = 0.0;
    for (ai, c) in after.clips.iter().enumerate() {
        let Some(&bi) = old.get(&clip_key(c)) else { continue };
        let b = &before.clips[bi];
        let n = c.prompt.min(b.prompt).min(c.e.len()).min(b.e.len());
        let (mut all, mut kept) = (0u64, 0u64);
        for w in 0..n { for l in 0..c.e[w].len() {
            let was: HashSet<usize> = b.e[w].get(l).cloned().unwrap_or_default().into_iter().collect();
            for x in &c.e[w][l] { all += 1; if was.contains(x) { kept += 1; } }
        } }
        let moved = if all > 0 { 1.0 - kept as f64 / all as f64 } else { 0.0 };
        let same_answer = b.answer.trim() == c.answer.trim();
        out.clips.push(ClipCmp { before: bi, after: ai, skill: c.skill.clone(), question: c.question.clone(), moved, same_answer });
        if same_answer { out.same += 1 } else { out.changed += 1 }
        moved_sum += moved;
        if let Some(p) = out.per.iter_mut().find(|p| p.id == c.skill) { p.n += 1; p.moved += moved; if same_answer { p.same += 1 } else { p.changed += 1 } }
    }
    for p in out.per.iter_mut() { p.moved = if p.n > 0 { p.moved / p.n as f64 } else { 0.0 }; }
    out.per.retain(|p| p.n > 0);
    out.moved = if out.clips.is_empty() { 0.0 } else { moved_sum / out.clips.len() as f64 };
    out
}

fn pct(v: f64) -> String { format!("{}%", (v * 100.0).round() as i64) }
fn most_least(cmp: &Cmp) -> (&SkillCmp, &SkillCmp) {
    let most = cmp.per.iter().fold(&cmp.per[0], |m, p| if p.moved > m.moved { p } else { m });
    let least = cmp.per.iter().fold(&cmp.per[0], |m, p| if p.moved < m.moved { p } else { m });
    (most, least)
}

pub fn compare_words(cmp: &Cmp) -> String {
    if cmp.clips.is_empty() { return "These two scans share no questions, so there is nothing to compare.".into(); }
    let mut s = format!("{} of {} answers changed. Reading the same questions, {} of the picks moved to other experts.", cmp.changed, cmp.clips.len(), pct(cmp.moved));
    if cmp.per.len() > 1 { let (m, l) = most_least(cmp); s.push_str(&format!(" {} moved most ({}), {} least ({}).", m.label, pct(m.moved), l.label, pct(l.moved))); }
    s
}

pub fn pair_words(cmp: &Cmp, a: &str, b: &str) -> String {
    if cmp.clips.is_empty() { return "These two scans share no questions, so there is nothing to compare.".into(); }
    let mut s = format!("{} and {} gave the same answer to {} of {} questions. Reading the same questions, {} of the picks went to different experts.", a, b, cmp.same, cmp.clips.len(), pct(cmp.moved));
    if cmp.per.len() > 1 { let (m, l) = most_least(cmp); s.push_str(&format!(" {} differed most ({}), {} least ({}).", m.label, pct(m.moved), l.label, pct(l.moved))); }
    s
}

/// The experts whose picks changed most between two scans of the same questions, as training targets.
pub fn moved_blocks(before: &Recording, after: &Recording, n: usize) -> Vec<Dial> {
    let old: HashMap<String, &Clip> = before.clips.iter().map(|c| (clip_key(c), c)).collect();
    let mut diff: BTreeMap<(usize, usize), i64> = BTreeMap::new();
    for c in &after.clips {
        let Some(b) = old.get(&clip_key(c)) else { continue };
        let words = c.prompt.min(b.prompt).min(c.e.len()).min(b.e.len());
        for w in 0..words { for l in 0..c.e[w].len() {
            for &x in &c.e[w][l] { *diff.entry((l, x)).or_default() += 1; }
            for &x in b.e[w].get(l).map(|v| v.as_slice()).unwrap_or(&[]) { *diff.entry((l, x)).or_default() -= 1; }
        } }
    }
    let mut list: Vec<((usize, usize), i64)> = diff.into_iter().filter(|(_, v)| *v != 0).collect();
    // ties fall back to the text order of "layer:index", as the original does
    list.sort_by(|a, b| b.1.abs().cmp(&a.1.abs()).then(format!("{}:{}", a.0 .0, a.0 .1).cmp(&format!("{}:{}", b.0 .0, b.0 .1))));
    list.into_iter().take(n.max(1)).map(|((layer, index), _)| Dial { kind: "expert".into(), layer, index, scale: 0.0 }).collect()
}

/// A cut model's keep list (layers[l][j] = the stock expert id of its expert j), checked against both shapes. A
/// layer may have kept fewer than the most (a cut with a different number on each), or have no experts (null). The
/// cutters write the kept experts in number order, whatever order the list has.
pub fn keep_map(keep: &Value, layers: usize, experts: usize, of: usize) -> Option<Vec<Vec<usize>>> {
    let l = keep.get("layers")?.as_array()?;
    if l.len() != layers { return None; }
    let before = if of > 0 { of } else { keep.get("experts_before").or(keep.get("of")).and_then(Value::as_u64).unwrap_or(0) as usize };
    let mut out = vec![];
    for k in l {
        if k.is_null() { out.push(vec![]); continue; }
        let k = k.as_array()?;
        if k.len() > experts { return None; }
        let ids: Option<Vec<usize>> = k.iter().map(|x| x.as_u64().map(|v| v as usize).filter(|&v| before == 0 || v < before)).collect();
        let mut ids = ids?;
        ids.sort_unstable();
        if ids.iter().collect::<HashSet<_>>().len() != ids.len() { return None; }
        out.push(ids);
    }
    if out.iter().map(Vec::len).max() != Some(experts) { return None; }
    Some(out)
}

/// A cut model's scan with its experts renamed to the stock model's.
pub fn line_up(r: &Recording, map: &[Vec<usize>], experts: usize) -> Recording {
    let mut out = r.clone();
    out.brain.experts = experts;
    for c in out.clips.iter_mut() { for row in c.e.iter_mut() { for (l, ids) in row.iter_mut().enumerate() { for x in ids.iter_mut() { if let Some(m) = map.get(l).and_then(|m| m.get(*x)) { *x = *m; } } } } }
    out
}

/// Can two scans be compared, and how: Ok((a, b, which was lined up: "", "a" or "b")) or the reason in words.
pub fn pair_up(a: &Recording, b: &Recording, keep_a: Option<&Value>, keep_b: Option<&Value>) -> Result<(Recording, Recording, &'static str), String> {
    if a.brain.kind != b.brain.kind { return Err("one scan is of experts and the other of neuron groups or attention heads, so they do not line up".into()); }
    if a.brain.layers != b.brain.layers { return Err(format!("the two models have a different number of layers ({} and {}), so they do not line up", a.brain.layers, b.brain.layers)); }
    if a.brain.experts == b.brain.experts { return Ok((a.clone(), b.clone(), "")); }
    if a.brain.kind != "experts" { return Err("the two models are different sizes, so they do not line up".into()); }
    let small_a = a.brain.experts < b.brain.experts;
    let (big, cutm, keep) = if small_a { (b, a, keep_a) } else { (a, b, keep_b) };
    let map = keep.and_then(|k| keep_map(k, cutm.brain.layers, cutm.brain.experts, big.brain.experts)).ok_or_else(|| format!(
        "{} has {} experts per layer and {} has {}, and there is no keep file saying which experts the smaller one kept, so they cannot be lined up",
        if cutm.brain.name.is_empty() { "One model" } else { &cutm.brain.name }, cutm.brain.experts, if big.brain.name.is_empty() { "the other" } else { &big.brain.name }, big.brain.experts))?;
    let lined = line_up(cutm, &map, big.brain.experts);
    Ok(if small_a { (lined, b.clone(), "a") } else { (a.clone(), lined, "b") })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec() -> Recording {
        clean_recording(&json!({
            "format": FORMAT, "version": 1, "id": "rec-1", "name": "Test", "when": "2026-11-30",
            "brain": { "name": "Tiny Q4_K_M", "experts": 4, "layers": 2, "used": 1 },
            "skills": [ { "id": "code", "label": "Coding" }, { "id": "chat", "label": "Chat" } ],
            "clips": [
                { "skill": "code", "question": "Sort a list", "answer": "Use sort.", "prompt": 2, "words": ["Sort", " list", " Use", " sort"], "e": [[[0],[0]], [[0],[1]], [[0],[0]], [[1],[0]]], "last": "." },
                { "skill": "chat", "question": "Hello", "answer": "Hi.", "prompt": 1, "words": ["Hello", " Hi"], "e": [[[2],[2]], [[2],[3, 99]]], "last": "!" }
            ]
        })).unwrap()
    }

    #[test]
    fn cleaning_checks_format_and_caps_ids() {
        assert!(clean_recording(&json!({ "format": "x" })).is_err());
        assert!(clean_recording(&json!({ "format": FORMAT, "version": 2 })).unwrap_err().contains("newer"));
        assert!(clean_recording(&json!({ "format": FORMAT, "version": 1, "brain": { "experts": 0, "layers": 2 } })).is_err());
        let r = rec();
        assert_eq!(r.clips.len(), 2);
        assert_eq!(r.clips[1].e[1][1], vec![3], "an id past the expert count is dropped");
        assert_eq!(r.brain.kind, "experts");
        assert_eq!(r.clips[0].prompt, 2);
    }

    #[test]
    fn specialise_finds_each_skills_experts() {
        let r = rec(); let sp = specialise(&r);
        assert_eq!(sp.top[0][0], 0, "expert 0 on layer 0 is Coding's");
        assert_eq!(sp.top[0][2], 1, "expert 2 on layer 0 is Chat's");
        assert_eq!(sp.top[0][3], -1);
        assert_eq!(sp.words, vec![4, 2]);
        assert_eq!(sp.total, 8);
        assert_eq!(sp.used, 7);
        assert!(sp.strength[0][0] > 0.0 && sp.strength[0][0] <= 1.0);
        assert_eq!(sp.picks[0][0], 3);
        assert!(sp.blend >= 0 && sp.blend <= 100);
        let lines = in_words(&r, &sp);
        assert!(lines[0].starts_with("7 of 8 experts"));
    }

    #[test]
    fn timeline_and_parts() {
        let r = rec();
        assert_eq!(timeline(&r, None).len(), 6);
        assert_eq!(timeline(&r, Some("chat")), vec![(1, 0), (1, 1)]);
        assert_eq!(part_of(&r.clips[0], 1), ("question", 0));
        assert_eq!(part_of(&r.clips[0], 3), ("answer", 2));
        let c = Clip { prompt: 1, words: vec!["Q".into(), "<think>".into(), "hm".into(), "</think>".into(), "A".into()], e: vec![vec![]; 5], ..Default::default() };
        assert_eq!(part_of(&c, 2), ("thinking", 2));
        assert_eq!(part_of(&c, 3), ("thinking", 3));
        assert_eq!(part_of(&c, 4), ("answer", 4));
    }

    #[test]
    fn say_swaps_whole_words_only() {
        let mut r = rec(); r.brain.kind = "neurons".into();
        assert_eq!(say(&r, "An expert and 4 experts; expert-id stays"), "A neuron group and 4 neuron groups; expert-id stays");
        r.brain.kind = "heads".into();
        assert_eq!(say(&r, "Experts here"), "Attention heads here");
        r.brain.kind = "experts".into();
        assert_eq!(say(&r, "experts"), "experts");
    }

    #[test]
    fn cuts_keep_at_least_what_the_model_picks() {
        let r = rec(); let sp = specialise(&r);
        let off = cut_of(&r, &sp, &HashSet::new(), true, 0, 0.0);
        assert!(off[0].contains(&3) && !off[0].contains(&0));
        let all: HashSet<usize> = [0, 1].into_iter().collect();
        let off = cut_of(&r, &sp, &all, true, 0, 0.0);
        assert_eq!(4 - off[0].len(), 1, "one expert is always kept (used = 1)");
        let off = cut_of(&r, &sp, &HashSet::new(), false, 2, 0.0);
        assert_eq!(off[0].len(), 2);
        let fx = cut_effect(&r, &off);
        assert_eq!(fx.off, 4); assert_eq!(fx.total, 8); assert_eq!(fx.picks, 12);
        let keep = keep_list(&r, &off);
        assert_eq!(keep[0].len(), 2);
        let (k, n) = cover_keep(&r, &sp, 0.95);
        assert_eq!(k.len(), 2); assert!(n >= 1 && k.iter().all(|s| s.len() == n));
        let off = cut_of(&r, &sp, &HashSet::new(), false, 0, 0.95);
        assert_eq!(off[0].len(), 4 - n);
    }

    #[test]
    fn cut_steps_match_the_lab() {
        assert_eq!(cut_steps(128, 8), vec![96, 80, 64, 48, 40, 32]);
        assert_eq!(cut_steps(8, 2), vec![2]);
    }

    #[test]
    fn expert_detail_counts_words() {
        let r = rec(); let sp = specialise(&r);
        let d = expert_detail(&r, &sp, 0, 0, 12);
        assert_eq!(d.picks, 3); assert_eq!(d.top, 0);
        assert_eq!(d.words[0].1, 1);
        assert_eq!(d.shares[0], (0, 100));
        assert_eq!(side_of(128), 12);
    }

    #[test]
    fn floors_scale_per_layer() {
        let mut r = rec(); assert!(!has_floors(&r));
        r.clips[0].a = Some(vec![vec![1.0, 2.0], vec![3.0, 4.0], vec![5.0, 6.0], vec![7.0, 8.0]]);
        r.clips[1].a = Some(vec![vec![2.0, 0.0], vec![4.0, 1.0]]);
        assert!(has_floors(&r));
        let sc = floor_scale(&r).unwrap();
        let f = floors_at(&r, &sc, 0, 3).unwrap();
        assert_eq!(f.len(), 2); assert!(f.iter().all(|v| (0.0..=1.0).contains(v)));
        assert_eq!(f[0], 1.0);
    }

    #[test]
    fn patterns_cover_every_word() {
        let r = rec(); let p = find_patterns(&r, 2);
        assert!(p.skills.len() <= 2 && !p.skills.is_empty());
        assert!(p.clips.iter().all(|c| c.by.as_ref().unwrap().len() == c.e.len()));
        assert_eq!(p.patterns.iter().map(|x| x.1).sum::<usize>(), 6);
        assert_eq!(find_patterns(&r, 2), p, "the same answer every time");
        let sp = specialise(&p);
        assert_eq!(sp.words.iter().sum::<u64>(), 6);
    }

    #[test]
    fn dials_are_tidied() {
        let d = |kind: &str, layer, index, scale| Dial { kind: kind.into(), layer, index, scale };
        let out = clean_dials(&[d("expert", 0, 1, 2.0), d("expert", 0, 1, 1.0), d("attn", 1, 5, 0.5), d("ffn", 0, 0, 9.0)], 4, 2).unwrap();
        assert_eq!(out, vec![d("attn", 1, 0, 0.5), d("ffn", 0, 0, 4.0)]);
        assert!(clean_dials(&[d("expert", 5, 0, 2.0)], 4, 2).is_err());
        assert!(clean_dials(&[d("expert", 0, 0, 2.0)], 0, 2).is_err());
        assert!(clean_dials(&[d("knob", 0, 0, 2.0)], 4, 2).is_err());
        assert_eq!(dial_words(&out), "2 dials set (the attention of 1 layer, the feed-forward block of 1 layer): 1 turned up, 1 turned down.");
        assert_eq!(dial_words(&[]), "Every part is as built.");
        assert_eq!(dial_scale(1.234), 1.23);
        let sp = specialise(&rec());
        assert_eq!(skill_dials(&sp, 1, 0.0, "expert").len(), sp.top.iter().flatten().filter(|&&t| t == 1).count());
    }

    #[test]
    fn before_and_after() {
        let a = rec(); let mut b = rec();
        b.clips[0].e[0][0] = vec![3]; b.clips[0].answer = "Different.".into();
        let cmp = compare_scans(&a, &b);
        assert_eq!(cmp.clips.len(), 2); assert_eq!(cmp.changed, 1); assert_eq!(cmp.same, 1);
        assert!((cmp.clips[0].moved - 0.25).abs() < 1e-9, "one of the four question picks moved");
        assert!(compare_words(&cmp).starts_with("1 of 2 answers changed."));
        let mv = moved_blocks(&a, &b, 64);
        assert_eq!(mv.len(), 2);
        assert!(pair_words(&cmp, "A", "B").contains("same answer to 1 of 2"));
    }

    #[test]
    fn pairing_lines_up_a_cut_model() {
        let big = rec();
        let mut small = rec(); small.brain.experts = 2;
        for c in small.clips.iter_mut() { for row in c.e.iter_mut() { for ids in row.iter_mut() { ids.retain(|&x| x < 2); } } }
        assert!(pair_up(&small, &big, None, None).is_err());
        let keep = json!({ "layers": [[2, 3], [0, 1]] });
        let (a, _, lined) = pair_up(&small, &big, Some(&keep), None).unwrap();
        assert_eq!(lined, "a"); assert_eq!(a.brain.experts, 4);
        assert_eq!(a.clips[0].e[0][0], vec![2]);
        let mut other = rec(); other.brain.layers = 3;
        assert!(pair_up(&other, &big, None, None).unwrap_err().contains("layers"));
    }

    #[test]
    fn thousands_groups_digits() {
        assert_eq!(thousands(0), "0"); assert_eq!(thousands(1234567), "1,234,567"); assert_eq!(thousands(999), "999");
    }
}
