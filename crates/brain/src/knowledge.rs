// Knowledge add-ons: fact files that plugins ship (plugin.json "knowledge"), searched by plain keyword lookup. Facts
// reach a model only through this lookup, never through training. Off by default in both places it shows:
//
// - GET /api/knowledge?q=...&plugin=...&n=... (route group "knowledge", off until switched on like every group);
// - the model's `lookup` tool (agent/tools.rs), offered only when settings.json has "knowledgeLookup": true and an
//   installed plugin ships at least one fact.
//
// A fact file is JSON lines, one fact per line:
//
//   {"id": "ship-aegis-gladius", "topic": "ships", "title": "Aegis Gladius",
//    "text": "Light fighter by Aegis Dynamics. Crew 1. ...", "patch": "4.3", "source": "https://...", "date": "2026-12-20",
//    "licence": "..."}
//
// id, title and text are required; topic, patch, source, date (the day the numbers were read) and licence are kept and shown when present. A bad line is
// skipped and counted, so one typo hides only itself. Search is BM25 over title (counted twice), topic and text,
// with no extra model, so it costs no memory or graphics card time.
//
// The same lookup also searches your own past: Topics (inn/bob/topics.json: name, summary, note, open points) and the
// older part of every chat (inn/bob/sessions/<id>.older.json, the messages no longer sent to the model). So "what did
// we decide last week" finds the words without putting the whole history back in the prompt. A locked chat file is
// skipped. Answers are a few short pieces in a tool result, at the end of the conversation, so the start of the
// prompt (and the engine's cache of it) stays the same.
//
// The shelf is read when first asked and again only when a plugin's manifest or fact file changes (their sizes and
// times are compared), so installed plugins cost chat nothing until a lookup runs.

#[path = "../../core/src/plugins.rs"]
#[allow(dead_code, unused_imports)]
mod rules;

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

/// The one switch for lookup (Settings > Tools, Look up knowledge): plugin facts, the knowledge library, older chat.
pub const SWITCH: &str = "knowledgeLookup";
/// Largest fact file read; a bigger one is skipped and reported.
pub const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Longest fact text kept (characters); longer text is cut.
const MAX_TEXT: usize = 1200;
/// How a lookup that found nothing starts.
pub const NOTHING: &str = "Nothing found for";
/// Most facts one lookup returns.
pub const MAX_RESULTS: usize = 10;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fact {
    pub plugin: String,
    pub id: String,
    pub topic: String,
    pub title: String,
    pub text: String,
    pub patch: String,
    pub source: String,
    /// The day the fact's numbers were read (YYYY-MM-DD), when the file says.
    pub date: String,
    pub licence: String,
    /// How sure it is: "unverified", "confirmed" or "disputed"; blank where the file doesn't say.
    pub status: String,
    /// The day to check it again (YYYY-MM-DD); blank for never.
    pub check_again: String,
}

impl Fact {
    pub fn to_json(&self, score: f64) -> Value {
        json!({ "plugin": self.plugin, "id": self.id, "topic": self.topic, "title": self.title, "text": self.text,
                "patch": self.patch, "source": self.source, "date": self.date, "status": self.status, "checkAgain": self.check_again, "licence": self.licence, "score": (score * 1000.0).round() / 1000.0 })
    }
}

/// Every installed plugin's facts, with the index lookup searches.
#[derive(Debug, Default)]
pub struct Shelf {
    pub facts: Vec<Fact>,
    /// What could not be read, one line each (shown by the route, never thrown).
    pub problems: Vec<String>,
    /// Plugin id and plugin name, for the tool's description.
    pub plugins: Vec<(String, String)>,
    terms: Vec<HashMap<String, u32>>,
    lens: Vec<u32>,
    df: HashMap<String, u32>,
    avg_len: f64,
}

/// Words a lookup ignores: too common to tell facts apart.
const STOP: &[&str] = &[
    "a", "an", "and", "are", "as", "at", "be", "by", "can", "do", "does", "for", "from", "how", "i", "in", "is", "it",
    "its", "me", "much", "my", "of", "on", "or", "the", "this", "to", "what", "when", "where", "which", "who", "why",
    "with", "without", "you",
];

/// Words that end in s but are not plurals.
const KEEP: &[&str] = &["gas", "bias", "lens", "series", "species", "physics", "mathematics", "always", "alias", "atlas", "canvas", "pancreas", "kudos", "chaos"];

/// A word in the singular, by English's regular endings ("masses" mass, "bodies" body, "neutrons" neutron); a word
/// that isn't a plural, or an irregular one, comes back as it is.
pub fn singular(w: &str) -> String {
    let cut = |n: usize| w[..w.len() - n].to_string();
    if w.len() < 4 || !w.is_ascii() || !w.ends_with('s') || ["ss", "us", "is"].iter().any(|e| w.ends_with(e)) || KEEP.contains(&w) || w.chars().any(|c| c.is_ascii_digit()) {
        w.to_string()
    } else if w.len() > 4 && w.ends_with("ies") {
        cut(3) + "y"
    } else if ["sses", "shes", "ches", "xes", "zzes"].iter().any(|e| w.ends_with(e)) {
        cut(2)
    } else {
        cut(1)
    }
}

