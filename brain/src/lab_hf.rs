// Brains and lesson sets on Hugging Face (lab-hf.js parseHfRef and hfLookup): a repo's public card read through the
// brain's Fetch (tests pass a fake; nothing reaches the internet in a test). The person's own HF_TOKEN goes only to
// huggingface.co and is never shown, logged or written.
//
// parse_hf_ref is the same port as forge.rs's on the Forge branch; one of the two goes when they meet.

use crate::agent::jsre;
use crate::js::{self, get, truthy};
use crate::outside::{Cut, Fetch, Opened};
use crate::Brain;
use regex::Regex;
use serde_json::{json, Value};
use std::io::Read;
use std::sync::{Arc, OnceLock};

/// lab-hf.js parseHfRef: "owner/name", a huggingface.co link, or hf:[datasets/]owner/name[:file][@rev]. Err is the
/// URIError a malformed %-escape in a link's file makes.
pub fn parse_hf_ref(input: &str, kind: &str) -> Result<Option<Value>, String> {
    let mut kind = kind.to_string();
    let mut s = js::trim(input).to_string();
    // .replace(/[?#].*$/, ''): from the first ? or # with no line break after it.
    let cut = s.char_indices().find(|(i, c)| (*c == '?' || *c == '#') && !s[*i..].contains(['\n', '\r', '\u{2028}', '\u{2029}'])).map(|(i, _)| i);
    if let Some(i) = cut {
        s.truncate(i);
    }
    let s = s.trim_end_matches('/').to_string();
    if s.is_empty() || js::len16(&s) > 400 {
        return Ok(None);
    }
    let low = s.to_ascii_lowercase();
    let (mut rev, mut file) = (String::new(), String::new());
    let mut s = s;
    if low.starts_with("hf:") {
        s = s[3..].to_string();
        if s.to_ascii_lowercase().starts_with("datasets/") {
            kind = "dataset".into();
            s = s[9..].to_string();
        }
        if let Some(at) = s.rfind('@').filter(|a| *a > 0) {
            rev = s[at + 1..].to_string();
            s.truncate(at);
        }
        if let Some(colon) = s.find(':').filter(|a| *a > 0) {
            file = s[colon + 1..].to_string();
            s.truncate(colon);
        }
    } else if low.starts_with("http://") || low.starts_with("https://") {
        static LINK: OnceLock<Regex> = OnceLock::new();
        let re = LINK.get_or_init(|| Regex::new(r"(?i)^https://huggingface\.co/(datasets/)?([^/]+/[^/]+)(?:/(?:tree|blob|resolve)/([^/]+)(?:/(.+))?)?$").unwrap());
        let Some(m) = re.captures(&s) else { return Ok(None) };
        if m.get(1).is_some() {
            kind = "dataset".into();
        }
        rev = m.get(3).map_or("", |x| x.as_str()).to_string();
        file = match m.get(4) {
            Some(f) => decode_uri_component(f.as_str())?,
            None => String::new(),
        };
        s = m[2].to_string();
    } else if low.starts_with("datasets/") {
        kind = "dataset".into();
        s = s[9..].to_string();
    }
    let name_part = |p: &str| p.len() <= 96 && p.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && p.chars().all(|c| js::word(c) || c == '.' || c == '-');
    let name_ok = s.split_once('/').is_some_and(|(a, b)| name_part(a) && name_part(b));
    let rev_ok = |r: &str| js::chars_ok(r, 1, 64, |c| js::word(c) || c == '.' || c == '-');
    if !name_ok || (!rev.is_empty() && !rev_ok(&rev)) {
        return Ok(None);
    }
    if !file.is_empty() && (kind != "dataset" || !file_ok(&file)) {
        return Ok(None);
    }
    Ok(Some(json!({ "kind": kind, "repo": s, "revision": if !rev.is_empty() && rev != "main" { rev } else { String::new() }, "file": file })))
}

/// lab-hf.js FILE: a lesson file's name in a set (no "..", 1 to 200 word characters, dots, slashes and dashes before
/// .jsonl, .json, .parquet or .csv).
pub fn file_ok(file: &str) -> bool {
    let lowf = file.to_ascii_lowercase();
    let ext = [".jsonl", ".json", ".parquet", ".csv"].iter().find(|e| lowf.ends_with(*e)).map(|e| e.len());
    !file.contains("..") && ext.is_some_and(|e| (1..=200).contains(&(file.len() - e))) && file.chars().all(|c| js::word(c) || matches!(c, '.' | '/' | '-'))
}

/// decodeURIComponent, with its URIError.
fn decode_uri_component(s: &str) -> Result<String, String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = b.get(i + 1..i + 3).and_then(|x| std::str::from_utf8(x).ok()).and_then(|x| u8::from_str_radix(x, 16).ok()).ok_or("URI malformed")?;
            out.push(h);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "URI malformed".to_string())
}

/// encodeURIComponent.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() || "-_.!~*'()".contains(c) {
            out.push(c);
        } else {
            let mut buf = [0u8; 4];
            for byte in c.encode_utf8(&mut buf).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    out
}

