// Model provenance (pedigree): where a model the Lab starts from came from before it reached us, shown beside the
// run lineage (lab_lineage.rs), which covers what our own runs did after. Group "lab".
//
// Many models we start from are made or changed by the community (fine-tunes, merges, abliterations, quantizations).
// Two sources tell their story:
// - The model's own file, read locally. A GGUF header carries general.* keys written by llama.cpp's converter:
//   author, organization, quantized_by, license (and .name/.link), the repo it was converted from
//   (general.source.*), and its base models (general.base_model.count with .{i}.name, .organization, .version,
//   .repo_url). A safetensors folder carries the same in its README.md front matter (base_model,
//   base_model_relation, license). The chat template is put through the model safety check (model_safety.rs), and
//   every repo named is checked against the blocked uploaders.
// - Hugging Face's public model cards, only when the person presses "Look up on Hugging Face" for one model
//   (POST /api/lab/provenance/lookup). Each card gives the repo's author, its commit now, licence, gated mark, and its
//   base models with the relation (cardData.base_model and base_model_relation, or the hub's
//   "base_model:<relation>:<repo>" tags). The walk follows bases back a few generations. No key is sent and nothing
//   about the person goes out: the only thing in each request is the public repo name. Blocked uploaders' repos are
//   never asked about. The answer is saved in <lab>/provenance/, so GET /api/lab/lineage stays a file read.
//
// Links nobody wrote down stay "unknown"; nothing is guessed from a file name.

use crate::js::{self, truthy};
use crate::lab::lab_dir;
use crate::model_safety::{blocked_uploader, template_notes, template_problem};
use crate::outside::{Cut, Fetch};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};

