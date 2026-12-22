// Give it eyes / Give it ears, the Lab's side (lab-senses-route.js; the pure parts in lab-senses.js): finding a reader
// (mmproj) that fits a brain, checking one, attaching it as a pair of Bob's own, trying the pair on one picture or
// sound, measuring it with the picture or sound pack and the quick quiz, forgetting a pair, the no-eyes switch, the
// built-in lessons, and Sharpen's Forge plan.
//
// Group "lab-jobs", cut-over: Attach and Measure are Lab jobs on the run list; Try holds the Lab's job while it asks;
// attaching and forgetting write made.json and Settings. A reader far away is read from its first megabytes through
// the brain's Fetch (tests pass a fake) and downloaded only when it lines up; the person's HF_TOKEN goes only to
// huggingface.co.
//
// Divergences, on purpose:
// - The picture pack's PNGs are packed with stored zlib blocks (no compression); Node deflates them. The pictures are
//   the same pixels, so an engine sees the same picture, but the built-in lessons' PNG files differ in their bytes.
// - The sound pack's samples use the computer's own sin (Node uses V8's). On Linux x86_64 every sound matches Node's
//   byte for byte (the tests compare them); on other systems that is unproven in our lab, as we have yet to test.
// - Each question is streamed with a connect timeout and the /health check while it is quiet; Node gives it 180
//   seconds whole. Thinking is off, as Node asks.

use crate::js::{self, get, truthy};
use crate::lab::{lab_dir, lab_models_dir};
use crate::lab_cut::{Signal, STOPPED};
use crate::lab_gguf::{read_gguf, reader_facts, Gguf};
use crate::lab_hf::{encode_uri_component, hf_lookup, key_value};
use crate::lab_jobs::{body, not_local, slug_of, write_json};
use crate::lab_play::{no_think, reply, stream_chat, Spec};
use crate::lab_run::{card_check, child_env, start_server, Job, Serve};
use crate::lab_view::{run_view, tool};
use crate::outside::{Cut, Opened};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::io::Read;
use std::path::{Path, PathBuf};

const GB: f64 = 1024.0 * 1024.0 * 1024.0;
const MAX_READER_GB: f64 = 8.0;
const MAX_UPLOAD: usize = 12 * 1024 * 1024;
const BUILTIN_LESSONS: usize = 600;
const SENSE_IDS: [&str; 2] = ["sight", "hearing"];

fn round1(x: f64) -> f64 {
    js::round(x * 10.0) / 10.0
}

fn sense_label(s: &str) -> &'static str {
    if s == "hearing" {
        "ears"
    } else {
        "eyes"
    }
}

fn sense_pack_name(s: &str) -> &'static str {
    if s == "hearing" {
        "Listening"
    } else {
        "Looking at pictures"
    }
}

fn attached_file(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("senses").join("attached.json")
}

fn measures_file(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("senses").join("measures.json")
}

fn senses_dir(cfg: &Value) -> PathBuf {
    lab_models_dir(cfg).join("senses")
}

/// lab-jobs.js readJson: the file's JSON, or the default.
fn read_or(p: &Path, d: Value) -> Value {
    js::read_json_strict(p).unwrap_or(d)
}

fn list_of(v: Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a,
        _ => vec![],
    }
}

// ---------------------------------------------------------------- where a reader comes from (parseSource)

/// A reader's source: { kind: 'file', path } | { kind: 'hf', repo, revision, file } | { kind: 'link', url }, with a
/// catalogue reader's sha256, saveAs, words and licence when it is one.
fn hf_source(repo: &str, rev: &str, file: &str) -> Option<Value> {
    let name_part = |p: &str| p.len() <= 96 && p.chars().next().is_some_and(|c| c.is_ascii_alphanumeric()) && p.chars().all(|c| js::word(c) || c == '.' || c == '-');
    let name_ok = repo.split_once('/').is_some_and(|(a, b)| name_part(a) && name_part(b));
    let rev_ok = rev.is_empty() || js::chars_ok(rev, 1, 64, |c| js::word(c) || c == '.' || c == '-');
    let file_ok = file.is_empty() || {
        let low = file.to_ascii_lowercase();
        let stem = file.len().saturating_sub(5);
        !file.contains("..") && !file.starts_with('/') && low.ends_with(".gguf") && (1..=200).contains(&stem) && file[..stem].chars().all(|c| js::word(c) || matches!(c, '.' | '/' | ' ' | '+' | '(' | ')' | '-'))
    };
    if !name_ok || !rev_ok || !file_ok {
        return None;
    }
    Some(json!({ "kind": "hf", "repo": repo, "revision": if !rev.is_empty() && rev != "main" { rev } else { "" }, "file": file }))
}

/// decodeURIComponent, with its URIError.
fn decode_uri(s: &str) -> Result<String, String> {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()).ok_or("URI malformed")?;
            out.push(h);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| "URI malformed".to_string())
}

/// A https address's host, lower-cased, and the address as new URL(...).href writes it (scheme and host lower-cased,
/// the default port dropped). None when it has a user or password, or no host.
fn https_parts(u: &str) -> Option<(String, String)> {
    let rest = &u[8..];
    let (auth, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if auth.contains('@') || auth.is_empty() {
        return None;
    }
    let host = auth.to_lowercase();
    let host = host.strip_suffix(":443").map(str::to_string).unwrap_or(host);
    let hostname = if host.starts_with('[') { host.clone() } else { host.split(':').next().unwrap_or("").to_string() };
    Some((hostname, format!("https://{host}{}", path.replace(' ', "%20"))))
}

/// lab-senses.js parseSource.
pub fn parse_source(input: &str) -> Result<Option<Value>, String> {
    let s = js::trim(input);
    if s.is_empty() || js::len16(s) > 600 {
        return Ok(None);
    }
    let low = s.to_ascii_lowercase();
    if low.starts_with("hf:") {
        let mut r = s[3..].to_string();
        let (mut rev, mut file) = (String::new(), String::new());
        if let Some(at) = r.rfind('@').filter(|a| *a > 0) {
            rev = r[at + 1..].to_string();
            r.truncate(at);
        }
        if let Some(c) = r.find(':').filter(|c| *c > 0) {
            file = r[c + 1..].to_string();
            r.truncate(c);
        }
        return Ok(hf_source(&r, &rev, &file));
    }
    if low.starts_with("http://") || low.starts_with("https://") {
        let u = match s.find(['?', '#']) {
            Some(i) => &s[..i],
            None => s,
        };
        static HF: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let re = HF.get_or_init(|| regex::Regex::new(r"(?i)^https://huggingface\.co/([^/]+/[^/]+?)(?:/(?:tree|blob|resolve)/([^/]+)(?:/(.+))?)?/?$").unwrap());
        if let Some(m) = re.captures(u) {
            let owner = m[1].split('/').next().unwrap_or("").to_ascii_lowercase();
            if owner == "datasets" || owner == "spaces" {
                return Ok(None);
            }
            let file = match m.get(3) {
                Some(f) => decode_uri(f.as_str())?,
                None => String::new(),
            };
            return Ok(hf_source(&m[1], m.get(2).map_or("", |x| x.as_str()), &file));
        }
        if !u.to_ascii_lowercase().starts_with("https://") {
            return Ok(None);
        }
        let Some((host, href)) = https_parts(u) else { return Ok(None) };
        let path = href.splitn(4, '/').nth(3).unwrap_or("");
        if !path.to_ascii_lowercase().ends_with(".gguf") {
            return Ok(None);
        }
        let private = ["localhost", "127.", "10.", "192.168.", "169.254.", "0.", "["].iter().any(|p| host.starts_with(p))
            || host.strip_prefix("172.").and_then(|r| r.split('.').next()).and_then(|n| n.parse::<u32>().ok()).is_some_and(|n| (16..=31).contains(&n) && host[4..].contains('.'));
        if private {
            return Ok(None);
        }
        return Ok(Some(json!({ "kind": "link", "url": href })));
    }
    let drive = s.len() >= 3 && s.as_bytes()[0].is_ascii_alphabetic() && s.as_bytes()[1] == b':' && matches!(s.as_bytes()[2], b'/' | b'\\');
    if js::is_abs(s) || drive {
        // path.normalize: an absolute path tidied; a Windows drive path read on another system kept as typed.
        let p = if js::is_abs(s) { js::ps(&js::resolve(Path::new(s))) } else { s.to_string() };
        return Ok(if low.ends_with(".gguf") { Some(json!({ "kind": "file", "path": p })) } else { None });
    }
    Ok(hf_source(s, "", ""))
}

/// hfFileUrl.
pub(crate) fn hf_file_url(s: &Value) -> String {
    let rev = js::string_or_empty(s.get("revision"));
    let file = js::string_or_empty(s.get("file"));
    format!("https://huggingface.co/{}/resolve/{}/{}", js::string(s.get("repo")), encode_uri_component(if rev.is_empty() { "main" } else { &rev }), file.split('/').map(encode_uri_component).collect::<Vec<_>>().join("/"))
}

fn host_of(url: &str) -> String {
    https_parts(url).map(|(h, _)| h).unwrap_or_default()
}

/// sourceWords.
pub(crate) fn source_words(s: &Value) -> String {
    match s["kind"].as_str() {
        Some("file") => format!("your file {}", crate::lab_plans::basename(&js::string(s.get("path")))),
        Some("hf") => {
            let file = js::string_or_empty(s.get("file"));
            format!("{}{} on Hugging Face", js::string(s.get("repo")), if file.is_empty() { String::new() } else { format!(", {file}") })
        }
        _ => format!("the link {}", host_of(&js::string(s.get("url")))),
    }
}

// ---------------------------------------------------------------- fetching (getFile, peekReader, downloadReader)

/// getFile: one GET, the key only to huggingface.co itself, redirects followed by hand (five at most, https only).
pub(crate) fn get_file(b: &Brain, url: &str, token: &str, headers: &[(String, String)], cut: &std::sync::Arc<Cut>) -> Result<Opened, String> {
    let mut u = url.to_string();
    for _ in 0..5 {
        let mut h = headers.to_vec();
        if !token.is_empty() && host_of(&u) == "huggingface.co" {
            h.push(("authorization".into(), format!("Bearer {token}")));
        }
        let res = b.fetch.open("GET", &u, &h, cut).map_err(|_| "fetch failed".to_string())?;
        if (300..400).contains(&res.status) {
            let Some(loc) = res.header("location").map(str::to_string) else { return Err("The download was sent elsewhere without saying where.".into()) };
            let next = crate::shop::resolve_url(&u, &loc);
            if !next.to_ascii_lowercase().starts_with("https://") {
                return Err("The download was sent to a plain http address, so the Lab stopped.".into());
            }
            u = next;
            continue;
        }
        return match res.status {
            401 | 403 => Err(if token.is_empty() { "This one is private or gated. Put your own HF_TOKEN in your environment, accept its terms on its page, and try again." } else { "Hugging Face says your token can't open this. If it's gated, accept its terms on its page first." }.into()),
            404 => Err("There's no file there.".into()),
            s if !(200..300).contains(&s) => Err(format!("The server answered {s}.")),
            _ => Ok(res),
        };
    }
    Err("The download kept being sent elsewhere, so the Lab stopped.".into())
}

/// totalOf: the whole size from Content-Range, else Content-Length.
pub(crate) fn total_of(res: &Opened) -> f64 {
    if let Some(n) = res.header("content-range").and_then(|cr| cr.rsplit('/').next()).filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())).and_then(|n| n.parse::<f64>().ok()) {
        return n;
    }
    let n = js::str_number(res.header("content-length").unwrap_or(""));
    if n.is_finite() {
        n
    } else {
        0.0
    }
}

