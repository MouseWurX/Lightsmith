// Rented jobs (Bob's src/lab-rent.js, src/rent-choices.js and model-lab/forge/rent-job.mjs): one rented RunPod GPU for
// one job, checked first, watched, and deleted at the end. Three kinds:
//   quants  smaller files of a full-size Hugging Face model, each put on Hugging Face and checked there
//   cut     the experts a mixture-of-experts model uses least taken out, smaller files made, then a wait for the user's
//           pick: download here, upload, or both
//   chat    a model on a GPU that holds all of it, answering in the Lab; good answers saved as lessons, bad ones as tests
// This file holds the job, its checks, what the GPU is sent and the routes; lab_rent_run.rs rents, watches and deletes.
//
// Rules kept here:
// - Money: off until "Allow the Lab to rent GPUs" (labForgeStart, the Forge's own switch) is on; every job has its own
//   limit in dollars; the press on Rent is the go for that job; every check runs again before anything is rented; $10
//   stays free on the RunPod account; one rented job at a time. A month limit set in Settings, Rented GPUs, holds too.
// - The GPU is deleted at the limit, at the end, on Stop, when it never answers or stops answering, and when a chat sits
//   unused. Its own command also deletes it, in case this computer is off (`pod_cmd`).
// - Keys go to RunPod and Hugging Face on curl's standard input (Fetch::send_web) and are never written, shown or
//   logged. The Hugging Face key also goes to the rented GPU, which downloads and uploads with it; the page says so. The
//   secret that lets this computer talk to the GPU is made for each job and removed with it.
//
// Differences from Bob, on purpose: Bob's watcher was a separate Node process; here it is a thread, and a job still
// running when Lightsmith opens again is picked up where it was. Bob's GPU was only deleted by the PC. The importance
// matrix also works for a model bigger than the GPU. $10 stays free, not $20 (owner, 7 Dec 2026).

use crate::js::{self, get, truthy};
use crate::lab::{lab_dir, lab_on, lesson_sets};
use crate::lab_hf::{encode_uri_component, get_follow};
use crate::outside::{Cut, Fetch};
use crate::rental_run::ask;
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(crate) const RUNPOD: &str = "https://api.runpod.io/v2";
pub(crate) const HF: &str = "https://huggingface.co";
const IMAGE: &str = "runpod/pytorch:2.8.0-py3.11-cuda12.8.1-cudnn-devel-ubuntu22.04";
/// What stays free on the RunPod account (owner, 7 Dec 2026).
const FLOOR: f64 = 10.0;
/// A management call's limit (none of these is a model server).
pub(crate) const CALL: Duration = Duration::from_secs(60);
const SPEND: [u32; 4] = [2, 5, 20, 50];
/// The sizes on offer and their bits for each weight, for the estimate.
const LEVELS: [(&str, f64); 7] = [("Q8_0", 8.5), ("Q6_K", 6.6), ("Q5_K_M", 5.7), ("Q4_K_M", 4.9), ("IQ4_XS", 4.3), ("Q3_K_M", 3.9), ("Q2_K", 3.0)];
const CONTEXTS: [u64; 7] = [4096, 8192, 16384, 32768, 65536, 131072, 262144];

/// A GPU on offer. The price is only shown before Check, which reads the live one.
struct Gpu {
    id: &'static str,
    name: &'static str,
    gb: f64,
    price: f64,
}

const GPUS: [Gpu; 4] = [
    Gpu { id: "NVIDIA RTX A5000", name: "RTX A5000, 24 GB", gb: 24.0, price: 0.27 },
    Gpu { id: "NVIDIA RTX A6000", name: "RTX A6000, 48 GB", gb: 48.0, price: 0.49 },
    Gpu { id: "NVIDIA L40S", name: "L40S, 48 GB", gb: 48.0, price: 0.86 },
    Gpu { id: "NVIDIA H100 80GB HBM3", name: "H100, 80 GB", gb: 80.0, price: 2.69 },
];

fn gpu(id: &str) -> Option<&'static Gpu> {
    GPUS.iter().find(|g| g.id == id)
}

fn text(v: &Value, path: &str) -> String {
    js::trim(&js::string_or_empty(v.pointer(path))).to_string()
}

fn count(v: Option<&Value>, lo: f64, hi: f64, usual: f64) -> f64 {
    let n = js::number(v).floor();
    if n.is_finite() && n != 0.0 { n.clamp(lo, hi) } else { usual }
}

fn cents(x: f64) -> f64 {
    js::round(x * 100.0) / 100.0
}

fn tenth(x: f64) -> f64 {
    js::round(x * 10.0) / 10.0
}

/// A file or folder name: letters, digits, dot, dash and underscore, 60 at most.
fn plain_name(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let c = if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-') { c } else { '-' };
        if !(c == '-' && out.ends_with('-')) {
            out.push(c);
        }
    }
    out.trim_matches(|c| c == '-' || c == '.').chars().take(60).collect()
}

/// Owner/Name on Hugging Face.
fn repo_ok(s: &str) -> bool {
    let ok = |p: &str| !p.is_empty() && p.len() <= 96 && p.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'));
    s.split_once('/').is_some_and(|(a, b)| ok(a) && ok(b) && a.starts_with(|c: char| c.is_ascii_alphanumeric()) && b != "." && b != "..")
}

fn revision_of(j: &Value) -> String {
    let r = text(j, "/source/revision");
    let ok = !r.is_empty() && r.len() <= 100 && !r.starts_with('-') && !r.contains("..") && r.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '/'));
    if ok { r } else { "main".into() }
}