/// How many generations a Hugging Face look-up follows back from the first repo.
pub const HUB_DEPTH: usize = 6;
/// The most model cards one look-up reads (merges have several bases each).
pub const HUB_MAX_CARDS: usize = 12;

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn text(m: &Map<String, Value>, k: &str) -> String {
    match m.get(k) {
        Some(Value::String(x)) => x.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// "owner/name" from a Hugging Face link or id ("https://huggingface.co/Qwen/Qwen3-4B", "hf.co/a/b", "a/b"), or "".
pub fn hf_repo_of(link: &str) -> String {
    let t = link.trim();
    let low = t.to_lowercase();
    let rest = ["https://huggingface.co/", "http://huggingface.co/", "https://hf.co/", "huggingface.co/", "hf.co/"]
        .iter()
        .find(|p| low.starts_with(*p))
        .map(|p| &t[p.len()..]);
    let rest = match rest {
        Some(r) => r,
        // A bare "owner/name" with no scheme; anything else with a scheme or a dot-host is not a Hugging Face repo.
        None if !t.contains("://") && t.matches('/').count() == 1 && !t.starts_with('/') => t,
        None => return String::new(),
    };
    let parts: Vec<&str> = rest.split(['?', '#']).next().unwrap_or("").split('/').filter(|p| !p.is_empty()).collect();
    let ok = |p: &str| !p.is_empty() && p != "." && p != ".." && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    match parts.as_slice() {
        [o, n, ..] if *o != "datasets" && *o != "spaces" && ok(o) && ok(n) => format!("{o}/{n}"),
        _ => String::new(),
    }
}

/// What a GGUF header says about where the model came from (general.* keys; arrays such as tags are not kept by the
/// header reader, so only the per-index keys are read).
pub fn from_gguf_meta(m: &Map<String, Value>) -> Value {
    let n = text(m, "general.base_model.count").parse::<usize>().unwrap_or(0).min(16);
    let bases: Vec<Value> = (0..n)
        .map(|i| {
            let k = |f: &str| text(m, &format!("general.base_model.{i}.{f}"));
            let url = k("repo_url");
            json!({ "name": k("name"), "organization": k("organization"), "version": k("version"), "url": url, "repo": hf_repo_of(&url) })
        })
        .collect();
    let d = text(m, "general.dataset.count").parse::<usize>().unwrap_or(0).min(16);
    let datasets: Vec<String> = (0..d).map(|i| text(m, &format!("general.dataset.{i}.name"))).filter(|x| !x.is_empty()).collect();
    let source_url = ["general.source.huggingface.repository", "general.source.repo_url", "general.source.url"].iter().map(|k| text(m, k)).find(|x| !x.is_empty()).unwrap_or_default();
    let own_url = ["general.repo_url", "general.url"].iter().map(|k| text(m, k)).find(|x| !x.is_empty()).unwrap_or_default();
    json!({
        "name": text(m, "general.name"), "basename": text(m, "general.basename"), "finetune": text(m, "general.finetune"),
        "version": text(m, "general.version"), "sizeLabel": text(m, "general.size_label"),
        "author": text(m, "general.author"), "organization": text(m, "general.organization"), "quantizedBy": text(m, "general.quantized_by"),
        "license": text(m, "general.license"), "licenseName": text(m, "general.license.name"), "licenseLink": text(m, "general.license.link"),
        "sourceUrl": source_url, "sourceRepo": hf_repo_of(&source_url), "url": own_url, "repo": hf_repo_of(&own_url),
        "bases": bases, "datasets": datasets,
    })
}

/// The YAML front matter of a model card (README.md), only the simple shapes cards use: `key: value` and
/// `key:` followed by `- item` lines. Gives key -> list of values.
pub fn card_front_matter(readme: &str) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let body = readme.trim_start_matches('\u{feff}');
    let mut lines = body.lines();
    if lines.next().map(str::trim) != Some("---") {
        return out;
    }
    let unq = |v: &str| v.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_string();
    let mut key = String::new();
    for l in lines {
        if l.trim() == "---" {
            break;
        }
        if let Some(item) = l.trim_start().strip_prefix("- ") {
            if !key.is_empty() && l.starts_with([' ', '-', '\t']) {
                out.entry(key.clone()).or_default().push(unq(item));
            }
            continue;
        }
        if l.starts_with([' ', '\t']) {
            continue;
        }
        if let Some((k, v)) = l.split_once(':') {
            key = k.trim().to_string();
            let v = v.trim();
            if v.starts_with('[') && v.ends_with(']') {
                out.insert(key.clone(), v[1..v.len() - 1].split(',').map(unq).filter(|x| !x.is_empty()).collect());
            } else if !v.is_empty() {
                out.insert(key.clone(), vec![unq(v)]);
            } else {
                out.entry(key.clone()).or_default();
            }
        }
    }
    out
}

/// What a safetensors folder's model card says about where it came from.
pub fn from_card(readme: &str) -> Value {
    let fm = card_front_matter(readme);
    let one = |k: &str| fm.get(k).and_then(|v| v.first()).cloned().unwrap_or_default();
    let relation = one("base_model_relation");
    let bases: Vec<Value> = fm.get("base_model").into_iter().flatten().map(|b| json!({ "name": b, "organization": "", "version": "", "url": "", "repo": hf_repo_of(b), "relation": relation })).collect();
    let datasets: Vec<String> = fm.get("datasets").cloned().unwrap_or_default();
    json!({
        "name": "", "basename": "", "finetune": "", "version": "", "sizeLabel": "", "author": "", "organization": "", "quantizedBy": "",
        "license": one("license"), "licenseName": one("license_name"), "licenseLink": one("license_link"),
        "sourceUrl": "", "sourceRepo": "", "url": "", "repo": "", "bases": bases, "datasets": datasets,
    })
}

/// The model safety check of a GGUF's chat templates and of every repo it names (model_safety.rs).
fn safety(m: &Map<String, Value>, facts: &Value) -> Value {
    let tpl = text(m, "tokenizer.chat_template");
    let tool = text(m, "tokenizer.chat_template.tool_use");
    let problem = template_problem(&tpl).or_else(|| template_problem(&tool));
    let mut named: Vec<String> = vec![s(facts, "sourceUrl").into(), s(facts, "url").into()];
    named.extend(facts["bases"].as_array().into_iter().flatten().map(|b| if s(b, "url").is_empty() { s(b, "name").to_string() } else { s(b, "url").to_string() }));
    let blocked: Vec<String> = named.into_iter().filter(|x| !x.is_empty() && blocked_uploader(x)).collect();
    json!({
        "template": if tpl.is_empty() && tool.is_empty() { "none" } else if problem.is_some() { "refused" } else { "passed" },
        "problem": problem.unwrap_or_default(),
        "notes": template_notes(&tpl),
        "blocked": blocked,
    })
}

/// The file name a model's saved look-up and facts use in <lab>/provenance (without the ending).
pub fn slot_of(name: &str) -> String {
    slot(name)
}

/// A name safe as a file name in <lab>/provenance (the model's file name, other characters as "_").
fn slot(name: &str) -> String {
    let t: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '_' }).take(120).collect();
    if t.is_empty() || t.chars().all(|c| c == '.') {
        "_".into()
    } else {
        t
    }
}