/// peekReader: the start of a far-away reader (8 MB, then 48), so one that doesn't fit is never downloaded.
fn peek_reader(b: &Brain, url: &str, token: &str, dir: &Path) -> Result<(Gguf, f64), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("peek-{}.gguf", &crate::hash::sha256_hex(format!("{url}{}", js::now_ms()).as_bytes())[..12]));
    let res = (|| {
        for mb in [8usize, 48] {
            let mut res = get_file(b, url, token, &[("range".into(), format!("bytes=0-{}", mb * 1024 * 1024 - 1))], &Cut::new())?;
            let total = total_of(&res);
            let mut buf = vec![];
            res.body.read_to_end(&mut buf).map_err(|e| e.to_string())?;
            if buf.len() > mb * 1024 * 1024 + 1024 {
                return Err("That server sent the whole file instead of its start, so it couldn't be checked first.".to_string());
            }
            std::fs::write(&tmp, &buf).map_err(|e| e.to_string())?;
            match read_gguf(&tmp) {
                Ok(g) => return Ok((g, if total > 0.0 { total } else { buf.len() as f64 })),
                Err(e) => {
                    if !e.contains("ends too soon") || buf.len() < mb * 1024 * 1024 {
                        return Err(format!("That isn't a reader file the Lab can read: {e}"));
                    }
                }
            }
        }
        Err("That file's header is too big to be a reader.".to_string())
    })();
    let _ = std::fs::remove_file(&tmp);
    res
}

/// downloadReader: into `file` through a .part, its sha256 checked when known; a partial file never stays.
fn download_reader(b: &Brain, url: &str, file: &Path, token: &str, sha256: &str, stop: &Signal, on_progress: &dyn Fn(f64, f64)) -> Result<(), String> {
    let cut = Cut::new();
    let mut res = get_file(b, url, token, &[], &cut)?;
    let total = total_of(&res);
    let max = MAX_READER_GB * GB;
    if total > max {
        return Err(format!("That file is {} GB, which is far too big to be a reader.", js::num_text(round1(total / GB))));
    }
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let part = PathBuf::from(format!("{}.part", file.display()));
    let r = (|| {
        let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
        let mut h = crate::hash::Sha256::default();
        let mut got = 0f64;
        let mut buf = vec![0u8; 1 << 16];
        loop {
            if stop.aborted() {
                return Err(STOPPED.to_string());
            }
            let n = res.body.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            got += n as f64;
            if got > max {
                return Err("That file is far too big to be a reader.".into());
            }
            h.update(&buf[..n]);
            std::io::Write::write_all(&mut out, &buf[..n]).map_err(|e| e.to_string())?;
            on_progress(got, total);
        }
        drop(out);
        if !sha256.is_empty() && h.hex() != sha256.to_lowercase() {
            return Err("The file that came down isn't the one the catalogue checked, so it was thrown away.".into());
        }
        std::fs::rename(&part, file).map_err(|e| e.to_string())
    })();
    if r.is_err() {
        cut.cut();
        let _ = std::fs::remove_file(&part);
    }
    r
}

// ---------------------------------------------------------------- does a reader fit a brain

/// textWidths: how wide the brain's words are (and, for deepstack vision families, that times the copies).
fn text_widths(g: &Gguf) -> (String, f64, Vec<f64>) {
    let a = g.meta.get("general.architecture").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
    let n0 = js::number(g.meta.get(&format!("{a}.embedding_length")));
    let n = if n0.is_finite() && n0 != 0.0 { n0 } else { 0.0 };
    let d0 = js::number(g.meta.get(&format!("{a}.n_deepstack_layers")));
    let deep = if d0.is_finite() && d0 != 0.0 { d0 } else { 0.0 };
    let mut widths = vec![];
    for w in [n, if deep != 0.0 { n * (1.0 + deep) } else { 0.0 }] {
        if w != 0.0 && !widths.contains(&w) {
            widths.push(w);
        }
    }
    (a, n, widths)
}

/// readerWidths: the reader's senses and how wide its translator speaks (from its settings, else its weights' shapes).
fn reader_widths(g: &Gguf) -> (Map<String, Value>, f64, String) {
    let f = reader_facts(g);
    let proj = [g.meta.get("clip.projector_type"), g.meta.get("clip.vision.projector_type")].into_iter().find(|v| truthy(*v)).flatten().map(|v| js::string(Some(v))).unwrap_or_default();
    let mut out = Map::new();
    for s in SENSE_IDS {
        if f[s] != true {
            continue;
        }
        let k = js::number(g.meta.get(if s == "sight" { "clip.vision.projection_dim" } else { "clip.audio.projection_dim" }));
        if k.is_finite() && k != 0.0 {
            out.insert(s.into(), json!({ "widths": [js::num(k)], "sure": true }));
            continue;
        }
        let mut widths: Vec<f64> = vec![];
        for t in &g.tensors {
            let n = &t.name;
            // isSightTensor(name) && name.startsWith('mm.'): the sight translator's own weights.
            let own = if s == "sight" { n.starts_with("mm.") && !n.starts_with("mm.a.") } else { n.starts_with("mm.a.") };
            if own && n.ends_with("weight") && t.dims.len() == 2 {
                for d in &t.dims {
                    if !widths.contains(&(*d as f64)) {
                        widths.push(*d as f64);
                    }
                }
            }
        }
        out.insert(s.into(), json!({ "widths": widths.iter().map(|w| js::num(*w)).collect::<Vec<_>>(), "sure": false }));
    }
    (out, js::number(f.get("size")), js::slice(&proj, 40))
}

/// readerFit: one reader against one brain, in words.
fn reader_fit(brain: &Gguf, reader: &Gguf) -> Value {
    let (arch, width, widths) = text_widths(brain);
    let (r, size, projector) = reader_widths(reader);
    let mut senses = Map::new();
    for s in SENSE_IDS {
        let Some(rs) = r.get(s) else { continue };
        let ws: Vec<f64> = rs["widths"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
        let hit = ws.iter().any(|w| widths.contains(w));
        let fits = if width == 0.0 {
            Value::Null
        } else if hit {
            json!(true)
        } else if rs["sure"] == true || !ws.is_empty() {
            json!(false)
        } else {
            Value::Null
        };
        senses.insert(s.into(), json!({ "fits": fits }));
    }
    let have: Vec<&String> = senses.keys().collect();
    let fits: Vec<&String> = have.iter().copied().filter(|s| senses[s.as_str()]["fits"] == true).collect();
    let unsure_any = have.iter().any(|s| senses[s.as_str()]["fits"].is_null());
    let words = if have.is_empty() {
        "This file has no eyes or ears in it, so it isn't a reader.".to_string()
    } else if !fits.is_empty() {
        format!("Lines up with this brain ({}). Borrowed from a relative, the first result can be a bit blurry; Sharpen fixes that.", fits.iter().map(|s| sense_label(s)).collect::<Vec<_>>().join(" and "))
    } else if unsure_any {
        "The Lab can't tell from the file whether it lines up. Try it: the engine will say.".to_string()
    } else {
        let first = r[have[0].as_str()]["widths"].get(0).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "?".into());
        format!("Doesn't line up: its translator speaks {first}-wide, and this brain listens {}-wide. A reader from another family needs a new translator: that's Sharpen, Train a new translator.", js::num_text(width))
    };
    json!({
        "width": js::num(width), "arch": arch, "projector": projector, "sizeGB": js::num(round1(size / GB)), "senses": senses,
        "ok": !fits.is_empty(), "unsure": fits.is_empty() && unsure_any, "words": words,
    })
}

// ---------------------------------------------------------------- the readers there are

/// readersHere: every reader file here (the catalogue's downloaded ones, own brains', the Lab's brains', the ones
/// the Lab attached), one per path: [{ id, name, path }].
fn readers_here(b: &Brain, cfg: &Value) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    let mut add = |p: &str, name: String| {
        if p.is_empty() || !p.to_lowercase().ends_with(".gguf") || !js::exists(Path::new(p)) || out.iter().any(|x| x["path"] == p) {
            return;
        }
        let b64 = crate::storybook::base64(p.as_bytes()).replace('+', "-").replace('/', "_").trim_end_matches('=').to_string();
        let tail: String = b64.chars().rev().take(16).collect::<Vec<_>>().into_iter().rev().collect();
        out.push(json!({ "id": format!("here-{tail}"), "name": name, "path": p }));
    };
    let cat = crate::catalog::current(cfg);
    let scan = crate::models::found(cfg);
    for e in js::concat_list(get(&cat, "models")) {
        if !js::concat_list(get(&e, "files")).iter().any(|f| f["role"] == "mmproj") {
            continue;
        }
        let loc = crate::models::locate(cfg, &scan, &e);
        if let Some(m) = loc.get("mmproj").filter(|v| truthy(Some(v))) {
            add(&js::string(Some(m)), format!("{}'s reader", js::string(e.get("name"))));
        }
    }
    for o in js::concat_list(cfg.get("ownModels").filter(|v| truthy(Some(v)))) {
        if let Some(m) = get(&o, "mmproj").filter(|v| truthy(Some(v))) {
            add(&js::string(Some(m)), format!("{}'s reader", js::string(o.get("name"))));
        }
    }
    for x in crate::lab::lab_brains(cfg, &b.machine) {
        if let Some(m) = get(&x, "mmproj").filter(|v| truthy(Some(v))) {
            add(&js::string(Some(m)), format!("{}'s reader", js::string(x.get("name"))));
        }
    }
    let sd = senses_dir(cfg);
    for (d, is_dir) in dir_entries(&sd) {
        if !is_dir {
            continue;
        }
        for (f, _) in dir_entries(&sd.join(&d)) {
            if f.to_lowercase().ends_with(".gguf") {
                add(&js::ps(&sd.join(&d).join(&f)), f.clone());
            }
        }
    }
    out
}