/// The job as it is run: only known fields, each in its range.
pub fn clean_job(j: &Value) -> Value {
    let kind = match j["kind"].as_str() {
        Some("cut") => "cut",
        Some("chat") => "chat",
        _ => "quants",
    };
    let gpus: Vec<&str> = j["cards"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|c| gpu(c).is_some()).collect();
    let cap = js::number(j.get("cap_usd"));
    let mut out = json!({ "kind": kind, "source": { "repo": text(j, "/source/repo"), "revision": revision_of(j) }, "cards": gpus, "cap_usd": js::num(if cap.is_finite() { cents(cap) } else { 0.0 }), "lamplight": "lamplight" });
    if kind == "chat" {
        let file = text(j, "/source/file");
        let ok = file.len() <= 200 && file.to_ascii_lowercase().ends_with(".gguf") && !file.contains("..") && !file.starts_with('-') && file.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '/'));
        out["source"]["file"] = json!(if ok { file.clone() } else { String::new() });
        let stem = file.rsplit('/').next().unwrap_or("").trim_end_matches(".gguf").split("-00001-of-").next().unwrap_or("").to_string();
        let name = text(j, "/name");
        out["name"] = json!(plain_name(if name.is_empty() { &stem } else { &name }));
        let ctx = j["ctx"].as_u64().filter(|c| CONTEXTS.contains(c)).unwrap_or(32768);
        out["ctx"] = json!(ctx);
        out["idle_min"] = js::num(count(j.get("idle_min"), 5.0, 120.0, 15.0));
        out["guess"] = json!(j["guess"] != json!(false));
        let set = plain_name(&text(j, "/lesson_set")).replace('.', "-");
        out["lesson_set"] = json!(if set.is_empty() { "rental-chat".to_string() } else { set.chars().take(40).collect() });
        return out;
    }
    out["name"] = json!(plain_name(&text(j, "/name")));
    out["upload"] = json!({ "repo": text(j, "/upload/repo") });
    let wanted: Vec<&str> = j["levels"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    out["levels"] = json!(LEVELS.iter().map(|l| l.0).filter(|l| wanted.contains(l)).collect::<Vec<_>>());
    out["imatrix"] = json!(j["imatrix"] != json!(false));
    out["keep_full"] = json!(j["keep_full"] == json!(true));
    if kind == "cut" {
        let on = j.pointer("/cut/count_on").and_then(Value::as_str).filter(|x| ["general", "lessons", "file"].contains(x)).unwrap_or("general");
        out["cut"] = json!({ "keep": js::num(count(j.pointer("/cut/keep"), 0.0, 100000.0, 0.0)), "count_on": on });
        out["wait_min"] = js::num(count(j.get("wait_min"), 10.0, 240.0, 60.0));
    }
    out
}

/// Hours, disk and dollars, worked out from the sizes. Unproven in our lab, as we have yet to test.
fn estimate(job: &Value, source: f64, price: f64, experts: f64) -> Value {
    let whole = source * 1.02;
    let cut = job["kind"] == "cut";
    // A cut keeps the part that isn't experts (about a tenth) and its share of the rest.
    let keep = js::number(job.pointer("/cut/keep"));
    let share = if cut && experts > 0.0 && keep > 0.0 { 0.1 + 0.9 * (keep / experts) } else { 1.0 };
    let full = whole * share;
    let sizes: Vec<f64> = LEVELS.iter().filter(|l| job["levels"].as_array().is_some_and(|a| a.contains(&json!(l.0)))).map(|l| full * l.1 / 16.0).collect();
    let all: f64 = sizes.iter().sum();
    let keep_full = job["keep_full"] == json!(true);
    let mut secs = 900.0 + source / 150e6 + whole / 250e6;
    if cut {
        secs += if job.pointer("/cut/count_on") == Some(&json!("file")) { 0.0 } else { (whole / 1e9 * 60.0).max(900.0) };
        secs += whole / 200e6 + js::number(job.get("wait_min")) * 60.0;
    }
    if job["imatrix"] == json!(true) {
        secs += (full / 1e9 * 40.0).max(600.0);
    }
    secs += sizes.iter().map(|b| full / 200e6 + b / 60e6).sum::<f64>() + if keep_full { full / 60e6 } else { 0.0 };
    let hours = tenth(secs / 3600.0);
    let room = if cut { full + all } else { sizes.iter().cloned().fold(0.0, f64::max) };
    let disk = ((source + whole + room) / 1e9 * 1.15 + 20.0).ceil();
    json!({ "hours": js::num(hours), "usd": js::num(cents(hours * price)), "diskGB": js::num(disk), "sendGB": js::num(tenth((all + if keep_full { full } else { 0.0 }) / 1e9)) })
}

/// GPU memory a chat needs: the file, the chat's memory (about 1 GB for 16K tokens) and some room.
fn chat_gb(bytes: f64, ctx: f64) -> f64 {
    tenth(bytes / 1e9 * 1.04 + ctx / 16384.0 + 1.5)
}

// ---------------------------------------------------------------- Hugging Face and RunPod

/// The two keys. Never printed: this has no Debug.
#[derive(Clone, Default)]
pub(crate) struct Keys {
    pub runpod: String,
    pub hf: String,
}

pub(crate) fn keys(b: &Brain, cfg: &Value) -> Keys {
    Keys { runpod: crate::rooms::rent_key(cfg, &b.machine, &b.locked_box(), "RUNPOD_API_KEY"), hf: crate::lab_hf::key_value(b, cfg, "HF_TOKEN") }
}

/// A service's words with the keys taken out, one line, short.
pub(crate) fn scrub(t: &str, k: &Keys) -> String {
    let mut t = t.to_string();
    for key in [&k.runpod, &k.hf] {
        if key.len() >= 8 {
            t = t.replace(key.as_str(), "[key]");
        }
    }
    js::slice(js::trim(&js::squash_space(&t)), 200)
}

fn bearer(key: &str) -> Vec<(String, String)> {
    let mut h = vec![("Content-Type".to_string(), "application/json".to_string())];
    if !key.is_empty() {
        h.push(("Authorization".into(), format!("Bearer {key}")));
    }
    h
}

/// GET from Hugging Face, redirects followed: (status, body); status 0 when it gave no answer.
fn hf_get(fetch: &dyn Fetch, path: &str, key: &str) -> (u16, String) {
    let Ok(mut o) = get_follow(fetch, &format!("{HF}{path}"), key, &Cut::new()) else { return (0, String::new()) };
    let mut t = Vec::new();
    match o.body.read_to_end(&mut t) {
        Ok(_) => (o.status, String::from_utf8_lossy(&t).into_owned()),
        Err(_) => (0, String::new()),
    }
}

/// A repo's files with their sizes, and whether it is gated. Err is the status (0: no answer).
pub(crate) fn hf_files(fetch: &dyn Fetch, repo: &str, revision: &str, key: &str) -> Result<(Vec<(String, f64)>, bool), u16> {
    let (status, t) = hf_get(fetch, &format!("/api/models/{repo}/revision/{}?blobs=true", encode_uri_component(revision)), key);
    let j: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
    if status != 200 || !j.is_object() {
        return Err(if status == 200 { 0 } else { status });
    }
    let files = j["siblings"].as_array().into_iter().flatten().map(|x| (js::string_or_empty(x.get("rfilename")), x["size"].as_f64().or_else(|| x.pointer("/lfs/size").and_then(Value::as_f64)).unwrap_or(0.0))).collect();
    Ok((files, truthy(j.get("gated"))))
}