/// The other forms a word may be written in: its singular, or its plural.
pub fn other_numbers(w: &str) -> Vec<String> {
    let one = singular(w);
    if one != w {
        return vec![one];
    }
    if w.len() < 3 || !w.chars().all(|c| c.is_ascii_alphabetic()) || (w.ends_with('s') && !w.ends_with("ss")) {
        return Vec::new();
    }
    vec![if ["ss", "sh", "ch", "x", "z"].iter().any(|e| w.ends_with(e)) {
        format!("{w}es")
    } else if w.ends_with('y') && !["ay", "ey", "oy", "uy"].iter().any(|e| w.ends_with(e)) {
        format!("{}ies", &w[..w.len() - 1])
    } else {
        format!("{w}s")
    }]
}

/// Lower-case words of letters and digits; a word joined by '-' or '.' between letters or digits (P-52, 4.3) is kept
/// whole as well as in parts, so "p-52" and "p52" both find the P-52 Merlin.
pub fn words(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '.' || c == '\'')) {
        let w = raw.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase().replace('\'', "");
        if w.is_empty() {
            continue;
        }
        let parts: Vec<&str> = w.split(['-', '.']).filter(|p| !p.is_empty()).collect();
        if parts.len() > 1 {
            out.push(parts.concat());
        }
        for p in parts {
            if !STOP.contains(&p) {
                out.push(p.to_string());
            }
        }
    }
    out
}

fn text_of(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).map(str::trim).unwrap_or("").to_string()
}

/// One plugin fact line, checked. A plugin's facts are short, so a long text is cut.
pub fn parse_fact(plugin: &str, line: &str) -> Result<Fact, String> {
    let mut f = parse_piece(plugin, line)?;
    if f.text.chars().count() > MAX_TEXT {
        f.text = f.text.chars().take(MAX_TEXT).collect();
    }
    Ok(f)
}

/// One line of a library pack, checked, with its text whole: a pack's maker has already cut it into pieces, and a
/// second cut here would go through a program, a proof or a table.
pub fn parse_piece(plugin: &str, line: &str) -> Result<Fact, String> {
    let v: Value = serde_json::from_str(line).map_err(|e| format!("not JSON ({e})"))?;
    if !v.is_object() {
        return Err("not a JSON object".into());
    }
    let (id, title) = (text_of(&v, "id"), text_of(&v, "title"));
    let text = text_of(&v, "text");
    if id.is_empty() || title.is_empty() || text.is_empty() {
        return Err("needs id, title and text".into());
    }
    Ok(Fact {
        plugin: plugin.to_string(),
        id,
        topic: text_of(&v, "topic"),
        title,
        text,
        patch: text_of(&v, "patch"),
        source: text_of(&v, "source"),
        date: text_of(&v, "date"),
        licence: text_of(&v, "licence"),
        status: text_of(&v, "status"),
        check_again: text_of(&v, "checkAgain"),
    })
}

impl Shelf {
    /// Reads every plugin under `plugins_dir` that lists knowledge files.
    pub fn read(plugins_dir: &Path) -> Shelf {
        let mut s = Shelf::default();
        for found in rules::scan(plugins_dir) {
            let Ok(m) = found.manifest else { continue };
            if m.knowledge.is_empty() {
                continue;
            }
            let before = s.facts.len();
            for k in &m.knowledge {
                let f = plugins_dir.join(&m.id).join(k);
                match std::fs::symlink_metadata(&f) {
                    Ok(md) if !md.is_file() => s.problems.push(format!("{}: {k} is not a plain file", m.id)),
                    Ok(md) if md.len() > MAX_FILE_BYTES => s.problems.push(format!("{}: {k} is bigger than 8 MB", m.id)),
                    Ok(_) => match std::fs::read_to_string(&f) {
                        Ok(raw) => {
                            let mut seen: Vec<String> = s.facts[before..].iter().map(|f| f.id.clone()).collect();
                            for (n, line) in raw.lines().enumerate() {
                                let line = line.trim().trim_start_matches('\u{feff}');
                                if line.is_empty() {
                                    continue;
                                }
                                match parse_fact(&m.id, line) {
                                    Ok(fact) if seen.contains(&fact.id) => s.problems.push(format!("{}: {k} line {}: id {} is used twice", m.id, n + 1, fact.id)),
                                    Ok(fact) => {
                                        seen.push(fact.id.clone());
                                        s.facts.push(fact);
                                    }
                                    Err(why) => s.problems.push(format!("{}: {k} line {}: {why}", m.id, n + 1)),
                                }
                            }
                        }
                        Err(e) => s.problems.push(format!("{}: {k} can't be read ({e})", m.id)),
                    },
                    Err(_) => s.problems.push(format!("{}: {k} is missing", m.id)),
                }
            }
            if s.facts.len() > before {
                s.plugins.push((m.id.clone(), m.name.clone()));
            }
        }
        s.index();
        s
    }