/// A folder's entries (name, is a folder) in the order the system gives them, sorted off Windows as libuv does.
fn dir_entries(d: &Path) -> Vec<(String, bool)> {
    let mut v: Vec<(String, bool)> = std::fs::read_dir(d).map(|r| r.flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), e.file_type().map(|t| t.is_dir()).unwrap_or(false))).collect()).unwrap_or_default();
    if !cfg!(windows) {
        v.sort();
    }
    v
}

fn brain_of(b: &Brain, cfg: &Value, id: Option<&Value>) -> Result<Value, String> {
    let id = js::string_or_empty(id);
    crate::lab::lab_brains(cfg, &b.machine).into_iter().find(|x| js::string(x.get("id")) == id).ok_or_else(|| "Pick a brain first.".to_string())
}

fn gguf_of(x: &Value, k: &str) -> Result<Gguf, String> {
    read_gguf(Path::new(&js::string_or_empty(x.get(k))))
}

/// checkReader: one reader against a brain (a file here, a catalogue reader, a Hugging Face file or another link).
fn check_reader(b: &Brain, cfg: &Value, brain: &Value, src: &Value) -> Result<Value, String> {
    let bg = gguf_of(brain, "gguf")?;
    let token = key_value(b, cfg, "HF_TOKEN");
    let with = |mut fit: Value, bytes: f64| {
        let o = fit.as_object_mut().unwrap();
        o.insert("where".into(), json!(source_words(src)));
        o.insert("bytes".into(), js::num(bytes));
        fit
    };
    match src["kind"].as_str() {
        Some("file") => {
            let p = PathBuf::from(js::string(src.get("path")));
            if !js::exists(&p) {
                return Err("That file isn't there.".into());
            }
            let fit = reader_fit(&bg, &read_gguf(&p)?);
            Ok(with(fit, std::fs::metadata(&p).map(|m| m.len() as f64).unwrap_or(0.0)))
        }
        Some("hf") if js::string_or_empty(src.get("file")).is_empty() => {
            let info = hf_lookup(b.fetch.as_ref(), &json!({ "kind": "model", "repo": src["repo"], "revision": src["revision"], "file": "" }), &token);
            if info["ok"] != true {
                return Err(js::string(info.get("error")));
            }
            let files: Vec<String> = js::concat_list(info.get("gguf")).iter().map(|f| js::string(Some(f))).filter(|f| looks_like_reader(f)).collect();
            let repo = js::string(src.get("repo"));
            let words = if files.is_empty() {
                format!("{repo} has no reader file (a .gguf with mmproj in its name). Readers usually sit next to the brain's own GGUF files.")
            } else {
                format!("{repo} has {}. Pick one to check.", if files.len() == 1 { "one reader file".to_string() } else { format!("{} reader files", files.len()) })
            };
            Ok(json!({ "pick": files.iter().take(20).collect::<Vec<_>>(), "license": js::string_or_empty(info.get("license")), "words": words }))
        }
        _ => {
            let url = if src["kind"] == "hf" { hf_file_url(src) } else { js::string(src.get("url")) };
            let (g, bytes) = peek_reader(b, &url, &token, &lab_dir(cfg).join("senses"))?;
            Ok(with(reader_fit(&bg, &g), bytes))
        }
    }
}

/// looksLikeReader: a .gguf whose name says it is an eye or ear.
fn looks_like_reader(f: &str) -> bool {
    let base = f.rsplit('/').next().unwrap_or(f).to_lowercase();
    f.to_lowercase().ends_with(".gguf") && ["mmproj", "projector", "vision", "audio", "clip", "encoder"].iter().any(|w| base.contains(w))
}

/// The catalogue's readers with their download address and sha256 (catalogReaders whole).
fn catalog_full(cfg: &Value) -> Result<Vec<Value>, String> {
    crate::lab_view::catalog_readers(cfg)
}

/// sourceFrom: the reader a form names (a catalogue reader, one here, or a source).
fn source_from(b: &Brain, cfg: &Value, bd: &Value) -> Result<Value, String> {
    if truthy(get(bd, "catalog")) {
        let c = catalog_full(cfg)?.into_iter().find(|x| x.get("id") == bd.get("catalog")).ok_or("That catalogue reader isn't in the list any more.")?;
        return Ok(json!({ "kind": "hf", "repo": c["repo"], "revision": c["revision"], "file": c["file"], "sha256": c["sha256"], "saveAs": c["saveAs"], "words": c["name"], "license": c["license"] }));
    }
    if truthy(get(bd, "here")) {
        let h = readers_here(b, cfg).into_iter().find(|x| x.get("id") == bd.get("here")).ok_or("That reader isn't on this replicant matrix any more.")?;
        return Ok(json!({ "kind": "file", "path": h["path"] }));
    }
    parse_source(&js::string_or_empty(get(bd, "source")))?.ok_or_else(|| "That isn't a file, a Hugging Face name or link, or a https link to a .gguf.".to_string())
}

/// The checks Attach, Try and Measure make (lab-senses-route.js canStart), the engine's own words last.
fn can_start(b: &Brain, cfg: &Value) -> Result<(), String> {
    crate::lab_run::preflight(b, cfg)?;
    let t = tool(cfg, &b.machine, "llama-server");
    if !t.found {
        return Err(format!("{} isn't in Bob's engine folder. Settings, Engines, Bob's own engine has it.", crate::lab_run::base(&t.path)));
    }
    Ok(())
}

// ---------------------------------------------------------------- the picture and sound packs

/// A small PNG painter (8-bit RGB, white to start), its pixels packed in stored zlib blocks.
struct Paint {
    w: i64,
    h: i64,
    px: Vec<u8>,
}

impl Paint {
    fn new(w: i64, h: i64) -> Paint {
        Paint { w, h, px: vec![255; (w * h * 3) as usize] }
    }
    fn set(&mut self, x: i64, y: i64, c: [u8; 3]) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        let i = ((y * self.w + x) * 3) as usize;
        self.px[i..i + 3].copy_from_slice(&c);
    }
    fn rect(&mut self, x0: i64, y0: i64, x1: i64, y1: i64, c: [u8; 3]) {
        for y in y0..y1 {
            for x in x0..x1 {
                self.set(x, y, c);
            }
        }
    }
    fn disc(&mut self, cx: i64, cy: i64, r: i64, c: [u8; 3]) {
        for y in -r..=r {
            for x in -r..=r {
                if x * x + y * y <= r * r {
                    self.set(cx + x, cy + y, c);
                }
            }
        }
    }
    fn tri(&mut self, cx: i64, cy: i64, r: i64, c: [u8; 3]) {
        for y in 0..=2 * r {
            let half = js::round((y as f64 / (2 * r) as f64) * r as f64) as i64;
            for x in -half..=half {
                self.set(cx + x, cy - r + y, c);
            }
        }
    }
    fn digits(&mut self, text: &str, x0: i64, y0: i64, s: i64, c: [u8; 3]) {
        for (k, d) in text.chars().enumerate() {
            let rows = FONT[d.to_digit(10).unwrap_or(0) as usize];
            for (y, row) in rows.iter().enumerate() {
                for (x, on) in row.chars().enumerate() {
                    if on == '1' {
                        let (k, x, y) = (k as i64, x as i64, y as i64);
                        self.rect(x0 + k * 6 * s + x * s, y0 + y * s, x0 + k * 6 * s + (x + 1) * s, y0 + (y + 1) * s, c);
                    }
                }
            }
        }
    }
    /// The picture's rows as PNG keeps them, each after a filter byte of 0.
    fn raw(&self) -> Vec<u8> {
        let w = self.w as usize;
        let mut raw = Vec::with_capacity((w * 3 + 1) * self.h as usize);
        for row in self.px.chunks(w * 3) {
            raw.push(0);
            raw.extend_from_slice(row);
        }
        raw
    }
    fn png(&self) -> Vec<u8> {
        let (w, h) = (self.w as usize, self.h as usize);
        let raw = self.raw();
        let mut ihdr = vec![];
        ihdr.extend((w as u32).to_be_bytes());
        ihdr.extend((h as u32).to_be_bytes());
        ihdr.extend([8, 2, 0, 0, 0]);
        let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
        out.extend(chunk(b"IHDR", &ihdr));
        out.extend(chunk(b"IDAT", &zlib_stored(&raw)));
        out.extend(chunk(b"IEND", &[]));
        out
    }
}

const FONT: [[&str; 7]; 10] = [
    ["01110", "10001", "10011", "10101", "11001", "10001", "01110"],
    ["00100", "01100", "00100", "00100", "00100", "00100", "01110"],
    ["01110", "10001", "00001", "00010", "00100", "01000", "11111"],
    ["11110", "00001", "00001", "01110", "00001", "00001", "11110"],
    ["00010", "00110", "01010", "10010", "11111", "00010", "00010"],
    ["11111", "10000", "11110", "00001", "00001", "10001", "01110"],
    ["01110", "10000", "10000", "11110", "10001", "10001", "01110"],
    ["11111", "00001", "00010", "00100", "01000", "01000", "01000"],
    ["01110", "10001", "10001", "01110", "10001", "10001", "01110"],
    ["01110", "10001", "10001", "01111", "00001", "00010", "01100"],
];

fn colour(n: &str) -> [u8; 3] {
    match n {
        "red" => [220, 30, 30],
        "green" => [30, 160, 50],
        "blue" => [30, 70, 220],
        "yellow" => [245, 205, 20],
        "black" => [20, 20, 20],
        "purple" => [130, 40, 170],
        _ => [245, 130, 20],
    }
}
const COLOUR_NAMES: [&str; 7] = ["red", "green", "blue", "yellow", "black", "purple", "orange"];

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for b in data {
        c ^= u32::from(*b);
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    c ^ 0xffff_ffff
}

fn chunk(ty: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    let mut td = ty.to_vec();
    td.extend_from_slice(data);
    out.extend_from_slice(&td);
    out.extend(crc32(&td).to_be_bytes());
    out
}

