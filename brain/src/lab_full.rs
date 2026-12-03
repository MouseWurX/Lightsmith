// Bring in a full-size brain (lab-fullsize.js, with lab-split.js partsOf and joinParts): POST /api/lab/full/{look,
// get,stop,add}. The Lab's own ways start from a full-size file (F16 or BF16); this is the way in. A Hugging Face name
// or link is looked up (its public card), its full-size GGUF files listed with their sizes, and the one picked is
// downloaded into <models>/bob/lab/full-size and put on Bob's list as one of Your own brains. A file already here is
// added the same way; a link to a .gguf elsewhere works too. The person's HF_TOKEN goes only to huggingface.co.
//
// One download at a time; it isn't a Lab job, so a job can run meanwhile. Its state lives on the Lab (like the
// Diffusion page's), the download in a thread that holds the Lab weakly, and Stop throws the part away. A brain in
// parts is joined into one file with llama-gguf-split (the Lab's ways read one file).

use crate::js::{self, get, truthy};
use crate::lab_cut::Signal;
use crate::lab_pages::find_tool;
use crate::lab_senses::{get_file, hf_file_url, parse_source, source_words, total_of};
use crate::outside::Cut;
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const GB: f64 = 1e9;
/// MAX_FULL_GB: nothing bigger comes down.
const MAX_FULL_GB: f64 = 40.0;

fn round1(x: f64) -> f64 {
    js::round(x * 10.0) / 10.0
}

/// FULL_FILE: a full-size file by its name, /(^|[-_.])(f16|bf16|f32)([-_.]|\.gguf$)/i.
fn full_file(name: &str) -> bool {
    let low = name.to_lowercase();
    for kind in ["f16", "bf16", "f32"] {
        let mut from = 0;
        while let Some(i) = low[from..].find(kind) {
            let at = from + i;
            let before = at == 0 || matches!(low.as_bytes()[at - 1], b'-' | b'_' | b'.');
            let rest = &low[at + kind.len()..];
            let after = rest.starts_with(['-', '_', '.']) || rest == ".gguf";
            if before && after {
                return true;
            }
            from = at + 1;
        }
    }
    false
}

/// isFull: a .gguf, full-size by its name, and no picture reader.
fn is_full(name: &str) -> bool {
    let low = name.to_lowercase();
    low.ends_with(".gguf") && full_file(name) && !low.contains("mmproj")
}

/// safeName: the last part of a path, anything but word letters, dots, + and - as _, at most 120.
fn safe_name(f: &str) -> String {
    let last = f.rsplit('/').next().unwrap_or("");
    let mut out = String::new();
    let mut run = false;
    for c in last.chars() {
        if js::word(c) || matches!(c, '.' | '+' | '-') {
            out.push(c);
            run = false;
        } else if !run {
            out.push('_');
            run = true;
        }
    }
    js::slice(&out, 120)
}

/// new URL(u).pathname, as given (still percent-encoded).
fn pathname(u: &str) -> String {
    let rest = u.split_once("://").map_or(u, |(_, r)| r);
    let path = rest.find('/').map_or("/", |i| &rest[i..]);
    path.split(['?', '#']).next().unwrap_or("/").to_string()
}

/// decodeURIComponent, leaving what doesn't decode as it is (Node throws there; a URL already parsed decodes).
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = vec![];
    let mut i = 0;
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h * 16 + l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ---------------------------------------------------------------- a brain in parts (lab-split.js)

/// partsOf: the parts of a brain split as name-0000k-of-0000n.gguf, which of them are here and which aren't.
pub(crate) struct Parts {
    pub first: PathBuf,
    pub n: usize,
    pub stem: String,
    pub files: Vec<PathBuf>,
    pub have: Vec<PathBuf>,
    pub missing: Vec<PathBuf>,
}

/// PART: /^(.*)-(\d{5})-of-(\d{5})\.gguf$/i on a file name: its stem, its number and how many.
fn part_name(name: &str) -> Option<(String, String, String)> {
    let low = name.to_lowercase();
    if !low.ends_with(".gguf") || name.len() < 5 + 16 {
        return None;
    }
    let body = &name[..name.len() - 5];
    let (head, n) = body.split_at(body.len() - 5);
    let head = head.strip_suffix("-of-")?;
    if head.len() < 6 {
        return None;
    }
    let (stem, k) = head.split_at(head.len() - 5);
    let stem = stem.strip_suffix('-')?;
    let digits = |s: &str| s.len() == 5 && s.bytes().all(|c| c.is_ascii_digit());
    (digits(k) && digits(n)).then(|| (stem.to_string(), k.to_string(), n.to_string()))
}