    /// A shelf from facts already in hand (tests, and callers that build their own).
    pub fn from_facts(facts: Vec<Fact>) -> Shelf {
        let mut s = Shelf { facts, ..Default::default() };
        s.index();
        s
    }

    fn index(&mut self) {
        self.terms.clear();
        self.lens.clear();
        self.df.clear();
        for f in &self.facts {
            let mut tf: HashMap<String, u32> = HashMap::new();
            let mut len = 0u32;
            for (field, weight) in [(&f.title, 2u32), (&f.topic, 1), (&f.text, 1)] {
                for w in words(field) {
                    *tf.entry(w).or_default() += weight;
                    len += weight;
                }
            }
            for w in tf.keys() {
                *self.df.entry(w.clone()).or_default() += 1;
            }
            self.terms.push(tf);
            self.lens.push(len);
        }
        self.avg_len = if self.lens.is_empty() { 0.0 } else { self.lens.iter().map(|&l| f64::from(l)).sum::<f64>() / self.lens.len() as f64 };
    }

    /// The best `n` facts for `query` (BM25, k1 1.2, b 0.75), best first, only those that share a word with it.
    /// `plugin` keeps the search to one plugin's facts when given.
    pub fn lookup(&self, query: &str, plugin: Option<&str>, n: usize) -> Vec<(&Fact, f64)> {
        let mut q = words(query);
        q.sort();
        q.dedup();
        let total = self.facts.len() as f64;
        let (k1, b) = (1.2, 0.75);
        let mut hits: Vec<(usize, f64)> = Vec::new();
        for (i, tf) in self.terms.iter().enumerate() {
            if plugin.is_some_and(|p| self.facts[i].plugin != p) {
                continue;
            }
            let mut score = 0.0;
            for w in &q {
                let Some(&f) = tf.get(w) else { continue };
                let df = f64::from(self.df[w]);
                let idf = ((total - df + 0.5) / (df + 0.5) + 1.0).ln();
                let f = f64::from(f);
                score += idf * f * (k1 + 1.0) / (f + k1 * (1.0 - b + b * f64::from(self.lens[i]) / self.avg_len.max(1.0)));
            }
            if score > 0.0 {
                hits.push((i, score));
            }
        }
        hits.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        hits.into_iter().take(n.clamp(1, MAX_RESULTS)).map(|(i, s)| (&self.facts[i], s)).collect()
    }
}

/// What the shelf was read from: each plugin's manifest and fact files with their size and time.
fn stamp(plugins_dir: &Path) -> Vec<(PathBuf, u64, Option<SystemTime>)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(plugins_dir) else { return out };
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    for d in dirs {
        let mut files = vec![d.join("plugin.json")];
        if let Ok(raw) = std::fs::read_to_string(d.join("plugin.json")) {
            if let Some(list) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')).ok().and_then(|v| v.get("knowledge").cloned()) {
                for k in list.as_array().into_iter().flatten().filter_map(Value::as_str) {
                    files.push(d.join(k));
                }
            }
        }
        for f in files {
            let md = std::fs::metadata(&f).ok();
            out.push((f, md.as_ref().map_or(0, |m| m.len()), md.and_then(|m| m.modified().ok())));
        }
    }
    out
}

type Stamp = Vec<(PathBuf, u64, Option<SystemTime>)>;

fn stamp_of(files: Vec<PathBuf>) -> Stamp {
    files
        .into_iter()
        .map(|f| {
            let md = std::fs::metadata(&f).ok();
            (f, md.as_ref().map_or(0, |m| m.len()), md.and_then(|m| m.modified().ok()))
        })
        .collect()
}

/// A shelf kept per key, read again only when its stamp changes.
fn kept(key: PathBuf, now: Stamp, read: impl FnOnce() -> Shelf) -> std::sync::Arc<Shelf> {
    static KEPT: OnceLock<Mutex<HashMap<PathBuf, (Stamp, std::sync::Arc<Shelf>)>>> = OnceLock::new();
    let mut kept = KEPT.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some((st, s)) = kept.get(&key) {
        if *st == now {
            return s.clone();
        }
    }
    let s = std::sync::Arc::new(read());
    kept.insert(key, (now, s.clone()));
    s
}

/// The shelf for this plugins folder, read again only when something in it changed. Kept per folder.
pub fn shelf(plugins_dir: &Path) -> std::sync::Arc<Shelf> {
    kept(plugins_dir.to_path_buf(), stamp(plugins_dir), || Shelf::read(plugins_dir))
}

/// Your Topics and the older part of every chat under `data_dir` (inn/bob, or the folder of the person who is in), as a
/// shelf. Kept until a file changes.
pub fn past_shelf(data_dir: &Path) -> std::sync::Arc<Shelf> {
    let data_dir = &crate::people::own_dir(data_dir);
    let sessions = data_dir.join("sessions");
    let mut files = vec![data_dir.join("topics.json")];
    if let Ok(rd) = std::fs::read_dir(&sessions) {
        let mut older: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.to_string_lossy().ends_with(".older.json")).collect();
        older.sort();
        files.extend(older);
    }
    let now = stamp_of(files.clone());
    kept(data_dir.join("sessions").join(".lookup"), now, || read_past(&files))
}

