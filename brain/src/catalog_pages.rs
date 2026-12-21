// Find more models and Add a model page (Bob's src/catalog-find.js, src/catalog-added.js and their two routes in
// server.js): POST /api/catalog-find, /api/catalog-added/look and /api/catalog-added/add, group "model-writes".
//
// Find searches Hugging Face or ModelScope through their own search APIs, only when the person presses Search. A hit is
// only a page to look at. Add a model page reads one page's file list and adds the picked files (one per quantization)
// to this computer's own list (settings catalogAdded), each pinned to the page's commit with its size and sha256, so
// the download is checked like any catalogue file. Nothing here downloads a model, and no sign-in is ever sent.
//
// Both ask the web through `Fetch` (one request, redirects not followed: Node's redirect 'error'), so tests pass a fake.
// Deliberate differences from Bob: plain wording ("this computer", no "Bob") in the answers' own words.

use crate::config::{self, Settings};
use crate::js::{self, get};
use crate::outside::{Cut, Fetch};
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::io::Read;
use std::sync::OnceLock;

pub const FIND_LIMIT: usize = 40;
pub const ADDED_MAX: usize = 60;
const TASK_OK: &[&str] = &["", "text-generation", "image-text-to-text", "text2text-generation", "conversational", "any-to-any", "image-to-text", "visual-question-answering"];