/// A zlib stream of stored blocks (valid for any inflater).
fn zlib_stored(raw: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65535).peekable();
    if raw.is_empty() {
        out.extend([1, 0, 0, 0xff, 0xff]);
    }
    while let Some(b) = blocks.next() {
        out.push(u8::from(blocks.peek().is_none()));
        let n = b.len() as u16;
        out.extend(n.to_le_bytes());
        out.extend((!n).to_le_bytes());
        out.extend_from_slice(b);
    }
    let (mut a, mut s) = (1u32, 0u32);
    for x in raw {
        a = (a + u32::from(*x)) % 65521;
        s = (s + a) % 65521;
    }
    out.extend(((s << 16) | a).to_be_bytes());
    out
}

/// How a pack's answer is marked.
enum Right {
    Word(&'static str),
    Number(u32),
    Side(&'static str),
    Digits(&'static str),
    Both(&'static str, &'static str),
    Up(bool),
    Silent,
}

fn word_in(w: &str, a: &str) -> bool {
    crate::agent::jsre::test(&format!(r"\b{w}\b"), "i", a)
}

impl Right {
    fn check(&self, a: &str) -> bool {
        match self {
            Right::Word(w) => word_in(w, a),
            Right::Number(n) => {
                let names = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten"];
                match crate::agent::jsre::first(r"\b(\d+|zero|one|two|three|four|five|six|seven|eight|nine|ten)\b", "", &a.to_lowercase()) {
                    Some(m) => m[1].as_ref().is_some_and(|x| x.1 == n.to_string() || x.1 == names[*n as usize]),
                    None => false,
                }
            }
            Right::Side(s) => word_in(s, a) && !word_in(if *s == "left" { "right" } else { "left" }, a),
            Right::Digits(n) => crate::agent::jsre::test(&format!(r"(^|\D){n}(\D|$)"), "", a),
            Right::Both(x, y) => word_in(x, a) && word_in(y, a),
            Right::Up(up) => {
                let (w, not) = if *up { ("up", "down") } else { ("down", "up") };
                word_in(w, a) && !word_in(not, a)
            }
            Right::Silent => crate::agent::jsre::test("silen", "i", a),
        }
    }
}

struct Item {
    id: String,
    q: &'static str,
    media: Vec<u8>,
    right: Right,
}

/// picturePack: plain shapes, so a right answer is clear.
fn picture_pack() -> Vec<Item> {
    let s = 256;
    let mut out = vec![];
    for (c, w) in [("red", "red"), ("green", "green"), ("blue", "blue"), ("yellow", "yellow")] {
        let mut p = Paint::new(s, s);
        p.rect(64, 64, 192, 192, colour(c));
        out.push(Item { id: format!("colour-{c}"), q: "What colour is the square? Answer with one word.", media: p.png(), right: Right::Word(w) });
    }
    for n in [2i64, 3, 5] {
        let mut p = Paint::new(s, s);
        for i in 0..n {
            p.disc(40 + ((i * 47) % 180), 60 + (i / 4) * 110 + (i % 2) * 40, 18, colour("black"));
        }
        out.push(Item { id: format!("count-{n}"), q: "How many circles are in the picture? Answer with a number.", media: p.png(), right: Right::Number(n as u32) });
    }
    for side in ["left", "right"] {
        let mut p = Paint::new(s, s);
        let x = if side == "left" { 24 } else { 160 };
        p.rect(x, 96, x + 72, 168, colour("red"));
        out.push(Item { id: format!("side-{side}"), q: "Is the red square on the left or the right of the picture? Answer with one word.", media: p.png(), right: Right::Side(side) });
    }
    for n in ["7", "42"] {
        let mut p = Paint::new(s, s);
        p.digits(n, if n.len() == 1 { 88 } else { 40 }, 72, 16, colour("black"));
        out.push(Item { id: format!("number-{n}"), q: "What number is written in the picture? Answer with the number only.", media: p.png(), right: Right::Digits(n) });
    }
    let mut p = Paint::new(s, s);
    p.disc(128, 128, 80, colour("blue"));
    out.push(Item { id: "shape-circle".into(), q: "What shape is in the picture? Answer with one word.", media: p.png(), right: Right::Word("circle") });
    let mut p = Paint::new(s, s);
    p.tri(128, 128, 80, colour("green"));
    out.push(Item { id: "shape-triangle".into(), q: "What shape is in the picture? Answer with one word.", media: p.png(), right: Right::Word("triangle") });
    let mut p = Paint::new(s, s);
    p.rect(24, 88, 104, 168, colour("purple"));
    p.rect(152, 88, 232, 168, colour("orange"));
    out.push(Item { id: "two-colours".into(), q: "There are two squares. What colours are they? Name both.", media: p.png(), right: Right::Both("purple", "orange") });
    out
}

/// A part of a sound: a tone (or a slide from one pitch to another), or quiet.
struct Tone {
    from: f64,
    to: f64,
    s: f64,
    quiet: bool,
}

fn tone(hz: f64, s: f64) -> Tone {
    Tone { from: hz, to: hz, s, quiet: false }
}
fn quiet(s: f64) -> Tone {
    Tone { from: 0.0, to: 0.0, s, quiet: true }
}

/// wav: 16 kHz, one channel, 16-bit.
fn wav(parts: &[Tone]) -> Vec<u8> {
    let rate = 16000.0;
    let mut samples: Vec<i16> = vec![];
    for x in parts {
        let n = js::round(x.s * rate) as i64;
        let mut ph = 0.0f64;
        for i in 0..n {
            let hz = if x.quiet { 0.0 } else { x.from + ((x.to - x.from) * i as f64) / n as f64 };
            ph += (2.0 * std::f64::consts::PI * hz) / rate;
            let edge = 1f64.min(i as f64 / 160.0).min((n - i) as f64 / 160.0);
            samples.push(if x.quiet { 0 } else { js::round(ph.sin() * 0.5 * edge * 32767.0) as i16 });
        }
    }
    let data_len = (samples.len() * 2) as u32;
    let mut h = vec![];
    h.extend(b"RIFF");
    h.extend((36 + data_len).to_le_bytes());
    h.extend(b"WAVEfmt ");
    h.extend(16u32.to_le_bytes());
    h.extend(1u16.to_le_bytes());
    h.extend(1u16.to_le_bytes());
    h.extend(16000u32.to_le_bytes());
    h.extend(32000u32.to_le_bytes());
    h.extend(2u16.to_le_bytes());
    h.extend(16u16.to_le_bytes());
    h.extend(b"data");
    h.extend(data_len.to_le_bytes());
    for v in samples {
        h.extend(v.to_le_bytes());
    }
    h
}

fn beeps(n: usize) -> Vec<Tone> {
    let mut v = vec![quiet(0.3)];
    for _ in 0..n {
        v.push(tone(880.0, 0.2));
        v.push(quiet(0.35));
    }
    v
}

/// soundPack.
fn sound_pack() -> Vec<Item> {
    let mut out = vec![];
    for n in [2usize, 3, 4] {
        out.push(Item { id: format!("beeps-{n}"), q: "How many beeps are in this sound? Answer with a number.", media: wav(&beeps(n)), right: Right::Number(n as u32) });
    }
    out.push(Item { id: "pitch-up".into(), q: "Does the pitch of this sound go up or down? Answer with one word.", media: wav(&[Tone { from: 300.0, to: 1200.0, s: 1.5, quiet: false }]), right: Right::Up(true) });
    out.push(Item { id: "pitch-down".into(), q: "Does the pitch of this sound go up or down? Answer with one word.", media: wav(&[Tone { from: 1200.0, to: 300.0, s: 1.5, quiet: false }]), right: Right::Up(false) });
    out.push(Item { id: "silence".into(), q: "Is there any sound in this clip, or is it silent? Answer \"sound\" or \"silent\".", media: wav(&[quiet(1.5)]), right: Right::Silent });
    out
}

/// pictureType.
fn picture_type(b: &[u8]) -> &'static str {
    if b.len() >= 2 && b[0] == 0x89 && b[1] == 0x50 {
        "image/png"
    } else if b.len() >= 2 && b[0] == 0xff && b[1] == 0xd8 {
        "image/jpeg"
    } else if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        "image/webp"
    } else if b.len() >= 3 && &b[..3] == b"GIF" {
        "image/gif"
    } else {
        ""
    }
}

/// soundType.
fn sound_type(b: &[u8]) -> &'static str {
    if b.len() >= 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WAVE" {
        "wav"
    } else if (b.len() >= 3 && &b[..3] == b"ID3") || (b.len() >= 2 && b[0] == 0xff && (b[1] & 0xe0) == 0xe0) {
        "mp3"
    } else {
        ""
    }
}

/// cleanUpload: the page's base64 of a picture or sound, checked for what it really is.
fn clean_upload(v: Option<&Value>, sense: &str) -> Result<Option<Vec<u8>>, String> {
    let s0 = js::string_or_empty(v);
    let s = match s0.strip_prefix("data:").and_then(|r| r.find(',').map(|i| &r[i + 1..])) {
        Some(rest) => rest.to_string(),
        None => s0.clone(),
    };
    if s.is_empty() {
        return Ok(None);
    }
    if js::len16(&s) as f64 > (MAX_UPLOAD as f64 * 4.0) / 3.0 + 8.0 {
        return Err("That file is too big. Pick one under 12 MB.".into());
    }
    let buf = crate::crypto::base64_decode(&s);
    if sense == "sight" && picture_type(&buf).is_empty() {
        return Err("That isn't a picture the engine can read (PNG, JPEG, WebP or GIF).".into());
    }
    if sense == "hearing" && sound_type(&buf).is_empty() {
        return Err("That isn't a sound the engine can read (WAV or MP3).".into());
    }
    Ok(Some(buf))
}

/// senseMessage: the question with a picture as an image part, or a sound as an audio part.
fn sense_message(q: &str, sense: &str, media: &[u8]) -> Vec<Value> {
    let b64 = crate::storybook::base64(media);
    let part = if sense == "hearing" {
        json!({ "type": "input_audio", "input_audio": { "data": b64, "format": sound_type(media) } })
    } else {
        json!({ "type": "image_url", "image_url": { "url": format!("data:{};base64,{b64}", picture_type(media)) } })
    };
    vec![json!({ "role": "user", "content": [{ "type": "text", "text": q }, part] })]
}

/// askSense: one sense question at temperature 0, thinking off.
fn ask_sense(port: u16, q: &str, sense: &str, media: &[u8], stop: &Signal) -> Result<String, String> {
    let body = json!({ "messages": sense_message(q, sense, media), "temperature": 0, "max_tokens": 200, "chat_template_kwargs": { "enable_thinking": false } });
    let (status, err, content, _) = stream_chat(port, body, stop)?;
    if status != 200 {
        let t = js::slice(&err, 300);
        return Err(if crate::agent::jsre::test("image|audio|mmproj|multimodal", "i", &t) { format!("The engine couldn't take that in with this reader: {t}") } else { format!("The engine answered {status}.") });
    }
    Ok(no_think(&content))
}