fn cut(text: &str, n: usize) -> String {
    let t: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= n { t } else { format!("{}...", t.chars().take(n).collect::<String>()) }
}

fn read_past(files: &[PathBuf]) -> Shelf {
    let mut facts = Vec::new();
    let mut problems = Vec::new();
    for f in files {
        let Ok(found) = crate::chats::read_vault_json(f) else {
            problems.push(format!("{} is locked", f.file_name().unwrap_or_default().to_string_lossy()));
            continue;
        };
        let Some(v) = found else { continue };
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if name == "topics.json" {
            for t in v.get("topics").and_then(Value::as_array).into_iter().flatten() {
                let g = |k: &str| text_of(t, k);
                let open: Vec<String> = t.get("open").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
                let body = [g("summary"), g("note"), if open.is_empty() { String::new() } else { format!("Open: {}", open.join("; ")) }].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
                let title = if g("project").is_empty() { g("name") } else { format!("{} > {}", g("project"), g("name")) };
                if title.is_empty() || body.is_empty() {
                    continue;
                }
                let when = t.get("lastSeen").and_then(Value::as_i64).map(crate::agent::run_tools::ymd).unwrap_or_default();
                facts.push(Fact { plugin: "topics".into(), id: format!("topic-{}", g("id")), topic: "your topics".into(), title: format!("Topic: {title}"), text: cut(&body, MAX_TEXT), patch: String::new(), source: when, date: String::new(), licence: String::new(), ..Fact::default() });
            }
            continue;
        }
        let chat = name.trim_end_matches(".older.json").to_string();
        for (i, m) in v.as_array().into_iter().flatten().enumerate() {
            let role = m.get("role").and_then(Value::as_str).unwrap_or("");
            if !(role == "user" || role == "assistant") || m.get("forgotten").is_some_and(|x| x == &Value::Bool(true)) {
                continue;
            }
            let words = crate::chats::said(m);
            if words.trim().is_empty() {
                continue;
            }
            let when = m.get("at").and_then(Value::as_i64).map(crate::agent::run_tools::ymd).unwrap_or_default();
            let who = if role == "user" { "The user" } else { "The assistant" };
            facts.push(Fact { plugin: "chat".into(), id: format!("{chat}-{i}"), topic: "older chat".into(), title: format!("{who} said{}", if when.is_empty() { String::new() } else { format!(" on {when}") }), text: cut(&words, 400), patch: String::new(), source: String::new(), date: String::new(), licence: String::new(), ..Fact::default() });
        }
    }
    let mut s = Shelf::from_facts(facts);
    s.problems = problems;
    s
}

/// Where plugins live for this brain: <home>/plugins, the same folder the Plugins page installs into.
pub fn plugins_dir(home: &crate::home::Home) -> PathBuf {
    home.agent_dir.join("plugins")
}

/// Whether the model's lookup tool is switched on. On by default since 8 Dec 2026 (the Star Citizen quiz: 12 of 100
/// alone, 100 of 100 with lookup, see docs/decisions.md); settings.json "knowledgeLookup": false turns it off. The tool
/// is still only offered when there is something to search.
pub fn tool_on(cfg: &Value) -> bool {
    cfg.get(SWITCH) != Some(&Value::Bool(false))
}