pub(crate) fn parts_of(file: &Path) -> Option<Parts> {
    let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    let (stem, _, of) = part_name(&file.file_name()?.to_string_lossy())?;
    let n: usize = of.parse().ok()?;
    if !(2..=999).contains(&n) {
        return None;
    }
    let files: Vec<PathBuf> = (1..=n).map(|i| dir.join(format!("{stem}-{i:05}-of-{of}.gguf"))).collect();
    let have: Vec<PathBuf> = files.iter().filter(|f| js::exists(f)).cloned().collect();
    let missing = files.iter().filter(|f| !have.contains(f)).cloned().collect();
    Some(Parts { first: files[0].clone(), n, stem, files, have, missing })
}

fn base(p: &Path) -> String {
    crate::lab_run::base(p)
}

/// joinParts: the parts of `first` joined into one file in `out_dir`. Ok is { ok, file, gb, parts }; a refusal is
/// { ok: false, error, keepParts }. The parts are deleted only after a join that worked, and only with `drop_parts`.
pub(crate) fn join_parts(b: &Brain, first: &Path, out_dir: &Path, drop_parts: bool, stop: &Signal) -> Value {
    let no = |e: String| json!({ "ok": false, "error": e, "keepParts": true });
    let Some(p) = parts_of(first) else { return no("That isn't a brain in parts.".into()) };
    if !p.missing.is_empty() {
        return no(format!("{} of its {} parts aren't here ({} first). Every part has to be in the same folder.", p.missing.len(), p.n, base(&p.missing[0])));
    }
    let cfg = b.cfg();
    let (found, tool) = find_tool(&cfg, &b.machine, "split");
    if !found {
        return no(js::string_or_empty(crate::voice::tables()["labTools"]["split"].get("missing")));
    }
    let bytes: f64 = p.files.iter().map(|f| std::fs::metadata(f).map_or(0, |m| m.len()) as f64).sum();
    let _ = std::fs::create_dir_all(out_dir);
    if let Some(free) = (b.machine.disk_free)(out_dir).map(|x| x as f64) {
        if free < bytes + GB {
            return no(format!(
                "Joining needs about {} GB free next to the parts and there's {} GB. The parts are kept; the brain still runs from them.",
                js::num_text(round1(bytes / GB)),
                js::num_text(round1(free / GB))
            ));
        }
    }
    let out = out_dir.join(format!("{}.gguf", p.stem));
    if js::exists(&out) {
        return no(format!("{} is already there. Use that one, or move it away first.", base(&out)));
    }
    let args = vec!["--merge".to_string(), js::ps(&p.first), js::ps(&out)];
    let (code, err) = match crate::lab_challenge::run_tool_lines(&tool, &args, &crate::lab_run::child_env(b), stop, &|_| {}) {
        Ok((code, _, err)) => (code, err),
        Err(e) => (Some(-1), e),
    };
    let size = std::fs::metadata(&out).map_or(0.0, |m| m.len() as f64);
    // The joined file holds the same tensors with one header instead of n, so it's a little smaller than the parts.
    if code != Some(0) || size == 0.0 || size < bytes * 0.98 || size > bytes * 1.01 {
        let _ = std::fs::remove_file(&out);
        let e = err.trim();
        let why = if e.is_empty() { String::new() } else { format!(" ({})", js::slice(e.split('\n').next_back().unwrap_or("").trim_end_matches('\r'), 200)) };
        return no(if stop.aborted() { "Stopped. The parts are kept.".into() } else { format!("The join didn't work{why}. The parts are kept; the brain still runs from them.") });
    }
    if drop_parts {
        for f in &p.files {
            let _ = std::fs::remove_file(f);
        }
    }
    json!({ "ok": true, "file": js::ps(&out), "gb": js::num(round1(size / GB)), "parts": p.n })
}

// ---------------------------------------------------------------- look