/// runSensePack: { right, of, score, misses }.
fn run_sense_pack(port: u16, sense: &str, stop: &Signal) -> Result<Value, String> {
    let pack = if sense == "hearing" { sound_pack() } else { picture_pack() };
    let mut right = 0;
    let mut misses = vec![];
    for (i, x) in pack.iter().enumerate() {
        if stop.aborted() {
            return Err(STOPPED.into());
        }
        let said = match ask_sense(port, x.q, sense, &x.media, stop) {
            Ok(s) => s,
            Err(e) if stop.aborted() || i == 0 => return Err(e),
            Err(_) => String::new(),
        };
        if x.right.check(&said) {
            right += 1;
        } else {
            misses.push(json!({ "id": x.id, "said": js::slice(&said, 160) }));
        }
    }
    Ok(json!({ "right": right, "of": pack.len(), "score": js::num(js::round(100.0 * right as f64 / pack.len() as f64)), "misses": misses }))
}

// ---------------------------------------------------------------- the built-in lessons and Sharpen's plan

/// writeBuiltinLessons: plain shapes (or beeps and slides), each with a caption and a question, as lessons.jsonl plus
/// pictures/ (or sounds/).
fn write_builtin_lessons(dir: &Path, count: usize, sense: &str) -> Result<Value, String> {
    let sub = if sense == "hearing" { "sounds" } else { "pictures" };
    std::fs::create_dir_all(dir.join(sub)).map_err(|e| e.to_string())?;
    let names: Vec<&str> = COLOUR_NAMES.iter().copied().filter(|c| *c != "black").collect();
    let mut lines = vec![];
    for i in 0..count {
        let (media, caption, q): (Vec<u8>, String, &str);
        if sense == "hearing" {
            let (n, up) = (1 + (i % 5), i % 2 == 0);
            if i % 3 == 0 {
                media = wav(&beeps(n));
                q = "How many beeps?";
                caption = format!("{n} beep{}.", if n > 1 { "s" } else { "" });
            } else {
                let (lo, hi) = (200.0 + (i % 7) as f64 * 50.0, 900.0 + (i % 5) as f64 * 100.0);
                media = wav(&[Tone { from: if up { lo } else { hi }, to: if up { hi } else { lo }, s: 1.0 + (i % 3) as f64 * 0.3, quiet: false }]);
                q = "Does the pitch go up or down?";
                caption = format!("It goes {}.", if up { "up" } else { "down" });
            }
        } else {
            let (c, n, kind, s) = (names[i % names.len()], 1 + (i % 6) as i64, i % 4, 192);
            let ii = i as i64;
            let mut p = Paint::new(s, s);
            if kind == 0 {
                p.rect(30 + (ii % 40), 30 + (ii % 30), 130 + (ii % 40), 130 + (ii % 30), colour(c));
                q = "Describe the picture.";
                caption = format!("A {c} square on a white background.");
            } else if kind == 1 {
                for k in 0..n {
                    p.disc(24 + ((k * 31 + ii) % 144), 30 + (k / 3) * 70 + (k % 2) * 20, 12, colour(c));
                }
                q = "How many circles are there?";
                caption = format!("There {} {c} circle{}.", if n == 1 { "is one".to_string() } else { format!("are {n}") }, if n > 1 { "s" } else { "" });
            } else if kind == 2 {
                let num = ((i * 7) % 100).to_string();
                p.digits(&num, 30, 50, 8, colour("black"));
                q = "What number is written?";
                caption = format!("The number {num}.");
            } else {
                let left = i % 2 == 0;
                p.tri(if left { 50 } else { 142 }, 96, 36, colour(c));
                q = "What is in the picture, and where?";
                caption = format!("A {c} triangle on the {}.", if left { "left" } else { "right" });
            }
            media = p.png();
        }
        let name = format!("{sub}/{i:04}.{}", if sense == "hearing" { "wav" } else { "png" });
        std::fs::write(dir.join(&name), media).map_err(|e| e.to_string())?;
        let mut o = json!({ "messages": [{ "role": "user", "content": q }, { "role": "assistant", "content": caption }] });
        o[if sense == "hearing" { "sounds" } else { "images" }] = json!([name]);
        lines.push(o.to_string());
    }
    std::fs::write(dir.join("lessons.jsonl"), lines.join("\n") + "\n").map_err(|e| e.to_string())?;
    Ok(json!({ "file": js::ps(&dir.join("lessons.jsonl")), "count": count }))
}

/// readOwnLessons: a folder of pictures (or sounds) with a caption each, or a lessons.jsonl already in that shape.
fn read_own_lessons(dir: &Path, sense: &str) -> Result<Value, String> {
    let md = std::fs::metadata(dir).map_err(|_| "That folder isn't there.".to_string())?;
    if !md.is_dir() {
        return Err("Pick a folder, not a file.".into());
    }
    let jl = dir.join("lessons.jsonl");
    if js::exists(&jl) {
        let t = String::from_utf8_lossy(&std::fs::read(&jl).map_err(|e| e.to_string())?).into_owned();
        let n = t.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)).filter(|l| !l.is_empty()).count();
        if n == 0 {
            return Err("Its lessons.jsonl is empty.".into());
        }
        return Ok(json!({ "file": js::ps(&jl), "count": n }));
    }
    let exts: &[&str] = if sense == "hearing" { &[".wav", ".mp3"] } else { &[".png", ".jpg", ".jpeg", ".webp"] };
    let pairs = dir_entries(dir)
        .into_iter()
        .filter(|(f, _)| {
            let low = f.to_lowercase();
            exts.iter().any(|e| low.ends_with(e)) && {
                let stem = match f.rfind('.') {
                    Some(i) => &f[..i],
                    None => f.as_str(),
                };
                js::exists(&dir.join(format!("{stem}.txt")))
            }
        })
        .count();
    if pairs < 20 {
        return Err(format!("I found {pairs} {} with a caption next to them (a .txt with the same name). Sharpen needs at least 20.", if sense == "hearing" { "sounds" } else { "pictures" }));
    }
    Ok(json!({ "pairs": pairs, "dir": js::ps(dir), "count": pairs }))
}

/// makeSensesPlan: the Forge plan Sharpen writes (it starts only from the Forge tab's purchase card).
fn make_senses_plan(form: &Value, forge_ready: bool) -> Result<(Value, Vec<String>, Vec<String>, f64), String> {
    let ways = &crate::lab_view::lv()["ways"];
    let way = ways.as_array().and_then(|a| a.iter().find(|w| w.get("id") == form.get("way")).or_else(|| a.first())).cloned().unwrap_or(Value::Null);
    let way_id = js::string(way.get("id"));
    let sense = js::str_in(form.get("sense"), &SENSE_IDS).unwrap_or("sight");
    let part = if sense == "hearing" { "ear" } else { "eye" };
    let (mut problems, mut notes) = (vec![], vec![]);
    let run: String = js::slice(&js::string_or_empty(form.get("run")).chars().filter(|c| js::word(*c) || matches!(c, '.' | '-')).collect::<String>(), 40);
    if run.is_empty() {
        problems.push("Give the run a name.".to_string());
    }
    let brain = parse_source(&js::string_or_empty(form.get("brainRepo")))?;
    let dir = js::trim(&js::string_or_empty(form.get("brainDir"))).to_string();
    let vol_dir = if dir.starts_with("/workspace/") && dir.len() > 11 && js::chars_ok(&dir[11..], 1, 200, |c| js::word(c) || matches!(c, '.' | '/' | '-')) && !dir.contains("..") { dir.clone() } else { String::new() };
    if !dir.is_empty() && vol_dir.is_empty() {
        problems.push("A brain on the Forge's own disk is a folder under /workspace/ there.".into());
    }
    let whole_repo = |s: &Option<Value>| s.as_ref().is_some_and(|s| s["kind"] == "hf" && js::string_or_empty(s.get("file")).is_empty());
    if !whole_repo(&brain) && vol_dir.is_empty() {
        problems.push("Name the brain's full-size weights: its Hugging Face repo (owner/name), or its folder on the Forge's disk. The running file on this replicant matrix can't be taught.".into());
    }
    let tower = parse_source(&js::string_or_empty(form.get("tower")))?;
    if !whole_repo(&tower) {
        problems.push(if way_id == "heal" { format!("Name where the {part} and its translator come from, in full-size form: the relative's Hugging Face repo (owner/name).") } else { format!("Name the ready-made {part} on Hugging Face (owner/name). It's never trained, only the translator is.") });
    }
    let lessons: Vec<Value> = js::concat_list(form.get("lessons").filter(|v| truthy(Some(v))))
        .iter()
        .filter_map(|l| {
            if truthy(get(l, "file")) {
                Some(json!({ "file": js::ps(&js::resolve(Path::new(&js::string(l.get("file"))))) }))
            } else if truthy(get(l, "dir")) {
                Some(json!({ "dir": js::ps(&js::resolve(Path::new(&js::string(l.get("dir"))))) }))
            } else {
                None
            }
        })
        .collect();
    if lessons.is_empty() {
        problems.push("Pick the lessons: the built-in set, a folder of your own, or both.".into());
    }
    // Number(x) || d: NaN and 0 give the default.
    let or = |v: f64, d: f64| if v.is_nan() || v == 0.0 { d } else { v };
    let hours = 1f64.max(or(js::number(form.get("hours")), js::number(way.get("hours"))));
    let num0 = |k: &str| or(js::number(form.get(k)), 0.0);
    let (hours_max, dollars_max) = (num0("hours_max"), num0("dollars_max"));
    // `or` turned NaN into 0, so these are never NaN here.
    if hours_max <= 0.0 || dollars_max <= 0.0 {
        notes.push("Type the hours and dollars you'll allow. A plan with caps of 0 never starts.".to_string());
    } else if hours_max < hours {
        notes.push(format!("The time cap is under the estimate ({} hours), so the run would stop before it's finished.", js::num_text(hours)));
    }
    if !forge_ready {
        notes.push("The Forge doesn't do Sharpen runs yet: teaching a brain to see or hear is new work on the rented card, still to be built. This plan can be saved, and it won't start until the Forge update.".into());
    }
    if sense == "hearing" && way_id == "heal" {
        notes.push("Bob's own brains have no ear to keep, so for them hearing is Train a new translator, with a ready-made ear.".into());
    }
    notes.push(if way_id == "full" { "Run Measure before and after: this one can cost a little text skill." } else { "Measure after it comes home: the pack should go up, and the quick quiz should stay where it was." }.into());
    let mut plan = Map::new();
    plan.insert("run".into(), json!(run));
    plan.insert("made_by".into(), json!("lab-senses"));
    plan.insert("rungs".into(), json!([]));
    if let Some(bs) = brain.as_ref().filter(|b| b["kind"] == "hf") {
        plan.insert("teacher".into(), bs["repo"].clone());
        if truthy(bs.get("revision")) {
            plan.insert("teacher_revision".into(), bs["revision"].clone());
        }
    }
    let mut senses = Map::new();
    senses.insert("sense".into(), json!(sense));
    senses.insert("way".into(), json!(way_id));
    if !vol_dir.is_empty() {
        senses.insert("brain_dir".into(), json!(vol_dir));
    }
    if let Some(t) = tower.as_ref().filter(|t| t["kind"] == "hf") {
        let mut o = Map::new();
        o.insert("repo".into(), t["repo"].clone());
        if truthy(t.get("revision")) {
            o.insert("revision".into(), t["revision"].clone());
        }
        senses.insert("tower".into(), Value::Object(o));
    }
    senses.insert("lessons".into(), json!(lessons));
    senses.insert("hours".into(), js::num(hours));
    senses.insert("out_name".into(), json!(format!("{run}-{}", if sense == "hearing" { "ears" } else { "eyes" })));
    plan.insert("senses".into(), Value::Object(senses));
    plan.insert("hours_max".into(), js::num(hours_max));
    plan.insert("dollars_max".into(), js::num(dollars_max));
    Ok((Value::Object(plan), problems, notes, hours))
}