/// Writes a small file in the upload repo (made private when it isn't there) and reads it back: the way the files will
/// go, proved before anything is rented. Err says what to do.
fn upload_check(fetch: &dyn Fetch, repo: &str, k: &Keys, now: f64) -> Result<(), String> {
    let (status, me) = hf_get(fetch, "/api/whoami-v2", &k.hf);
    let me: Value = serde_json::from_str(&me).unwrap_or(Value::Null);
    if status == 0 {
        return Err("Hugging Face didn't answer. Try again in a minute.".into());
    }
    if status != 200 {
        return Err("Hugging Face didn't accept your key. Make a new one at huggingface.co/settings/tokens and save it as HF_TOKEN.".into());
    }
    if me.pointer("/auth/accessToken/role") == Some(&json!("read")) {
        return Err("Your Hugging Face key can only read. Make one with write access and save it as HF_TOKEN.".into());
    }
    let (owner, name) = repo.split_once('/').unwrap_or(("", repo));
    let mut body = json!({ "type": "model", "name": name, "private": true });
    if me["name"].as_str().is_some_and(|n| n != owner) {
        body["organization"] = json!(owner);
    }
    let made = ask(fetch, "POST", &format!("{HF}/api/repos/create"), &bearer(&k.hf), body.to_string().as_bytes(), CALL);
    match made {
        Ok((200..=299 | 409, _)) => {}
        Ok((s, t)) => return Err(format!("{repo} couldn't be made on Hugging Face ({s} {}). The first part must be your Hugging Face name, or an organization you can write to.", scrub(&t, k))),
        Err(e) => return Err(format!("{repo} couldn't be made on Hugging Face ({}).", scrub(&e, k))),
    }
    let stamp = format!("upload check from Lightsmith's Lab {}\n", js::iso_time(now));
    let lines = format!(
        "{}\n{}",
        json!({ "key": "header", "value": { "summary": "Upload check", "description": "" } }),
        json!({ "key": "file", "value": { "content": crate::storybook::base64(stamp.as_bytes()), "path": "upload-check.txt", "encoding": "base64" } })
    );
    let headers = vec![("Content-Type".to_string(), "application/x-ndjson".to_string()), ("Authorization".to_string(), format!("Bearer {}", k.hf))];
    match ask(fetch, "POST", &format!("{HF}/api/models/{repo}/commit/main"), &headers, lines.as_bytes(), CALL) {
        Ok((200..=299, _)) => {}
        Ok((s, t)) => return Err(format!("{repo} couldn't be written to ({s} {}).", scrub(&t, k))),
        Err(e) => return Err(format!("{repo} couldn't be written to ({}).", scrub(&e, k))),
    }
    let (_, back) = hf_get(fetch, &format!("/{repo}/resolve/main/upload-check.txt?t={}", now as u64), &k.hf);
    if back == stamp { Ok(()) } else { Err("A small file was written but couldn't be read back. Check again in a minute.".into()) }
}

/// RunPod's live prices for the GPUs and the account's balance.
fn runpod_facts(fetch: &dyn Fetch, k: &Keys) -> Result<(Value, Option<f64>), String> {
    let body = json!({ "query": "query { gpuTypes { id securePrice } myself { clientBalance } }" }).to_string();
    match ask(fetch, "POST", "https://api.runpod.io/graphql", &bearer(&k.runpod), body.as_bytes(), CALL) {
        Ok((401 | 403, _)) => Err("RunPod didn't accept your key. Make a new one in RunPod, Settings, API keys.".into()),
        Ok((200, t)) => {
            let j: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
            if !j["data"]["gpuTypes"].is_array() {
                return Err("RunPod's answer couldn't be read. Try again in a minute.".into());
            }
            Ok((j["data"]["gpuTypes"].clone(), j.pointer("/data/myself/clientBalance").and_then(Value::as_f64)))
        }
        _ => Err("RunPod didn't answer. Try again in a minute.".into()),
    }
}

// ---------------------------------------------------------------- the checks

#[derive(Default)]
struct Found {
    steps: Vec<Value>,
    problems: Vec<String>,
    notes: Vec<String>,
}

impl Found {
    fn ok(&mut self, what: impl Into<String>) {
        self.steps.push(json!({ "ok": true, "what": what.into() }));
    }
    fn bad(&mut self, what: &str, why: impl Into<String>) {
        let why = why.into();
        self.steps.push(json!({ "ok": false, "what": what, "why": why }));
        self.problems.push(why);
    }
}

fn cannot_open(status: u16, repo: &str, has_key: bool) -> String {
    match status {
        401 | 403 => format!("Hugging Face won't open {repo} {}. If it is gated, accept its terms on its page first.", if has_key { "with your key" } else { "without a key" }),
        404 => format!("Hugging Face has no model called {repo}. Check the spelling and the capitals."),
        0 => "Hugging Face didn't answer. Try again in a minute.".into(),
        s => format!("Hugging Face answered {s} for {repo}. Try again in a minute."),
    }
}