fn fits(gb: f64) -> String {
    let most = crate::lab_home::PLAY_MAX_GB;
    if gb <= most {
        format!("Fits the Lab's ways (up to {} GB).", js::num_text(most))
    } else if gb <= MAX_FULL_GB {
        format!("Too big for the Lab's ways (they stop at {} GB); it would only run, not be worked on.", js::num_text(most))
    } else {
        "Too big to bring in.".into()
    }
}

const NOT_FULL: &str = "Its name doesn't say F16 or BF16. If it's a running file (Q4 and friends), the Lab's ways won't start from it.";

/// lookFullSize: a source looked up without downloading it.
pub fn look_full_size(b: &Brain, input: &str, token: &str) -> Value {
    let no = |e: &str| json!({ "ok": false, "error": e });
    let src = match parse_source(input) {
        Ok(Some(s)) => s,
        Ok(None) => return no("Say where the brain is: a Hugging Face name (owner/name) or link, a link to a .gguf file, or the path of a .gguf file on this replicant matrix."),
        Err(e) => return no(&e),
    };
    match src["kind"].as_str() {
        Some("file") => {
            let seen = match crate::models::inspect_own(&js::string(src.get("path"))) {
                Ok(s) => s,
                Err(e) => return no(&e),
            };
            let file = js::string(seen.get("file"));
            let full = is_full(&file);
            let warn = if full { "" } else { NOT_FULL };
            if let Some(pp) = parts_of(Path::new(&file)) {
                let gb = round1(pp.have.iter().map(|f| std::fs::metadata(f).map_or(0, |m| m.len()) as f64).sum::<f64>() / GB);
                let note = if pp.missing.is_empty() {
                    format!("{} parts. Add joins them into one file in the Lab's full-size folder (about {} GB more on disk); your parts stay where they are.", pp.n, js::num_text(gb))
                } else {
                    format!("{} of its {} parts aren't in that folder. Put them all together first.", pp.missing.len(), pp.n)
                };
                let name = js::string(seen.get("name"));
                let name = match part_tail(&name) {
                    Some(i) => name[..i].to_string(),
                    None => name,
                };
                return json!({
                    "ok": true, "kind": "file", "name": name, "path": file, "license": "",
                    "files": [{ "file": base(&pp.first), "gb": js::num(gb), "fits": fits(gb), "full": full, "parts": pp.n, "note": note }], "warn": warn,
                });
            }
            let gb = js::number(seen.get("sizeGB"));
            json!({ "ok": true, "kind": "file", "name": seen["name"], "path": file, "license": "", "files": [{ "file": base(Path::new(&file)), "gb": seen["sizeGB"], "fits": fits(gb), "full": full }], "warn": warn })
        }
        Some("link") => {
            let url = js::string(src.get("url"));
            let res = match get_file(b, &url, "", &[("range".into(), "bytes=0-0".into())], &Cut::new()) {
                Ok(r) => r,
                Err(e) => return no(&e),
            };
            let gb = round1(total_of(&res) / GB);
            drop(res);
            let file = safe_name(&pathname(&url));
            let full = is_full(&file);
            let name = if file.to_lowercase().ends_with(".gguf") { file[..file.len() - 5].to_string() } else { file.clone() };
            json!({
                "ok": true, "kind": "link", "name": name, "url": url, "license": "", "files": [{ "file": file, "gb": js::num(gb), "fits": fits(gb), "full": full }],
                "warn": if full { "" } else { "Its name doesn't say F16 or BF16. If it's a running file, the Lab's ways won't start from it." },
            })
        }
        _ => look_hf(b, &src, token),
    }
}

/// /-\d{5}-of-\d{5}$/i at the end of a name: where it starts.
fn part_tail(name: &str) -> Option<usize> {
    let b = name.as_bytes();
    if b.len() < 15 {
        return None;
    }
    let at = b.len() - 15;
    let t = &name[at..];
    let d = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
    (t.starts_with('-') && d(&t[1..6]) && t[6..10].eq_ignore_ascii_case("-of-") && d(&t[10..])).then_some(at)
}