/// The lookup tool's answer: plugin facts first (with patch and source), then your past (topics and older chat), as
/// short numbered lines; or a plain "nothing found".
pub fn tool_answer(shelf: &Shelf, past: &Shelf, library: &[crate::library::Hit], query: &str) -> String {
    // A plugin fact Lightwell already serves as table lines (pack "plugin-<id>", same thing) is not given twice.
    let served: std::collections::HashSet<(String, String)> = library.iter().filter(|h| crate::lightwell::is_fact(h)).map(|h| (h.pack.clone(), crate::lightwell::key_of(&h.fact.title))).collect();
    let facts: Vec<_> = shelf.lookup(query, None, 5).into_iter().filter(|(f, _)| !served.contains(&(format!("plugin-{}", f.plugin), crate::lightwell::key_of(&crate::lightwell::plugin_thing(&f.title).0)))).collect();
    let mine = past.lookup(query, None, 3);
    if facts.is_empty() && mine.is_empty() && library.is_empty() {
        return format!("{NOTHING} \"{}\". Say you don't know rather than guess.", query.trim());
    }
    let mut out = String::new();
    if !facts.is_empty() {
        out.push_str("From installed knowledge:\n");
        for (i, (f, _)) in facts.iter().enumerate() {
            let patch = match (f.patch.is_empty(), f.date.is_empty()) {
                (true, _) => String::new(),
                (false, true) => format!(" (true as of patch {})", f.patch),
                (false, false) => format!(" (true as of patch {}, read {})", f.patch, f.date),
            };
            let source = if f.source.is_empty() { String::new() } else { format!(" Source: {}", f.source) };
            out.push_str(&format!("{}. {}{}: {}{}\n", i + 1, f.title, patch, f.text, source));
        }
    }
    // Lightwell's fact lines first, best first (exact hits, then found, then linked), one short line each.
    let (lines, passages): (Vec<&crate::library::Hit>, Vec<&crate::library::Hit>) = library.iter().partition(|h| crate::lightwell::is_fact(h));
    let facts_at = out.len();
    if !lines.is_empty() {
        out.push_str("From Lightwell (facts, best first):\n");
        for (i, h) in lines.iter().enumerate() {
            let via = h.fact.topic.strip_prefix("linked from ").map(|t| format!(" (linked from {t})")).unwrap_or_default();
            let source = if h.fact.source.is_empty() { String::new() } else { format!(" Source: {}", h.fact.source) };
            let kind = if h.kind == "benchmark" { " (benchmark pack)" } else { "" };
            out.push_str(&format!("{}. {}{via}{kind}.{source}\n", i + 1, h.fact.text));
        }
    }
    let passages_at = out.len();
    if !passages.is_empty() {
        out.push_str("From the knowledge library:\n");
        for (i, h) in passages.iter().enumerate() {
            let mut kind = if h.kind == "benchmark" { ", benchmark pack".to_string() } else { String::new() };
            for (what, said) in [("", &h.fact.status), ("read ", &h.fact.date), ("check again from ", &h.fact.check_again)] {
                if !said.is_empty() {
                    kind.push_str(&format!(", {what}{said}"));
                }
            }
            let source = if h.fact.source.is_empty() { String::new() } else { format!(" Source: {}", h.fact.source) };
            out.push_str(&format!("{}. {} ({}{}): {}{}\n", i + 1, h.fact.title, h.pack_name, kind, h.fact.text, source));
        }
    }
    // The search puts a passage first when it has the very code name or version asked about.
    if library.first().is_some_and(|h| !crate::lightwell::is_fact(h)) {
        let before = out[facts_at..passages_at].to_string();
        out.replace_range(facts_at..passages_at, "");
        out.push_str(&before);
    }
    if !mine.is_empty() {
        out.push_str("From earlier chats and topics:\n");
        for (i, (f, _)) in mine.iter().enumerate() {
            let when = if f.plugin == "topics" && !f.source.is_empty() { format!(" (last seen {})", f.source) } else { String::new() };
            out.push_str(&format!("{}. {}{}: {}\n", i + 1, f.title, when, f.text));
        }
    }
    out.trim_end().to_string()
}

/// What the knowledge library has on a message, found by the app before the model answers. None when nothing fits, or
/// when the library isn't ready within `wait` (it goes on getting ready).
pub fn given(lib: &Path, cfg: &Value, text: &str, today: &str, wait: std::time::Duration) -> Option<Given> {
    if !lib.is_dir() {
        return None;
    }
    let until = std::time::Instant::now() + wait;
    // Pages read before are searched beside the packs, so a big pack being indexed doesn't hold them up.
    let kept = {
        let (tx, rx) = std::sync::mpsc::channel();
        let (lib, cfg, text, today) = (lib.to_path_buf(), cfg.clone(), text.to_string(), today.to_string());
        std::thread::spawn(move || {
            let _ = tx.send(crate::looked_up::for_message(&lib, &cfg, &text, &today));
        });
        rx
    };
    // One at a time: while a big pack is being indexed, messages don't pile up behind it.
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    use std::sync::atomic::Ordering::SeqCst;
    struct Free;
    impl Drop for Free {
        fn drop(&mut self) {
            BUSY.store(false, SeqCst);
        }
    }
    let packs = (!BUSY.swap(true, SeqCst)).then(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        let (lib, cfg, text) = (lib.to_path_buf(), cfg.clone(), text.to_string());
        std::thread::spawn(move || {
            let _free = Free;
            let _ = tx.send(crate::lightwell::about_message(&lib, &cfg, &text));
        });
        rx
    });
    let left = || until.saturating_duration_since(std::time::Instant::now());
    let hits = packs.and_then(|rx| rx.recv_timeout(left()).ok()).unwrap_or_default();
    let kept = kept.recv_timeout(left()).unwrap_or_default();
    if hits.is_empty() && kept.ids.is_empty() {
        return None;
    }
    Some(Given { hits, kept, lib: lib.to_path_buf(), cfg: cfg.clone(), today: today.to_string() })
}

/// What `given` found, for the note beside the message.
pub struct Given {
    hits: Vec<crate::library::Hit>,
    kept: crate::looked_up::Kept,
    lib: std::path::PathBuf,
    cfg: Value,
    today: String,
}

/// How a looked-up part's key starts among the entries a note shows.
pub const LOOKED_UP: &str = "looked-up/";