/// Every check, before anything is rented: { job, ok, problems, notes, steps, est, price, sourceBytes, files }. The
/// upload check writes one small file in the user's own repo; nothing else changes anything anywhere. `month`: the month
/// limit set in Settings (0: none) and what this month cost so far.
pub(crate) fn check(fetch: &dyn Fetch, raw: &Value, k: &Keys, month: (f64, f64), now: f64) -> Value {
    let mut job = clean_job(raw);
    let mut f = Found::default();
    let kind = js::string_or_empty(job.get("kind"));
    let (repo, rev) = (text(&job, "/source/repo"), text(&job, "/source/revision"));
    let (chat, cut) = (kind == "chat", kind == "cut");
    let upload = text(&job, "/upload/repo");
    let cap = js::number(job.get("cap_usd"));
    if !repo_ok(&repo) {
        f.bad("Model", if chat { "Type the Hugging Face name of the model's files, like unsloth/Qwen3-30B-A3B-GGUF." } else { "Type the model's Hugging Face name, like Qwen/Qwen3-8B." });
    } else if crate::model_safety::blocked_uploader(&repo) {
        f.bad("Model", "Models from this uploader are not used in Lightsmith.");
    }
    if chat && text(&job, "/source/file").is_empty() {
        f.bad("File", "Pick which file to chat with.");
    }
    if !chat {
        if text(&job, "/name").is_empty() {
            f.bad("Name", "Give the files a name.");
        }
        if job["levels"].as_array().is_some_and(Vec::is_empty) {
            f.bad("Sizes", "Pick at least one size.");
        }
        if if cut { !upload.is_empty() && !repo_ok(&upload) } else { !repo_ok(&upload) } {
            f.bad("Upload", "Type where the files go on Hugging Face, like YourName/Qwen3-8B-GGUF.");
        }
        if cut && upload.is_empty() {
            f.notes.push("With no Hugging Face name for the files they can only come to this computer. If you don't pick Download in time, they are deleted with the GPU.".into());
        }
    }
    if job["cards"].as_array().is_some_and(Vec::is_empty) {
        f.bad("GPU", "Pick a GPU.");
    }
    if !(cap > 0.0) {
        f.bad("Limit", "Pick the most to spend.");
    }
    if k.runpod.is_empty() {
        f.bad("RunPod key", "There is no RunPod key on this computer. Add RUNPOD_API_KEY in Settings, Rented GPUs.");
    }
    if k.hf.is_empty() && !chat {
        f.bad("Hugging Face key", "There is no Hugging Face key on this computer. Add one that can write (HF_TOKEN) in Settings.");
    }

    // The model: its files and their size.
    let (mut bytes, mut experts, mut need) = (0.0, 0.0, 0.0);
    let mut listed: Vec<Value> = vec![];
    if repo_ok(&repo) && (chat || !k.hf.is_empty()) {
        match hf_files(fetch, &repo, &rev, &k.hf) {
            Err(s) => f.bad("Model", cannot_open(s, &repo, !k.hf.is_empty())),
            Ok((files, gated)) => {
                if gated {
                    f.notes.push(format!("{repo} is gated: your Hugging Face account must have accepted its terms on its page."));
                }
                if chat {
                    let part = |n: &str| n.split_once("-of-").and_then(|(a, _)| a.rsplit('-').next()).and_then(|x| x.parse::<u32>().ok()).unwrap_or(1);
                    listed = files.iter().filter(|x| x.0.to_ascii_lowercase().ends_with(".gguf") && !x.0.to_ascii_lowercase().contains("mmproj") && part(&x.0) == 1).take(80).map(|x| json!({ "name": x.0, "bytes": js::num(x.1) })).collect();
                    let file = text(&job, "/source/file");
                    bytes = match file.split_once("-00001-of-") {
                        Some((a, of)) => files.iter().filter(|x| x.0.starts_with(&format!("{a}-")) && x.0.ends_with(&format!("-of-{of}"))).map(|x| x.1).sum(),
                        None => files.iter().filter(|x| x.0 == file).map(|x| x.1).sum(),
                    };
                    if !file.is_empty() && bytes == 0.0 {
                        f.bad("File", format!("{repo} has no file called {file}."));
                    } else if bytes > 0.0 {
                        f.ok(format!("Model: {file}, {} GB", js::num_text(tenth(bytes / 1e9))));
                    }
                } else {
                    bytes = files.iter().filter(|x| x.0.ends_with(".safetensors")).map(|x| x.1).sum();
                    if bytes == 0.0 {
                        f.bad("Model", format!("{repo} has no .safetensors files. This starts from the full-size model, not from GGUF files."));
                    } else {
                        f.ok(format!("Model: {repo}, {} GB", js::num_text(tenth(bytes / 1e9))));
                    }
                }
            }
        }
    }
    if cut && bytes > 0.0 {
        let (s, t) = hf_get(fetch, &format!("/{repo}/resolve/{}/config.json", encode_uri_component(&rev)), &k.hf);
        let j: Value = if s == 200 { serde_json::from_str(&t).unwrap_or(Value::Null) } else { Value::Null };
        let c = j.get("text_config").filter(|x| x.is_object()).unwrap_or(&j);
        experts = ["num_experts", "num_local_experts", "n_routed_experts"].iter().find_map(|x| c[*x].as_f64().filter(|n| *n > 0.0)).unwrap_or(0.0);
        let keep = js::number(job.pointer("/cut/keep"));
        let on = text(&job, "/cut/count_on");
        if !j.is_object() {
            f.bad("Experts", format!("{repo}'s config.json couldn't be read, so its experts can't be counted."));
        } else if experts == 0.0 {
            f.bad("Experts", format!("{repo} isn't a mixture-of-experts model, so it has no experts to cut."));
        } else if on == "file" {
            f.ok(format!("Experts: {} in each layer; your keep file says which stay", js::num_text(experts)));
        } else if !(keep >= 1.0 && keep < experts) {
            f.bad("Experts", format!("Keep between 1 and {} of its {} experts in each layer.", js::num_text(experts - 1.0), js::num_text(experts)));
        } else {
            f.ok(format!("Experts: keeping {} of {} in each layer, the ones {} use most", js::num_text(keep), js::num_text(experts), if on == "lessons" { "your lessons" } else { "general texts" }));
        }
    }
    // A chat needs a GPU that holds all of it.
    if chat && bytes > 0.0 {
        let ctx = js::number(job.get("ctx"));
        need = chat_gb(bytes, ctx);
        let picked: Vec<String> = job["cards"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        let fit: Vec<String> = picked.iter().filter(|c| gpu(c).is_some_and(|g| g.gb >= need)).cloned().collect();
        if let Some(g) = fit.first().and_then(|c| gpu(c)) {
            f.ok(format!("Fits on the GPU: about {} of {} GB", js::num_text(need), js::num_text(g.gb)));
            job["cards"] = json!(fit);
        } else if !picked.is_empty() {
            f.bad("GPU", format!("It needs about {} GB on the GPU with {}K tokens of context. Pick a bigger GPU{}.", js::num_text(need), js::num_text(ctx / 1024.0), if ctx > 8192.0 { " or a smaller context" } else { "" }));
        }
    }
    if repo_ok(&upload) && !k.hf.is_empty() {
        match upload_check(fetch, &upload, k, now) {
            Ok(()) => f.ok(format!("Upload: wrote and read back a small file in {upload}")),
            Err(e) => f.bad("Upload", e),
        }
    }
    // The live price, the balance and the limits.
    let mut price = 0.0;
    if !k.runpod.is_empty() && job["cards"].as_array().is_some_and(|a| !a.is_empty()) {
        match runpod_facts(fetch, k) {
            Err(e) => f.bad("RunPod", e),
            Ok((live, balance)) => {
                for c in job["cards"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    let now = live.as_array().into_iter().flatten().find(|x| x["id"] == c).and_then(|x| x["securePrice"].as_f64()).filter(|p| *p > 0.0);
                    price = f64::max(price, now.or_else(|| gpu(c).map(|g| g.price)).unwrap_or(0.0));
                }
                f.ok(format!("RunPod key works: ${price:.2} an hour for this GPU"));
                match balance {
                    Some(bal) if cap > 0.0 && bal < cap + FLOOR => f.bad("Balance", format!("Your RunPod balance is ${bal:.2}. ${FLOOR:.0} stays free on top of the limit, so add money there or pick a lower limit.")),
                    Some(_) => {}
                    None => f.notes.push("RunPod didn't say your balance. Make sure it covers the limit.".into()),
                }
            }
        }
    }
    if month.0 > 0.0 && cap > 0.0 && month.1 + cap > month.0 {
        f.bad("Month", format!("That could pass this month's limit in Settings, Rented GPUs (${:.2}; ${:.2} spent so far).", month.0, month.1));
    }
    let mut est = Value::Null;
    if bytes > 0.0 && price > 0.0 && chat {
        let start = (720.0 + bytes / 150e6 + bytes / 1e9 * 2.0) / 3600.0;
        let left = (((cap / price) - start) * 10.0).floor() / 10.0;
        let cost = cents(start * price);
        est = json!({ "hours": js::num(tenth(start)), "usd": js::num(cost), "chatHours": js::num(left.max(0.0)), "diskGB": js::num((bytes / 1e9 * 1.2 + 30.0).ceil()) });
        f.ok(format!("Ready in about {:.0} minutes (about ${cost:.2}). The limit then leaves about {} hours of chat", start * 60.0, js::num_text(left.max(0.0))));
        if cap > 0.0 && left < 0.5 {
            f.bad("Limit", format!("The limit leaves under half an hour of chat. Pick at least ${:.0}.", (cost + price).ceil()));
        }
        f.notes.push(format!("It ends by itself after {} minutes with no message.", js::num_text(js::number(job.get("idle_min")))));
    } else if bytes > 0.0 && price > 0.0 {
        est = estimate(&job, bytes, price, experts);
        let usd = js::number(est.get("usd"));
        f.ok(format!("About {} hours and ${usd:.2}, with {} GB of disk", js::num_text(js::number(est.get("hours"))), js::num_text(js::number(est.get("diskGB")))));
        if cap > 0.0 && usd > cap {
            f.bad("Limit", format!("The estimate is about ${usd:.2}, over your ${} limit. Pick at least ${:.0}, fewer sizes or a cheaper GPU.", js::num_text(cap), (usd * 1.3).ceil()));
        } else if cap > 0.0 && usd * 1.3 > cap {
            f.notes.push("The limit is close to the estimate. If the job runs slowly it stops at the limit; files already on Hugging Face stay there.".into());
        }
        if cut {
            f.notes.push(format!("The files come to about {} GB. The GPU keeps running, and costing, while it waits for your pick (up to {} minutes) and while files download.", js::num_text(js::number(est.get("sendGB"))), js::num_text(js::number(job.get("wait_min")))));
        }
    }
    if !est.is_null() {
        f.notes.push("Times and costs are worked out from the sizes. Unproven in our lab, as we have yet to test.".into());
    }
    json!({ "job": job, "ok": f.problems.is_empty(), "problems": f.problems, "notes": f.notes, "steps": f.steps, "est": est, "price": js::num(price), "sourceBytes": js::num(bytes), "needGB": js::num(need), "files": listed })
}

// ---------------------------------------------------------------- what the GPU is sent

/// The scripts, compressed, for the pod's environment.
fn kit() -> String {
    let lf = |t: &str| t.replace("\r\n", "\n");
    let files = json!({
        "quants-pod.sh": lf(include_str!("../data/rentjob/quants-pod.sh")),
        "chat-pod.sh": lf(include_str!("../data/rentjob/chat-pod.sh")),
        "cut-pod.mjs": lf(include_str!("../data/rentjob/cut-pod.mjs")),
        "lab-gguf.js": lf(include_str!("../data/rentjob/lab-gguf.js")),
        "kit-common/safety.sh": lf(include_str!("../../model-lab/kit-common/safety.sh")),
        "kit-common/hf_names.py": lf(include_str!("../../model-lab/kit-common/hf_names.py")),
    });
    crate::storybook::base64(&miniz_oxide::deflate::compress_to_vec_zlib(files.to_string().as_bytes(), 9))
}

/// The pod's command: unpacks the scripts and runs the job's. Two ways out that don't need this computer: the pod
/// removes itself when the limit is spent, and a while after its script ended (time for this computer to fetch the logs).
fn pod_cmd(chat: bool, cap: f64, price: f64) -> String {
    let secs = (cap / price * 3600.0).floor().max(60.0) as u64;
    let gone = "runpodctl remove pod $RUNPOD_POD_ID";
    let (script, after) = if chat { ("chat-pod.sh", 300) } else { ("quants-pod.sh", 1800) };
    format!(
        "(sleep {secs}; {gone}) & mkdir -p /workspace/kit && python3 -c \"import os,json,zlib,base64; f=json.loads(zlib.decompress(base64.b64decode(os.environ['JOB_KIT']))); [ (os.makedirs(os.path.dirname('/workspace/kit/'+k), exist_ok=True), open('/workspace/kit/'+k,'w').write(v)) for k,v in f.items() ]\" && bash /workspace/kit/{script}; sleep {after}; {gone}; sleep infinity"
    )
}

/// The create request for one GPU type.
pub(crate) fn pod_body(name: &str, gpu_id: &str, job: &Value, est: &Value, price: f64, hf: &str, secret: &str) -> Value {
    let chat = job["kind"] == "chat";
    let cap = js::number(job.get("cap_usd"));
    let disk = js::number(est.get("diskGB"));
    let mut env = json!({
        "JOB_KIT": kit(), "JOB_JSON": job.to_string(), "CAP_USD": js::num_text(cap), "PRICE_HR": js::num_text(price), "CRAWL_MB": "1024", "CRAWL_MIN": "10",
        "KC": "/workspace/kit/kit-common", "KC_STALL_SECS": "1800",
    });
    if chat {
        // The release this copy of Lightsmith installs, checked against the same fingerprint.
        if let Some((tag, print)) = crate::releases::brain_engine_pin_for("linux-x64") {
            env["LL_BIN_URL"] = json!(format!("https://github.com/MouseWurX/lamplight/releases/download/{tag}/{tag}-linux-x64.tar.gz"));
            env["LL_BIN_SHA"] = json!(print.trim_start_matches("sha256:"));
        }
    }
    env[if chat { "CHAT_KEY" } else { "PICK_SECRET" }] = json!(secret);
    if !hf.is_empty() {
        env["HF_TOKEN"] = json!(hf);
    }
    json!({
        "name": name, "image": IMAGE, "cloud": "SECURE", "gpu": { "id": gpu_id, "count": 1 }, "disk": 40,
        "mounts": { "persistent": { "size": js::num(if disk.is_finite() { disk.max(60.0) } else { 200.0 }), "path": "/workspace" } },
        "ports": if chat { json!(["8765/http", "8766/http"]) } else { json!(["8765/http"]) },
        "env": env, "entrypoint": ["bash", "-c"], "cmd": [pod_cmd(chat, cap, price)],
    })
}

// ---------------------------------------------------------------- the page and the routes

pub(crate) fn jobs_dir(cfg: &Value) -> PathBuf {
    lab_dir(cfg).join("rented-jobs")
}

pub(crate) fn id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 80 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

pub(crate) fn live_of(dir: &Path, id: &str) -> Value {
    js::read_json(&dir.join(format!("{id}.live.json"))).unwrap_or(Value::Null)
}

/// Whether a job's record says it still has, or may have, a rented GPU.
pub(crate) fn going(live: &Value) -> bool {
    matches!(live["state"].as_str(), Some("checking" | "renting" | "running"))
}

fn tail(file: &Path, n: usize) -> Vec<String> {
    let t = std::fs::read_to_string(file).unwrap_or_default().replace("\r\n", "\n");
    let l: Vec<&str> = t.lines().collect();
    l[l.len().saturating_sub(n)..].iter().map(|x| x.to_string()).collect()
}

/// The jobs so far, newest first.
pub(crate) fn jobs(b: &Brain, cfg: &Value) -> Vec<Value> {
    let dir = jobs_dir(cfg);
    let mut out: Vec<Value> = std::fs::read_dir(&dir)
        .map(|r| r.flatten().filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".json").map(str::to_string)).filter(|id| id_ok(id) && !id.ends_with("-keep")).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .map(|id| {
            let live = live_of(&dir, &id);
            let running = b.lab.rents().has(&id);
            // `lost`: its record says it is running but nothing here watches it (a job Bob started, or one whose GPU couldn't
            // be deleted).
            json!({ "id": id, "job": js::read_json(&dir.join(format!("{id}.json"))).unwrap_or(Value::Null), "running": running, "lost": !running && (going(&live) || live["podLeft"] == json!(true)), "log": tail(&dir.join(format!("{id}.log")), 30), "live": live })
        })
        .collect();
    out.sort_by(|a, b| js::number(b.pointer("/live/at")).partial_cmp(&js::number(a.pointer("/live/at"))).unwrap_or(std::cmp::Ordering::Equal));
    out
}