fn look_hf(b: &Brain, src: &Value, token: &str) -> Value {
    let no = |e: String| json!({ "ok": false, "error": e });
    let repo = js::string(src.get("repo"));
    let rev = js::string_or_empty(src.get("revision"));
    let api = format!("https://huggingface.co/api/models/{repo}{}?blobs=true", if rev.is_empty() { String::new() } else { format!("/revision/{}", crate::lab_hf::encode_uri_component(&rev)) });
    let h: Vec<(String, String)> = if token.is_empty() { vec![] } else { vec![("authorization".into(), format!("Bearer {token}"))] };
    // redirect: 'error': a move is as good as no answer.
    let mut res = match b.fetch.open("GET", &api, &h, &Cut::new()) {
        Ok(r) if !(300..400).contains(&r.status) => r,
        _ => return no("Hugging Face couldn't be reached from this replicant matrix.".into()),
    };
    match res.status {
        401 | 403 => {
            return no(if token.is_empty() { "This one is private or gated. Put your own HF_TOKEN in the environment Bob starts from, then try again." } else { "Hugging Face says your token can't open this one. If it's gated, accept its terms on its page first." }.into())
        }
        404 => return no(format!("Hugging Face has no model called {repo}.")),
        s if !(200..300).contains(&s) => return no(format!("Hugging Face answered {s}. Try again later.")),
        _ => {}
    }
    let mut text = String::new();
    let j: Value = match res.body.read_to_string(&mut text).ok().and_then(|_| serde_json::from_str(&text).ok()) {
        Some(j) => j,
        None => return no("Hugging Face sent something the Lab couldn't read.".into()),
    };
    let card = j.get("cardData").filter(|c| truthy(Some(c))).cloned().unwrap_or(json!({}));
    let lic = match card.get("license") {
        Some(Value::Array(a)) => js::string(a.first()),
        l if truthy(l) => js::string(l),
        _ => j["tags"].as_array().into_iter().flatten().filter_map(Value::as_str).find(|t| t.starts_with("license:")).map(|t| t[8..].to_string()).unwrap_or_default(),
    };
    let license = js::slice(&lic, 60);
    let sib: Vec<(String, f64)> = j["siblings"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| {
            let f = x.get("rfilename").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
            let n = js::number(x.get("size"));
            (f, if n.is_nan() { 0.0 } else { n })
        })
        .filter(|x| !x.0.is_empty())
        .collect();
    let ggufs: Vec<&(String, f64)> = sib.iter().filter(|x| x.0.to_lowercase().ends_with(".gguf")).collect();
    let full: Vec<&&(String, f64)> = ggufs.iter().filter(|x| is_full(&x.0)).collect();
    let mut files = vec![];
    for f in &full {
        if let Some((stem, k, _)) = part_name(&f.0) {
            if k != "00001" {
                continue;
            }
            let parts: Vec<&&&(String, f64)> = full.iter().filter(|x| x.0.starts_with(&format!("{stem}-")) && of_tail(&x.0)).collect();
            let gb = round1(parts.iter().map(|x| x.1).sum::<f64>() / GB);
            files.push(json!({ "file": f.0, "gb": js::num(gb), "fits": fits(gb), "full": true, "parts": parts.len(), "note": format!("{} parts; the Lab fetches them all and joins them into one file.", parts.len()) }));
            continue;
        }
        let gb = round1(f.1 / GB);
        files.push(json!({ "file": f.0, "gb": js::num(gb), "fits": fits(gb), "full": true }));
    }
    let want = js::string_or_empty(src.get("file"));
    if !want.is_empty() && !files.iter().any(|x| x["file"] == want.as_str()) {
        return no(format!("{repo} has no full-size file called {want}."));
    }
    let known = !license.is_empty() && license != "unknown";
    let running = ggufs.iter().filter(|x| !is_full(&x.0) && !x.0.to_lowercase().contains("mmproj")).count();
    let mut out = json!({
        "ok": true, "kind": "hf", "repo": repo, "revision": rev, "name": repo.split('/').nth(1).unwrap_or(""), "license": license, "licenseKnown": known,
        "gated": truthy(j.get("gated")), "files": files, "running": running,
    });
    if files_empty(&out) {
        out["warn"] = json!(if !ggufs.is_empty() {
            format!("{repo} has only running files (Q4 and friends), no F16 or BF16. Try the maker's own repo, or one whose name ends -GGUF with BF16 in its list.")
        } else if sib.iter().any(|x| x.0.to_lowercase().ends_with(".safetensors")) {
            format!("{repo} has safetensors weights, not GGUF files. The Lab can't convert those here yet; look for a -GGUF repo of the same brain.")
        } else {
            format!("{repo} has no GGUF files.")
        });
    }
    if !known {
        out["note"] = json!("No licence on its card, so there's no clear right to share what you make from it: keep it private.");
    }
    out
}