/// forgeDoesSenses.
fn forge_ready(b: &Brain, cfg: &Value) -> bool {
    let forge = crate::lab_pages::forge_dir(cfg, &b.machine);
    !forge.is_empty() && js::exists(&Path::new(&forge).join("forge").join("senses.mjs"))
}

// ---------------------------------------------------------------- attaching, trying, measuring, forgetting

/// registerPair: the brain and its new reader into Bob as a brain of their own (the same brain file, nothing copied).
fn register_pair(b: &Brain, cfg: &Value, brain: &Value, reader: &str, fit: &Value, words: &str) -> Result<Value, String> {
    let senses: Vec<&str> = SENSE_IDS.iter().copied().filter(|s| fit["senses"].get(s).is_some_and(|x| truthy(Some(x)) && x["fits"] != false)).collect();
    let two = senses.len() == 2;
    let hearing_only = !two && senses.first() == Some(&"hearing");
    let tag = if two { "eyes and ears" } else if hearing_only { "ears" } else { "eyes" };
    let bname = js::string(brain.get("name"));
    let id = js::slice(&format!("lab-{}-{}", slug_of(Some(&json!(bname))), if two { "senses" } else if hearing_only { "ears" } else { "eyes" }), 64);
    let name = format!("{} with {tag} (made in the Lab)", bname.strip_suffix(" (made in the Lab)").unwrap_or(&bname));
    let made = lab_dir(cfg).join("made.json");
    let mut list: Vec<Value> = list_of(read_or(&made, json!([])));
    if let Some(bad) = list.iter().find(|m| m.is_null()) {
        return Err(format!("Cannot read properties of {} (reading 'id')", js::string(Some(bad))));
    }
    list.retain(|m| js::string(m.get("id")) != id);
    let gguf = js::string(brain.get("gguf"));
    let size_gb = match (std::fs::metadata(&gguf), std::fs::metadata(reader)) {
        (Ok(a), Ok(r)) => round1((a.len() + r.len()) as f64 / GB),
        _ => 0.0,
    };
    let mut jobs: Vec<Value> = js::concat_list(get(brain, "jobs").filter(|v| truthy(Some(v))));
    if !truthy(get(brain, "jobs")) {
        jobs = vec![json!("bob")];
    }
    if senses.contains(&"sight") {
        jobs.push(json!("eyes"));
    }
    let jobs = crate::lab_jobs::unique(jobs);
    let category = if senses.contains(&"sight") && brain["category"] == "tiny" { json!("tiny") } else { brain.get("category").cloned().unwrap_or(Value::Null) };
    let mut e = Map::new();
    e.insert("id".into(), json!(id));
    e.insert("name".into(), json!(name));
    e.insert("fromName".into(), json!(bname));
    for (k, v) in [("family", brain.get("family").cloned()), ("category", Some(category)), ("jobs", Some(json!(jobs))), ("license", brain.get("license").cloned())] {
        if let Some(v) = v {
            e.insert(k.into(), v);
        }
    }
    e.insert("gguf".into(), json!(gguf));
    e.insert("mmproj".into(), json!(reader));
    e.insert("sizeGB".into(), js::num(size_gb));
    e.insert("what".into(), json!(format!("{bname} with {tag} borrowed from {words}. Attached in the Lab; not sharpened yet, so it may see a bit blurry.")));
    e.insert("at".into(), js::num(crate::lab_play::now()));
    list.push(Value::Object(e));
    write_json(&made, &Value::Array(list)).map_err(|e| e.to_string())?;
    let mut patch = json!({ "llamacpp": { "models": {} } });
    patch["llamacpp"]["models"][&id] = json!({ "gguf": gguf, "mmproj": reader });
    crate::config::Settings::open(&b.home, &b.machine).save(&patch).map_err(|e| e.to_string())?;
    let af = attached_file(cfg);
    let mut att: Vec<Value> = list_of(read_or(&af, json!([]))).into_iter().filter(|a| js::string(a.get("id")) != id).collect();
    att.push(json!({ "id": id, "name": name, "brain": brain["id"], "senses": senses, "reader": reader, "from": words, "at": js::num(crate::lab_play::now()) }));
    write_json(&af, &Value::Array(att)).map_err(|e| e.to_string())?;
    Ok(json!({ "id": id, "name": name, "senses": senses }))
}