/// The catalogue's models each kind of job can start from: full-size ones for smaller files and cuts, files for a chat.
fn picks(cfg: &Value) -> Value {
    let cat = crate::catalog::current(cfg);
    let list = |k: &str| cat[k].as_array().cloned().unwrap_or_default();
    let full: Vec<Value> = list("bigBrains").iter().filter(|m| repo_ok(&text(m, "/hf"))).map(|m| json!({ "id": m["id"], "name": m["name"], "repo": m["hf"], "license": m["license"] })).collect();
    let files: Vec<Value> = list("models")
        .iter()
        .filter(|m| m["category"].as_str().is_some_and(|c| ["chat", "coding", "thinking", "vision", "small", "tiny"].contains(&c)) && !truthy(m.get("notYet")) && !truthy(m.get("maxCardGB")))
        .filter_map(|m| {
            let from = crate::models::rent_as_of(m);
            let mut p = from.splitn(3, '/');
            let (o, r, file) = (p.next()?, p.next()?, p.next()?);
            let bytes = m["files"].as_array()?.iter().find(|f| f["role"] == "gguf")?["bytes"].as_f64().filter(|b| *b > 0.0).or_else(|| m["sizeGB"].as_f64().map(|g| g * 1e9))?;
            Some(json!({ "id": m["id"], "name": m["name"], "repo": format!("{o}/{r}"), "file": file, "bytes": js::num(bytes), "license": m["license"] }))
        })
        .collect();
    json!({ "full": full, "files": files })
}