fn files_empty(v: &Value) -> bool {
    v["files"].as_array().is_none_or(Vec::is_empty)
}

/// /-of-\d{5}\.gguf$/i.
fn of_tail(f: &str) -> bool {
    f.len() >= 14 && {
        let t = &f[f.len() - 14..];
        t[..4].eq_ignore_ascii_case("-of-") && t[4..9].bytes().all(|c| c.is_ascii_digit()) && t[9..].eq_ignore_ascii_case(".gguf")
    }
}

// ---------------------------------------------------------------- the download

/// The download now (Node's cur) and the last one (last).
#[derive(Clone)]
pub(crate) struct Down {
    gen: u64,
    name: Value,
    file: String,
    done: f64,
    total: f64,
    state: &'static str,
    error: String,
    note: String,
    added: Value,
    part: usize,
    parts: usize,
    stop: Signal,
    cut: Arc<Cut>,
}

#[derive(Default)]
pub(crate) struct Slot {
    cur: Option<Down>,
    last: Option<Down>,
    gen: u64,
}

fn view_of(c: Option<&Down>) -> Value {
    let Some(c) = c else { return Value::Null };
    json!({
        "name": c.name, "file": c.file, "done": js::num(c.done), "total": js::num(c.total), "state": c.state, "error": c.error, "note": c.note,
        "gb": js::num(round1(c.total / GB)), "doneGB": js::num(round1(c.done / GB)), "added": c.added, "part": c.part, "parts": c.parts,
    })
}

/// FullSize.view.
pub(crate) fn view(b: &Brain) -> Value {
    b.lab.full(|s| view_of(s.cur.as_ref().or(s.last.as_ref())))
}

fn tell(b: &Brain) {
    let v = view(b);
    b.lab.broadcast(b, json!({ "type": "lab-full", "full": v }));
}

/// fetchTo: one file to `dest` through a .part, picking up a .part left from before (a Range request).
fn fetch_to(b: &Brain, url: &str, dest: &Path, token: &str, stop: &Signal, cut: &Arc<Cut>, on_progress: &mut dyn FnMut(f64) -> bool) -> Result<f64, String> {
    let part = PathBuf::from(format!("{}.part", dest.display()));
    let mut have = std::fs::metadata(&part).map_or(0, |m| m.len()) as f64;
    let range = |n: f64| vec![("range".to_string(), format!("bytes={n}-"))];
    let mut res = get_file(b, url, token, &if have > 0.0 { range(have) } else { vec![] }, cut)?;
    if have > 0.0 && res.status != 206 {
        // The server starts over, so do we.
        have = 0.0;
        let _ = std::fs::remove_file(&part);
    }
    if have > 0.0 && res.status == 206 && !content_range_ok(res.header("content-range").unwrap_or("")) {
        have = 0.0;
        let _ = std::fs::remove_file(&part);
        res = get_file(b, url, token, &[], cut)?;
    }
    let mut out = std::fs::OpenOptions::new().create(true).write(true).append(have > 0.0).truncate(have == 0.0).open(&part).map_err(|e| e.to_string())?;
    let mut got = have;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        if stop.aborted() {
            return Err("Stopped.".into());
        }
        let n = res.body.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        got += n as f64;
        if got > MAX_FULL_GB * GB {
            return Err("That file is bigger than it said, so the Lab stopped.".into());
        }
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        if !on_progress(got) {
            return Err("Stopped.".into());
        }
    }
    drop(out);
    std::fs::rename(&part, dest).map_err(|e| e.to_string())?;
    Ok(got)
}

/// /^bytes \d+-/.
fn content_range_ok(cr: &str) -> bool {
    cr.strip_prefix("bytes ").is_some_and(|r| {
        let d = r.bytes().take_while(u8::is_ascii_digit).count();
        d > 0 && r[d..].starts_with('-')
    })
}