fn provenance_dir(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("provenance")
}

fn write_json(file: &Path, v: &Value) {
    if let Some(d) = file.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = PathBuf::from(format!("{}.{}.tmp", js::ps(file), std::process::id()));
    if std::fs::write(&tmp, crate::saving::spaced(v, 1)).is_ok() {
        let _ = std::fs::rename(&tmp, file);
    }
}

/// The model's own facts from its file or folder, read again only when the file's size or time changed (a GGUF
/// header with a large vocabulary takes a moment to read).
fn local_facts(cfg: &Value, name: &str, path: &Path) -> Value {
    let Ok(md) = std::fs::metadata(path) else {
        return json!({ "found": false, "kind": "" });
    };
    let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64).unwrap_or(0);
    let stamp = json!({ "size": md.len(), "mtimeMs": mtime, "dir": md.is_dir() });
    let cache = provenance_dir(cfg).join(format!("{}.file.json", slot(name)));
    if let Some(c) = js::read_json(&cache).filter(|c| c.get("stamp") == Some(&stamp)) {
        return c["facts"].clone();
    }
    let facts = if md.is_dir() {
        match std::fs::read_to_string(path.join("README.md")) {
            Ok(r) => json!({ "found": true, "kind": "folder", "file": from_card(&r), "safety": { "template": "none", "problem": "", "notes": [], "blocked": [] } }),
            Err(_) => json!({ "found": true, "kind": "folder", "file": Value::Null, "safety": Value::Null }),
        }
    } else if js::ps(path).to_lowercase().ends_with(".gguf") {
        match crate::lab_gguf::read_gguf(path) {
            Ok(g) => {
                let f = from_gguf_meta(&g.meta);
                let sf = safety(&g.meta, &f);
                json!({ "found": true, "kind": "gguf", "file": f, "safety": sf })
            }
            Err(e) => json!({ "found": true, "kind": "gguf", "file": Value::Null, "safety": Value::Null, "error": e.replace(&js::ps(path), name) }),
        }
    } else {
        json!({ "found": true, "kind": "", "file": Value::Null, "safety": Value::Null })
    };
    // Folder models: the blocked-uploader check on the bases their card names.
    let mut facts = facts;
    if s(&facts, "kind") == "folder" && facts["file"].is_object() {
        let blocked: Vec<String> = facts["file"]["bases"].as_array().into_iter().flatten().map(|b| s(b, "name").to_string()).filter(|x| blocked_uploader(x)).collect();
        facts["safety"]["blocked"] = json!(blocked);
    }
    write_json(&cache, &json!({ "stamp": stamp, "facts": facts }));
    facts
}

/// The repo the look-up starts from when the person gives none: the repo the file says it was converted from, its
/// own repo, else its first base model.
pub fn repo_guess(file: &Value) -> String {
    for k in ["sourceRepo", "repo"] {
        if !s(file, k).is_empty() {
            return s(file, k).to_string();
        }
    }
    file["bases"].as_array().into_iter().flatten().map(|b| s(b, "repo").to_string()).find(|r| !r.is_empty()).unwrap_or_default()
}