/// GET /api/lab/rent.
pub fn get_rent(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    if !lab_on(&cfg) {
        return Reply::err(403, "The Lab is off.");
    }
    let k = keys(b, &cfg);
    Reply::ok(json!({
        "allowed": cfg.get("labForgeStart") == Some(&json!(true)), "hasRunpod": !k.runpod.is_empty(), "hasHf": !k.hf.is_empty(),
        "jobs": jobs(b, &cfg), "picks": picks(&cfg), "spend": SPEND, "levels": LEVELS.iter().map(|l| l.0).collect::<Vec<_>>(),
        "gpus": GPUS.iter().map(|g| json!({ "id": g.id, "name": g.name, "gb": js::num(g.gb), "perHour": g.price })).collect::<Vec<_>>(),
        "sets": lesson_sets(&cfg).iter().map(|s| json!({ "id": s["id"], "name": s["name"], "count": s["count"] })).collect::<Vec<_>>(),
    }))
}

/// The month limit in Settings and what this month cost.
pub(crate) fn month(b: &Brain, cfg: &Value) -> (f64, f64) {
    let cap = crate::rent::rentals_of_pub(cfg).and_then(|r| r["caps"]["month"].as_f64()).unwrap_or(0.0);
    (cap, crate::rent::month_spent_pub(b, cfg))
}

/// The messages a chat may send: plain text from the user, the model and a system line; the last 200.
fn messages(v: &Value) -> Vec<Value> {
    let l: Vec<Value> = v.as_array().into_iter().flatten().filter(|m| matches!(m["role"].as_str(), Some("system" | "user" | "assistant")) && m["content"].is_string()).map(|m| json!({ "role": m["role"], "content": js::slice(m["content"].as_str().unwrap_or(""), 200_000) })).collect();
    l[l.len().saturating_sub(200)..].to_vec()
}

