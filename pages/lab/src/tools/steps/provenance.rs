//! Model provenance on Steps and pipelines: where each model the Lab's runs started from came from before it reached
//! us (its own file's general.* keys or model card, the model safety check, and a Hugging Face look-up of public
//! model cards when the person asks), then the Lab runs that used it. From GET /api/lab/lineage's `models`; the
//! look-up is POST /api/lab/provenance/lookup. Unknown links read "Unknown", never a guess.
use crate::kit;
use serde_json::Value;

/// How a model relates to its base, in words ("fine-tune of").
pub fn relation_words(r: &str) -> &'static str {
    match r {
        "finetune" => "fine-tune of",
        "quantized" => "quantization of",
        "merge" => "merge of",
        "adapter" => "adapter on",
        _ => "made from (how not stated)",
    }
}

fn or_unknown(t: String) -> String { if t.trim().is_empty() { "Unknown".into() } else { t } }

fn licence(f: &Value) -> String {
    let id = kit::s(f, "license");
    let name = kit::s(f, "licenseName");
    match (id.is_empty(), name.is_empty()) {
        (false, false) if !id.eq_ignore_ascii_case(name) => format!("{name} ({id})"),
        (false, _) => id.to_string(),
        (true, false) => name.to_string(),
        _ => String::new(),
    }
}

fn short_commit(c: &str) -> String { c.chars().take(10).collect() }

/// The model's own file in rows of (label, value): who made it, who quantized it, licence, the repo it was converted
/// from, its base models, and its datasets. Empty fields read "Unknown".
pub fn file_rows(m: &Value) -> Vec<(String, String)> {
    if !kit::b(m, "found") { return vec![("Model file".into(), "Not found on this computer, so its own record can't be read.".into())]; }
    let f = &m["file"];
    if !f.is_object() {
        let why = if kit::s(m, "error").is_empty() { "Its file holds no provenance this Lab can read.".to_string() } else { kit::s(m, "error").to_string() };
        return vec![("Model file".into(), why)];
    }
    let who = [kit::s(f, "author"), kit::s(f, "organization")].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(", ");
    let bases: Vec<String> = kit::arr(f, "bases").iter().map(|b| {
        let mut t = if kit::s(b, "repo").is_empty() { kit::s(b, "name").to_string() } else { kit::s(b, "repo").to_string() };
        if t.is_empty() { t = "Unnamed".into(); }
        if !kit::s(b, "organization").is_empty() && kit::s(b, "repo").is_empty() { t = format!("{t} ({})", kit::s(b, "organization")); }
        if !kit::s(b, "relation").is_empty() { t = format!("{} {t}", relation_words(kit::s(b, "relation"))); }
        t
    }).collect();
    let datasets = kit::strs(f, "datasets");
    let mut rows = vec![
        ("Made by".into(), or_unknown(who)),
        ("Quantized by".into(), or_unknown(kit::s(f, "quantizedBy").to_string())),
        ("Licence".into(), or_unknown(licence(f))),
        ("Converted from".into(), or_unknown(if kit::s(f, "sourceRepo").is_empty() { kit::s(f, "sourceUrl").to_string() } else { kit::s(f, "sourceRepo").to_string() })),
        ("Base models".into(), if bases.is_empty() { "None listed in the file".into() } else { bases.join("; ") }),
    ];
    if !datasets.is_empty() { rows.push(("Datasets".into(), datasets.join(", "))); }
    rows
}

/// The model safety check in words, and whether it failed.
pub fn safety_line(m: &Value) -> Option<(String, bool)> {
    let sf = &m["safety"];
    if !sf.is_object() { return None; }
    let blocked = kit::strs(sf, "blocked");
    if !blocked.is_empty() { return Some((format!("Names a blocked uploader: {}", blocked.join(", ")), true)); }
    Some(match kit::s(sf, "template") {
        "refused" => (format!("The chat template fails the safety check: {}", kit::s(sf, "problem")), true),
        "passed" => {
            let notes = kit::strs(sf, "notes");
            (if notes.is_empty() { "The chat template passes the safety check.".into() } else { format!("The chat template passes the safety check (note: {}).", notes.join("; ")) }, false)
        }
        _ => ("No chat template in the file.".into(), false),
    })
}

/// The Hugging Face ancestry in lines, nearest first: "owner/name: fine-tune of a/b; by owner; licence mit; commit
/// 0123456789". A repo whose card couldn't be read says why; the walk's stop reason comes last.
pub fn hub_lines(m: &Value) -> Vec<(String, bool)> {
    let h = &m["hub"];
    if !h.is_object() { return vec![]; }
    let mut out: Vec<(String, bool)> = kit::arr(h, "chain").iter().map(|c| {
        let repo = kit::s(c, "repo");
        if !kit::s(c, "error").is_empty() { return (format!("{repo}: {}", kit::s(c, "error")), kit::b(c, "blocked")); }
        let bases = kit::arr(c, "bases");
        let mut parts: Vec<String> = vec![];
        parts.push(if bases.is_empty() { "no base model listed (the start of what is known)".into() } else {
            bases.iter().map(|b| format!("{} {}", relation_words(kit::s(b, "relation")), kit::s(b, "repo"))).collect::<Vec<_>>().join(", ")
        });
        parts.push(format!("by {}", or_unknown(kit::s(c, "author").to_string())));
        parts.push(format!("licence {}", if kit::s(c, "license").is_empty() { "unknown".to_string() } else { kit::s(c, "license").to_string() }));
        if !kit::s(c, "commit").is_empty() { parts.push(format!("commit {}", short_commit(kit::s(c, "commit")))); }
        if kit::b(c, "gated") { parts.push("gated".into()); }
        let blocked = bases.iter().any(|b| kit::b(b, "blocked"));
        (format!("{repo}: {}", parts.join("; ")), blocked)
    }).collect();
    if !kit::s(h, "stopped").is_empty() { out.push((kit::s(h, "stopped").to_string(), false)); }
    out
}

/// One line for Compare: the chain of repos the model came from, nearest first, or what its file names, or "Unknown".
pub fn came_from_text(m: &Value) -> String {
    if !m.is_object() { return "-".into(); }
    let chain: Vec<String> = kit::arr(&m["hub"], "chain").iter().map(|c| kit::s(c, "repo").to_string()).filter(|r| !r.is_empty()).collect();
    if !chain.is_empty() { return chain.join(", from "); }
    let f = &m["file"];
    let mut v: Vec<String> = vec![];
    if !kit::s(f, "sourceRepo").is_empty() { v.push(kit::s(f, "sourceRepo").to_string()); }
    for b in kit::arr(f, "bases") { let r = if kit::s(b, "repo").is_empty() { kit::s(b, "name") } else { kit::s(b, "repo") }; if !r.is_empty() && !v.iter().any(|x| x == r) { v.push(r.to_string()); } }
    if v.is_empty() { "Unknown".into() } else { v.join(", from ") }
}

/// The Lab runs that started from this model, newest first ("LoRA (run-2)").
pub fn used_by_text(m: &Value) -> String {
    let v: Vec<String> = kit::arr(m, "usedBy").iter().map(|u| format!("{} ({})", kit::s(u, "name"), kit::s(u, "run"))).collect();
    if v.is_empty() { "-".into() } else { v.join(", ") }
}