/// secret-box.js keyValue: the environment's key when it is set at all, else the one saved in Settings.
pub fn key_value(b: &Brain, cfg: &Value, name: &str) -> String {
    let data = std::path::PathBuf::from(js::string_or_empty(get(cfg, "dataDir")));
    if let Some(v) = crate::secret_box::env_key(&data, &b.machine, name) {
        return v;
    }
    crate::secret_box::saved_key(&data, &b.locked_box(), name)
}

fn bearer(token: &str) -> Vec<(String, String)> {
    if token.is_empty() {
        vec![]
    } else {
        vec![("authorization".into(), format!("Bearer {token}"))]
    }
}

fn read_all(mut o: Opened) -> Option<Vec<u8>> {
    let mut v = vec![];
    o.body.read_to_end(&mut v).ok()?;
    Some(v)
}

/// lab-hf.js LICENCE_OK.
fn licence_open(lic: &str) -> bool {
    jsre::test(r"^(apache-2\.0|mit|bsd(-[23]-clause)?|cc-by-4\.0|cc-by-sa-4\.0|cc0-1\.0|odc-by|llama3(\.[123])?|gemma|openrail\+*|bigscience-openrail-m|creativeml-openrail-m|other)$", "i", lic) && lic != "other"
}

/// hfLookup: what the Lab shows about a repo before it is used. `r` is a parsed reference.
pub fn hf_lookup(fetch: &dyn Fetch, r: &Value, token: &str) -> Value {
    let kind = js::string(r.get("kind"));
    let repo = js::string(r.get("repo"));
    let rev = js::string_or_empty(r.get("revision"));
    let file = js::string_or_empty(r.get("file"));
    let ds = kind == "dataset";
    let api = format!("https://huggingface.co/api/{}/{repo}{}", if ds { "datasets" } else { "models" }, if rev.is_empty() { String::new() } else { format!("/revision/{}", encode_uri_component(&rev)) });
    // redirect: 'error': a redirect is a failed fetch.
    let res = match fetch.open("GET", &api, &bearer(token), &Cut::new()) {
        Ok(o) if !(300..400).contains(&o.status) => o,
        _ => return json!({ "ok": false, "error": "Hugging Face couldn't be reached from this replicant matrix." }),
    };
    let status = res.status;
    if status == 401 || status == 403 {
        let why = if token.is_empty() { "This one is private or gated. Put your own HF_TOKEN in your environment, accept its terms on its page, and look again." } else { "Hugging Face says your token can't open this one. If it's gated, accept its terms on its page first." };
        return json!({ "ok": false, "private": true, "error": why });
    }
    if status == 404 {
        return json!({ "ok": false, "error": format!("Hugging Face has no {} called {repo}{}.", if ds { "dataset" } else { "model" }, if rev.is_empty() { String::new() } else { format!(" at {rev}") }) });
    }
    if !(200..300).contains(&status) {
        return json!({ "ok": false, "error": format!("Hugging Face answered {status}. Try again later.") });
    }
    let Some(mut j) = read_all(res).and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else {
        return json!({ "ok": false, "error": "Hugging Face sent something the Lab couldn't read." });
    };
    js::normalize(&mut j);
    let card = get(&j, "cardData").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!({}));
    let lic_v = match get(&card, "license") {
        Some(Value::Array(a)) => a.first().map(|x| js::string(Some(x))).unwrap_or_else(|| "undefined".into()),
        x if truthy(x) => js::string(x),
        _ => get(&j, "tags")
            .filter(|v| truthy(Some(v)))
            .and_then(Value::as_array)
            .and_then(|tags| tags.iter().find(|t| js::string(Some(t)).starts_with("license:")))
            .and_then(Value::as_str)
            .map(|t| t.chars().skip(8).collect::<String>())
            .unwrap_or_default(),
    };
    let lic = js::slice(&lic_v, 60);
    let files: Vec<String> = get(&j, "siblings").and_then(Value::as_array).into_iter().flatten().map(|x| js::string_or_empty(get(x, "rfilename"))).filter(|f| !f.is_empty()).collect();
    let known = !lic.is_empty() && lic != "unknown";
    let mut out = json!({
        "ok": true, "kind": kind, "repo": repo, "revision": rev, "file": file, "license": lic, "licenseKnown": known, "licenseOpen": licence_open(&lic),
        "gated": truthy(get(&j, "gated")), "private": truthy(get(&j, "private")), "url": format!("https://huggingface.co/{}{repo}", if ds { "datasets/" } else { "" }),
    });
    if !ds {
        let total = js::number(js::at(&j, &["safetensors", "total"]));
        let params = if total.is_finite() && total != 0.0 { js::num(js::round(total / 1e8) / 10.0) } else { Value::Null };
        let arch = js::slice(&js::string_or_empty(js::at(&j, &["config", "architectures"]).and_then(|a| a.get(0))), 80);
        let ty = js::slice(&js::string_or_empty(js::at(&j, &["config", "model_type"])), 40);
        out["cls"] = json!(crate::lab::class_of(Some(&params)));
        out["paramsB"] = params;
        out["moe"] = json!(jsre::test("moe", "i", &format!("{arch}{ty}")) || jsre::test(r"-A\d+(\.\d+)?B\b", "i", &repo));
        out["arch"] = json!(arch);
        out["modelType"] = json!(ty);
        let weights = files.iter().any(|f| f.to_ascii_lowercase().ends_with(".safetensors"));
        out["weights"] = json!(weights);
        out["gguf"] = json!(files.iter().filter(|f| f.to_ascii_lowercase().ends_with(".gguf")).take(40).collect::<Vec<_>>());
        if !weights {
            out["warn"] = json!("This repo has no safetensors weights, so the Forge can't teach or cut it. A GGUF-only repo can only be run, not taught.");
        }
    } else {
        let readable: Vec<&String> = files.iter().filter(|f| file_ok(f)).take(60).collect();
        out["files"] = json!(readable);
        if !file.is_empty() && !files.contains(&file) {
            return json!({ "ok": false, "error": format!("{repo} has no file called {file}.") });
        }
        if readable.is_empty() {
            out["warn"] = json!("This dataset has no JSONL, JSON, Parquet or CSV files the Forge can read.");
        }
    }
    if !known {
        out["note"] = json!("No licence on its card, so there's no clear right to share what you make from it: keep it private. The set itself is never uploaded anywhere.");
    }
    out
}