/// Saves the exchange up to a marked answer: a good one as a lesson in the job's set, a bad one as a test (never
/// taught).
fn mark(cfg: &Value, job: &Value, bd: &Value) -> Result<Value, String> {
    let m = messages(&bd["messages"]);
    let model = format!("{}/{}", text(job, "/source/repo"), text(job, "/source/file"));
    let answered = m.len() >= 2 && m.last().is_some_and(|x| x["role"] == "assistant" && !js::trim(x["content"].as_str().unwrap_or("")).is_empty()) && m.iter().any(|x| x["role"] == "user");
    match bd["kind"].as_str() {
        Some("lesson") => {
            if !answered {
                return Err("A lesson needs your question and the answer you liked.".into());
            }
            let set = text(job, "/lesson_set");
            let dir = lab_dir(cfg).join("lessons").join(if set.is_empty() { "rental-chat" } else { &set });
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            let about = dir.join("write.json");
            if !js::exists(&about) {
                crate::forge::write_json(&about, &json!({ "name": "Lessons from rented chats", "skills": ["chat"], "note": "Answers you marked good in a chat with a model on a rented GPU." })).map_err(|e| e.to_string())?;
            }
            let file = dir.join("lessons.jsonl");
            let line = json!({ "messages": m, "skill": "chat", "source": "rental-chat", "model": model, "judged": "person: good", "at": js::iso_time(js::now_ms()) });
            let mut old = std::fs::read_to_string(&file).unwrap_or_default();
            if !old.is_empty() && !old.ends_with('\n') {
                old.push('\n');
            }
            old.push_str(&format!("{line}\n"));
            std::fs::write(&file, &old).map_err(|e| e.to_string())?;
            Ok(json!({ "saved": "lesson", "set": set, "count": old.lines().filter(|l| !l.trim().is_empty()).count() }))
        }
        Some("test") => {
            let list: Vec<Value> = m.iter().enumerate().map(|(i, x)| json!({ "id": format!("m{i}"), "role": x["role"], "content": x["content"] })).collect();
            let why = bd["why"].as_str().unwrap_or("marked bad in a rented chat");
            let case = if answered { crate::chat_memory::chats::case_for(&list, &format!("m{}", list.len() - 1), why, js::now_ms()) } else { None };
            let Some(mut case) = case else { return Err("A test needs your question and the answer that went wrong.".into()) };
            case["job"] = json!("rental-chat");
            case["model"] = json!(model);
            Ok(json!({ "saved": "test", "count": crate::chat_memory::chats::save_test(cfg, &case) }))
        }
        _ => Err("Mark it good or bad.".into()),
    }
}

/// Why the ready files don't fit on this computer: a download that fails half way would lose them with the GPU.
fn no_room(b: &Brain, cfg: &Value, live: &Value) -> Option<String> {
    let need: f64 = live["ready"].as_array()?.iter().filter_map(|f| f["bytes"].as_f64()).sum::<f64>() + 1e9;
    let free = b.lab.rents().room(cfg)? as f64;
    (free < need).then(|| format!("The files need {} GB and this computer has {} GB free where models go. Make room, then pick Download again{}.", js::num_text(tenth(need / 1e9)), js::num_text(tenth(free / 1e9)), if live["canUpload"] == json!(true) { ", or pick Upload" } else { "" }))
}

/// Puts a downloaded file into Lightsmith, as Build does with a model made here.
fn use_file(b: &Brain, cfg: &Value, job: &Value, live: &Value, name: &str) -> Result<Value, String> {
    let f = live["downloaded"].as_array().into_iter().flatten().find(|x| x["name"] == name && Path::new(&js::string_or_empty(x.get("path"))).is_file()).ok_or("That file isn't on this computer.")?;
    let stem = name.strip_suffix(".gguf").unwrap_or(name);
    let id = format!("lab-{}", js::slice(&crate::place::slug_of(stem), 60));
    let repo = text(job, "/source/repo");
    let keep = js::number(job.pointer("/cut/keep"));
    let what = format!("Cut in the Lab on a rented GPU from {repo}: {}. Not tested yet.", if keep > 0.0 { format!("{} experts kept in each layer", js::num_text(keep)) } else { "the experts in your keep file kept".into() });
    let file = lab_dir(cfg).join("made.json");
    let mut list = match js::read_json_strict(&file) {
        Some(Value::Array(a)) => a,
        None if !js::exists(&file) => vec![],
        _ => return Err("The Lab's list of made models couldn't be read, so nothing was changed.".into()),
    };
    list.retain(|m| m["id"] != json!(id));
    list.push(json!({ "id": id, "name": format!("{stem} (made in the Lab)"), "fromName": repo, "family": "Lab", "category": "chat", "jobs": ["bob"], "license": "", "gguf": f["path"], "mmproj": null, "sizeGB": js::num(tenth(js::number(f.get("bytes")) / 1e9)), "what": what, "at": js::num(js::now_ms().floor()) }));
    crate::forge::write_json(&file, &Value::Array(list)).map_err(|e| e.to_string())?;
    let mut patch = json!({ "llamacpp": { "models": {} } });
    patch["llamacpp"]["models"][&id] = json!({ "gguf": f["path"] });
    crate::config::Settings::open(&b.home, &b.machine).save(&patch).map_err(|e| e.to_string())?;
    Ok(json!({ "id": id }))
}