/// Attach: a Lab job (check it lines up, get the reader, put the pair into Bob).
fn attach(b: &Brain, cfg: &Value, bd: &Value) -> Result<Value, String> {
    can_start(b, cfg)?;
    let brain = brain_of(b, cfg, get(bd, "brain"))?;
    let src = source_from(b, cfg, bd)?;
    if src["kind"] == "hf" && js::string_or_empty(src.get("file")).is_empty() {
        return Err("Pick which file in that repo is the reader.".into());
    }
    let words = if truthy(src.get("words")) { js::string(src.get("words")) } else { source_words(&src) };
    let now = crate::lab_play::now();
    let id = crate::lab_run::new_run_id(now);
    let bname = js::string(brain.get("name"));
    let run = json!({
        "id": id, "kind": "senses-attach", "name": format!("Attach a reader to {bname}"), "from": brain["id"], "fromName": brain["name"], "state": "running", "at": js::num(now),
        "steps": [{ "id": "check", "label": "Check it lines up", "state": "running" }, { "id": "get", "label": if src["kind"] == "file" { "Use your file where it is" } else { "Download the reader" }, "state": "waiting" }, { "id": "add", "label": "Put the pair into Bob", "state": "waiting" }],
        "progress": 0,
    });
    let stop = Signal::default();
    if !b.lab.begin(cfg, run.clone(), Job { id: id.clone(), kind: "senses-attach".into(), stop: stop.clone() }) {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    let twin = b.twin();
    let cfg2 = cfg.clone();
    let rid = id.clone();
    let name = js::string(run.get("name"));
    std::thread::Builder::new()
        .name("lab-senses-attach".into())
        .spawn(move || {
            let b = &twin;
            let _end = crate::lab_run::JobEnd::new(b.twin(), rid.clone());
            let lab = b.lab.clone();
            let set = |i: usize, st: &str| {
                lab.tell(b, &cfg2, &rid, |r| {
                    r["steps"][i]["state"] = json!(st);
                    r["step"] = r["steps"][i]["id"].clone();
                    r["stepLabel"] = r["steps"][i]["label"].clone();
                });
            };
            let res = (|| -> Result<Value, String> {
                let fit = check_reader(b, &cfg2, &brain, &src)?;
                let none = fit["senses"].as_object().is_none_or(|o| o.is_empty());
                if none || (fit["ok"] != true && fit["unsure"] != true) {
                    return Err(js::string(fit.get("words")));
                }
                set(0, "done");
                set(1, "running");
                let mut file = js::string_or_empty(src.get("path"));
                if src["kind"] != "file" {
                    let hf = src["kind"] == "hf";
                    let url = if hf { hf_file_url(&src) } else { js::string(src.get("url")) };
                    let folder = slug_of(Some(&json!(if hf { js::string(src.get("repo")) } else { host_of(&url) })));
                    let named = if truthy(src.get("saveAs")) {
                        js::string(src.get("saveAs"))
                    } else if hf {
                        crate::lab_plans::basename(&js::string(src.get("file")))
                    } else {
                        crate::lab_plans::basename(&url.splitn(4, '/').nth(3).map(|p| format!("/{p}")).unwrap_or_default())
                    };
                    let f = senses_dir(&cfg2).join(&folder).join(safe_name(&named));
                    file = js::ps(&f);
                    if !js::exists(&f) {
                        let last = std::cell::Cell::new(0f64);
                        let token = key_value(b, &cfg2, "HF_TOKEN");
                        download_reader(b, &url, &f, &token, &js::string_or_empty(src.get("sha256")), &stop, &|got, total| {
                            lab.update(&cfg2, &rid, |r| {
                                if total > 0.0 {
                                    r["progress"] = js::num(js::round(100.0 * got / total));
                                }
                            });
                            if js::now_ms() - last.get() > 2000.0 {
                                last.set(js::now_ms());
                                lab.tell(b, &cfg2, &rid, |_| {});
                            }
                        })?;
                    }
                    let again = reader_fit(&gguf_of(&brain, "gguf")?, &read_gguf(&f)?);
                    if again["ok"] != true && again["unsure"] != true {
                        let _ = std::fs::remove_file(&f);
                        return Err(js::string(again.get("words")));
                    }
                }
                set(1, "done");
                set(2, "running");
                let made = register_pair(b, &cfg2, &brain, &file, &fit, &words)?;
                set(2, "done");
                Ok(json!({ "attached": made, "words": fit["words"] }))
            })();
            let done = match res {
                Ok(report) => {
                    lab.update(&cfg2, &rid, |r| {
                        r["report"] = report;
                        r["state"] = json!("done");
                        r["stepLabel"] = json!("");
                        r["progress"] = json!(100);
                    });
                    json!({ "type": "lab-done", "name": name, "ok": true })
                }
                Err(e) => {
                    let err = if stop.aborted() { "You stopped it. Nothing was attached.".to_string() } else { e };
                    lab.update(&cfg2, &rid, |r| {
                        r["state"] = json!(if stop.aborted() { "stopped" } else { "failed" });
                        r["error"] = json!(err);
                        if let Some(s) = r["steps"].as_array_mut().and_then(|a| a.iter_mut().find(|s| s["state"] == "running")) {
                            s["state"] = json!("failed");
                        }
                    });
                    json!({ "type": "lab-done", "name": name, "ok": false, "error": err })
                }
            };
            lab.broadcast(b, done);
            lab.end(&rid);
            lab.tell(b, &cfg2, &rid, |_| {});
        })
        .map_err(|e| e.to_string())?;
    Ok(json!({ "started": run_view(&run) }))
}

/// safeName: a file name of word characters, dots, pluses, brackets and dashes.
fn safe_name(s: &str) -> String {
    let s = if s.is_empty() { "reader" } else { s };
    let mut out = String::new();
    let mut run = false;
    for c in s.chars() {
        if js::word(c) || matches!(c, '.' | '+' | '(' | ')' | '-') {
            out.push(c);
            run = false;
        } else if !run {
            out.push('-');
            run = true;
        }
    }
    let t = js::slice(out.trim_matches('-'), 120);
    if t.is_empty() {
        "reader.gguf".into()
    } else {
        t
    }
}

/// pairOf: a brain with a reader to try.
fn pair_of(b: &Brain, cfg: &Value, id: Option<&Value>) -> Result<Value, String> {
    let x = brain_of(b, cfg, id)?;
    if !truthy(x.get("mmproj")) {
        return Err(format!("{} has no eyes or ears to try. Attach a reader first.", js::string(x.get("name"))));
    }
    Ok(x)
}

/// Try: one question with the person's own picture or sound (or the pack's own), at temperature 0. The Lab's job
/// while it runs; its answer comes back to the page.
fn try_it(b: &Brain, cfg: &Value, bd: &Value) -> Result<Value, String> {
    can_start(b, cfg)?;
    let brain = pair_of(b, cfg, get(bd, "brain"))?;
    let sense = js::str_in(get(bd, "sense"), &SENSE_IDS).unwrap_or("sight");
    let r = reader_facts(&gguf_of(&brain, "mmproj")?);
    if r[sense] != true {
        return Err(format!("{}'s reader has no {}.", js::string(brain.get("name")), sense_label(sense)));
    }
    let up = clean_upload(get(bd, "upload"), sense)?;
    let (sample_q, sample) = if sense == "hearing" {
        let p = sound_pack().swap_remove(1);
        (p.q, p.media)
    } else {
        let p = picture_pack().into_iter().find(|x| x.id == "two-colours").unwrap();
        (p.q, p.media)
    };
    let q0 = js::slice(js::trim(&crate::agent::jsre::replace(r"\s+", "g", &js::string_or_empty(get(bd, "question")), " ")), 500);
    let question = if !q0.is_empty() {
        q0
    } else if up.is_some() {
        if sense == "hearing" { "What do you hear?" } else { "What is in this picture?" }.to_string()
    } else {
        sample_q.to_string()
    };
    if let Some(ask) = card_check(b, get(bd, "unload") == Some(&json!(true))) {
        return Ok(ask);
    }
    let stop = Signal::default();
    if !b.lab.begin_quiet(Job { id: "senses-try".into(), kind: "senses-try".into(), stop: stop.clone() }) {
        return Err("The Lab is already busy with a job. Wait for it, or stop it.".into());
    }
    struct Free<'a>(&'a Brain);
    impl Drop for Free<'_> {
        fn drop(&mut self) {
            self.0.lab.end("senses-try");
        }
    }
    let _free = Free(b);
    let exe = tool(cfg, &b.machine, "llama-server").path;
    let mm = js::string(brain.get("mmproj"));
    let srv = start_server(&exe, &js::string(brain.get("gguf")), Serve { mmproj: Some(&mm), ctx: Some(8192), ..Serve::default() }, &child_env(b), &stop, &|_| {})?;
    let t0 = js::now_ms();
    let media = up.clone().unwrap_or(sample);
    let answer = ask_sense(srv.port, &question, sense, &media, &stop)?;
    Ok(json!({ "answer": js::slice(&answer, 4000), "question": question, "sample": up.is_none(), "seconds": js::num(js::round((js::now_ms() - t0) / 100.0) / 10.0), "where": srv.place }))
}

/// Measure: the sense pack, then the quick quiz, as a Lab job. Kept in senses/measures.json.
fn measure(b: &Brain, cfg: &Value, bd: &Value) -> Result<Value, String> {
    can_start(b, cfg)?;
    let brain = pair_of(b, cfg, get(bd, "brain"))?;
    let r = reader_facts(&gguf_of(&brain, "mmproj")?);
    let senses: Vec<&'static str> = SENSE_IDS.iter().copied().filter(|s| r[*s] == true).collect();
    if let Some(ask) = card_check(b, get(bd, "unload") == Some(&json!(true))) {
        return Ok(ask);
    }
    let bname = js::string(brain.get("name"));
    let mut steps = vec![("serve".to_string(), format!("Start {bname}"))];
    steps.extend(senses.iter().map(|s| (s.to_string(), sense_pack_name(s).to_string())));
    steps.push(("quiz".into(), "Quick quiz (text)".into()));
    let mut spec = Spec::new("senses-measure", format!("Measure {bname}"), brain["id"].clone(), brain["name"].clone(), steps);
    // Measure's own runner leaves the last step named when it is done.
    spec.clear_step = false;
    let cfg2 = cfg.clone();
    crate::lab_play::run_job(b, cfg, spec, move |x| {
        let b = x.b;
        x.set("serve", "running", None);
        let exe = tool(&cfg2, &b.machine, "llama-server").path;
        let mm = js::string(brain.get("mmproj"));
        let srv = start_server(&exe, &js::string(brain.get("gguf")), Serve { mmproj: Some(&mm), ctx: Some(8192), ..Serve::default() }, &child_env(b), &x.stop, &|_| {})?;
        x.set("serve", "done", None);
        let mut packs = Map::new();
        for s in &senses {
            x.set(s, "running", None);
            packs.insert(s.to_string(), run_sense_pack(srv.port, s, &x.stop)?);
            x.set(s, "done", None);
        }
        x.set("quiz", "running", None);
        let a = crate::lab_quiz::Asker { port: srv.port, stop: &x.stop, gen: None, repeat: 0 };
        let quiz = crate::lab_quiz::run_quiz(&a, crate::lab_quiz::QuizOpts { on_step: &mut |_, _| {}, log: None })?;
        x.set("quiz", "done", None);
        let rec = json!({
            "brain": brain["id"], "name": brain["name"], "when": crate::lab_play::day(crate::lab_play::now()),
            "packs": packs.iter().map(|(k, v)| (k.clone(), json!({ "score": v["score"], "right": v["right"], "of": v["of"] }))).collect::<Map<_, _>>(),
            "quiz": quiz["score"], "where": srv.place,
        });
        let mf = measures_file(&x.cfg);
        let mut all = list_of(read_or(&mf, json!([])));
        all.push(rec.clone());
        let all = all[all.len().saturating_sub(200)..].to_vec();
        write_json(&mf, &Value::Array(all)).map_err(|e| e.to_string())?;
        drop(srv);
        Ok(json!({ "senses": rec, "misses": packs.iter().map(|(k, v)| (k.clone(), json!(v["misses"].as_array().map(|m| m.iter().take(6).cloned().collect::<Vec<_>>()).unwrap_or_default()))).collect::<Map<_, _>>() }))
    })
}

/// Forget an attached pair: it leaves Bob's list. A reader the Lab downloaded is deleted; your own file never is.
fn forget(b: &Brain, cfg: &Value, id: &str) -> Result<Value, String> {
    let af = attached_file(cfg);
    let att = list_of(read_or(&af, json!([])));
    let a = att.iter().find(|x| js::string(x.get("id")) == id).cloned().ok_or("That pair isn't attached.")?;
    if b.lab.busy() {
        return Err("The Lab is busy. Wait for it first.".into());
    }
    write_json(&af, &Value::Array(att.iter().filter(|x| js::string(x.get("id")) != id).cloned().collect())).map_err(|e| e.to_string())?;
    let made = lab_dir(cfg).join("made.json");
    let kept: Vec<Value> = list_of(read_or(&made, json!([]))).into_iter().filter(|m| js::string(m.get("id")) != id).collect();
    write_json(&made, &Value::Array(kept)).map_err(|e| e.to_string())?;
    let mut patch = json!({ "llamacpp": { "models": {} } });
    patch["llamacpp"]["models"][id] = Value::Null;
    crate::config::Settings::open(&b.home, &b.machine).save(&patch).map_err(|e| e.to_string())?;
    let reader = js::string_or_empty(a.get("reader"));
    let ours = js::resolve(&senses_dir(cfg));
    let theirs = js::resolve(Path::new(&reader));
    let inside = theirs != ours && theirs.starts_with(&ours);
    let still = att.iter().any(|x| js::string(x.get("id")) != id && js::string_or_empty(x.get("reader")) == reader);
    if inside && !still {
        let _ = std::fs::remove_file(&theirs);
    }
    Ok(json!({ "forgot": id }))
}

// ---------------------------------------------------------------- the routes (POST /api/lab/senses/*)

const LOCAL_ONLY: [&str; 8] = ["attach", "try", "measure", "noeyes", "save", "lessons", "forget", "check"];