impl Given {
    pub fn count(&self) -> usize {
        self.hits.len() + self.kept.ids.len()
    }
    /// The packs' entries in it.
    pub fn packs(&self) -> impl Iterator<Item = &crate::library::Hit> {
        self.hits.iter()
    }
    /// The looked-up parts in it (looked_up.rs), by their ids.
    pub fn looked_up(&self) -> Vec<String> {
        self.kept.ids.clone()
    }
    /// The note with every entry in it.
    pub fn full(&self) -> String {
        self.note(&Default::default()).0
    }
    /// The note, and the entries it shows as [key, name]. Those in `shown` are still in an earlier note of the chat, so
    /// they are only named.
    pub fn note(&self, shown: &std::collections::HashSet<String>) -> (String, Vec<Value>) {
        // An entry that has changed since is another entry.
        let key = |at: &str, h: &crate::library::Hit| {
            use std::hash::{Hash, Hasher};
            let mut sum = std::collections::hash_map::DefaultHasher::new();
            (&h.fact.text, &h.fact.status, &h.fact.date).hash(&mut sum);
            format!("{at}/{}/{:x}", h.fact.id, sum.finish())
        };
        let (seen, new): (Vec<_>, Vec<_>) = self.hits.iter().map(|h| (key(&h.pack, h), h)).partition(|(k, _)| shown.contains(k));
        let looked = |h: &crate::library::Hit| key(LOOKED_UP.trim_end_matches('/'), h);
        let kept = self.kept.without(&self.lib, &self.cfg, &self.today, &|h| shown.contains(&looked(h)));
        let mut above: Vec<String> = Vec::new();
        for h in seen.iter().map(|(_, h)| *h).chain(self.kept.parts().filter(|h| shown.contains(&looked(h)))) {
            let name = crate::js::slice(&h.fact.title, 80);
            if !name.is_empty() && !above.contains(&name) {
                above.push(name);
            }
        }
        // With nothing but old pages, "use what answers it" would say the opposite of their own heading.
        let mut note = if self.hits.is_empty() && self.kept.old { GIVEN_START } else { GIVEN_NOTE }.to_string();
        if !above.is_empty() {
            note = format!("{note}\nAlready shown above: {}.", above.join(", "));
        }
        if !new.is_empty() {
            let none = Shelf::default();
            let hits: Vec<_> = new.iter().map(|(_, h)| (*h).clone()).collect();
            note = format!("{note}\n{}", tool_answer(&none, &none, &hits, ""));
        }
        if !kept.is_empty() {
            note = format!("{note}\n{kept}");
        }
        let shows = new.iter().map(|(k, h)| (k.clone(), *h)).chain(self.kept.parts().map(|h| (looked(h), h)).filter(|(k, _)| !shown.contains(k)));
        (note, shows.map(|(k, h)| json!([k, h.fact.title])).collect())
    }
}

/// How the note `given` makes starts, by which examples/lookup_trial.rs finds it.
pub const GIVEN_START: &str = "The app looked this message up in the user's knowledge library.";
const GIVEN_NOTE: &str = "The app looked this message up in the user's knowledge library. Use what answers it, in place of what you remember, and name the source. Leave out anything that is about something else, without mentioning it. For more, call lookup.";