/// POST /api/lab/rent/{check,start,stop,forget,pick,use,chat,mark}. The switch is the Forge's (/api/lab/forge/allow).
pub fn post_rent(b: &Brain, c: &Call) -> Reply {
    let cfg = b.cfg();
    if !lab_on(&cfg) {
        return Reply::err(403, "The Lab is off.");
    }
    if !c.local {
        return Reply::err(403, "Rented jobs can only be used on this computer.");
    }
    let bd = crate::lab_jobs::body(c);
    let what = c.path.strip_prefix("/api/lab/rent/").unwrap_or("");
    let none = json!({});
    if what == "check" {
        return Reply::ok(check(b.fetch.as_ref(), get(&bd, "job").unwrap_or(&none), &keys(b, &cfg), month(b, &cfg), js::now_ms()));
    }
    if what == "start" {
        return crate::lab_play::reply(crate::lab_rent_run::start(b, &cfg, &bd));
    }
    let id = js::string_or_empty(bd.get("id"));
    let dir = jobs_dir(&cfg);
    let job = if id_ok(&id) { js::read_json(&dir.join(format!("{id}.json"))) } else { None };
    let Some(job) = job else { return Reply::err(400, "There is no rented job by that name.") };
    let live = live_of(&dir, &id);
    let running = b.lab.rents().has(&id);
    crate::lab_play::reply(match what {
        "stop" => crate::lab_rent_run::stop(b, &cfg, &id, &live),
        "forget" if running || going(&live) || live["podLeft"] == json!(true) => Err("Stop it first.".into()),
        "forget" => {
            for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let n = f.file_name().to_string_lossy().into_owned();
                if n.starts_with(&format!("{id}.")) || n == format!("{id}-lessons.txt") || n == format!("{id}-keep.json") {
                    let _ = std::fs::remove_file(f.path());
                } else if n == format!("{id}-out") {
                    let _ = std::fs::remove_dir_all(f.path());
                }
            }
            Ok(json!({ "forgot": id }))
        }
        "pick" => {
            let pick = bd["pick"].as_str().unwrap_or("");
            if !["download", "upload", "both"].contains(&pick) {
                Err("Pick Download, Upload or both.".into())
            } else if !running || live["phase"] != "waiting" {
                Err("That job isn't waiting for a pick.".into())
            } else if pick != "download" && live["canUpload"] != json!(true) {
                Err("This job has no Hugging Face name for its files, so it can only download.".into())
            } else if let Some(why) = no_room(b, &cfg, &live).filter(|_| pick != "upload") {
                Err(why)
            } else {
                std::fs::write(dir.join(format!("{id}.pick")), pick).map(|_| json!({ "picked": pick })).map_err(|e| e.to_string())
            }
        }
        "use" => use_file(b, &cfg, &job, &live, bd["file"].as_str().unwrap_or("")),
        "chat" if !running || live["chatReady"] != json!(true) => Err("That chat isn't ready, or it has ended.".into()),
        "chat" => crate::lab_rent_run::chat(b, &dir, &id, &job, &live, messages(&bd["messages"]), bd["think"] == json!(true)),
        "mark" if job["kind"] == "chat" => mark(&cfg, &job, &bd),
        "mark" => Err("There is no rented chat by that name.".into()),
        _ => return Reply::err(404, "no"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_is_cleaned_to_what_the_gpu_may_be_told() {
        let j = clean_job(&json!({ "kind": "cut", "name": "My model!! v2.", "source": { "repo": " Qwen/Qwen3-30B-A3B ", "revision": "--evil" }, "levels": ["Q2_K", "Q8_0", "rm -rf"], "cards": ["NVIDIA L40S", "a card"], "cap_usd": 5.004, "cut": { "keep": 64.9, "count_on": "x" }, "wait_min": 9999, "secret": "x" }));
        assert_eq!((&j["name"], &j["source"], &j["levels"], &j["cards"]), (&json!("My-model-v2"), &json!({ "repo": "Qwen/Qwen3-30B-A3B", "revision": "main" }), &json!(["Q8_0", "Q2_K"]), &json!(["NVIDIA L40S"])));
        assert_eq!((&j["cut"], &j["wait_min"], &j["cap_usd"], j.get("secret")), (&json!({ "keep": 64, "count_on": "general" }), &json!(240), &json!(5), None));
        let c = clean_job(&json!({ "kind": "chat", "source": { "repo": "a/b", "file": "q/Model-Q4_K_M-00001-of-00003.gguf" }, "ctx": 5, "lesson_set": "../up" }));
        assert_eq!((&c["name"], &c["ctx"], &c["idle_min"], &c["lesson_set"]), (&json!("Model-Q4_K_M"), &json!(32768), &json!(15), &json!("up")));
        assert_eq!(clean_job(&json!({ "kind": "chat", "source": { "file": "../x.gguf" } }))["source"]["file"], "");
        assert!(repo_ok("a/b.c") && !repo_ok("a/b/c") && !repo_ok("-a/b") && !repo_ok("a/..") && !repo_ok("a b/c"));
        assert!(id_ok("my-model-20261222") && !id_ok("../x") && !id_ok(""));
    }

    #[test]
    fn the_pod_ends_itself_and_its_scripts_unpack() {
        let job = clean_job(&json!({ "kind": "chat", "source": { "repo": "a/b", "file": "m.gguf" }, "cards": ["NVIDIA L40S"], "cap_usd": 2 }));
        let p = pod_body("n", "NVIDIA L40S", &job, &json!({ "diskGB": 44 }), 1.0, "", "s3cret");
        let cmd = p["cmd"][0].as_str().unwrap();
        assert!(cmd.starts_with("(sleep 7200; runpodctl remove pod") && cmd.contains("chat-pod.sh; sleep 300; runpodctl remove pod"), "{cmd}");
        assert_eq!((&p["env"]["CHAT_KEY"], p["env"].get("HF_TOKEN"), &p["mounts"]["persistent"]["size"]), (&json!("s3cret"), None, &json!(60)));
        let packed = crate::agent::doc_text::from_base64(p["env"]["JOB_KIT"].as_str().unwrap());
        let files: Value = serde_json::from_slice(&miniz_oxide::inflate::decompress_to_vec_zlib(&packed).unwrap()).unwrap();
        assert_eq!(files.as_object().unwrap().len(), 6);
        assert!(files["quants-pod.sh"].as_str().unwrap().starts_with("#!/bin/bash\n"));
        assert!(p["env"]["LL_BIN_URL"].as_str().unwrap().contains("/lamplight-") && p["env"]["LL_BIN_SHA"].as_str().unwrap().len() == 64);
    }

    #[test]
    fn an_estimate_grows_with_the_work() {
        let job = |keep: u32| clean_job(&json!({ "kind": "cut", "levels": ["Q4_K_M"], "cut": { "keep": keep } }));
        let (small, big) = (estimate(&job(16), 60e9, 1.0, 128.0), estimate(&job(100), 60e9, 1.0, 128.0));
        assert!(js::number(small.get("usd")) < js::number(big.get("usd")) && js::number(small.get("diskGB")) < js::number(big.get("diskGB")));
        assert_eq!(chat_gb(20e9, 32768.0), 24.3);
    }
}