/// POST /api/lab/senses/<what>.
pub fn senses_route(b: &Brain, c: &Call) -> Reply {
    let what = c.path.strip_prefix("/api/lab/senses/").unwrap_or("");
    if !["match", "check", "attach", "try", "measure", "noeyes", "plan", "save", "lessons", "forget"].contains(&what) {
        return Reply::err(404, "no");
    }
    if LOCAL_ONLY.contains(&what) && !c.local {
        return not_local();
    }
    let cfg = b.cfg();
    let bd = body(c);
    reply(match what {
        "match" => senses_match(b, &cfg, &bd, c.local),
        "check" => brain_of(b, &cfg, get(&bd, "brain")).and_then(|brain| {
            let src = source_from(b, &cfg, &bd)?;
            check_reader(b, &cfg, &brain, &src)
        }),
        "attach" => attach(b, &cfg, &bd),
        "try" => try_it(b, &cfg, &bd),
        "measure" => measure(b, &cfg, &bd),
        "forget" => forget(b, &cfg, &js::string_or_empty(get(&bd, "id"))),
        "noeyes" => brain_of(b, &cfg, get(&bd, "brain")).and_then(|brain| {
            let mut list: Vec<Value> = crate::lab_jobs::unique(js::concat_list(js::at(&cfg, &["llamacpp", "noEyes"]).filter(|v| truthy(Some(v)))));
            let bid = brain["id"].clone();
            if get(&bd, "on") == Some(&json!(true)) {
                if !list.contains(&bid) {
                    list.push(bid.clone());
                }
            } else {
                list.retain(|x| *x != bid);
            }
            crate::config::Settings::open(&b.home, &b.machine).save(&json!({ "llamacpp": { "noEyes": list } })).map_err(|e| e.to_string())?;
            Ok(json!({ "noEyes": list.contains(&bid) }))
        }),
        "lessons" => {
            let sense = js::str_in(get(&bd, "sense"), &SENSE_IDS).unwrap_or("sight");
            if truthy(get(&bd, "dir")) {
                let d = js::string(bd.get("dir"));
                let abs = js::resolve(Path::new(&d));
                read_own_lessons(&abs, sense).map(|r| json!({ "dir": b.machine.path_text(&abs), "count": r["count"] }))
            } else {
                let dir = lab_dir(&cfg).join("senses").join(format!("lessons-{sense}"));
                if js::exists(&dir.join("lessons.jsonl")) {
                    Ok(json!({ "file": b.machine.path_text(&dir.join("lessons.jsonl")), "count": BUILTIN_LESSONS }))
                } else {
                    write_builtin_lessons(&dir, BUILTIN_LESSONS, sense).map(|mut r| {
                        r["file"] = json!(b.machine.path_text(&dir.join("lessons.jsonl")));
                        r
                    })
                }
            }
        }
        _ => plan_or_save(b, &cfg, &bd, what == "plan", c.local),
    })
}

fn senses_match(b: &Brain, cfg: &Value, bd: &Value, local: bool) -> Result<Value, String> {
    let brain = brain_of(b, cfg, get(bd, "brain"))?;
    let bg = match gguf_of(&brain, "gguf") {
        Ok(g) => g,
        Err(e) => return Ok(json!({ "error": e })),
    };
    let mm = js::string_or_empty(brain.get("mmproj"));
    let here: Vec<Value> = readers_here(b, cfg)
        .into_iter()
        .filter(|h| js::string(h.get("path")) != mm)
        .filter_map(|h| {
            let g = read_gguf(Path::new(&js::string(h.get("path")))).ok()?;
            let fit = reader_fit(&bg, &g);
            if fit["ok"] != true && fit["unsure"] != true {
                return None;
            }
            let mut o = Map::new();
            o.insert("id".into(), h["id"].clone());
            o.insert("name".into(), h["name"].clone());
            if local {
                o.insert("path".into(), json!(b.machine.path_text(Path::new(&js::string(h.get("path"))))));
            }
            for (k, v) in fit.as_object().cloned().unwrap_or_default() {
                o.insert(k, v);
            }
            Some(Value::Object(o))
        })
        .collect();
    let fam = js::string_or_empty(brain.get("family")).to_lowercase();
    let cat: Vec<Value> = catalog_full(cfg)?
        .into_iter()
        .filter(|c| fam.is_empty() || js::string(c.get("family")).to_lowercase() == fam)
        .map(|mut c| {
            if let Some(o) = c.as_object_mut() {
                o.shift_remove("url");
                o.shift_remove("sha256");
            }
            c
        })
        .collect();
    Ok(json!({ "brain": { "id": brain["id"], "name": brain["name"] }, "here": here, "catalog": cat }))
}

fn plan_or_save(b: &Brain, cfg: &Value, bd: &Value, plan_only: bool, local: bool) -> Result<Value, String> {
    let form = get(bd, "form").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!({}));
    let ready = forge_ready(b, cfg);
    let (plan, problems, notes, hours) = make_senses_plan(&form, ready)?;
    if plan_only {
        return Ok(json!({ "problems": problems, "notes": notes, "hours": js::num(hours), "text": if local { crate::saving::spaced(&plan, 1) } else { String::new() } }));
    }
    if let Some(p) = problems.first() {
        return Err(p.clone());
    }
    let dir = lab_dir(cfg).join("forge-plans");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = dir.join(format!("{}.json", slug_of(plan.get("run"))));
    write_json(&file, &plan).map_err(|e| e.to_string())?;
    Ok(json!({ "file": crate::lab_plans::basename(&js::ps(&file)), "notes": notes }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_read_as_node_reads_them() {
        let p = |s: &str| parse_source(s).unwrap();
        assert_eq!(p("hf:a/b:mmproj-f16.gguf@v1").unwrap(), json!({ "kind": "hf", "repo": "a/b", "revision": "v1", "file": "mmproj-f16.gguf" }));
        assert_eq!(p("https://huggingface.co/a/b/resolve/main/mm%20proj.gguf?x=1").unwrap()["file"], "mm proj.gguf");
        assert_eq!(p("https://huggingface.co/datasets/a/b"), None);
        assert_eq!(p("https://Example.com:443/r/mm.GGUF").unwrap(), json!({ "kind": "link", "url": "https://example.com/r/mm.GGUF" }));
        assert_eq!(p("https://192.168.1.4/mm.gguf"), None);
        assert_eq!(p("https://172.20.0.1/mm.gguf"), None);
        assert_eq!(p("https://172.40.0.1/mm.gguf").unwrap()["kind"], "link");
        assert_eq!(p("http://example.com/mm.gguf"), None);
        assert_eq!(p("https://u:p@example.com/mm.gguf"), None);
        assert_eq!(p("owner/name").unwrap()["kind"], "hf");
        assert_eq!(p("not a name"), None);
        assert_eq!(safe_name("my reader?.gguf"), "my-reader-.gguf");
        assert_eq!(safe_name("???"), "reader.gguf");
        assert!(looks_like_reader("x/mmproj-F16.gguf") && !looks_like_reader("model-q4.gguf"));
    }

    #[test]
    fn packs_are_pictures_and_sounds() {
        let p = picture_pack();
        assert_eq!(p.len(), 14);
        assert_eq!(picture_type(&p[0].media), "image/png");
        assert!(p[4].right.check("There are 2 circles.") && p[4].right.check("two") && !p[4].right.check("twenty"));
        assert!(p[7].right.check("Left.") && !p[7].right.check("left, no, right"));
        assert!(p[9].right.check("It says 7") && !p[9].right.check("17"));
        let s = sound_pack();
        assert_eq!(s.len(), 6);
        assert_eq!(sound_type(&s[0].media), "wav");
        assert_eq!(s[0].media.len(), 44 + 2 * (4800 + 2 * (3200 + 5600)));
        assert!(s[5].right.check("Silent."));
        // A stored zlib stream: header, one final block, the Adler-32 of the bytes.
        assert_eq!(zlib_stored(b"abc"), vec![0x78, 0x01, 1, 3, 0, 0xfc, 0xff, b'a', b'b', b'c', 0x02, 0x4d, 0x01, 0x27]);
        assert_eq!(crc32(b"IEND"), 0xae42_6082);
    }

    /// The pixels inside a PNG this module wrote (stored zlib blocks, read back without an inflater).
    fn pixels(png: &[u8]) -> Vec<u8> {
        let mut i = 8;
        let mut z = vec![];
        while i < png.len() {
            let n = u32::from_be_bytes(png[i..i + 4].try_into().unwrap()) as usize;
            if &png[i + 4..i + 8] == b"IDAT" {
                z.extend_from_slice(&png[i + 8..i + 8 + n]);
            }
            i += 12 + n;
        }
        let (mut out, mut k) = (vec![], 2);
        loop {
            let last = z[k] & 1 == 1;
            let n = u16::from_le_bytes([z[k + 1], z[k + 2]]) as usize;
            out.extend_from_slice(&z[k + 5..k + 5 + n]);
            k += 5 + n;
            if last {
                return out;
            }
        }
    }

    /// The same pictures and sounds as Node's packs: each picture's rows and each sound's bytes hashed as Node's
    /// lab-senses.js makes them (sha256, first 16 hex letters; the PNG rows after Node's deflate is undone).
    #[test]
    fn packs_match_nodes() {
        let h = |b: &[u8]| crate::hash::sha256_hex(b)[..16].to_string();
        let pics: Vec<(String, String)> = picture_pack().iter().map(|x| (x.id.clone(), h(&pixels(&x.media)))).collect();
        let want = [
            ("colour-red", "6de80701f9e859ba"), ("colour-green", "e7cd1f9e1fc435b7"), ("colour-blue", "a4d3ef74b31095c6"), ("colour-yellow", "2ac2d2cf61ec5dfa"),
            ("count-2", "e3ca1dd35f8c5513"), ("count-3", "e6e8238eb0ef5df2"), ("count-5", "b314ba07f88374fd"), ("side-left", "a25511e6842c0a8a"),
            ("side-right", "fff5a932e74fdafa"), ("number-7", "092c044c7362c02f"), ("number-42", "2b12e1ff3e623843"), ("shape-circle", "442d49140ab3c029"),
            ("shape-triangle", "70919291293eb6d2"), ("two-colours", "c0b64a155f4e9563"),
        ];
        assert_eq!(pics, want.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>());
        let sounds: Vec<(String, String)> = sound_pack().iter().map(|x| (x.id.clone(), h(&x.media))).collect();
        let want = [("beeps-2", "9e95d3efd60a4c7a"), ("beeps-3", "e6c230b86535b069"), ("beeps-4", "fceb05e7e9bb321f"), ("pitch-up", "557cfc14e9c9813e"), ("pitch-down", "a50c2cdd816cb088"), ("silence", "20c51a2ccfac3b83")];
        assert_eq!(sounds, want.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>());
    }

    #[test]
    fn uploads_are_checked_for_what_they_are() {
        let png = crate::storybook::base64(&[0x89, 0x50, 0x4e, 0x47]);
        assert_eq!(clean_upload(Some(&json!(format!("data:image/png;base64,{png}"))), "sight").unwrap().unwrap()[0], 0x89);
        assert!(clean_upload(Some(&json!(png)), "hearing").is_err());
        assert!(clean_upload(Some(&json!("")), "sight").unwrap().is_none());
    }
}