/// Every model the Lab's runs started from, by file name: (name, path, the runs that used it, newest first).
pub fn run_models(runs: &[Value]) -> Vec<(String, PathBuf, Vec<Value>)> {
    let mut out: Vec<(String, PathBuf, Vec<Value>)> = vec![];
    for r in runs {
        let Some(path) = crate::lab_lineage::parent_path(r) else { continue };
        let name = crate::lab_lineage::file_name(&path);
        if name.is_empty() {
            continue;
        }
        let used = json!({ "run": r["id"], "name": r.get("name").cloned().unwrap_or(json!(s(r, "step"))), "started": r["started"] });
        match out.iter_mut().find(|(n, _, _)| *n == name) {
            Some((_, _, list)) => list.push(used),
            None => out.push((name, PathBuf::from(path), vec![used])),
        }
    }
    out
}

/// Each run model's provenance for GET /api/lab/lineage, by file name. No path leaves: models are named by file name.
pub fn models(cfg: &Value, runs: &[Value]) -> Map<String, Value> {
    let mut out = Map::new();
    for (name, path, used) in run_models(runs) {
        let facts = local_facts(cfg, &name, &path);
        let hub = js::read_json(&provenance_dir(cfg).join(format!("{}.hub.json", slot(&name)))).filter(|h| h.is_object()).unwrap_or(Value::Null);
        let guess = if facts["file"].is_object() { repo_guess(&facts["file"]) } else { String::new() };
        let mut v = facts;
        v["name"] = json!(name);
        v["repoGuess"] = json!(guess);
        v["hub"] = hub;
        v["usedBy"] = json!(used);
        out.insert(name, v);
    }
    out
}