/// POST /api/lab/forge/hf (lab.js forgeHf): the Forge tab's "Look it up" for a brain or a lesson set on Hugging Face.
/// Only a look-up of the repo's public card; nothing is sent there but the name (and the person's own HF_TOKEN, when
/// one is set). Nothing is uploaded from here: uploads happen only in the Forge's rented runs, behind the standard
/// quant-name guard (model-lab/kit-common/hf_names.py, Lightsmith PR 146).
pub fn forge_hf(b: &Brain, c: &crate::Call) -> crate::Reply {
    if !c.local {
        return crate::lab_jobs::not_local();
    }
    let bd = crate::lab_jobs::body(c);
    let asked = js::slice(&js::string_or_empty(get(&bd, "ref").filter(|v| truthy(Some(v)))), 400);
    let kind = if get(&bd, "kind") == Some(&json!("dataset")) { "dataset" } else { "model" };
    // parseHfRef(ref, kind), else hfLookup's own parseHfRef(ref) as a model.
    let r = match parse_hf_ref(&asked, kind) {
        Ok(Some(r)) => Some(r),
        Ok(None) => match parse_hf_ref(&asked, "model") {
            Ok(r) => r,
            Err(e) => return crate::Reply::err(400, &e),
        },
        Err(e) => return crate::Reply::err(400, &e),
    };
    let Some(r) = r else {
        return crate::Reply::ok(json!({ "ok": false, "error": "That isn't a Hugging Face name or link. It looks like owner/name, or a huggingface.co link." }));
    };
    let token = key_value(b, &b.cfg(), "HF_TOKEN");
    crate::Reply::ok(hf_lookup(b.fetch.as_ref(), &r, &token))
}

/// A GET that follows redirects (fetch's redirect: 'follow'), the key sent to huggingface.co only. Gives the answer
/// and where it came from in the end.
pub fn get_follow(fetch: &dyn Fetch, url: &str, token: &str, cut: &Arc<Cut>) -> Result<Opened, String> {
    let mut u = url.to_string();
    for _ in 0..=20 {
        let to_hf = u.starts_with("https://huggingface.co/");
        let r = fetch.open("GET", &u, &if to_hf { bearer(token) } else { vec![] }, cut)?;
        let loc = if [301, 302, 303, 307, 308].contains(&r.status) { r.header("location").map(str::to_string) } else { None };
        match loc {
            Some(l) => u = crate::shop::resolve_url(&u, &l),
            None => return Ok(r),
        }
    }
    Err("fetch failed".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn references_read_as_node_reads_them() {
        let p = |s: &str, k: &str| parse_hf_ref(s, k).unwrap();
        assert_eq!(p("hf:datasets/a/b:data/train.jsonl@v2", "dataset").unwrap(), json!({ "kind": "dataset", "repo": "a/b", "revision": "v2", "file": "data/train.jsonl" }));
        assert_eq!(p("https://huggingface.co/datasets/a/b/blob/main/x%20y.json", "model"), None);
        assert_eq!(p("https://huggingface.co/datasets/a/b/blob/main/x.json?download=1", "model").unwrap()["file"], "x.json");
        assert_eq!(p("a/b", "model").unwrap()["kind"], "model");
        assert_eq!(p("hf:a/../b", "dataset"), None);
        assert!(parse_hf_ref("https://huggingface.co/datasets/a/b/blob/main/%zz.json", "dataset").is_err());
        assert_eq!(encode_uri_component("v 1/é"), "v%201%2F%C3%A9");
        assert!(licence_open("MIT") && !licence_open("other") && !licence_open("unknown"));
    }
}