/// FullSize.start: a download (Hugging Face or a link), answered at once with its view; a file here is added.
fn start(b: &Brain, input: &str, file: &str) -> Result<Value, String> {
    if let Some(name) = b.lab.full(|s| s.cur.as_ref().map(|c| js::string(Some(&c.name)))) {
        return Err(format!("{name} is still coming down. Stop it first, or wait."));
    }
    let cfg = b.cfg();
    let token = crate::lab_hf::key_value(b, &cfg, "HF_TOKEN");
    let look = look_full_size(b, input, &token);
    if look["ok"] != true {
        return Err(js::string(look.get("error")));
    }
    if look["kind"] == "file" {
        return add_file(b, &js::string(look.get("path")), &js::string(look.get("name")));
    }
    let files = look["files"].as_array().cloned().unwrap_or_default();
    let pick = files.iter().find(|x| x["file"] == file).cloned().or_else(|| (files.len() == 1).then(|| files[0].clone()));
    let Some(pick) = pick else {
        return Err(if !files.is_empty() {
            "Pick one of its files first.".into()
        } else {
            Some(js::string_or_empty(look.get("warn"))).filter(|w| !w.is_empty()).unwrap_or_else(|| "There's no full-size file there.".into())
        });
    };
    let gb = js::number(pick.get("gb"));
    let pf = js::string(pick.get("file"));
    if gb > MAX_FULL_GB {
        return Err(format!("{pf} is {} GB, too big to bring in.", js::num_text(gb)));
    }
    let dir = crate::lab::lab_models_dir(&cfg).join("full-size");
    let _ = std::fs::create_dir_all(&dir);
    if let Some(free) = (b.machine.disk_free)(&dir).map(|x| js::round(x as f64 / GB)) {
        if free < gb + 2.0 {
            return Err(format!("{pf} needs about {} GB and there's {} GB free. Free some space first.", js::num_text(gb), js::num_text(free)));
        }
    }
    let hf = look["kind"] == "hf";
    let at = |f: String| json!({ "repo": look["repo"], "revision": look["revision"], "file": f });
    let urls: Vec<String> = if !hf {
        vec![js::string(look.get("url"))]
    } else if let Some(n) = pick.get("parts").and_then(Value::as_u64).filter(|n| *n > 0) {
        (1..=n).map(|i| hf_file_url(&at(pf.replacen("-00001-of-", &format!("-{i:05}-of-"), 1)))).collect()
    } else {
        vec![hf_file_url(&at(pf.clone()))]
    };
    let dests: Vec<PathBuf> = urls.iter().map(|u| dir.join(safe_name(&decode(&pathname(u))))).collect();
    if let Some(have) = dests.iter().find(|d| js::exists(d)) {
        return Err(format!("{} is already in the Lab's full-size folder. Add it from there instead (paste its path).", base(have)));
    }
    let src = parse_source(input).ok().flatten().unwrap_or(Value::Null);
    let place = if hf { format!("{} on Hugging Face", js::string(look.get("repo"))) } else { source_words(&src) };
    let license = js::string_or_empty(look.get("license"));
    let (stop, cut) = (Signal::default(), Cut::new());
    let gen = b.lab.full(|s| {
        s.gen += 1;
        s.cur = Some(Down {
            gen: s.gen, name: look["name"].clone(), file: pf.clone(), done: 0.0, total: js::round(gb * GB), state: "downloading", error: String::new(), note: String::new(),
            added: Value::Null, part: 1, parts: urls.len(), stop: stop.clone(), cut: cut.clone(),
        });
        s.gen
    });
    tell(b);
    // The thread's own brain, without the Lab: it holds the Lab weakly, so a Lab that goes ends the download.
    let lab = b.lab.downgrade();
    let mut t = b.twin();
    t.lab = crate::lab_run::Lab::default();
    let token = if hf { token } else { String::new() };
    let name = js::string(look.get("name"));
    std::thread::spawn(move || {
        let with = |f: &mut dyn FnMut(&mut Down)| -> bool {
            let Some(l) = lab.upgrade() else { return false };
            l.full(|s| {
                if let Some(c) = s.cur.as_mut().filter(|c| c.gen == gen) {
                    f(c);
                }
            });
            true
        };
        let send = || {
            if let Some(l) = lab.upgrade() {
                let v = l.full(|s| view_of(s.cur.as_ref().or(s.last.as_ref())));
                l.broadcast(&t, json!({ "type": "lab-full", "full": v }));
            }
        };
        let r = (|| -> Result<Value, String> {
            let mut got = 0.0;
            let mut last: Option<Instant> = None;
            for (i, u) in urls.iter().enumerate() {
                with(&mut |c| c.part = i + 1);
                let bytes = fetch_to(&t, u, &dests[i], &token, &stop, &cut, &mut |n| {
                    let alive = with(&mut |c| c.done = got + n);
                    if last.is_none_or(|l| l.elapsed() > Duration::from_millis(1500)) {
                        last = Some(Instant::now());
                        send();
                    }
                    alive
                })?;
                got += bytes;
            }
            with(&mut |c| {
                c.done = got;
                if c.total == 0.0 {
                    c.total = got;
                }
            });
            // In parts: joined into one file, then the parts go. If the join can't happen, the first part goes on
            // the list: the brain runs from its parts as they are.
            let mut first = js::ps(&dests[0]);
            if dests.len() > 1 {
                with(&mut |c| c.state = "joining");
                send();
                let j = join_parts(&t, &dests[0], dests[0].parent().unwrap_or(Path::new(".")), true, &stop);
                if j["ok"] == true {
                    first = js::string(j.get("file"));
                } else {
                    let e = js::string(j.get("error"));
                    with(&mut |c| c.note = e.clone());
                }
            }
            add(&t, &first, &name, &license, &place)
        })();
        let Some(l) = lab.upgrade() else { return };
        match r {
            Ok(added) => {
                l.full(|s| {
                    if let Some(c) = s.cur.as_mut().filter(|c| c.gen == gen) {
                        c.added = added["added"].clone();
                        c.state = "done";
                    }
                });
            }
            Err(e) => {
                for d in &dests {
                    let _ = std::fs::remove_file(format!("{}.part", d.display()));
                }
                let stopped = stop.aborted();
                if stopped {
                    for d in &dests {
                        let _ = std::fs::remove_file(d);
                    }
                }
                l.full(|s| {
                    if let Some(c) = s.cur.as_mut().filter(|c| c.gen == gen) {
                        if stopped {
                            c.state = "stopped";
                            c.error = "Stopped. The part that came down was thrown away.".into();
                        } else {
                            c.state = "failed";
                            c.error = js::slice(&e, 300);
                        }
                    }
                });
            }
        }
        l.full(|s| {
            if let Some(c) = s.cur.take_if(|c| c.gen == gen) {
                s.last = Some(c);
            }
        });
        drop(l);
        send();
    });
    Ok(view(b))
}