/// The bases a Hugging Face model card names, with the relation to each: the card's base_model and
/// base_model_relation first, then the hub's "base_model:<relation>:<repo>" tags for any it left out.
pub fn hub_bases(j: &Value) -> Vec<(String, String)> {
    let card = &j["cardData"];
    let rel = card.get("base_model_relation").and_then(Value::as_str).unwrap_or("").to_string();
    let mut out: Vec<(String, String)> = vec![];
    let listed: Vec<String> = match card.get("base_model") {
        Some(Value::String(x)) => vec![x.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        _ => vec![],
    };
    let tagged: Vec<(String, String)> = j["tags"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter_map(|t| t.strip_prefix("base_model:"))
        .map(|t| match t.split_once(':') {
            Some((r, repo)) if ["finetune", "quantized", "merge", "adapter"].contains(&r) => (repo.to_string(), r.to_string()),
            _ => (t.to_string(), String::new()),
        })
        .collect();
    for b in listed {
        let repo = hf_repo_of(&b);
        let repo = if repo.is_empty() { b.trim().to_string() } else { repo };
        let r = if rel.is_empty() { tagged.iter().find(|(t, x)| t.eq_ignore_ascii_case(&repo) && !x.is_empty()).map(|(_, x)| x.clone()).unwrap_or_default() } else { rel.clone() };
        if !out.iter().any(|(o, _)| o.eq_ignore_ascii_case(&repo)) {
            out.push((repo, r));
        }
    }
    for (repo, r) in tagged {
        match out.iter_mut().find(|(o, _)| o.eq_ignore_ascii_case(&repo)) {
            Some(slot) if slot.1.is_empty() => slot.1 = r,
            Some(_) => {}
            None => out.push((repo, r)),
        }
    }
    out.retain(|(r, _)| !r.is_empty());
    out
}

fn hub_license(j: &Value) -> String {
    match j["cardData"].get("license") {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Array(a)) => a.first().and_then(Value::as_str).unwrap_or("").to_string(),
        _ => j["tags"].as_array().into_iter().flatten().filter_map(Value::as_str).find_map(|t| t.strip_prefix("license:")).unwrap_or("").to_string(),
    }
}

/// One card of the walk: the repo and what Hugging Face says about it, or why it couldn't say.
fn hub_card(fetch: &dyn Fetch, repo: &str) -> (Value, Option<&'static str>) {
    let node = |extra: Value| {
        let mut v = json!({ "repo": repo, "author": "", "commit": "", "license": "", "gated": false, "bases": [], "blocked": false, "error": "" });
        if let (Some(o), Some(e)) = (v.as_object_mut(), extra.as_object()) {
            o.extend(e.clone());
        }
        v
    };
    if blocked_uploader(repo) {
        return (node(json!({ "blocked": true, "error": "Blocked uploader: not looked up." })), None);
    }
    let url = format!("https://huggingface.co/api/models/{repo}");
    let mut res = match fetch.open("GET", &url, &[], &Cut::new()) {
        Ok(r) if !(300..400).contains(&r.status) => r,
        Ok(_) => return (node(json!({ "error": "Hugging Face moved this repo; the move was not followed." })), None),
        Err(_) => return (node(json!({ "error": "Hugging Face could not be reached." })), Some("Hugging Face could not be reached.")),
    };
    match res.status {
        401 | 403 => return (node(json!({ "error": "Private or gated: its card can't be read without signing in." })), None),
        404 => return (node(json!({ "error": "Not on Hugging Face (renamed, removed, or never there)." })), None),
        429 => return (node(json!({ "error": "Hugging Face asked to slow down." })), Some("Hugging Face asked to slow down. Look up again later.")),
        st if !(200..300).contains(&st) => return (node(json!({ "error": format!("Hugging Face answered {st}.") })), None),
        _ => {}
    }
    let mut body = String::new();
    let Some(j) = res.body.read_to_string(&mut body).ok().and_then(|_| serde_json::from_str::<Value>(&body).ok()).filter(Value::is_object) else {
        return (node(json!({ "error": "Hugging Face sent something that couldn't be read." })), None);
    };
    let bases: Vec<Value> = hub_bases(&j).into_iter().map(|(r, rel)| json!({ "repo": r, "relation": rel, "blocked": blocked_uploader(&r) })).collect();
    let author = if s(&j, "author").is_empty() { repo.split('/').next().unwrap_or("").to_string() } else { s(&j, "author").to_string() };
    (
        node(json!({
            "author": author, "commit": s(&j, "sha"), "license": hub_license(&j), "gated": truthy(j.get("gated")),
            "lastModified": s(&j, "lastModified"), "bases": bases,
        })),
        None,
    )
}

/// The walk from `repo` back through its bases: each card once, nearest first, at most HUB_DEPTH generations and
/// HUB_MAX_CARDS cards. `stopped` says why it ended early, if it did.
pub fn hub_walk(fetch: &dyn Fetch, repo: &str) -> Value {
    let mut chain = vec![];
    let mut seen: HashSet<String> = HashSet::new();
    let mut todo: VecDeque<(String, usize)> = VecDeque::from([(repo.to_string(), 0)]);
    let mut stopped = String::new();
    while let Some((r, depth)) = todo.pop_front() {
        if !seen.insert(r.to_lowercase()) {
            continue;
        }
        if chain.len() >= HUB_MAX_CARDS {
            stopped = format!("Stopped after {HUB_MAX_CARDS} model cards; older ancestors were not looked up.");
            break;
        }
        let (mut card, halt) = hub_card(fetch, &r);
        card["generation"] = json!(depth);
        let bases: Vec<String> = card["bases"].as_array().into_iter().flatten().map(|b| s(b, "repo").to_string()).collect();
        chain.push(card);
        if let Some(h) = halt {
            stopped = h.to_string();
            break;
        }
        if depth + 1 > HUB_DEPTH {
            if !bases.is_empty() {
                stopped = format!("Stopped after {HUB_DEPTH} generations; older ancestors were not looked up.");
            }
            continue;
        }
        for b in bases {
            todo.push_back((b, depth + 1));
        }
    }
    json!({ "repo": repo, "chain": chain, "stopped": stopped })
}

/// POST /api/lab/provenance/lookup {model, repo?}: reads the public Hugging Face cards from `repo` (or the repo the
/// model's file names) back through its bases, and saves the answer beside the Lab's lineage.
pub fn post_lookup(b: &Brain, c: &Call) -> Reply {
    let body = c.body.clone().unwrap_or(json!({}));
    let name = s(&body, "model").to_string();
    let cfg = b.cfg();
    let runs = crate::lab::list_runs(&cfg);
    let Some((name, path, _)) = run_models(&runs).into_iter().find(|(n, _, _)| *n == name) else {
        return Reply::err(404, "No Lab run started from a model with that name.");
    };
    let typed = s(&body, "repo").trim().to_string();
    let repo = if typed.is_empty() {
        let facts = local_facts(&cfg, &name, &path);
        if facts["file"].is_object() { repo_guess(&facts["file"]) } else { String::new() }
    } else {
        hf_repo_of(&typed)
    };
    if repo.is_empty() {
        return Reply::err(400, if typed.is_empty() { "The model's file names no Hugging Face repo. Type the repo it came from (owner/name)." } else { "That isn't a Hugging Face model repo. Type it as owner/name or paste its link." });
    }
    let mut walk = hub_walk(b.fetch.as_ref(), &repo);
    walk["at"] = json!(js::iso_time(js::now_ms()));
    write_json(&provenance_dir(&cfg).join(format!("{}.hub.json", slot(&name))), &walk);
    Reply::ok(json!({ "model": name, "hub": walk }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repos_from_links_and_ids() {
        assert_eq!(hf_repo_of("https://huggingface.co/Qwen/Qwen3-4B"), "Qwen/Qwen3-4B");
        assert_eq!(hf_repo_of("https://huggingface.co/Qwen/Qwen3-4B/tree/main"), "Qwen/Qwen3-4B");
        assert_eq!(hf_repo_of("hf.co/unsloth/x-GGUF"), "unsloth/x-GGUF");
        assert_eq!(hf_repo_of("meta-llama/Llama-3.1-8B"), "meta-llama/Llama-3.1-8B");
        assert_eq!(hf_repo_of("https://example.com/a/b"), "");
        assert_eq!(hf_repo_of("https://huggingface.co/datasets/a/b"), "");
        assert_eq!(hf_repo_of("Qwen3 4B"), "");
        assert_eq!(hf_repo_of("a/../b"), "");
    }

    #[test]
    fn front_matter_lists_and_values() {
        let fm = card_front_matter("---\nlicense: apache-2.0\nbase_model:\n- Qwen/Qwen3-4B\n- 'x/y'\nbase_model_relation: merge\ntags: [a, b]\n---\n# Card\nbase_model: no\n");
        assert_eq!(fm["license"], vec!["apache-2.0"]);
        assert_eq!(fm["base_model"], vec!["Qwen/Qwen3-4B", "x/y"]);
        assert_eq!(fm["base_model_relation"], vec!["merge"]);
        assert_eq!(fm["tags"], vec!["a", "b"]);
        assert!(card_front_matter("# no front matter").is_empty());
    }

    #[test]
    fn bases_from_card_and_tags() {
        let j = json!({ "cardData": { "base_model": "Qwen/Qwen3-4B" }, "tags": ["base_model:Qwen/Qwen3-4B", "base_model:quantized:Qwen/Qwen3-4B", "license:mit"] });
        assert_eq!(hub_bases(&j), vec![("Qwen/Qwen3-4B".to_string(), "quantized".to_string())]);
        assert_eq!(hub_license(&j), "mit");
        let m = json!({ "cardData": { "base_model": ["a/one", "b/two"], "base_model_relation": "merge" } });
        assert_eq!(hub_bases(&m), vec![("a/one".into(), "merge".into()), ("b/two".into(), "merge".into())]);
        assert!(hub_bases(&json!({})).is_empty());
    }

    #[test]
    fn slots_are_plain_file_names() {
        assert_eq!(slot("qwen3-4b-q8_0.gguf"), "qwen3-4b-q8_0.gguf");
        assert_eq!(slot("../x y"), ".._x_y");
        assert_eq!(slot(".."), "_");
    }
}