fn re(cell: &'static OnceLock<regex::Regex>, pat: &str) -> &'static regex::Regex {
    cell.get_or_init(|| regex::Regex::new(pat).unwrap())
}

/// encodeURIComponent.
pub fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// decodeURIComponent, lenient (a bad escape is kept as it is).
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// catalog-find.js txt: control characters and angle brackets turned to spaces, trimmed, cut to n.
fn find_txt(v: Option<&Value>, n: usize) -> String {
    let s = match v {
        None | Some(Value::Null) => String::new(),
        Some(v) => js::string(Some(v)),
    };
    let s: String = s.chars().map(|c| if (c as u32) < 0x20 || c == '<' || c == '>' { ' ' } else { c }).collect();
    js::slice(js::trim(&s), n)
}

/// catalog-added.js txt: only a string, with control characters and <>{}`\ taken out, spaces squashed.
fn added_txt(s: &str, n: usize) -> String {
    let s: String = s.chars().filter(|c| (*c as u32) >= 0x20 && !"<>{}`\\".contains(*c)).collect();
    js::slice(js::trim(&js::squash_space(&s)), n)
}

fn day(v: Option<&Value>) -> String {
    let s = v.and_then(Value::as_str).unwrap_or("");
    let ok = s.len() >= 10 && s.as_bytes()[..10].iter().enumerate().all(|(i, b)| if i == 4 || i == 7 { *b == b'-' } else { b.is_ascii_digit() });
    if ok {
        s[..10].to_string()
    } else {
        String::new()
    }
}

fn count(v: Option<&Value>) -> f64 {
    let n = js::number(v);
    if n.is_finite() && n >= 0.0 {
        js::round(n)
    } else {
        0.0
    }
}

fn repo_ok(r: &str) -> bool {
    let p: Vec<&str> = r.split('/').collect();
    p.len() == 2 && p.iter().all(|s| (1..=96).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-'))
}

/// The query, tidied (cleanQuery).
pub fn clean_query(q: &Value) -> (String, String, String, String) {
    let host = match get(q, "host").and_then(Value::as_str) {
        Some(h @ ("hf" | "ms")) => h.to_string(),
        _ => "hf".into(),
    };
    let sort = match get(q, "sort").and_then(Value::as_str) {
        Some(s @ ("newest" | "updated" | "downloads")) => s.to_string(),
        _ => "newest".into(),
    };
    let text: String = find_txt(get(q, "q"), 80).chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || " .+-".contains(c) { c } else { ' ' }).collect();
    let text = js::trim(&js::squash_space(&text)).to_string();
    let cur = get(q, "cursor").map(|v| js::string(Some(v))).unwrap_or_default();
    let cur_ok = (1..=600).contains(&cur.len()) && cur.chars().all(|c| c.is_ascii_alphanumeric() || "_=+/-".contains(c));
    (host, sort, text, if cur_ok { cur } else { String::new() })
}

fn page_number(cursor: &str) -> Option<u64> {
    ((1..=4).contains(&cursor.len()) && cursor.bytes().all(|b| b.is_ascii_digit())).then(|| cursor.parse().unwrap_or(1))
}

/// findUrl: the site's search address for a query.
pub fn find_url(q: &Value) -> String {
    let (host, sort, text, cursor) = clean_query(q);
    if host == "ms" {
        let page = page_number(&cursor).unwrap_or(1);
        return format!("https://www.modelscope.cn/openapi/v1/models?search={}&page_size={FIND_LIMIT}&page_number={page}", encode(js::trim(&format!("{text} gguf"))));
    }
    let sort = match sort.as_str() {
        "updated" => "lastModified",
        "downloads" => "downloads",
        _ => "createdAt",
    };
    let search = if text.is_empty() { String::new() } else { format!("&search={}", encode(&text)) };
    let cur = if !cursor.is_empty() && page_number(&cursor).is_none() { format!("&cursor={}", encode(&cursor)) } else { String::new() };
    format!("https://huggingface.co/api/models?filter=gguf{search}&sort={sort}&direction=-1&limit={FIND_LIMIT}{cur}")
}

/// baseOf: "base_model:quantized:Qwen/X" -> ("Qwen/X", "quantized").
pub fn base_of(tags: &[String]) -> (String, String) {
    static R: OnceLock<regex::Regex> = OnceLock::new();
    let r = re(&R, r"^base_model:(?:(quantized|finetune|merge|adapter):)?([\w.-]+/[\w.-]+)$");
    let hits: Vec<(String, String)> = tags.iter().filter_map(|t| r.captures(t).map(|c| (c[2].to_string(), c.get(1).map(|m| m.as_str().to_string()).unwrap_or_default()))).collect();
    hits.iter().find(|h| !h.1.is_empty()).or(hits.first()).cloned().unwrap_or_default()
}

fn tags_of(x: &Value) -> Vec<String> {
    js::concat_list(get(x, "tags")).iter().map(|t| js::string(Some(t))).collect()
}

fn short_name(repo: &str) -> String {
    static R: OnceLock<regex::Regex> = OnceLock::new();
    let name = repo.split('/').nth(1).unwrap_or("");
    find_txt(Some(&json!(re(&R, r"(?i)[-_.]?GGUF$").replace(name, "").into_owned())), 80)
}

/// hfHit: one Hugging Face search answer as a hit, or None (private, gated, not a brain).
pub fn hf_hit(x: &Value) -> Option<Value> {
    let repo = get(x, "id").filter(|v| js::truthy(Some(v))).or(get(x, "modelId").filter(|v| js::truthy(Some(v)))).map(|v| js::string(Some(v))).unwrap_or_default();
    if !repo_ok(&repo) || get(x, "private") == Some(&json!(true)) || js::truthy(get(x, "gated")) {
        return None;
    }
    let tags = tags_of(x);
    let task = js::string_or_empty(get(x, "pipeline_tag"));
    if !TASK_OK.contains(&task.as_str()) {
        return None;
    }
    let (base, how) = base_of(&tags);
    let license = tags.iter().find(|t| t.starts_with("license:")).map(|t| t[8..].to_string()).unwrap_or_default();
    Some(json!({
        "host": "hf", "repo": repo, "name": short_name(&repo), "page": format!("https://huggingface.co/{repo}"), "created": day(get(x, "createdAt")), "modified": day(get(x, "lastModified")),
        "downloads": js::num(count(get(x, "downloads"))), "likes": js::num(count(get(x, "likes"))), "license": find_txt(Some(&json!(license)), 40), "base": base, "how": how, "task": task, "sees": task == "image-text-to-text",
    }))
}

/// msHit: one ModelScope search answer as a hit, or None.
pub fn ms_hit(x: &Value) -> Option<Value> {
    let repo = js::string_or_empty(get(x, "id"));
    if !repo_ok(&repo) || get(x, "private") == Some(&json!(true)) || get(x, "gated") == Some(&json!(true)) {
        return None;
    }
    let tags = tags_of(x);
    if !tags.iter().any(|t| t.to_lowercase().contains("gguf")) && !repo.to_lowercase().contains("gguf") {
        return None;
    }
    let task = js::concat_list(get(x, "tasks")).first().map(|t| js::string(Some(t))).unwrap_or_default();
    if !TASK_OK.contains(&task.as_str()) {
        return None;
    }
    let params = count(get(x, "params"));
    Some(json!({
        "host": "ms", "repo": repo, "name": short_name(&repo), "page": format!("https://modelscope.cn/models/{repo}"), "created": day(get(x, "created_at")), "modified": day(get(x, "last_modified")),
        "downloads": js::num(count(get(x, "downloads"))), "likes": js::num(count(get(x, "likes"))), "license": find_txt(get(x, "license"), 40), "base": "", "how": "", "task": task, "sees": task == "image-text-to-text",
        "paramsB": js::num(if params > 0.0 { js::round(js::number(get(x, "params")) / 1e8) / 10.0 } else { 0.0 }),
    }))
}

/// The cursor of the Link header's rel="next" address.
pub fn next_cursor(link: &str) -> String {
    static R: OnceLock<regex::Regex> = OnceLock::new();
    let r = re(&R, r#"<[^>]*[?&]cursor=([^&>]+)[^>]*>;\s*rel="next""#);
    r.captures(link).map(|c| decode(&c[1])).unwrap_or_default()
}

/// sortHits: newest or last changed first (as text), or the most downloaded first.
pub fn sort_hits(mut hits: Vec<Value>, sort: &str) -> Vec<Value> {
    let key = |h: &Value| -> String {
        match sort {
            "newest" => js::string_or_empty(get(h, "created")),
            _ => Some(js::string_or_empty(get(h, "modified"))).filter(|s| !s.is_empty()).unwrap_or_else(|| js::string_or_empty(get(h, "created"))),
        }
    };
    if sort == "downloads" {
        hits.sort_by(|a, b| js::number(get(b, "downloads")).partial_cmp(&js::number(get(a, "downloads"))).unwrap_or(std::cmp::Ordering::Equal));
    } else {
        hits.sort_by_key(|h| std::cmp::Reverse(key(h)));
    }
    hits
}

struct Got {
    status: u16,
    link: String,
    body: String,
}

/// One GET, redirects not followed (Node: redirect 'error', so a redirect counts as no answer).
fn fetch(f: &dyn Fetch, url: &str, headers: &[(String, String)]) -> Result<Got, ()> {
    let mut o = f.open("GET", url, headers, &Cut::new()).map_err(|_| ())?;
    if (300..400).contains(&o.status) && o.header("location").is_some() {
        return Err(());
    }
    let link = o.header("link").unwrap_or("").to_string();
    let mut body = String::new();
    let _ = o.body.read_to_string(&mut body);
    Ok(Got { status: o.status, link, body })
}

/// findModels: Ok({ ok, host, hits, next, total? }) or Err(the words to show).
pub fn find_models(f: &dyn Fetch, q: &Value) -> Result<Value, String> {
    let (host, sort, _, cursor) = clean_query(q);
    let site = if host == "ms" { "ModelScope" } else { "Hugging Face" };
    let res = fetch(f, &find_url(q), &[("accept".into(), "application/json".into())]).map_err(|_| format!("{site} couldn't be reached. Check the internet connection and try again."))?;
    if res.status == 429 {
        return Err(format!("{site} says it is being asked too often. Wait a minute and try again."));
    }
    if !(200..300).contains(&res.status) {
        return Err(format!("{site} answered {}. Try again later.", res.status));
    }
    let unread = || format!("{site} sent something that couldn't be read.");
    let j: Value = serde_json::from_str(&res.body).map_err(|_| unread())?;
    if host == "ms" {
        let list = js::at(&j, &["data", "models"]).and_then(Value::as_array).filter(|_| get(&j, "success") == Some(&json!(true))).ok_or_else(unread)?;
        let page = page_number(&cursor).unwrap_or(1);
        let total = count(js::at(&j, &["data", "total_count"]));
        let more = (page as f64) * (FIND_LIMIT as f64) < total && list.len() == FIND_LIMIT && page < 50;
        let hits = sort_hits(list.iter().filter_map(ms_hit).collect(), &sort);
        return Ok(json!({ "ok": true, "host": "ms", "hits": hits, "next": if more { (page + 1).to_string() } else { String::new() }, "total": js::num(total) }));
    }
    let list = j.as_array().ok_or_else(unread)?;
    let hits: Vec<Value> = list.iter().take(FIND_LIMIT).filter_map(hf_hit).collect();
    Ok(json!({ "ok": true, "host": "hf", "hits": hits, "next": next_cursor(&res.link) }))
}

// ------------------------------------------------------------------ Add a model page

/// A pasted page: ("hf" | "ms", repo, revision), ("other", "", "") for another site, None when it isn't a link or name.
pub fn parse_page(input: &str) -> Option<(String, String, String)> {
    static MS: OnceLock<regex::Regex> = OnceLock::new();
    static HF: OnceLock<regex::Regex> = OnceLock::new();
    static NAME: OnceLock<regex::Regex> = OnceLock::new();
    static FILE: OnceLock<regex::Regex> = OnceLock::new();
    let s = js::trim(input).to_string();
    if s.is_empty() || s.encode_utf16().count() > 400 {
        return None;
    }
    let ms = re(&MS, r"(?i)^https?://(?:www\.)?modelscope\.cn/models/([A-Za-z0-9][\w.-]{0,95}/[A-Za-z0-9][\w.-]{0,95})(?:[/?#].*)?$");
    if let Some(c) = ms.captures(&s) {
        return Some(("ms".into(), c[1].to_string(), String::new()));
    }
    let mut s = s;
    for (from, to) in [("https://hf.co/", "https://huggingface.co/"), ("http://huggingface.co/", "https://huggingface.co/")] {
        if s.len() >= from.len() && s[..from.len()].eq_ignore_ascii_case(from) {
            s = format!("{to}{}", &s[from.len()..]);
        }
    }
    if let Some(i) = s.find(['?', '#']) {
        s.truncate(i);
    }
    let file = re(&FILE, r"(?i)^(https://huggingface\.co/[^/]+/[^/]+)/(?:blob|resolve)/([^/]+)/.*$");
    s = file.replace(&s, "$1/tree/$2").into_owned();
    let s = s.trim_end_matches('/').to_string();
    let name = re(&NAME, r"^[A-Za-z0-9][\w.-]{0,95}/[A-Za-z0-9][\w.-]{0,95}$");
    if s.len() >= 7 && (s[..7].eq_ignore_ascii_case("http://") || s.len() >= 8 && s[..8].eq_ignore_ascii_case("https://")) {
        let hf = re(&HF, r"(?i)^https://huggingface\.co/([^/]+/[^/]+)(?:/tree/([\w.-]{1,64}))?$");
        let Some(c) = hf.captures(&s) else { return Some(("other".into(), String::new(), String::new())) };
        let repo = c[1].to_string();
        let first = repo.split('/').next().unwrap_or("").to_lowercase();
        if ["datasets", "spaces", "models", "docs", "blog", "collections"].contains(&first.as_str()) || !name.is_match(&repo) {
            return Some(("other".into(), String::new(), String::new()));
        }
        let rev = c.get(2).map(|m| m.as_str()).filter(|r| *r != "main").unwrap_or("").to_string();
        return Some(("hf".into(), repo, rev));
    }
    name.is_match(&s).then(|| ("hf".into(), s.clone(), String::new()))
}

fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn file_ok(name: &str) -> bool {
    static R: OnceLock<regex::Regex> = OnceLock::new();
    !name.contains("..") && re(&R, r"(?i)^\w[\w.+/-]{0,180}\.gguf$").is_match(name)
}

/// place.js quantOf for a file name: "Q4_K_M", "IQ2_S", "BF16"... or "".
pub fn quant_of(name: &str) -> String {
    static R: OnceLock<regex::Regex> = OnceLock::new();
    let r = re(&R, r"(?i)(?:^|[-_.])((?:UD-)?I?Q\d(?:_[A-Z0-9]+)*|TQ\d_\d|MXFP\d|BF16|F16|F32|FP8)(?:[-_.]|$)");
    let base = name.rsplit(['/', '\\']).next().unwrap_or("");
    match r.captures(base) {
        Some(c) => {
            let q = c[1].to_uppercase();
            q.strip_prefix("UD-").map(str::to_string).unwrap_or(q)
        }
        None => String::new(),
    }
}

/// A file as the site lists it.
#[derive(Debug, Clone)]
pub struct SiteFile {
    pub name: String,
    pub bytes: u64,
    pub sha256: String,
    /// ModelScope only: the commit it was last changed in (its pin).
    pub rev: Option<String>,
}

impl SiteFile {
    fn pinned(&self) -> bool {
        self.bytes > 0 && is_hex(&self.sha256, 64) && self.rev.as_deref().is_none_or(|r| is_hex(r, 40))
    }
    fn json(&self) -> Value {
        let mut v = json!({ "name": self.name, "bytes": self.bytes, "sha256": self.sha256 });
        if let Some(r) = self.rev.as_ref().filter(|r| !r.is_empty()) {
            v["rev"] = json!(r);
        }
        v
    }
}

/// groupQuants: one choice per quantization (a brain in parts is one choice, and can't be added yet), and the smallest
/// pinned picture reader.
pub fn group_quants(files: &[SiteFile]) -> (Vec<Value>, Option<SiteFile>) {
    static PART: OnceLock<regex::Regex> = OnceLock::new();
    static HELPER: OnceLock<regex::Regex> = OnceLock::new();
    let part = re(&PART, r"(?i)-(\d{5})-of-(\d{5})\.gguf$");
    let helper = re(&HELPER, r"(?i)(^|[-_.])(eagle\d*|draft|mtp)([-_.]|$)");
    let ggufs: Vec<&SiteFile> = files.iter().filter(|f| file_ok(&f.name)).collect();
    let is_mm = |f: &SiteFile| f.name.rsplit('/').next().unwrap_or("").to_lowercase().contains("mmproj");
    let mut groups: Vec<(String, Vec<&SiteFile>)> = Vec::new();
    for f in ggufs.iter().filter(|f| !is_mm(f)) {
        let key = part.replace(&f.name, ".gguf").into_owned();
        match groups.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.1.push(f),
            None => groups.push((key, vec![f])),
        }
    }
    let mut choices: Vec<(u64, Value)> = groups
        .into_iter()
        .map(|(key, parts)| {
            let bytes: u64 = parts.iter().map(|f| f.bytes).sum();
            let pinned = parts.iter().all(|f| f.pinned());
            let tail = key.rsplit('/').next().unwrap_or("");
            let why = if helper.is_match(tail) {
                "A helper file that speeds up another model, not a model to chat with.".to_string()
            } else if parts.len() > 1 {
                format!("In {} parts. Parts can't be joined yet.", parts.len())
            } else if !pinned {
                "The site gave no checksum for it, so the download can't be checked.".to_string()
            } else {
                String::new()
            };
            let v = json!({
                "key": key, "quant": quant_of(&key), "bytes": bytes, "sizeGB": js::num(js::round(bytes as f64 / 1e9 * 10.0) / 10.0), "parts": parts.len(),
                "can": why.is_empty(), "why": why, "files": parts.iter().map(|f| f.json()).collect::<Vec<_>>(),
            });
            (bytes, v)
        })
        .collect();
    choices.sort_by_key(|c| c.0);
    let choices: Vec<Value> = choices.into_iter().take(80).map(|c| c.1).collect();
    let mut readers: Vec<&SiteFile> = ggufs.into_iter().filter(|f| is_mm(f) && f.pinned()).collect();
    readers.sort_by_key(|f| f.bytes);
    (choices, readers.first().map(|f| (*f).clone()))
}

/// A page read: its site, repo, commit, licence, choices and picture reader.
#[derive(Debug, Clone)]
pub struct Page {
    pub host: String,
    pub repo: String,
    pub commit: String,
    pub license: String,
    pub choices: Vec<Value>,
    pub reader: Option<SiteFile>,
}

const NO_GGUF: &str = "That page has no .gguf files. The engine runs .gguf; look for the model's \"GGUF\" page.";

/// readPage: the page's file list from the hosting site. Nothing is downloaded.
pub fn read_page(f: &dyn Fetch, input: &str) -> Result<Page, String> {
    let Some((host, repo, rev)) = parse_page(input) else { return Err("That isn't a model page. Paste the page's link, or its name like owner/name.".into()) };
    if host == "ms" {
        return read_model_scope(f, &repo);
    }
    if host != "hf" {
        return Err("Only Hugging Face and ModelScope (modelscope.cn) pages can be read. Paste the model's page from one of those.".into());
    }
    let url = format!("https://huggingface.co/api/models/{repo}{}?blobs=true", if rev.is_empty() { String::new() } else { format!("/revision/{}", encode(&rev)) });
    let res = fetch(f, &url, &[]).map_err(|_| "Hugging Face couldn't be reached from this computer.".to_string())?;
    match res.status {
        401 | 403 => return Err("That page is private, or needs you to sign in and accept its terms. Only pages anyone can open can be added.".into()),
        404 => return Err(format!("Hugging Face has no model called {repo}.")),
        s if !(200..300).contains(&s) => return Err(format!("Hugging Face answered {s}. Try again later.")),
        _ => {}
    }
    let j: Value = serde_json::from_str(&res.body).map_err(|_| "Hugging Face sent something that couldn't be read.".to_string())?;
    let commit = js::string_or_empty(get(&j, "sha"));
    if !is_hex(&commit, 40) {
        return Err("Hugging Face didn't say which version of the page this is, so it can't be pinned.".into());
    }
    if js::truthy(get(&j, "gated")) {
        return Err("That page needs you to sign in and accept its terms. Only pages anyone can open can be added.".into());
    }
    let files: Vec<SiteFile> = js::concat_list(get(&j, "siblings"))
        .iter()
        .map(|x| {
            let size = js::nullish(js::at(x, &["lfs", "size"]), js::nullish(get(x, "size"), &Value::Null)).clone();
            let n = js::number(Some(&size));
            let sha = js::string_or_empty(js::at(x, &["lfs", "sha256"]).filter(|v| js::truthy(Some(v))).or(js::at(x, &["lfs", "oid"])));
            SiteFile { name: js::string_or_empty(get(x, "rfilename")), bytes: if n.is_finite() && n > 0.0 && n.fract() == 0.0 { n as u64 } else { 0 }, sha256: sha.trim_start_matches("sha256:").to_string(), rev: None }
        })
        .collect();
    let (choices, reader) = group_quants(&files);
    if choices.is_empty() {
        return Err(NO_GGUF.into());
    }
    let card = get(&j, "cardData").cloned().unwrap_or(json!({}));
    let lic = match get(&card, "license") {
        Some(Value::Array(a)) => js::string_or_empty(a.first()),
        Some(v) if js::truthy(Some(v)) => js::string(Some(v)),
        _ => tags_of(&j).into_iter().find(|t| t.starts_with("license:")).map(|t| t[8..].to_string()).unwrap_or_default(),
    };
    Ok(Page { host: "hf".into(), repo, commit, license: added_txt(&lic, 60), choices, reader })
}

fn read_model_scope(f: &dyn Fetch, repo: &str) -> Result<Page, String> {
    let res = fetch(f, &format!("https://modelscope.cn/api/v1/models/{repo}/repo/files?Revision=master&Recursive=true"), &[]).map_err(|_| "ModelScope couldn't be reached from this computer.".to_string())?;
    match res.status {
        401 | 403 => return Err("That page is private, or needs you to sign in. Only pages anyone can open can be added.".into()),
        404 => return Err(format!("ModelScope has no model called {repo}.")),
        s if !(200..300).contains(&s) => return Err(format!("ModelScope answered {s}. Try again later.")),
        _ => {}
    }
    let unread = "ModelScope sent something that couldn't be read.".to_string();
    let j: Value = serde_json::from_str(&res.body).map_err(|_| unread.clone())?;
    let Some(list) = js::at(&j, &["Data", "Files"]).and_then(Value::as_array) else {
        let msg = js::string_or_empty(get(&j, "Message")).to_lowercase();
        return Err(if get(&j, "Code") == Some(&json!(404)) || msg.contains("not exist") || msg.contains("not found") { format!("ModelScope has no model called {repo}.") } else { unread });
    };
    let files: Vec<SiteFile> = list
        .iter()
        .filter(|x| x.is_object() && get(x, "Type") != Some(&json!("tree")))
        .map(|x| {
            let n = js::number(get(x, "Size"));
            let name = js::string_or_empty(get(x, "Path").filter(|v| js::truthy(Some(v))).or(get(x, "Name")));
            SiteFile { name, bytes: if n.is_finite() && n > 0.0 && n.fract() == 0.0 { n as u64 } else { 0 }, sha256: js::string_or_empty(get(x, "Sha256")).to_lowercase(), rev: Some(js::string_or_empty(get(x, "Revision"))) }
        })
        .collect();
    let (choices, reader) = group_quants(&files);
    if choices.is_empty() {
        return Err(NO_GGUF.into());
    }
    let commit = choices.iter().find(|c| c["can"] == true).and_then(|c| c["files"][0]["rev"].as_str()).unwrap_or("").to_string();
    Ok(Page { host: "ms".into(), repo: repo.to_string(), commit, license: String::new(), choices, reader })
}

fn slug(s: &str) -> String {
    let low = s.to_lowercase();
    let low = low.strip_suffix(".gguf").unwrap_or(&low);
    let mut out = String::new();
    for c in low.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches(['-', '.']).to_string()
}

/// addedId: added-<repo name>-<file name>, ModelScope's with ms- in front.
pub fn added_id(repo: &str, key: &str, host: &str) -> String {
    let id = format!("added-{}{}-{}", if host == "ms" { "ms-" } else { "" }, slug(repo.split('/').nth(1).unwrap_or("")), slug(key.rsplit('/').next().unwrap_or("")));
    js::slice(&id, 110)
}

fn file_url(host: &str, repo: &str, commit: &str, name: &str) -> String {
    format!("{}/{repo}/resolve/{commit}/{}", if host == "ms" { "https://modelscope.cn/models" } else { "https://huggingface.co" }, name.split('/').map(encode).collect::<Vec<_>>().join("/"))
}

/// makeEntry, as settings keep it (config::clean_added gives it its full catalogue shape).
pub fn make_entry(page: &Page, choice: &Value) -> Value {
    static GG: OnceLock<regex::Regex> = OnceLock::new();
    let f = &choice["files"][0];
    let base = re(&GG, r"(?i)[-_.]?GGUF$").replace(page.repo.split('/').nth(1).unwrap_or(""), "").into_owned();
    let host = if page.host == "ms" { "ms" } else { "hf" };
    let commit = f["rev"].as_str().filter(|r| !r.is_empty()).unwrap_or(&page.commit).to_string();
    let key = choice["key"].as_str().unwrap_or("");
    let id = added_id(&page.repo, key, host);
    let mut files = vec![json!({ "url": file_url(host, &page.repo, &commit, f["name"].as_str().unwrap_or("")), "role": "gguf", "verify": true, "bytes": f["bytes"], "sha256": f["sha256"] })];
    if let Some(r) = &page.reader {
        let rc = r.rev.as_deref().filter(|x| !x.is_empty()).unwrap_or(&page.commit);
        files.push(json!({ "url": file_url(host, &page.repo, rc, &r.name), "role": "mmproj", "verify": true, "bytes": r.bytes, "sha256": r.sha256, "saveAs": format!("{id}-mmproj.gguf") }));
    }
    let quant = choice["quant"].as_str().unwrap_or("");
    let name = js::slice(&format!("{base}{}", if quant.is_empty() { String::new() } else { format!(" {quant}") }), 80);
    json!({ "id": id, "name": name, "quant": quant, "license": page.license, "source": { "host": host, "repo": page.repo, "commit": commit }, "files": files })
}

/// What the page shows of a page read (the look answer).
fn view(page: &Page, mine: &[String]) -> Value {
    json!({
        "repo": page.repo, "commit": page.commit, "license": page.license,
        "reader": page.reader.as_ref().map(|r| json!({ "name": r.name, "sizeGB": js::num(js::round(r.bytes as f64 / 1e8) / 10.0) })),
        "choices": page.choices.iter().map(|c| {
            let id = js::string_or_empty(make_entry(page, c).get("id"));
            json!({ "key": c["key"], "quant": c["quant"], "sizeGB": c["sizeGB"], "parts": c["parts"], "can": c["can"], "why": c["why"], "added": mine.contains(&id) })
        }).collect::<Vec<_>>(),
    })
}

fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}