/// FullSize.stop.
fn stop(b: &Brain) -> bool {
    b.lab.full(|s| match &s.cur {
        Some(c) => {
            c.stop.abort();
            c.cut.cut();
            true
        }
        None => false,
    })
}

/// FullSize.addFile: one part of a brain in parts is joined into the Lab's full-size folder first (the parts stay);
/// if the join can't happen, the first part goes on the list as it is.
fn add_file(b: &Brain, file: &str, name: &str) -> Result<Value, String> {
    let Some(pp) = parts_of(Path::new(file)) else { return add(b, file, name, "", "") };
    let dir = crate::lab::lab_models_dir(&b.cfg()).join("full-size");
    let j = join_parts(b, &pp.first, &dir, false, &Signal::default());
    let mut out = if j["ok"] == true { add(b, &js::string(j.get("file")), name, "", "")? } else { add(b, &js::ps(&pp.first), name, "", "")? };
    let o = out.as_object_mut().unwrap();
    if j["ok"] == true {
        o.insert("joined".into(), j["parts"].clone());
    } else {
        o.insert("note".into(), j["error"].clone());
    }
    Ok(out)
}

/// FullSize.add: a file on Bob's list as one of Your own brains, with a note of where it came from beside it.
fn add(b: &Brain, file: &str, name: &str, license: &str, place: &str) -> Result<Value, String> {
    let seen = crate::models::inspect_own(file)?;
    let cfg = b.cfg();
    let seen_file = js::string(seen.get("file"));
    let list = crate::config::clean_own_models(cfg.get("ownModels"));
    if let Some(had) = list.iter().find(|o| js::string(o.get("gguf")).to_lowercase() == seen_file.to_lowercase()) {
        return Ok(json!({ "added": had, "already": true }));
    }
    let nm = js::trim(name);
    let nm = if nm.is_empty() { js::string(seen.get("name")) } else { nm.to_string() };
    let mut all = list.clone();
    all.push(json!({ "id": crate::models::own_id(&nm, &list), "name": nm, "gguf": seen_file }));
    let next = crate::config::clean_own_models(Some(&Value::Array(all)));
    if next.len() == list.len() {
        return Err("Bob couldn't add that one (the list is full, or the name is empty).".into());
    }
    crate::config::Settings::open(&b.home, &b.machine).save(&json!({ "ownModels": next })).map_err(|e| e.to_string())?;
    let note = json!({ "file": seen_file, "name": nm, "license": license, "where": place, "when": js::iso_time(js::now_ms()) });
    let stem = if seen_file.to_lowercase().ends_with(".gguf") { &seen_file[..seen_file.len() - 5] } else { seen_file.as_str() };
    let _ = std::fs::write(format!("{stem}.from.json"), serde_json::to_string_pretty(&note).unwrap_or_default().replace("\n  ", "\n "));
    Ok(json!({ "added": next[next.len() - 1], "already": false, "sizeGB": seen["sizeGB"], "arch": seen["arch"] }))
}