/// GET /api/knowledge?q=...&plugin=...&n=...: the best facts for a query, and what could not be read.
pub fn get_knowledge(b: &crate::Brain, c: &crate::Call) -> crate::Reply {
    let q: String = c.q("q").unwrap_or("").chars().take(300).collect();
    let n = c.q("n").and_then(|n| n.parse::<usize>().ok()).unwrap_or(5);
    let s = shelf(&plugins_dir(&b.home));
    let facts: Vec<Value> = if q.trim().is_empty() { Vec::new() } else { s.lookup(&q, c.q("plugin"), n).into_iter().map(|(f, sc)| f.to_json(sc)).collect() };
    let plugins: Vec<Value> = s.plugins.iter().map(|(id, name)| json!({ "id": id, "name": name })).collect();
    // The knowledge library's pieces come back apart ("library"), each with its pack and kind; a plugin filter
    // keeps the answer to that plugin's facts only.
    let library: Vec<Value> = if q.trim().is_empty() || c.q("plugin").is_some() { Vec::new() } else { crate::lightwell::search(&crate::library::dir(&b.home), &b.cfg(), &q, n.clamp(1, MAX_RESULTS)).iter().map(crate::library::Hit::to_json).collect() };
    // Pages looked up before come apart again, each with its date, status and day to check it again.
    let looked: Vec<Value> = if c.q("plugin").is_some() || !crate::looked_up::searched(&b.cfg()) { Vec::new() } else { crate::looked_up::find(&crate::library::dir(&b.home), &b.cfg(), &q, n.clamp(1, MAX_RESULTS), None).iter().map(crate::library::Hit::to_json).collect() };
    crate::Reply::ok(json!({ "facts": facts, "count": s.facts.len(), "plugins": plugins, "library": library, "lookedUp": looked, "problems": s.problems }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(id: &str, title: &str, text: &str) -> Fact {
        Fact { plugin: "star-citizen".into(), id: id.into(), topic: "ships".into(), title: title.into(), text: text.into(), patch: "4.3".into(), source: String::new(), date: String::new(), licence: String::new(), ..Fact::default() }
    }

    fn shelf_of() -> Shelf {
        Shelf::from_facts(vec![
            fact("gladius", "Aegis Gladius", "Light fighter. Crew 1. No cargo."),
            fact("merlin", "Kruger P-52 Merlin", "Snub fighter carried by the Constellation. Crew 1."),
            fact("c2", "Crusader C2 Hercules", "Heavy cargo ship. Cargo 696 SCU. Crew 2 to 3."),
            fact("hull", "Hull reading", "TACCO reads hull health as a share of full, 0 to 1."),
        ])
    }

    #[test]
    fn words_keep_joined_names_whole_and_in_parts() {
        assert_eq!(words("The P-52 at 4.3!"), vec!["p52", "p", "52", "43", "4", "3"]);
        assert_eq!(words("What's Crusader's cargo?"), vec!["whats", "crusaders", "cargo"]);
    }

    #[test]
    fn lookup_ranks_the_matching_fact_first() {
        let s = shelf_of();
        assert_eq!(s.lookup("how much cargo does the C2 Hercules carry", None, 3)[0].0.id, "c2");
        assert_eq!(s.lookup("p52 merlin", None, 3)[0].0.id, "merlin");
        assert_eq!(s.lookup("gladius", None, 3).len(), 1);
        assert!(s.lookup("the and of", None, 3).is_empty());
        assert!(s.lookup("gladius", Some("other-plugin"), 3).is_empty());
        assert_eq!(s.lookup("crew", None, 50).len(), 3, "n is capped and only matches count");
    }

    #[test]
    fn a_fact_line_needs_id_title_and_text() {
        assert!(parse_fact("p", r#"{"id":"a","title":"A","text":"t","patch":"4.3"}"#).is_ok());
        assert!(parse_fact("p", r#"{"id":"a","title":"A"}"#).is_err());
        assert!(parse_fact("p", "[1]").is_err());
        let long = format!(r#"{{"id":"a","title":"A","text":"{}"}}"#, "x".repeat(5000));
        assert_eq!(parse_fact("p", &long).unwrap().text.chars().count(), MAX_TEXT);
    }

    #[test]
    fn the_tool_answers_with_patch_or_says_nothing_found() {
        let s = shelf_of();
        let none = Shelf::default();
        let a = tool_answer(&s, &none, &[], "Gladius crew");
        assert!(a.starts_with("From installed knowledge:\n1. Aegis Gladius (true as of patch 4.3): Light fighter."), "{a}");
        assert!(tool_answer(&s, &none, &[], "quantum drive").starts_with("Nothing found"));
    }

    #[test]
    fn library_pieces_say_their_pack_and_a_benchmark_pack_says_so() {
        let hit = |kind: &str| crate::library::Hit { fact: fact("q", "Entropy", "Never decreases in an isolated system."), pack: "p".into(), pack_name: "Physics books".into(), kind: kind.into(), score: 1.0 };
        let none = Shelf::default();
        let a = tool_answer(&none, &none, &[hit("reference")], "entropy");
        assert_eq!(a, "From the knowledge library:\n1. Entropy (Physics books): Never decreases in an isolated system.");
        assert!(tool_answer(&none, &none, &[hit("benchmark")], "entropy").contains("(Physics books, benchmark pack)"));
    }

    #[test]
    fn the_tool_is_on_unless_switched_off() {
        assert!(tool_on(&json!({})));
        assert!(tool_on(&json!({ "knowledgeLookup": true })));
        assert!(!tool_on(&json!({ "knowledgeLookup": false })));
    }

    #[test]
    fn installed_plugins_are_read_bad_lines_reported_and_changes_picked_up() {
        let dir = std::env::temp_dir().join(format!("lightsmith-knowledge-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let sc = dir.join("star-citizen");
        std::fs::create_dir_all(sc.join("knowledge")).unwrap();
        std::fs::create_dir_all(dir.join("games")).unwrap();
        let manifest = json!({ "id": "star-citizen", "name": "TACCO", "version": "1.0.0", "permissions": [], "pages": [], "knowledge": ["knowledge/facts.jsonl"] });
        std::fs::write(sc.join("plugin.json"), manifest.to_string()).unwrap();
        std::fs::write(dir.join("games/plugin.json"), json!({ "id": "games", "name": "Games", "version": "1.0.0", "permissions": [], "pages": [] }).to_string()).unwrap();
        let lines = [
            r#"{"id":"gladius","title":"Aegis Gladius","text":"Light fighter.","patch":"4.3"}"#,
            "not json",
            r#"{"id":"gladius","title":"Again","text":"twice"}"#,
            "",
        ];
        std::fs::write(sc.join("knowledge/facts.jsonl"), lines.join("\n")).unwrap();
        let s = shelf(&dir);
        assert_eq!(s.facts.len(), 1);
        assert_eq!(s.plugins, vec![("star-citizen".to_string(), "TACCO".to_string())]);
        assert_eq!(s.problems.len(), 2, "{:?}", s.problems);
        assert!(std::sync::Arc::ptr_eq(&s, &shelf(&dir)), "unchanged folder: the kept shelf");
        std::fs::write(sc.join("knowledge/facts.jsonl"), format!("{}\n{}", lines[0], r#"{"id":"merlin","title":"P-52 Merlin","text":"Snub fighter."}"#)).unwrap();
        assert_eq!(shelf(&dir).facts.len(), 2, "a changed fact file is read again");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(shelf(&dir).facts.is_empty());
    }

    #[test]
    fn plugin_facts_need_no_switch_and_the_switch_adds_the_past() {
        use crate::agent::{run_tools, tools, Can, Env, Os};
        let dir = std::env::temp_dir().join(format!("lightsmith-knowledge-tool-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let home = crate::home::Home { config_file: dir.join("config.json"), agent_dir: dir.clone(), inn_dir: dir.join("inn"), data_dir: dir.join("inn/bob") };
        let env = |cfg: Value| Env { cfg, home: home.clone(), os: Os::Linux, home_dir: String::new(), ram_total: 0, ram_free: 0, can: Can::default(), max_ctx: None, meaning_groups: Vec::new(), recalled: String::new(), machine: None };
        let on = json!({ "knowledgeLookup": true });
        assert!(tools::lookup_tool(&env(on.clone())).is_none(), "on, but nothing installed and no past");
        let sc = dir.join("plugins/star-citizen");
        std::fs::create_dir_all(sc.join("knowledge")).unwrap();
        std::fs::write(sc.join("plugin.json"), json!({ "id": "star-citizen", "name": "TACCO for Star Citizen", "version": "1.0.0", "permissions": [], "pages": [], "knowledge": ["knowledge/facts.jsonl"] }).to_string()).unwrap();
        std::fs::write(sc.join("knowledge/facts.jsonl"), r#"{"id":"c2","title":"Crusader C2 Hercules","text":"Heavy cargo ship. Cargo 696 SCU.","patch":"4.3"}"#).unwrap();
        let plain = tools::lookup_tool(&env(json!({ "knowledgeLookup": false }))).expect("a plugin's own facts need no switch");
        let words = plain["function"]["description"].as_str().unwrap();
        assert!(words.contains("TACCO for Star Citizen") && !words.contains("earlier chats"), "{words}");
        let e0 = env(json!({ "knowledgeLookup": false }));
        let c0 = run_tools::Ctx { env: &e0, today: String::new(), now: 0, web: None, emit: None, notes_project: String::new(), session: String::new(), trail: None };
        assert!(run_tools::run(&c0, "lookup", &json!({ "query": "C2 cargo" })).unwrap().unwrap().contains("696 SCU"));
        assert!(tools::lookup_tool(&env(json!({}))).unwrap()["function"]["description"].as_str().unwrap().contains("earlier chats"), "the switch is on by default");
        let t = tools::lookup_tool(&env(on.clone())).expect("on and installed");
        assert!(t["function"]["description"].as_str().unwrap().contains("earlier chats"));
        assert_eq!(t["function"]["name"], "lookup");
        assert!(t["function"]["description"].as_str().unwrap().contains("TACCO for Star Citizen"));
        let e = env(on);
        let c = run_tools::Ctx { env: &e, today: String::new(), now: 0, web: None, emit: None, notes_project: String::new(), session: String::new(), trail: None };
        let a = run_tools::run(&c, "lookup", &json!({ "query": "C2 cargo" })).unwrap().unwrap();
        assert!(a.contains("696 SCU") && a.contains("patch 4.3"), "{a}");
        assert_eq!(run_tools::summary("lookup", &json!({ "query": "C2 cargo" })).unwrap(), "look up: C2 cargo");
        assert!(run_tools::is_look("lookup"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn older_chat_and_topics_are_found_and_locked_files_skipped() {
        let dir = std::env::temp_dir().join(format!("lightsmith-knowledge-past-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sessions")).unwrap();
        let day = 1_796_083_200_000i64; // 2026-12-01
        std::fs::write(dir.join("sessions/a.older.json"), json!([
            { "role": "user", "content": "Let's use port 2942 for the telemetry", "at": day },
            { "role": "assistant", "content": "Agreed: port 2942.", "at": day },
            { "role": "tool", "content": "port 2942 tool output" },
            { "role": "user", "content": "forget this port", "forgotten": true }
        ]).to_string()).unwrap();
        std::fs::write(dir.join("sessions/b.older.json"), b"BOBVAULT1\nsecret").unwrap();
        std::fs::write(dir.join("topics.json"), json!({ "topics": [{ "id": "t1", "name": "TACCO telemetry", "summary": "Reading the game's gRPC port", "open": ["test on LIVE"], "lastSeen": day }] }).to_string()).unwrap();
        let p = past_shelf(&dir);
        assert_eq!(p.facts.len(), 3, "{:?}", p.facts);
        assert_eq!(p.problems.len(), 1);
        let a = tool_answer(&Shelf::default(), &p, &[], "telemetry port");
        assert!(a.starts_with("From earlier chats and topics:\n"), "{a}");
        assert!(a.contains("The user said on 2026-12-01: Let's use port 2942") && a.contains("Topic: TACCO telemetry (last seen 2026-12-01)"), "{a}");
        assert!(!a.contains("tool output") && !a.contains("forget this"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