/// POST /api/catalog-find: one search of Hugging Face or ModelScope.
pub fn find(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Finding models only works on this computer itself, not from a phone.");
    }
    match find_models(b.fetch.as_ref(), &body(c)) {
        Ok(v) => Reply::ok(v),
        Err(why) => Reply::err(502, &why),
    }
}

/// POST /api/catalog-added/look and /add: look at a page's files, or add the picked ones to this computer's list.
pub fn added(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Model pages can only be added on this computer itself, not from a phone.");
    }
    let bd = body(c);
    let input = get(&bd, "page").filter(|v| js::truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
    let page = match read_page(b.fetch.as_ref(), &input) {
        Ok(p) => p,
        Err(why) => return Reply::err(400, &why),
    };
    let cfg = b.cfg();
    let have = config::clean_added(cfg.get("catalogAdded"));
    let mine: Vec<String> = have.iter().map(|e| js::string_or_empty(get(e, "id"))).collect();
    if c.path.ends_with("/look") {
        return Reply::ok(view(&page, &mine));
    }
    let keys: Vec<String> = js::concat_list(get(&bd, "keys")).iter().map(|k| js::string(Some(k))).collect();
    let picked: Vec<Value> = page.choices.iter().filter(|ch| ch["can"] == true && keys.iter().any(|k| ch["key"] == *k)).map(|ch| make_entry(&page, ch)).collect();
    if picked.is_empty() {
        return Reply::err(400, "Tick at least one to add.");
    }
    let ids: Vec<String> = picked.iter().map(|x| js::string_or_empty(get(x, "id"))).collect();
    let mut all: Vec<Value> = have.into_iter().filter(|e| !ids.contains(&js::string_or_empty(get(e, "id")))).collect();
    all.extend(picked.iter().cloned());
    let next = config::clean_added(Some(&Value::Array(all)));
    if !ids.iter().all(|id| next.iter().any(|e| e["id"] == *id)) {
        return Reply::err(400, &format!("Your list of added models is full ({ADDED_MAX}). Remove one you don't use first."));
    }
    let removed: Vec<Value> = js::concat_list(cfg.get("catalogRemoved")).into_iter().filter(|x| !ids.iter().any(|id| x == id)).collect();
    if let Err(e) = Settings::open(&b.home, &b.machine).save(&json!({ "catalogAdded": next, "catalogRemoved": removed })) {
        return Reply::err(500, &e.to_string());
    }
    let added: Vec<Value> = ids.iter().map(|id| next.iter().find(|e| e["id"] == *id).map(|e| json!({ "id": e["id"], "name": e["name"] })).unwrap_or(Value::Null)).collect();
    Reply::ok(json!({ "ok": true, "added": added }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::Opened;
    use std::sync::Mutex;

    /// A web that answers by address: (status, extra headers, body); every address asked is kept.
    struct Web(Vec<(&'static str, u16, Vec<(String, String)>, String)>, Mutex<Vec<String>>);
    impl Fetch for Web {
        fn open(&self, method: &str, url: &str, _: &[(String, String)], _: &std::sync::Arc<Cut>) -> Result<Opened, String> {
            assert_eq!(method, "GET");
            self.1.lock().unwrap().push(url.to_string());
            let (_, status, headers, body) = self.0.iter().find(|w| url.starts_with(w.0)).ok_or("fetch failed")?;
            Ok(Opened { status: *status, headers: headers.clone(), body: Box::new(std::io::Cursor::new(body.clone().into_bytes())) })
        }
    }
    fn web(list: Vec<(&'static str, u16, Vec<(String, String)>, String)>) -> Web {
        Web(list, Mutex::new(vec![]))
    }

    const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn search_addresses_match_bobs() {
        assert_eq!(find_url(&json!({})), "https://huggingface.co/api/models?filter=gguf&sort=createdAt&direction=-1&limit=40");
        assert_eq!(find_url(&json!({ "q": "qwen 3.8<b>", "sort": "downloads", "cursor": "abc==" })), "https://huggingface.co/api/models?filter=gguf&search=qwen%203.8%20b&sort=downloads&direction=-1&limit=40&cursor=abc%3D%3D");
        assert_eq!(find_url(&json!({ "host": "ms", "q": "qwen", "cursor": "3" })), "https://www.modelscope.cn/openapi/v1/models?search=qwen%20gguf&page_size=40&page_number=3");
        assert_eq!(find_url(&json!({ "host": "ms" })), "https://www.modelscope.cn/openapi/v1/models?search=gguf&page_size=40&page_number=1");
        assert_eq!(clean_query(&json!({ "host": "x", "sort": "y", "cursor": "bad cursor" })), ("hf".into(), "newest".into(), "".into(), "".into()));
    }

    #[test]
    fn hugging_face_hits_keep_only_open_brains() {
        let list = json!([
            { "id": "unsloth/Qwen3.8-27B-GGUF", "createdAt": "2026-11-01T00:00:00Z", "downloads": 10, "likes": 2, "tags": ["base_model:Qwen/Base", "base_model:quantized:Qwen/Qwen3.8-27B", "license:apache-2.0"], "pipeline_tag": "image-text-to-text" },
            { "id": "a/b-GGUF", "gated": "manual", "pipeline_tag": "text-generation" },
            { "id": "a/painter", "pipeline_tag": "text-to-image" },
            { "id": "bad name", "pipeline_tag": "" },
        ]);
        let w = web(vec![("https://huggingface.co/api/models?", 200, vec![("link".into(), "<https://huggingface.co/api/models?filter=gguf&cursor=eyJ4%3D>; rel=\"next\"".into())], list.to_string())]);
        let got = find_models(&w, &json!({ "q": "qwen" })).unwrap();
        assert_eq!(got["next"], "eyJ4=");
        let hits = got["hits"].as_array().unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["name"], "Qwen3.8-27B");
        assert_eq!(hits[0]["base"], "Qwen/Qwen3.8-27B");
        assert_eq!(hits[0]["how"], "quantized");
        assert_eq!(hits[0]["license"], "apache-2.0");
        assert_eq!(hits[0]["created"], "2026-11-01");
        assert_eq!(hits[0]["sees"], true);
    }

    #[test]
    fn modelscope_pages_on_and_sorted() {
        let models: Vec<Value> = (0..40).map(|i| json!({ "id": format!("o/m{i}-GGUF"), "downloads": i, "tasks": ["text-generation"], "created_at": format!("2026-10-{:02}", i % 28 + 1), "params": 27000000000u64 })).collect();
        let w = web(vec![("https://www.modelscope.cn/", 200, vec![], json!({ "success": true, "data": { "models": models, "total_count": 100 } }).to_string())]);
        let got = find_models(&w, &json!({ "host": "ms", "sort": "downloads" })).unwrap();
        assert_eq!(got["next"], "2");
        assert_eq!(got["total"], 100);
        assert_eq!(got["hits"][0]["repo"], "o/m39-GGUF");
        assert_eq!(got["hits"][0]["paramsB"], 27.0);
        let w = web(vec![("https://www.modelscope.cn/", 200, vec![], json!({ "success": false }).to_string())]);
        assert_eq!(find_models(&w, &json!({ "host": "ms" })).unwrap_err(), "ModelScope sent something that couldn't be read.");
    }

    #[test]
    fn search_failures_say_what_happened() {
        let w = web(vec![]);
        assert!(find_models(&w, &json!({})).unwrap_err().contains("couldn't be reached"));
        let w = web(vec![("https://huggingface.co/", 429, vec![], String::new())]);
        assert!(find_models(&w, &json!({})).unwrap_err().contains("asked too often"));
        let w = web(vec![("https://huggingface.co/", 500, vec![], String::new())]);
        assert_eq!(find_models(&w, &json!({})).unwrap_err(), "Hugging Face answered 500. Try again later.");
        let w = web(vec![("https://huggingface.co/", 302, vec![("location".into(), "https://elsewhere/".into())], String::new())]);
        assert!(find_models(&w, &json!({})).unwrap_err().contains("couldn't be reached"));
    }

    #[test]
    fn pasted_pages_are_told_apart() {
        let p = |s: &str| parse_page(s).map(|(h, r, v)| format!("{h} {r} {v}"));
        assert_eq!(p("unsloth/Qwen3.8-27B-GGUF").as_deref(), Some("hf unsloth/Qwen3.8-27B-GGUF "));
        assert_eq!(p("https://hf.co/a/b/").as_deref(), Some("hf a/b "));
        assert_eq!(p("https://huggingface.co/a/b/blob/v2/x/y.gguf?download=1").as_deref(), Some("hf a/b v2"));
        assert_eq!(p("https://huggingface.co/a/b/tree/main").as_deref(), Some("hf a/b "));
        assert_eq!(p("https://huggingface.co/datasets/a").as_deref(), Some("other  "));
        assert_eq!(p("https://example.com/a/b").as_deref(), Some("other  "));
        assert_eq!(p("https://www.modelscope.cn/models/Qwen/Qwen3-8B-GGUF/files").as_deref(), Some("ms Qwen/Qwen3-8B-GGUF "));
        assert_eq!(p("just words"), None);
        assert_eq!(p(""), None);
    }

    #[test]
    fn quantizations_are_grouped_and_explained() {
        let f = |name: &str, bytes: u64, sha: &str| SiteFile { name: name.into(), bytes, sha256: sha.into(), rev: None };
        let files = vec![
            f("M-Q4_K_M.gguf", 5_000_000_000, SHA),
            f("M-UD-IQ2_S.gguf", 2_000_000_000, SHA),
            f("big/M-Q8_0-00001-of-00002.gguf", 4_000_000_000, SHA),
            f("big/M-Q8_0-00002-of-00002.gguf", 4_000_000_000, SHA),
            f("M-Q5_K_M.gguf", 6_000_000_000, ""),
            f("mtp-M.gguf", 100, SHA),
            f("mmproj-M-f16.gguf", 900_000_000, SHA),
            f("mmproj-M-bf16.gguf", 800_000_000, SHA),
            f("README.md", 10, SHA),
        ];
        let (choices, reader) = group_quants(&files);
        let keys: Vec<&str> = choices.iter().map(|c| c["key"].as_str().unwrap()).collect();
        assert_eq!(keys, ["mtp-M.gguf", "M-UD-IQ2_S.gguf", "M-Q4_K_M.gguf", "M-Q5_K_M.gguf", "big/M-Q8_0.gguf"]);
        assert_eq!(choices[1]["quant"], "IQ2_S");
        assert_eq!(choices[1]["can"], true);
        assert!(choices[0]["why"].as_str().unwrap().contains("helper"));
        assert!(choices[3]["why"].as_str().unwrap().contains("checksum"));
        assert_eq!(choices[4]["parts"], 2);
        assert_eq!(choices[4]["sizeGB"], 8.0);
        assert_eq!(reader.unwrap().name, "mmproj-M-bf16.gguf");
    }

    fn hf_page() -> String {
        json!({ "sha": COMMIT, "cardData": { "license": ["mit"] }, "siblings": [
            { "rfilename": "Small-Q4_K_M.gguf", "lfs": { "size": 2_000_000_000u64, "sha256": SHA } },
            { "rfilename": "mmproj-Small-f16.gguf", "lfs": { "size": 500_000_000u64, "oid": SHA } },
        ] }).to_string()
    }

    #[test]
    fn a_page_becomes_a_pinned_entry() {
        let w = web(vec![("https://huggingface.co/api/models/someone/Small-Uncensored-GGUF", 200, vec![], hf_page())]);
        let page = read_page(&w, "someone/Small-Uncensored-GGUF").unwrap();
        assert_eq!(w.1.lock().unwrap()[0], "https://huggingface.co/api/models/someone/Small-Uncensored-GGUF?blobs=true");
        assert_eq!(page.license, "mit");
        let e = make_entry(&page, &page.choices[0]);
        assert_eq!(e["id"], "added-small-uncensored-gguf-small-q4-k-m");
        assert_eq!(e["name"], "Small-Uncensored Q4_K_M");
        assert_eq!(e["files"][0]["url"], format!("https://huggingface.co/someone/Small-Uncensored-GGUF/resolve/{COMMIT}/Small-Q4_K_M.gguf"));
        let full = config::clean_added(Some(&json!([e])));
        assert_eq!(full.len(), 1);
        assert_eq!(full[0]["naughty"], true);
        assert_eq!(full[0]["files"][1]["role"], "mmproj");
        assert_eq!(full[0]["files"][1]["saveAs"], "added-small-uncensored-gguf-small-q4-k-m-mmproj.gguf");
        assert_eq!(full[0]["jobs"][0], "small");
    }

    #[test]
    fn page_failures_say_what_happened() {
        let w = web(vec![("https://huggingface.co/api/models/a/gone", 404, vec![], String::new()), ("https://huggingface.co/api/models/a/shut", 401, vec![], String::new()), ("https://huggingface.co/api/models/a/gated", 200, vec![], json!({ "sha": COMMIT, "gated": "auto" }).to_string()), ("https://huggingface.co/api/models/a/none", 200, vec![], json!({ "sha": COMMIT, "siblings": [] }).to_string())]);
        assert_eq!(read_page(&w, "a/gone").unwrap_err(), "Hugging Face has no model called a/gone.");
        assert!(read_page(&w, "a/shut").unwrap_err().contains("private"));
        assert!(read_page(&w, "a/gated").unwrap_err().contains("sign in"));
        assert!(read_page(&w, "a/none").unwrap_err().contains("no .gguf"));
        assert!(read_page(&w, "https://example.com/x").unwrap_err().contains("Hugging Face and ModelScope"));
        assert!(read_page(&w, "nonsense").unwrap_err().contains("isn't a model page"));
    }

    #[test]
    fn modelscope_pages_pin_each_file_to_its_commit() {
        let files = json!({ "Data": { "Files": [
            { "Type": "tree", "Path": "sub" },
            { "Type": "blob", "Path": "M-Q4_K_M.gguf", "Size": 3_000_000_000u64, "Sha256": SHA.to_uppercase(), "Revision": COMMIT },
        ] } });
        let w = web(vec![("https://modelscope.cn/api/v1/models/o/M-GGUF/repo/files", 200, vec![], files.to_string())]);
        let page = read_page(&w, "https://modelscope.cn/models/o/M-GGUF").unwrap();
        assert_eq!(page.commit, COMMIT);
        let e = make_entry(&page, &page.choices[0]);
        assert_eq!(e["id"], "added-ms-m-gguf-m-q4-k-m");
        assert_eq!(e["files"][0]["url"], format!("https://modelscope.cn/models/o/M-GGUF/resolve/{COMMIT}/M-Q4_K_M.gguf"));
        let w = web(vec![("https://modelscope.cn/", 200, vec![], json!({ "Code": 404 }).to_string())]);
        assert_eq!(read_page(&w, "https://modelscope.cn/models/o/x").unwrap_err(), "ModelScope has no model called o/x.");
    }

    #[test]
    fn quant_names_come_from_the_file() {
        assert_eq!(quant_of("Qwen3.6-35B-A3B-UD-Q4_K_XL.gguf"), "Q4_K_XL");
        assert_eq!(quant_of("x/M.IQ1_S.gguf"), "IQ1_S");
        assert_eq!(quant_of("m-bf16.gguf"), "BF16");
        assert_eq!(quant_of("m-TQ1_0.gguf"), "TQ1_0");
        assert_eq!(quant_of("model.gguf"), "");
    }

    fn brain_in(tag: &str, fetch: Web) -> (Brain, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("ls-catpages-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("home/inn/bob")).unwrap();
        std::fs::write(dir.join("config.json"), "{}").unwrap();
        std::fs::write(dir.join("home/inn/bob/settings.json"), r#"{"catalogRemoved":["added-small-gguf-small-q4-k-m","other"]}"#).unwrap();
        let home = crate::home::Home::from_env(&|k| match k {
            "BOB_CONFIG" => Some(dir.join("config.json").to_string_lossy().into()),
            "BOB_AGENT_DIR" => Some(dir.join("home").to_string_lossy().into()),
            _ => None,
        })
        .unwrap();
        let mut b = Brain::with_machine(home, crate::config::Machine::test());
        b.fetch = std::sync::Arc::new(fetch);
        (b, dir)
    }

    fn post(b: &Brain, path: &str, body: Value, local: bool) -> Reply {
        let mut c = Call::get(path);
        c.method = "POST".into();
        c.body = Some(body);
        c.local = local;
        if path.starts_with("/api/catalog-find") {
            find(b, &c)
        } else {
            added(b, &c)
        }
    }

    #[test]
    fn adding_a_page_saves_the_picked_files_and_shows_them_as_added() {
        let (b, dir) = brain_in("add", web(vec![("https://huggingface.co/api/models/someone/Small-GGUF", 200, vec![], hf_page())]));
        let look = post(&b, "/api/catalog-added/look", json!({ "page": "someone/Small-GGUF" }), true);
        assert_eq!(look.status, 200);
        assert_eq!(look.body["choices"][0]["added"], false);
        assert_eq!(look.body["reader"]["sizeGB"], 0.5);
        assert_eq!(post(&b, "/api/catalog-added/add", json!({ "page": "someone/Small-GGUF", "keys": [] }), true).body["error"], "Tick at least one to add.");
        let r = post(&b, "/api/catalog-added/add", json!({ "page": "someone/Small-GGUF", "keys": ["Small-Q4_K_M.gguf"] }), true);
        assert_eq!(r.body, json!({ "ok": true, "added": [{ "id": "added-small-gguf-small-q4-k-m", "name": "Small Q4_K_M" }] }));
        let cfg = b.cfg();
        assert_eq!(cfg["catalogAdded"][0]["id"], "added-small-gguf-small-q4-k-m");
        assert_eq!(cfg["catalogRemoved"], json!(["other"]), "an added brain comes back off the removed list");
        assert!(crate::catalog::current(&cfg)["models"].as_array().unwrap().iter().any(|m| m["id"] == "added-small-gguf-small-q4-k-m"));
        assert_eq!(post(&b, "/api/catalog-added/look", json!({ "page": "someone/Small-GGUF" }), true).body["choices"][0]["added"], true);
        assert_eq!(post(&b, "/api/catalog-added/look", json!({ "page": "x" }), false).status, 403);
        assert_eq!(post(&b, "/api/catalog-find", json!({}), false).status, 403);
        assert_eq!(post(&b, "/api/catalog-find", json!({}), true).status, 502, "the fake web has no search");
        let _ = std::fs::remove_dir_all(&dir);
    }

}