/// fullSizeRoute: Look from anywhere (the path left out away from this computer); the rest only here.
pub fn post(b: &Brain, c: &Call) -> Reply {
    let body = crate::lab_jobs::body(c);
    if !crate::lab::lab_on(&b.cfg()) {
        return Reply::err(403, "The Computer Science Lab is off.");
    }
    let s = |k: &str| js::string_or_empty(get(&body, k));
    if c.path == "/api/lab/full/look" {
        let token = crate::lab_hf::key_value(b, &b.cfg(), "HF_TOKEN");
        let mut v = look_full_size(b, &s("input"), &token);
        if !c.local {
            if let Some(o) = v.as_object_mut() {
                o.shift_remove("path");
            }
        }
        return Reply::ok(v);
    }
    if !c.local {
        return Reply::err(403, "Brains are brought in on this replicant matrix itself, not from the phone.");
    }
    let r = match c.path.as_str() {
        "/api/lab/full/get" => start(b, &s("input"), &s("file")),
        "/api/lab/full/stop" => Ok(json!({ "stopped": stop(b) })),
        _ => add_file(b, &s("file"), &s("name")),
    };
    match r {
        Ok(v) => Reply::ok(v),
        Err(e) => Reply::err(400, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_read_as_node_reads_them() {
        for (n, want) in [("m-F16.gguf", true), ("m.bf16.gguf", true), ("m_f32-x.gguf", true), ("mf16.gguf", false), ("m-f16x.gguf", false), ("mmproj-f16.gguf", false), ("m-Q4_K_M.gguf", false), ("m-f16.bin", false)] {
            assert_eq!(is_full(n), want, "{n}");
        }
        assert_eq!(part_name("Big-BF16-00001-of-00003.gguf"), Some(("Big-BF16".into(), "00001".into(), "00003".into())));
        assert_eq!(part_name("x-0001-of-00003.gguf"), None);
        assert_eq!(part_tail("Big-00002-of-00003"), Some(3));
        assert!(of_tail("a-00001-OF-00002.GGUF") && !of_tail("a-00001-of-0002.gguf"));
        assert_eq!(safe_name("/a/b/My File (1)%20x.gguf"), "My_File_1_20x.gguf");
        assert_eq!(pathname("https://h.example/a/b%20c.gguf?x=1#y"), "/a/b%20c.gguf");
        assert_eq!(decode("/a/b%20c.gguf"), "/a/b c.gguf");
        assert!(content_range_ok("bytes 10-20/30") && !content_range_ok("bytes */30"));
    }

    #[test]
    fn own_ids_as_node_makes_them() {
        let list = vec![json!({ "id": "own-my-brain" })];
        assert_eq!(crate::models::own_id("My  Brain!", &list), "own-my-brain-2");
        assert_eq!(crate::models::own_id("", &[]), "own-brain");
        assert_eq!(crate::models::own_id("---", &[]), "own-brain");
        assert_eq!(crate::models::own_id("Qwen3.6 35B-A3B BF16 from the maker", &[]), "own-qwen3-6-35b-a3b-bf16-from-the-");
    }
}
