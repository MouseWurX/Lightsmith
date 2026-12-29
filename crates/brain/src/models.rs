// The model shop's read routes (src/models.js ModelShop and the server.js routes around it):
//   GET /api/models        the brain list with what is here, your own brains, loose files, engines and downloads
//   GET /api/roles         which brain or model does each job, and what each job could use
//   GET /api/hardware      the graphics card, memory and disk, and the starter set that fits
//   GET /api/models/caps   what an Ollama brain can do (Ollama as the engine only)
//   GET /api/idle          whether Bob is idle (nothing running in Rust yet: see PORT.md)
//
// Everything is read fresh from Bob's folders on each call. Node's own model scan (inn/bob/model-scan.json, rewritten
// at every start and every ten minutes) is read as Node holds it; Rust walks the model folders itself only when there
// is no scan file. Downloads come from inn/bob/downloads.json as Node reads it at start. These routes write nothing (the
// list changes and picks are model_writes.rs); the scan, the added-brain sweep and downloading stay Node's.

use crate::catalog;
use crate::config::{self, Machine};
use crate::engine::{gguf, parts};
use crate::js::{self, at, get, is_true, truthy};
use crate::setup;
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;

const MODEL_EXT: &[&str] = &[".gguf", ".safetensors", ".ckpt", ".pt", ".pth", ".bin", ".sft"];
const SKIP: &[&str] = &["node_modules", ".git", "__pycache__", "site-packages", "venv", ".venv", "env", "cache", ".cache", "Lib", "include", "temp", "tmp", "logs", "blobs"];
const MIN_BYTES: u64 = 20_000_000;

/// ModelShop.JOBS.
pub(crate) const JOBS: &[(&str, &str, &str, &str)] = &[
    ("bob", "Chat", "Chat, planning, to-do list, reminders", "llm"),
    ("tinker", "Coding", "Writing and fixing code", "llm"),
    ("ledger", "Spreadsheets", "Data entry and spreadsheets", "llm"),
    ("scout", "Research", "Web research with sources", "llm"),
    ("reviewer", "Review", "Careful review of code and plans", "llm"),
    ("painter", "Image & video prompts", "Writes the picture and video prompts", "llm"),
    ("housekeeping", "Housekeeping", "Sums up older chat and sorts Topics while Bob is idle (empty: the main brain)", "llm"),
    ("eyes", "Seeing pictures", "Looks at pictures you attach (needs a vision model)", "llm"),
    ("image", "Pictures", "Paints the picture", "images"),
    ("edit", "Picture edits", "Keeps a character or scene looking the same from a reference", "edit"),
    ("video", "Video", "Films the clip", "video"),
    ("voice", "Hearing you", "Turns your voice into text", "voice"),
    ("speech", "Bob's voice", "Reads his replies aloud (\u{1f508} button)", "speech"),
    ("music", "Music", "Composes songs and background music", "music"),
    ("sfx", "Sound effects", "Makes short sounds for games and videos", "sfx"),
];

fn re(p: &str) -> regex::Regex {
    regex::Regex::new(p).expect("a fixed pattern")
}
fn sv(s: impl Into<String>) -> Value {
    Value::String(s.into())
}
fn st<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
pub(crate) fn agent_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(cfg["agentDir"].as_str().unwrap_or(""))
}
/// cfg.bobModelsDir (config.js always sets it).
pub(crate) fn models_dir(cfg: &Value) -> PathBuf {
    cfg.as_object().map(config::bob_models_dir).unwrap_or_default()
}
fn base_name(p: &str) -> String {
    let p = p.trim_end_matches(['/', '\\']);
    p.rsplit(['/', '\\']).next().unwrap_or("").to_string()
}

// ---------------------------------------------------------------- files of a brain (models.js)

/// guessKind: what a loose model file is for, from its folder and name.
pub fn guess_kind(p: &str) -> &'static str {
    let s = p.to_lowercase().replace('\\', "/");
    if re("wan|ltx|hunyuan|cogvideo|mochi|animatediff|svd|video|skyreels|vace|framepack").is_match(&s) {
        return "video";
    }
    if re("whisper|tts|kokoro|piper|xtts|f5|ace-?step|audio|music|voice").is_match(&s) {
        return "voice";
    }
    if s.contains("lora") {
        return "images";
    }
    if re("/(checkpoints|diffusion_models|unet|vae|text_encoders|clip|controlnet|upscale_models|embeddings)/").is_match(&s) || re("flux|sdxl|sd3|z[-_]?image|qwen[-_]image|hidream|stable").is_match(&s) {
        return "images";
    }
    if s.contains("code") {
        return "coding";
    }
    if re("vl|vision|llava|mmproj").is_match(&s) {
        return "vision";
    }
    if s.ends_with(".gguf") {
        return "chat";
    }
    "other"
}

/// ownerOf: whose folder a model file sits in.
pub fn owner_of(p: &str) -> &'static str {
    let s = p.to_lowercase().replace('\\', "/");
    if s.contains("/models/bob/") {
        return "Bob";
    }
    if s.contains("comfy") {
        return "ComfyUI";
    }
    if re("maestro|wan2gp|wangp").is_match(&s) {
        return "Maestro";
    }
    if s.contains("pinokio") {
        return "Pinokio";
    }
    if re(r"ollama|/models/(?:blobs|manifests)/").is_match(&s) {
        return "Ollama";
    }
    if re(r"/models/[\w.-]+/[^/]+\.gguf$").is_match(&s) {
        return "Bob";
    }
    "other"
}

/// saveNameOf: the name a catalogue file is saved under.
pub fn save_name_of(f: &Value) -> String {
    if let Some(s) = get(f, "saveAs").and_then(Value::as_str) {
        let mut cs = s.chars();
        if cs.next().is_some_and(js::word) && js::chars_ok(s, 1, 151, |c| js::word(c) || matches!(c, '.' | '+' | '-')) {
            return s.to_string();
        }
    }
    config::file_name_of(st(f, "url"))
}

fn is_part_role(r: &str) -> bool {
    r.strip_prefix("gguf-part-").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// idFolderFile: a copy in a folder named after the model, beside Bob's own folder.
fn id_folder_file(cfg: &Value, entry: &Value, f: &Value) -> Option<String> {
    let id = st(entry, "id");
    if id.is_empty() || !id.chars().all(|c| js::word(c) || c == '.' || c == '-') || !truthy(get(f, "url")) {
        return None;
    }
    let dir = models_dir(cfg).parent().map(Path::to_path_buf).unwrap_or_default().join(id);
    let mut names = vec![save_name_of(f)];
    let from_url = config::file_name_of(st(f, "url"));
    if !names.contains(&from_url) {
        names.push(from_url);
    }
    for n in names {
        let p = dir.join(&n);
        if js::exists(Path::new(&format!("{}.part", js::ps(&p)))) {
            continue;
        }
        let Ok(md) = std::fs::metadata(&p) else { continue };
        if truthy(get(f, "bytes")) && md.len() as f64 != js::number(get(f, "bytes")) {
            continue;
        }
        return Some(js::ps(&p));
    }
    None
}

/// The scan Node holds (inn/bob/model-scan.json, which Node rewrites after every scan), or a fresh walk of the model
/// folders when there is none.
pub fn found(cfg: &Value) -> Value {
    let f = Path::new(cfg["dataDir"].as_str().unwrap_or("")).join("model-scan.json");
    match js::read_json_strict(&f) {
        Some(v) if truthy(Some(&v)) => v,
        _ => json!({ "at": null, "files": scan(cfg) }),
    }
}

/// ModelShop.scan's walk, in memory: every big model file under Bob's folder and modelSearchRoots.
pub fn scan(cfg: &Value) -> Vec<Value> {
    let mut roots: Vec<PathBuf> = vec![models_dir(cfg)];
    for r in js::concat_list(get(cfg, "modelSearchRoots")) {
        let p = PathBuf::from(js::string(Some(&r)));
        if !roots.contains(&p) {
            roots.push(p);
        }
    }
    // The homes of files found on the drives that couldn't be linked (model_find.rs).
    for p in crate::model_find::found_places(cfg) {
        if !roots.contains(&p) {
            roots.push(p);
        }
    }
    let mut files: Vec<Value> = Vec::new();
    fn walk(dir: &Path, depth: u32, files: &mut Vec<Value>) {
        if depth > 9 || files.len() > 5000 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut ents: Vec<_> = rd.flatten().collect();
        ents.sort_by_key(|e| e.file_name());
        for e in ents {
            let name = e.file_name().to_string_lossy().into_owned();
            let p = dir.join(&name);
            let Ok(t) = e.file_type() else { continue };
            if t.is_dir() {
                if !SKIP.contains(&name.as_str()) && !name.starts_with('.') {
                    walk(&p, depth + 1, files);
                }
                continue;
            }
            let ext = name.rfind('.').map(|i| name[i..].to_lowercase()).unwrap_or_default();
            // A file link (found/, model_find.rs) counts like the file; folder links are never walked.
            if !(t.is_file() || t.is_symlink()) || !MODEL_EXT.contains(&ext.as_str()) || name.ends_with(".part") {
                continue;
            }
            if let Ok(md) = std::fs::metadata(&p) {
                // A split model's first part may hold no weights (DeepSeek V4.1's is 6 MB): such a part counts with the others.
                if md.is_file() && (md.len() >= MIN_BYTES || parts::large(&p, MIN_BYTES)) {
                    let ps = js::ps(&p);
                    files.push(json!({ "path": ps, "name": name, "size": md.len(), "kind": guess_kind(&ps), "owner": owner_of(&ps) }));
                }
            }
        }
    }
    for r in roots.iter().filter(|r| js::exists(r)) {
        walk(r, 0, &mut files);
    }
    // The folders searched can lie inside each other: each file counts once.
    let mut seen = std::collections::HashSet::new();
    files.retain(|f| seen.insert(st(f, "path").to_string()));
    files
}

/// ModelShop.scan: the folders walked again and the answer kept in inn/bob/model-scan.json. One walk at a time.
pub fn rescan(cfg: &Value) -> Value {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let found = json!({ "at": js::iso_time(js::now_ms()), "files": scan(cfg) });
    let _ = std::fs::write(Path::new(cfg["dataDir"].as_str().unwrap_or("")).join("model-scan.json"), crate::saving::spaced(&found, 1));
    found
}

/// ModelShop.freshen: a scan older than ten minutes is run again in the background, so a model copied in by hand shows
/// up at the next look. Only where Rust owns the scan (group "model-writes" started).
fn freshen(b: &Brain) {
    static BUSY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    use std::sync::atomic::Ordering;
    if !b.groups.lock().unwrap().iter().any(|g| g == "model-writes") {
        return;
    }
    let cfg = b.cfg();
    let file = Path::new(cfg["dataDir"].as_str().unwrap_or("")).join("model-scan.json");
    let fresh = std::fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age < Duration::from_secs(600));
    if fresh || BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    b.loops.spawn("model-scan", move || {
        rescan(&cfg);
        BUSY.store(false, Ordering::SeqCst);
    });
    // Nothing started (Lightsmith is closing): the next look may try again.
    if b.loops.quitting() {
        BUSY.store(false, Ordering::SeqCst);
    }
}

/// A test's home, or one in the temporary folder: nothing reaches for its drives or the internet by itself.
pub(crate) fn trial_home(b: &Brain, cfg: &Value) -> bool {
    let low = |p: &Path| PathBuf::from(js::ps(&js::resolve(p)).to_lowercase());
    b.machine.env("BOB_TEST") == Some("1") || low(&agent_dir(cfg)).starts_with(low(&std::env::temp_dir()))
}

/// What server.js starts for the model shop (group "model-writes"): downloads left in line carry on when "Resume
/// downloads at startup" is on, the model folders are scanned, the first look for models on the drives runs after
/// twenty seconds, and the newest model list is checked after a minute and a half, then once a day.
pub fn start(b: &Brain) {
    let twin = b.twin();
    let loops = b.loops.clone();
    b.loops.spawn("model-shop", move || {
        twin.shop().pump();
        rescan(&twin.cfg());
        if trial_home(&twin, &twin.cfg()) || !loops.sleep(Duration::from_secs(20)) {
            return;
        }
        crate::model_find::first_look(&twin);
        let mut wait = Duration::from_secs(70);
        while loops.sleep(wait) {
            let cfg = twin.cfg();
            if catalog::due(&cfg) {
                catalog::check(&twin, &cfg);
            }
            wait = Duration::from_secs(3600);
        }
    });
}

/// ModelShop.locate: where each of an entry's files is here (role -> path).
pub fn locate(cfg: &Value, scan: &Value, entry: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    let dir = models_dir(cfg);
    for f in js::concat_list(get(entry, "files")) {
        let role = js::string(get(&f, "role"));
        if truthy(get(entry, "into")) {
            let p = if st(entry, "into") == "ace-checkpoints" && truthy(get(&f, "path")) {
                let root = match at(cfg, &["audio", "aceModelsDir"]).filter(|v| truthy(Some(v))) {
                    Some(d) => PathBuf::from(js::string(Some(d))),
                    None => agent_dir(cfg).join("audio-workshop").join("ace-step-1.5").join("checkpoints"),
                };
                let root = js::resolve(&root);
                let p = js::resolve(&root.join(js::string(get(&f, "path"))));
                if !p.starts_with(&root) || p == root {
                    continue;
                }
                p
            } else {
                dir.join(st(entry, "category")).join(save_name_of(&f))
            };
            if let Ok(md) = std::fs::metadata(&p) {
                let size = md.len() as f64;
                let ok = if is_true(get(&f, "sizeOnly")) { size > 0.0 } else { size == js::number(get(&f, "bytes")) };
                if !truthy(get(&f, "bytes")) || ok {
                    out.insert(role, sv(js::ps(&p)));
                }
            }
            continue;
        }
        let name = save_name_of(&f);
        let mine = dir.join(st(entry, "category")).join(&name);
        if js::exists(&mine) {
            out.insert(role, sv(js::ps(&mine)));
            continue;
        }
        if let Some(p) = id_folder_file(cfg, entry, &f) {
            out.insert(role, sv(p));
            continue;
        }
        let mut alt = vec![name.to_lowercase()];
        alt.extend(js::concat_list(get(&f, "aka")).iter().map(|n| js::string(Some(n)).to_lowercase()));
        // The scan may still list a file deleted since: another copy with the same name counts then.
        let here = |x: &&Value| alt.contains(&st(x, "name").to_lowercase()) && js::exists(Path::new(st(x, "path")));
        if let Some(h) = scan["files"].as_array().and_then(|a| a.iter().find(here)) {
            out.insert(role, h["path"].clone());
        }
    }
    let part1_dir = out.get("gguf").and_then(Value::as_str).map(|g| Path::new(g).parent().map(Path::to_path_buf).unwrap_or_default());
    let drop: Vec<String> = out
        .iter()
        .filter(|(r, p)| is_part_role(r) && part1_dir.as_ref().is_none_or(|d| Path::new(p.as_str().unwrap_or("")).parent() != Some(d.as_path())))
        .map(|(r, _)| r.clone())
        .collect();
    for r in drop {
        out.shift_remove(&r);
    }
    out
}

/// configuredGguf: the .gguf a brain was given by hand in config.json, if that file is really there.
fn configured_gguf(cfg: &Value, entry: &Value) -> Option<String> {
    let map = at(cfg, &["llamacpp", "models"]).cloned().unwrap_or(json!({}));
    let mut keys = vec![];
    for k in [get(entry, "id"), get(entry, "ollama")] {
        if truthy(k) {
            keys.push(js::string(k));
        }
    }
    if truthy(get(entry, "ollama")) {
        keys.push(format!("{}:latest", js::string(get(entry, "ollama"))));
    }
    for k in keys {
        let Some(v) = get(&map, &k) else { continue };
        let p = match v {
            Value::String(s) => s.clone(),
            o => js::string_or_empty(get(o, "gguf")),
        };
        if !p.is_empty() && p.to_lowercase().ends_with(".gguf") && std::fs::metadata(&p).is_ok_and(|m| m.is_file()) {
            return Some(p);
        }
    }
    None
}

/// engineShort: a brain only a newer Brain Engine runs, in plain words, or ''.
fn engine_short(cfg: &Value, entry: &Value) -> String {
    let min = js::number(get(entry, "engineMin"));
    if !(min.is_finite() && min != 0.0) {
        return String::new();
    }
    let f = agent_dir(cfg).join("brain-engine").join("bob-brainengine.json");
    let n = std::fs::read_to_string(f)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(t.strip_prefix('\u{feff}').unwrap_or(&t)).ok())
        .map(|j| crate::engine::args::be_number(&js::string_or_empty(get(&j, "version"))))
        .unwrap_or(0) as f64;
    if n >= min {
        return String::new();
    }
    let has = if n > 0.0 { format!(" (this replicant matrix has Brain Engine {})", js::num_text(n)) } else { " (this replicant matrix has none)".into() };
    format!("{} needs Brain Engine {} or newer{has}. Settings, Engines, Brain Engine gets or updates it.", js::string(get(entry, "name")), js::num_text(min))
}

/// hf-sign-in.js gatedBlock.
pub(crate) fn gated_block(cfg: &Value, m: &Machine, entry: &Value) -> String {
    if !truthy(get(entry, "gated")) {
        return String::new();
    }
    let why = if truthy(get(entry, "gatedWhy")) { format!(" {}", js::string(get(entry, "gatedWhy"))) } else { String::new() };
    let name = js::string(get(entry, "name"));
    if cfg.get("hfGated") != Some(&json!(true)) {
        return format!("{name} needs a Hugging Face account to download. Switch on Settings, How Bob works, \"Download brains that need a Hugging Face account\", and save a read-only Hugging Face key as HF_TOKEN in \u{1f510} Locked secrets.{why}");
    }
    if !config::key_saved(cfg, m, "HF_TOKEN") {
        return format!("{name} needs a Hugging Face account to download, and no key is saved. Save a read-only Hugging Face key as HF_TOKEN in Settings, This replicant matrix, \u{1f510} Locked secrets.{why}");
    }
    String::new()
}

/// What Ollama has: its own answer (only while "Use Ollama too" is on) and its manifests on disk.
pub struct Ollama {
    pub live: Option<Vec<String>>,
    pub manifests: Vec<String>,
}

impl Ollama {
    pub fn read(cfg: &Value) -> Ollama {
        Ollama { live: ollama_names(cfg), manifests: ollama_manifests(cfg) }
    }
    pub(crate) fn has(&self, n: &str) -> bool {
        self.live.as_ref().is_some_and(|l| l.iter().any(|x| x == n)) || self.manifests.iter().any(|x| x == n)
    }
    /// Both, in the order Node's Set keeps them.
    fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for n in self.live.iter().flatten().chain(self.manifests.iter()) {
            if !out.contains(n) {
                out.push(n.clone());
            }
        }
        out
    }
}

pub(crate) fn ollama_on(cfg: &Value) -> bool {
    cfg.get("useOllama") == Some(&json!(true)) || cfg["engine"] == "ollama"
}

/// One call to Ollama: a connect timeout, and `read` as the most it may take to answer (Node's own limits).
pub(crate) fn ollama_call(url: &str, method: &str, path: &str, body: Option<&Value>, read: Duration) -> Option<Value> {
    let rest = url.strip_prefix("http://")?;
    let host = rest.split('/').next().unwrap_or("");
    let addr = host.to_socket_addrs().ok()?.next()?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).ok()?;
    s.set_read_timeout(Some(read)).ok()?;
    let b = body.map(|v| v.to_string()).unwrap_or_default();
    let head = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{b}", b.len());
    s.write_all(head.as_bytes()).ok()?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).ok()?;
    let text = String::from_utf8_lossy(&raw);
    let (h, rest) = text.split_once("\r\n\r\n")?;
    let code: u16 = h.split_whitespace().nth(1)?.parse().ok()?;
    if !(200..300).contains(&code) {
        return None;
    }
    let body = if h.to_ascii_lowercase().contains("transfer-encoding: chunked") {
        let mut out = String::new();
        let mut r = rest;
        while let Some((n, more)) = r.split_once("\r\n") {
            let n = usize::from_str_radix(n.trim(), 16).unwrap_or(0);
            if n == 0 || more.len() < n {
                break;
            }
            out.push_str(&more[..n]);
            r = more[n..].strip_prefix("\r\n").unwrap_or(&more[n..]);
        }
        out
    } else {
        rest.to_string()
    };
    serde_json::from_str(&body).ok()
}

pub(crate) fn ollama_url(cfg: &Value) -> String {
    let u = if truthy(get(cfg, "ollamaUrl")) { js::string(get(cfg, "ollamaUrl")) } else { "http://127.0.0.1:11434".into() };
    u.strip_suffix('/').unwrap_or(&u).to_string()
}

/// ollamaNames: Ollama's own list, or None while it's off or doesn't answer.
pub(crate) fn ollama_names(cfg: &Value) -> Option<Vec<String>> {
    if !ollama_on(cfg) {
        return None;
    }
    let v = ollama_call(&ollama_url(cfg), "GET", "/api/tags", None, Duration::from_secs(3))?;
    Some(v.get("models")?.as_array()?.iter().map(|m| js::string(get(m, "name"))).collect())
}

/// ollamaManifests: model:tag for every manifest in Ollama's folder (read from disk, not a call to Ollama).
fn ollama_manifests(cfg: &Value) -> Vec<String> {
    let base = at(cfg, &["llamacpp", "ollamaModelsDir"]).filter(|v| truthy(Some(v))).map(|v| PathBuf::from(js::string(Some(v)))).unwrap_or_else(|| agent_dir(cfg).join("models"));
    let base = base.join("manifests").join("registry.ollama.ai").join("library");
    let names = |d: &Path| -> Option<Vec<String>> {
        let mut v: Vec<String> = std::fs::read_dir(d).ok()?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        Some(v)
    };
    let mut out = Vec::new();
    // Node reads the whole folder in one try: a model folder it can't list stops the reading there.
    let Some(models) = names(&base) else { return out };
    for m in models {
        let Some(tags) = names(&base.join(&m)) else { break };
        for t in tags {
            let n = format!("{m}:{t}");
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

/// ModelShop.statusOf.
pub(crate) fn status_of(cfg: &Value, m: &Machine, scan: &Value, entry: &Value, ollama: &Ollama) -> Value {
    let pulled = truthy(get(entry, "ollama")) && ollama.has(st(entry, "ollama"));
    let located = locate(cfg, scan, entry);
    let need = js::concat_list(get(entry, "files")).len();
    let have = located.len();
    let all_here = need > 0 && have == need;
    let by_hand = if !pulled && !all_here { configured_gguf(cfg, entry) } else { None };
    let state = if pulled || all_here || by_hand.is_some() {
        "installed"
    } else if have > 0 {
        "partial"
    } else {
        "missing"
    };
    let where_: Vec<Value> = if pulled {
        vec![json!("Ollama")]
    } else if by_hand.is_some() {
        vec![json!("config.json")]
    } else {
        let mut w: Vec<Value> = Vec::new();
        for p in located.values() {
            let o = json!(owner_of(p.as_str().unwrap_or("")));
            if !w.contains(&o) {
                w.push(o);
            }
        }
        w
    };
    let via_ollama = truthy(get(entry, "ollama")) && cfg["engine"] == "ollama";
    let mut o = Map::new();
    o.insert("state".into(), json!(state));
    o.insert("where".into(), Value::Array(where_));
    o.insert("located".into(), Value::Object(located));
    o.insert("canDownload".into(), json!((via_ollama && ollama.live.is_some()) || need > 0));
    if truthy(get(entry, "gated")) {
        let sign = gated_block(cfg, m, entry);
        o.insert("signIn".into(), json!(if sign.is_empty() { "ready" } else { "needed" }));
        o.insert("signInWhy".into(), json!(sign));
    }
    let why = engine_short(cfg, entry);
    if !why.is_empty() {
        o.insert("engineWhy".into(), json!(why));
    }
    Value::Object(o)
}

/// rentAsOf: how a rented machine fetches a brain from Bob's list (Owner/Repo/file.gguf), or ''.
pub(crate) fn rent_as_of(entry: &Value) -> String {
    let f = js::concat_list(get(entry, "files")).into_iter().find(|f| st(f, "role") == "gguf");
    let url = f.map(|f| js::string_or_empty(get(&f, "url"))).unwrap_or_default();
    let r = re(r"(?i)^https://huggingface\.co/([\w.-]+/[\w.-]+)/resolve/[0-9a-f]{40}/([^?#]+\.gguf)$");
    r.captures(&url).map(|c| format!("{}/{}", &c[1], &c[2])).unwrap_or_default()
}

// ---------------------------------------------------------------- your own brains (own-models.js)

const OWN_FAMILY: &str = "Your own";
const MADE_BY_BOB: &str = "Bob's own brain";
const YOUR_OWN_FILE: &str = "your own file";
const CARD_JOBS: &[&str] = &["bob", "small", "deep", "tinker", "reviewer", "office", "eyes", "ledger", "scout", "painter"];
const DIFFUSION_ARCHS: &[&str] = &["dream", "llada", "llada-moe", "rnd1"];

/// own-models.js txt.
fn txt(v: Option<&Value>, n: usize) -> String {
    let Some(Value::String(s)) = v else { return String::new() };
    let s: String = s.chars().filter(|c| !matches!(*c as u32, 0..=0x1f) && !"<>{}`\\".contains(*c)).collect();
    js::slice(js::trim(&js::squash_space(&s)), n)
}
/// own-models.js cleanName.
fn clean_name(v: Option<&Value>) -> String {
    let s = js::string_or_empty(v);
    let s: String = s.chars().filter(|c| !matches!(*c as u32, 0..=0x1f) && !"<>{}\"`\\".contains(*c)).collect();
    js::slice(js::trim(&js::squash_space(&s)), 60)
}
/// own-models.js num.
fn card_num(v: Option<&Value>, max: f64) -> Option<f64> {
    let n = js::number(v);
    (n.is_finite() && n > 0.0 && n <= max).then(|| js::round(n * 10.0) / 10.0)
}
fn ymd(v: Option<&Value>) -> String {
    let s = js::string_or_empty(v);
    let b = s.as_bytes();
    let ok = b.len() == 10 && b.iter().enumerate().all(|(i, c)| if i == 4 || i == 7 { *c == b'-' } else { c.is_ascii_digit() });
    if ok {
        s
    } else {
        String::new()
    }
}
fn scores_of(o: Option<&Value>) -> Vec<(String, f64)> {
    let Some(Value::Object(o)) = o else { return vec![] };
    o.iter().take(8).map(|(k, v)| (txt(Some(&sv(k.clone())), 24), card_num(Some(v), 100000.0))).filter_map(|(k, v)| (!k.is_empty()).then_some(v.map(|v| (k, v))).flatten()).collect()
}

/// cleanCard: a brain card that matches its file, cleaned, or None.
fn clean_card(j: &Value, gguf: &str, size: u64) -> Option<Value> {
    if !j.is_object() || j.get("card") != Some(&json!(1)) {
        return None;
    }
    if js::string_or_empty(get(j, "file")).to_lowercase() != base_name(gguf).to_lowercase() && !(get(j, "file").is_none() && base_name(gguf).is_empty()) {
        return None;
    }
    if !(js::is_integer(get(j, "bytes")) && js::number(get(j, "bytes")) == size as f64) {
        return None;
    }
    let dir = Path::new(gguf).parent().map(Path::to_path_buf).unwrap_or_default();
    let mm = get(j, "mmproj").and_then(Value::as_str).filter(|s| {
        s.to_lowercase().ends_with(".gguf") && s.len() > 5 && s[..s.len() - 5].chars().all(|c| js::word(c) || " .()+-".contains(c)) && base_name(s) == *s
    });
    let mut out = Map::new();
    out.insert("name".into(), sv(clean_name(get(j, "name"))));
    out.insert("family".into(), sv(txt(get(j, "family"), 30)));
    out.insert("madeByBob".into(), json!(j.get("madeByBob") == Some(&json!(true))));
    let mut jobs: Vec<String> = Vec::new();
    for x in js::concat_list(get(j, "jobs")) {
        if let Some(s) = x.as_str().filter(|s| CARD_JOBS.contains(s)) {
            if !jobs.iter().any(|y| y == s) {
                jobs.push(s.into());
            }
        }
    }
    out.insert("jobs".into(), json!(jobs));
    out.insert("mmproj".into(), sv(mm.map(|m| js::ps(&dir.join(m))).unwrap_or_default()));
    for (k, max) in [("params", 5000.0), ("activeParams", 5000.0), ("vramGB", 4096.0), ("ctx", 1e8)] {
        out.insert(k.into(), card_num(get(j, k), max).map(js::num).unwrap_or(Value::Null));
    }
    out.insert(
        "cutFrom".into(),
        match get(j, "cutFrom") {
            Some(c @ Value::Object(_)) => {
                let hf = js::string_or_empty(get(c, "hf"));
                let hf_ok = hf.split_once('/').is_some_and(|(a, b)| [a, b].iter().all(|p| !p.is_empty() && p.chars().all(|c| js::word(c) || c == '.' || c == '-')));
                json!({ "name": txt(get(c, "name"), 60), "by": txt(get(c, "by"), 40), "hf": if hf_ok { hf } else { String::new() } })
            }
            _ => Value::Null,
        },
    );
    out.insert("expertsKept".into(), sv(txt(get(j, "expertsKept"), 40)));
    out.insert("published".into(), sv(ymd(get(j, "published"))));
    out.insert("license".into(), sv(txt(get(j, "license"), 80)));
    out.insert("what".into(), sv(txt(get(j, "what"), 300)));
    if let Some(b @ Value::Object(_)) = get(j, "benchmark") {
        let s = scores_of(get(b, "scores"));
        if !s.is_empty() {
            let report = js::string_or_empty(get(b, "report"));
            let report_ok = report.starts_with("https://") && report.len() > 8 && !report.chars().any(|c| js::is_js_space(c) || "\"<>".contains(c));
            let mut bench = json!({ "date": ymd(get(b, "date")), "report": if report_ok { js::slice(&report, 300) } else { String::new() }, "scores": s.iter().map(|(k, v)| (k.clone(), js::num(*v))).collect::<Map<_, _>>() });
            if let Some(bl @ Value::Object(_)) = get(b, "baseline") {
                bench["baseline"] = json!({ "name": txt(get(bl, "name"), 60), "scores": scores_of(get(bl, "scores")).iter().map(|(k, v)| (k.clone(), js::num(*v))).collect::<Map<_, _>>() });
            }
            out.insert("benchmark".into(), bench);
        }
    }
    Some(Value::Object(out))
}

fn read_card(gguf: &str) -> Option<Value> {
    let size = std::fs::metadata(gguf).ok()?.len();
    let card = re(r"(?i)\.gguf$").replace(gguf, ".bob.json").into_owned();
    let t = std::fs::read_to_string(card).ok()?;
    if js::len16(&t) > 65536 {
        return None;
    }
    let j: Value = serde_json::from_str(&t).ok()?;
    clean_card(&j, gguf, size)
}

/// benchLine: "Benchmarked November 8, 2026: Coding 81.2% (...), Tools 93%."
fn bench_line(b: &Value) -> String {
    const MONTHS: &[&str] = &["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    let Some(scores) = b.get("scores").and_then(Value::as_object) else { return String::new() };
    let d = st(b, "date");
    let day = if d.is_empty() {
        String::new()
    } else {
        let mo: usize = d[5..7].parse().unwrap_or(0);
        format!(" {} {}, {}", MONTHS.get(mo.wrapping_sub(1)).copied().unwrap_or("undefined"), d[8..10].parse::<u32>().unwrap_or(0), &d[..4])
    };
    let base = at(b, &["baseline", "scores"]).cloned().unwrap_or(json!({}));
    let parts: Vec<String> = scores
        .iter()
        .map(|(k, v)| {
            let tail = match base.get(k).filter(|x| !x.is_null()) {
                Some(bv) => format!(" ({}: {}%)", Some(st(&b["baseline"], "name")).filter(|s| !s.is_empty()).unwrap_or("the brain it was cut from"), js::string(Some(bv))),
                None => String::new(),
            };
            format!("{k} {}%{tail}", js::string(Some(v)))
        })
        .collect();
    format!("Benchmarked{day}: {}.", parts.join(", "))
}

/// own-models.js inspectOwn: what the file says about itself (name, size, how big, its card), or why it can't be
/// added.
pub(crate) fn inspect_own(file: &str) -> Result<Value, String> {
    let p: String = file.chars().filter(|c| !matches!(*c as u32, 0..=0x1f)).collect();
    let p = js::trim(&p).to_string();
    if p.is_empty() || !js::is_abs(&p) || !p.to_lowercase().ends_with(".gguf") {
        return Err("That isn't a .gguf file.".into());
    }
    let md = std::fs::metadata(&p).map_err(|_| "Bob can't find that file.".to_string())?;
    if !md.is_file() {
        return Err("That isn't a file.".into());
    }
    let i = gguf::info(Path::new(&p)).ok_or("That file isn't a GGUF brain Bob can read (it may be damaged, or not a model).")?;
    let table = parts::table(Path::new(&p));
    let params = params_of(&i.name, &p);
    let card = read_card(&p);
    let stem = parts::whole_name(&base_name(&p)).map(|w| w.0).unwrap_or_else(|| Path::new(&p).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    let or_s = |a: String, b: String| if a.is_empty() { b } else { a };
    let card_name = card.as_ref().map(|c| st(c, "name").to_string()).unwrap_or_default();
    let name = or_s(card_name, or_s(if says_nothing(&i.name) { String::new() } else { clean_name(Some(&json!(if says_nothing(&i.title) { &i.name } else { &i.title }))) }, stem));
    let card_params = card.as_ref().and_then(|c| c.get("params")).filter(|v| truthy(Some(v))).cloned();
    let mut out = json!({
        "file": p, "name": name, "arch": i.arch, "params": card_params.unwrap_or_else(|| params.map_or(Value::Null, js::num)),
        "sizeGB": js::num(js::round(parts::disk_bytes(Path::new(&p)) as f64 / 1e9 * 10.0) / 10.0), "ctxTrain": i.ctx_train.filter(|c| *c > 0),
    });
    if table == parts::Table::Missing {
        out["needs"] = json!(format!("This model also needs its lookup table (the \"Engram\" file for {}). Put that file in the same folder before you use the model.", if i.basename.is_empty() { "it" } else { &i.basename }));
    }
    if let Some(c) = &card {
        let bench = &c["benchmark"];
        let benchmarked = if truthy(bench.get("date")) { bench["date"].clone() } else { json!(if truthy(Some(bench)) { "yes" } else { "" }) };
        out["card"] = json!({ "family": c["family"], "jobs": c["jobs"], "madeByBob": c["madeByBob"], "benchmarked": benchmarked });
        let mm = st(c, "mmproj");
        if !mm.is_empty() && std::fs::metadata(mm).is_ok_and(|m| m.is_file()) {
            out["mmproj"] = json!(mm);
        }
    }
    Ok(out)
}

/// inspect_own for a file to run: any part of a split model stands for the whole (the engine opens part 1), and all of
/// it has to be there.
pub(crate) fn inspect_model(file: &str) -> Result<Value, String> {
    let file = js::trim(file);
    let one = parts::first(Path::new(file));
    if Path::new(file).is_file() {
        if let Some((_, why)) = parts::missing(&one) {
            return Err(format!("This model is split into parts, and {why}. Put all its parts in one folder."));
        }
        if gguf::info(&one).is_some_and(|i| i.table_only) {
            return Err("This file is a lookup table that belongs to another model. Add that model instead; its table is found by itself when both are in one folder.".into());
        }
        return inspect_own(&js::ps(&one));
    }
    inspect_own(file)
}

/// Whether a file's own name is only a converter's leftovers ("hf 256x23B"): a folder word and sizes, so the file
/// name says more.
fn says_nothing(name: &str) -> bool {
    const LEFTOVERS: &[&str] = &["hf", "gguf", "model", "models", "merged", "output", "out", "checkpoint", "ckpt", "snapshot", "final", "tmp", "temp", "export", "converted"];
    name.to_lowercase().split(|c: char| c.is_whitespace() || "-_./".contains(c)).filter(|w| !w.is_empty()).all(|w| {
        let size = w.starts_with(|c: char| c.is_ascii_digit()) && w.chars().all(|c| c.is_ascii_digit() || "xbmk".contains(c));
        size || LEFTOVERS.contains(&w)
    })
}

/// own-models.js ownId: own-<the name in small letters>, with -2, -3 ... when taken.
pub(crate) fn own_id(name: &str, list: &[Value]) -> String {
    let low = if name.is_empty() { "brain".to_string() } else { name.to_lowercase() };
    let mut dashed = String::new();
    for c in low.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            dashed.push(c);
        } else if !dashed.ends_with('-') {
            dashed.push('-');
        }
    }
    let cut: String = dashed.trim_matches('-').chars().take(30).collect();
    let base = format!("own-{}", if cut.is_empty() { "brain" } else { &cut });
    let (mut id, mut n) = (base.clone(), 2);
    while list.iter().any(|o| st(o, "id") == id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// paramsOf: how big a brain is from its header name or file name ("35B" -> 35).
fn params_of(info_name: &str, file: &str) -> Option<f64> {
    let label = [info_name.to_string(), base_name(file)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ").to_lowercase();
    let c: Vec<char> = label.chars().collect();
    let an = |x: char| x.is_ascii_lowercase() || x.is_ascii_digit();
    for i in 0..c.len() {
        if i > 0 && an(c[i - 1]) {
            continue;
        }
        let mut j = i;
        if c.get(j) == Some(&'e') {
            j += 1;
        }
        let d0 = j;
        while c.get(j).is_some_and(char::is_ascii_digit) {
            j += 1;
        }
        if j == d0 {
            continue;
        }
        let int_end = j;
        let mut end = None;
        if c.get(j) == Some(&'.') {
            let mut k = j + 1;
            while c.get(k).is_some_and(char::is_ascii_digit) {
                k += 1;
            }
            if k > j + 1 && c.get(k) == Some(&'b') && !c.get(k + 1).is_some_and(|x| an(*x)) {
                end = Some(k);
            }
        }
        if end.is_none() && c.get(int_end) == Some(&'b') && !c.get(int_end + 1).is_some_and(|x| an(*x)) {
            end = Some(int_end);
        }
        if let Some(e) = end {
            return c[d0..e].iter().collect::<String>().parse().ok();
        }
    }
    None
}

/// jobsFor: the jobs offered for a brain of this size.
fn jobs_for(params: Option<f64>, vision: bool) -> Vec<&'static str> {
    let mut j = vec!["bob", "office", "ledger", "scout", "painter"];
    if params.is_none_or(|p| p <= 8.0) {
        j.push("small");
    }
    if params.is_none_or(|p| p >= 12.0) {
        j.extend(["deep", "reviewer"]);
    }
    if params.is_none_or(|p| p >= 7.0) {
        j.push("tinker");
    }
    if vision {
        j.push("eyes");
    }
    j
}

/// ownEntry: the catalogue-shaped entry for one of your own brains.
fn own_entry(o: &Value) -> Value {
    let gguf = st(o, "gguf").to_string();
    let mmproj = st(o, "mmproj").to_string();
    let md = std::fs::metadata(&gguf).ok();
    let here = md.as_ref().is_some_and(|m| m.is_file());
    let size = if here { parts::disk_bytes(Path::new(&gguf)) } else { 0 };
    let held = parts::held_bytes(Path::new(&gguf)).unwrap_or(0);
    let info = if here { gguf::info(Path::new(&gguf)) } else { None };
    let card = if here { read_card(&gguf) } else { None };
    let params = card.as_ref().and_then(|c| c["params"].as_f64()).filter(|p| *p != 0.0).or_else(|| params_of(info.as_ref().map(|i| i.name.as_str()).unwrap_or(""), &gguf));
    let size_gb = js::round(size as f64 / 1e9 * 10.0) / 10.0;
    let vision = !mmproj.is_empty();
    let where_ = format!("From your own file: {}{}.", base_name(&gguf), if vision { format!(", with the picture reader {}", base_name(&mmproj)) } else { String::new() });
    let card_jobs: Vec<Value> = card.as_ref().map(|c| c["jobs"].as_array().cloned().unwrap_or_default().into_iter().filter(|j| j != "eyes" || vision).collect()).unwrap_or_default();
    let cut = card
        .as_ref()
        .filter(|c| !st(&c["cutFrom"], "name").is_empty())
        .map(|c| {
            let by = st(&c["cutFrom"], "by");
            let kept = st(c, "expertsKept");
            format!("Cut from {}{}{}.", if by.is_empty() { String::new() } else { format!("{by}'s ") }, st(&c["cutFrom"], "name"), if kept.is_empty() { String::new() } else { format!(", keeping {kept} experts") })
        })
        .unwrap_or_default();
    let arch = info.as_ref().map(|i| i.arch.clone()).unwrap_or_default();
    let diffusion = DIFFUSION_ARCHS.contains(&arch.to_lowercase().as_str());
    let what = if diffusion {
        format!("{where_} A diffusion brain ({arch}): it writes a whole block at once, which Bob's chat can't run. Try it in the Lab: Learn, Diffusion brains.")
    } else if let Some(c) = &card {
        [st(c, "what").to_string(), cut, format!("{where_} Its brain card says what it's for.")].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ")
    } else {
        let ctx = info.as_ref().and_then(|i| i.ctx_train).filter(|c| *c > 0);
        format!(
            "{where_} Bob only knows what the file says: {}{}{}. How well it does its jobs is for you to judge.",
            params.map(|p| format!("about {}B", js::num_text(p))).unwrap_or_else(|| "size unknown".into()),
            if arch.is_empty() { String::new() } else { format!(", {arch}") },
            ctx.map(|c| format!(", made for up to {}K", js::num_text(js::round(c as f64 / 1024.0)))).unwrap_or_default()
        )
    };
    let mut e = Map::new();
    e.insert("id".into(), o["id"].clone());
    e.insert("name".into(), o["name"].clone());
    e.insert("family".into(), json!(card.as_ref().map(|c| st(c, "family")).filter(|f| !f.is_empty()).unwrap_or(OWN_FAMILY)));
    e.insert("category".into(), json!("chat"));
    e.insert("own".into(), json!(true));
    e.insert(
        "jobs".into(),
        if diffusion {
            json!([])
        } else if !card_jobs.is_empty() {
            Value::Array(card_jobs)
        } else {
            json!(jobs_for(params, vision))
        },
    );
    if diffusion {
        e.insert("diffusion".into(), json!(true));
    }
    e.insert("what".into(), json!(what));
    e.insert("sizeGB".into(), js::num(size_gb));
    let held_gb = js::round(held as f64 / 1e9 * 10.0) / 10.0;
    if held_gb < size_gb {
        e.insert("heldGB".into(), js::num(held_gb));
    }
    let vram = card.as_ref().and_then(|c| c["vramGB"].as_f64()).filter(|v| *v != 0.0);
    e.insert(
        "vramGB".into(),
        match vram {
            Some(v) => js::num(v),
            None if size_gb != 0.0 => js::num((held_gb * 1.15).ceil().max(2.0)),
            None => Value::Null,
        },
    );
    if let Some(p) = params.filter(|p| *p != 0.0) {
        e.insert("params".into(), js::num(p));
    }
    if let Some(c) = &card {
        e.insert("card".into(), json!(true));
        if is_true(c.get("madeByBob")) {
            e.insert("madeByBob".into(), json!(true));
        }
        if !st(c, "published").is_empty() {
            e.insert("published".into(), c["published"].clone());
        }
        if let Some(b) = c.get("benchmark") {
            e.insert("bench".into(), json!(bench_line(b)));
            if !st(b, "report").is_empty() {
                e.insert("benchReport".into(), b["report"].clone());
            }
        }
    }
    e.insert("license".into(), json!(card.as_ref().map(|c| st(c, "license")).filter(|f| !f.is_empty()).unwrap_or("As its maker says")));
    e.insert("pick".into(), json!("optional"));
    e.insert("trial".into(), json!(true));
    e.insert(
        "trialNote".into(),
        json!(if card.is_some() { "Your own file; you pick it yourself, Bob never recommends it over the ones he knows." } else { "Your own file; Bob never recommends it over the ones he knows." }),
    );
    e.insert("files".into(), json!([]));
    e.insert("ownFile".into(), json!(gguf));
    if vision {
        e.insert("ownMmproj".into(), json!(mmproj));
    }
    let mut located = Map::new();
    if here {
        located.insert("gguf".into(), json!(gguf));
        if vision {
            located.insert("mmproj".into(), json!(mmproj));
        }
    }
    e.insert(
        "status".into(),
        if here {
            json!({ "state": "installed", "where": ["your file"], "located": located, "canDownload": false })
        } else {
            json!({ "state": "missing", "where": [], "located": {}, "canDownload": false, "gone": true })
        },
    );
    Value::Object(e)
}

/// ownEntries.
pub fn own_entries(cfg: &Value) -> Vec<Value> {
    config::clean_own_models(cfg.get("ownModels")).iter().map(own_entry).collect()
}

/// fileLabel: a brain's name, with "(your own file)" or "(Bob's own brain)" when that's unusual.
fn file_label(entry: &Value, gguf: Option<&str>) -> String {
    let tag = if is_true(entry.get("madeByBob")) {
        MADE_BY_BOB
    } else if let Some(g) = gguf.filter(|g| !g.is_empty()) {
        let s = g.to_lowercase().replace('\\', "/");
        let id = st(entry, "id").to_lowercase();
        let mine = s.contains("/models/bob/") || (!id.is_empty() && s.contains(&format!("/models/{id}/")));
        if mine {
            ""
        } else {
            YOUR_OWN_FILE
        }
    } else {
        ""
    };
    let name = js::string(get(entry, "name"));
    if tag.is_empty() {
        name
    } else {
        format!("{name} ({tag})")
    }
}

// ---------------------------------------------------------------- downloads (ModelShop.loadDownloads, downloadsView)

/// inn/bob/downloads.json.
pub(crate) fn downloads_file(cfg: &Value) -> PathBuf {
    Path::new(cfg["dataDir"].as_str().unwrap_or("")).join("downloads.json")
}

/// ModelShop.loadDownloads: the list as Node holds it once started (old finished ones dropped, an unfinished one
/// paused, or queued again with "resume after restart" on).
pub(crate) fn load_downloads(cfg: &Value) -> Vec<Value> {
    let list = js::read_json_strict(&downloads_file(cfg)).and_then(|v| v.as_array().cloned()).unwrap_or_default();
    let keep = js::now_ms() - 7.0 * 864e5;
    let resume = at(cfg, &["downloads", "resumeOnStart"]) == Some(&json!(true)) || cfg.get("resumeJobs") == Some(&json!(true));
    list.into_iter()
        .filter(|d| truthy(Some(d)) && d.get("id").is_some_and(Value::is_string) && truthy(get(d, "name")))
        .filter(|d| !(matches!(st(d, "state"), "done" | "cancelled") && js::number(Some(js::or(get(d, "doneAt"), &json!(0)))) < keep))
        .map(|mut d| {
            let s = st(&d, "state").to_string();
            if s == "downloading" || s == "queued" {
                if resume {
                    d["state"] = json!("queued");
                    d["retryAt"] = json!(0);
                } else {
                    d["state"] = json!("paused");
                    d["note"] = json!(if s == "downloading" { "Bob was closed while this was downloading. Press Resume to carry on." } else { "Waiting from last time. Press Resume to start it." });
                }
            }
            d
        })
        .collect()
}

fn downloads_view(cfg: &Value) -> Vec<Value> {
    downloads_view_of(load_downloads(cfg))
}

/// ModelShop.downloadsView, with nothing running (shop.rs adds the progress of the ones that are).
pub(crate) fn downloads_view_of(list: Vec<Value>) -> Vec<Value> {
    list.into_iter()
        .map(|d| {
            let mut o = Map::new();
            for k in ["id", "name", "kind", "state", "addedAt", "doneAt", "error", "note", "tries", "retryAt", "viaOllama"] {
                if let Some(v) = d.get(k) {
                    o.insert(k.into(), v.clone());
                }
            }
            o.insert("phase".into(), if truthy(get(&d, "state")) { d["state"].clone() } else { d.get("state").cloned().unwrap_or(Value::Null) });
            o.insert("done".into(), js::nullish(get(&d, "done"), &json!(0)).clone());
            o.insert("total".into(), js::nullish(get(&d, "total"), &json!(0)).clone());
            o.insert("rate".into(), json!(0));
            o.insert("eta".into(), Value::Null);
            if o.get("phase") == Some(&Value::Null) && d.get("state").is_none() {
                o.remove("phase");
            }
            Value::Object(o)
        })
        .collect()
}

// ---------------------------------------------------------------- the routes

/// sessions.js sessionBrains(cfg, { picked: true }).
pub fn session_brains_picked(cfg: &Value) -> Map<String, Value> {
    let sb = cfg.get("sessionBrains").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!({}));
    let or = |k: &str, d: Value| if truthy(get(&sb, k)) { sb[k].clone() } else { d };
    let mut out = Map::new();
    out.insert("small".into(), if sb.get("small") == Some(&json!("")) { json!("") } else { or("small", json!("gemma4:e4b")) });
    let g = get(&sb, "gaming");
    out.insert(
        "gaming".into(),
        if g == Some(&json!("")) {
            json!("")
        } else if truthy(g) && !js::string(g).to_lowercase().contains("e4b") {
            g.unwrap().clone()
        } else {
            json!("qwen3-4b")
        },
    );
    for k in ["coding", "office", "deep"] {
        out.insert(k.into(), or(k, json!("")));
    }
    out
}

/// inUseIds: the models in a slot right now.
pub fn in_use_ids(cfg: &Value) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let slots = cfg.get("models").and_then(Value::as_object).cloned().unwrap_or_default();
    for v in slots.values().chain(session_brains_picked(cfg).values()) {
        if let Some(s) = v.as_str().filter(|s| !s.is_empty()) {
            if !out.iter().any(|x| x == s) {
                out.push(s.into());
            }
        }
    }
    out
}

/// Loose files as models: a split model is one entry (its size every part's, its path part 1's), left out when part 1
/// is a listed model's; and a lookup table that belongs to a model isn't one.
fn whole_models(files: Vec<Value>, known: &[String]) -> Vec<Value> {
    static TABLE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| re("(?i)engram|n-?gram"));
    let mut out: Vec<Value> = Vec::new();
    for mut f in files {
        let path = st(&f, "path").to_string();
        let name = base_name(&path);
        if table.is_match(&name) && gguf::info(Path::new(&path)).is_some_and(|i| i.table_only) {
            continue;
        }
        // Without part 1 it can't be opened: its parts are shown as the files they are.
        if let Some((whole, of)) = parts::whole_name(&name).filter(|_| parts::first(Path::new(&path)).is_file()) {
            let one = js::ps(&parts::first(Path::new(&path)));
            if known.contains(&one.to_lowercase()) {
                continue;
            }
            if let Some(o) = out.iter_mut().find(|o| st(o, "path") == one) {
                o["size"] = json!(o["size"].as_u64().unwrap_or(0) + f["size"].as_u64().unwrap_or(0));
                continue;
            }
            f["path"] = json!(one);
            f["name"] = json!(format!("{whole} ({of} parts)"));
        }
        out.push(f);
    }
    out
}

/// ModelShop.list() and the GET /api/models wrapping around it.
pub fn list(cfg: &Value, m: &Machine) -> Value {
    let cat = catalog::current(cfg);
    let scan = found(cfg);
    let ollama = Ollama::read(cfg);
    let mut models: Vec<Value> = Vec::new();
    for e in cat["models"].as_array().into_iter().flatten() {
        let mut x = e.clone();
        x["files"] = Value::Array(js::concat_list(get(e, "files")).iter().map(|f| json!({ "name": save_name_of(f), "role": f.get("role").cloned().unwrap_or(Value::Null) })).collect());
        if x["files"].as_array().is_some_and(|a| a.iter().any(|f| f["role"].is_null())) {
            for f in x["files"].as_array_mut().unwrap() {
                if f["role"].is_null() {
                    f.as_object_mut().unwrap().remove("role");
                }
            }
        }
        x["rentAs"] = json!(rent_as_of(e));
        x["status"] = status_of(cfg, m, &scan, e, &ollama);
        models.push(x);
    }
    models.extend(own_entries(cfg));
    let known: Vec<String> = models.iter().flat_map(|x| x["status"]["located"].as_object().map(|o| o.values().map(|p| js::string(Some(p)).to_lowercase()).collect::<Vec<_>>()).unwrap_or_default()).collect();
    let extras: Vec<Value> = scan["files"].as_array().into_iter().flatten().filter(|f| !known.contains(&st(f, "path").to_lowercase()) && st(f, "owner") != "Ollama").cloned().collect();
    let extras = whole_models(extras, &known);
    // The added-brain sweep (Node saves its result; here it only shapes this answer).
    let (got, removed_now) = catalog::sweep_added(&models, cfg.get("catalogAddedGot").unwrap_or(&json!([])), cfg.get("catalogRemoved").unwrap_or(&json!([])));
    let swept = got != js::concat_list(cfg.get("catalogAddedGot")) || removed_now != js::concat_list(cfg.get("catalogRemoved"));
    let removed_ids = if swept { json!(clean_removed(&removed_now)) } else { cfg.get("catalogRemoved").cloned().unwrap_or(json!([])) };
    let (models, removed) = catalog::split_removed(models, &removed_ids, &in_use_ids(cfg));
    let mut active = Map::new();
    active.insert("engine".into(), cfg.get("engine").cloned().unwrap_or(Value::Null));
    if let Some(v) = cfg.get("models") {
        active.insert("models".into(), v.clone());
    }
    if let Some(v) = at(cfg, &["painter", "engine"]) {
        active.insert("painter".into(), v.clone());
    }
    if let Some(v) = at(cfg, &["stt", "provider"]) {
        active.insert("stt".into(), v.clone());
    }
    if active.get("engine") == Some(&Value::Null) && cfg.get("engine").is_none() {
        active.remove("engine");
    }
    let mut out = Map::new();
    for k in ["categories", "packs"] {
        if let Some(v) = cat.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    out.insert("models".into(), Value::Array(models));
    out.insert("extras".into(), Value::Array(extras));
    out.insert("engines".into(), Value::Array(setup::engine_status(cfg, m)));
    out.insert("engineChoices".into(), setup::engine_choices(cfg, m));
    out.insert("bigBrains".into(), if truthy(get(&cat, "bigBrains")) { cat["bigBrains"].clone() } else { json!([]) });
    out.insert("updated".into(), if truthy(get(&cat, "updated")) { cat["updated"].clone() } else { json!("") });
    out.insert("scannedAt".into(), scan.get("at").cloned().unwrap_or(Value::Null));
    if scan.get("at").is_none() {
        out.remove("scannedAt");
    }
    // Left out until the first look at the drives (Bob sends '').
    if let Some(l) = crate::model_find::read_links(cfg) {
        out.insert("drivesText".into(), json!(crate::model_find::summary(&l)));
    }
    out.insert("ollamaRunning".into(), json!(ollama.live.is_some()));
    out.insert("job".into(), Value::Null);
    out.insert("downloads".into(), Value::Array(downloads_view(cfg)));
    out.insert("active".into(), Value::Object(active));
    out.insert("removed".into(), Value::Array(removed));
    // Other Bobs' rooms come from their Bob-Net hellos, which only Node holds.
    out.insert("bobNet".into(), json!([]));
    Value::Object(out)
}

/// config.js cleanRemoved.
fn clean_removed(v: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    for k in v {
        let ok = k.as_str().is_some_and(|s| js::chars_ok(s, 1, 100, |c| js::word(c) || matches!(c, '.' | ':' | '/' | '-')));
        if ok && !out.contains(k) {
            out.push(k.clone());
        }
    }
    out.truncate(500);
    out
}

/// GET /api/models.
pub fn get_models(b: &Brain, _c: &Call) -> Reply {
    freshen(b);
    let mut v = list(&b.cfg(), &b.machine);
    // While the shop holds the download list (group "model-writes"), its running downloads show their progress.
    if let Some(shop) = b.shop.get() {
        v["job"] = shop.job();
        v["downloads"] = Value::Array(shop.view());
    }
    Reply::ok(v)
}

/// canHear: a catalogue brain that hears (the voice job, with a reader file).
pub(crate) fn can_hear(e: &Value) -> bool {
    let files = js::concat_list(get(e, "files"));
    js::concat_list(get(e, "jobs")).iter().any(|j| j == "voice") && files.iter().any(|f| st(f, "role") == "gguf") && files.iter().any(|f| st(f, "role") == "mmproj")
}

/// Ollama's capabilities for a brain (engine.show), asked only with Ollama as the engine; [] otherwise or on any error.
fn ollama_caps(cfg: &Value, name: &str, wait: Duration) -> Vec<Value> {
    if cfg["engine"] != "ollama" {
        return vec![];
    }
    ollama_call(&ollama_url(cfg), "POST", "/api/show", Some(&json!({ "model": name })), wait).and_then(|v| v.get("capabilities").and_then(Value::as_array).cloned()).unwrap_or_default()
}

/// ModelShop.roles().
pub fn roles(cfg: &Value, m: &Machine) -> Value {
    let cat = catalog::current(cfg);
    let entries: Vec<Value> = cat["models"].as_array().cloned().unwrap_or_default();
    let scan = found(cfg);
    let ollama = Ollama::read(cfg);
    let names = ollama.names();
    let skip = re(r"embed|-base\b|:.*-base");
    let mut ll: Vec<String> = names.iter().filter(|n| !skip.is_match(n)).cloned().collect();
    ll.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let mut llms: Vec<Value> = ll
        .iter()
        .map(|n| {
            let hit = entries.iter().find(|x| x.get("ollama").and_then(Value::as_str) == Some(n.as_str()));
            let mut o = json!({ "value": n, "label": hit.map(|e| format!("{} ({n})", js::string(get(e, "name")))).unwrap_or_else(|| n.clone()) });
            if hit.is_none() {
                o["caps"] = Value::Array(ollama_caps(cfg, n, Duration::from_secs(3)));
            }
            o
        })
        .collect();
    let mut own_embed: Vec<Value> = Vec::new();
    let mut opts: Map<String, Value> = Map::new();
    for k in ["images", "edit", "video", "voice", "speech", "music", "sfx"] {
        opts.insert(k.into(), json!([]));
    }
    opts["speech"] = json!([{ "value": "windows", "label": "Windows voices (built in)" }]);
    let push = |opts: &mut Map<String, Value>, k: &str, v: Value| {
        if let Some(a) = opts.get_mut(k).and_then(Value::as_array_mut) {
            a.push(v);
        }
    };
    let (music, sfx) = setup::audio_ready(cfg, m);
    if music {
        push(&mut opts, "music", json!({ "value": "ace-step", "label": "ACE-Step (audio tools)" }));
    }
    if sfx {
        push(&mut opts, "sfx", json!({ "value": "audioldm2", "label": "AudioLDM 2 (audio tools, personal use)" }));
    }
    if setup::voices_ready(cfg, m).1 {
        push(&mut opts, "speech", json!({ "value": "chatterbox", "label": "Chatterbox (graphics card, most natural)" }));
    }
    let mut located: Vec<Map<String, Value>> = Vec::with_capacity(entries.len());
    for e in &entries {
        let s = status_of(cfg, m, &scan, e, &ollama);
        let loc = s["located"].as_object().cloned().unwrap_or_default();
        located.push(loc.clone());
        if s["state"] != "installed" {
            continue;
        }
        let gguf = loc.get("gguf").and_then(Value::as_str);
        if st(e, "category") == "embed" {
            if let Some(g) = gguf {
                own_embed.push(json!({ "value": e["id"], "label": file_label(e, Some(g)) }));
            }
            continue;
        }
        if let Some(g) = gguf {
            if !llms.iter().any(|l| l["value"] == e["id"]) {
                llms.push(json!({ "value": e["id"], "label": file_label(e, Some(g)) }));
            }
        }
        if truthy(at(e, &["use", "painter", "sdcpp", "edit"])) {
            push(&mut opts, "edit", json!({ "value": e["id"], "label": e.get("name").cloned().unwrap_or(Value::Null) }));
        } else if opts.contains_key(st(e, "category")) {
            push(&mut opts, st(e, "category"), json!({ "value": e["id"], "label": e.get("name").cloned().unwrap_or(Value::Null) }));
        }
    }
    for o in own_entries(cfg) {
        if o["status"]["state"] == "installed" && !llms.iter().any(|l| l["value"] == o["id"]) {
            let mut caps = vec![json!("completion"), json!("tools")];
            if truthy(get(&o, "ownMmproj")) {
                caps.push(json!("vision"));
            }
            llms.push(json!({ "value": o["id"], "label": format!("{} ({})", st(&o, "name"), if is_true(o.get("madeByBob")) { MADE_BY_BOB } else { YOUR_OWN_FILE }), "caps": caps }));
        }
    }
    let comfy = at(cfg, &["comfy", "workflowFile"]).filter(|v| truthy(Some(v))).map(|v| js::exists(Path::new(&js::string(Some(v))))).unwrap_or(false);
    if comfy {
        push(&mut opts, "images", json!({ "value": "comfy", "label": "ComfyUI (my own workflow)" }));
    }
    // Maestro's own models, while it is switched on (maestro.enabled) and answering.
    let maestro = crate::maestro::models(cfg);
    for mm in &maestro {
        let note = if mm["downloaded"] == json!(false) { ", downloads on first use" } else { "" };
        push(&mut opts, st(mm, "kind"), json!({ "value": format!("maestro:{}", st(mm, "modelType")), "label": format!("Maestro: {}{note}", st(mm, "label")), "group": "maestro" }));
    }
    for (i, e) in entries.iter().enumerate() {
        if !can_hear(e) {
            continue;
        }
        let loc = &located[i];
        if loc.contains_key("gguf") && loc.contains_key("mmproj") {
            if let Some(a) = opts.get_mut("voice").and_then(Value::as_array_mut) {
                a.insert(0, json!({ "value": format!("be:{}", st(e, "id")), "label": format!("{} on Brain Engine (processor)", js::string(get(e, "name"))) }));
            }
        }
    }
    let stt_model = at(cfg, &["stt", "model"]).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "gemma4:e4b".into());
    if ollama_on(cfg) && (names.contains(&stt_model) || names.iter().any(|n| n == "gemma4:e4b")) {
        push(&mut opts, "voice", json!({ "value": "ollama:gemma4:e4b", "label": "Gemma 4 E4B through Ollama" }));
    }
    let p = cfg.get("painter").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!({}));
    let loc_of = |i: usize, role: &str| located[i].get(role).and_then(Value::as_str).map(String::from);
    let find_id = |pred: &dyn Fn(usize, &Value) -> bool| entries.iter().enumerate().find(|(i, e)| pred(*i, e)).map(|(_, e)| js::string(get(e, "id"))).unwrap_or_default();
    let diff_of = |k: &str| at(&p, &["sdcpp", k, "diffusionModel"]).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v)));
    let img_now = if st(&p, "engine") == "comfy" {
        if comfy {
            "comfy".to_string()
        } else {
            String::new()
        }
    } else {
        match diff_of("image") {
            Some(d) => find_id(&|i, e| st(e, "category") == "images" && truthy(at(e, &["use", "painter"])) && loc_of(i, "diffusionModel").as_deref() == Some(d.as_str())),
            None => String::new(),
        }
    };
    let vid_now = match diff_of("video") {
        Some(d) => find_id(&|i, e| st(e, "category") == "video" && loc_of(i, "diffusionModel").as_deref() == Some(d.as_str())),
        None => String::new(),
    };
    let stt = cfg.get("stt").cloned().unwrap_or(Value::Null);
    let stt_now = match setup::stt_provider(cfg, m).as_str() {
        "whispercpp" => match get(&stt, "model").filter(|v| truthy(Some(v))) {
            Some(mo) => {
                let mo = js::string(Some(mo));
                find_id(&|i, e| st(e, "category") == "voice" && loc_of(i, "model").as_deref() == Some(mo.as_str()))
            }
            None => String::new(),
        },
        "ollama" => format!("ollama:{stt_model}"),
        "brainengine" => {
            let want = if st(&stt, "provider") == "brainengine" && truthy(get(&stt, "model")) { js::string(get(&stt, "model")) } else { "gemma4-e4b".into() };
            let want = format!("be:{want}");
            if opts["voice"].as_array().is_some_and(|a| a.iter().any(|o| o["value"] == *want.as_str())) {
                want
            } else {
                String::new()
            }
        }
        _ => String::new(),
    };
    let mz = cfg.get("maestro").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!({}));
    let img_cur = if st(&p, "engine") == "maestro" && truthy(get(&mz, "image")) { format!("maestro:{}", js::string(get(&mz, "image"))) } else { img_now };
    let vid_cur = if truthy(get(&mz, "video")) { format!("maestro:{}", js::string(get(&mz, "video"))) } else { vid_now };
    let tts = cfg.get("tts").cloned().unwrap_or(Value::Null);
    let tp = st(&tts, "provider");
    let speech_now = match tp {
        "piper" | "kokoro" => {
            let hit = match get(&tts, "model").filter(|v| truthy(Some(v))) {
                Some(mo) => {
                    let mo = js::string(Some(mo));
                    find_id(&|i, e| st(e, "category") == "speech" && at(e, &["use", "tts", "provider"]).and_then(Value::as_str) == Some(tp) && loc_of(i, "model").as_deref() == Some(mo.as_str()))
                }
                None => String::new(),
            };
            if !hit.is_empty() {
                hit
            } else if tp == "kokoro" {
                "kokoro-v1".into()
            } else {
                String::new()
            }
        }
        "chatterbox" => "chatterbox".into(),
        _ => "windows".into(),
    };
    let edit_now = match diff_of("edit") {
        Some(d) => find_id(&|i, e| truthy(at(e, &["use", "painter", "sdcpp", "edit"])) && loc_of(i, "diffusionModel").as_deref() == Some(d.as_str())),
        None => String::new(),
    };
    let mut current = Map::new();
    for (id, _, _, kind) in JOBS {
        if *kind == "llm" {
            current.insert((*id).into(), at(cfg, &["models", id]).filter(|v| truthy(Some(v))).cloned().unwrap_or(json!("")));
        }
    }
    current.insert("image".into(), json!(img_cur));
    current.insert("edit".into(), json!(edit_now));
    current.insert("video".into(), json!(vid_cur));
    current.insert("voice".into(), json!(stt_now));
    current.insert("speech".into(), json!(speech_now));
    current.insert("music".into(), json!(if music { "ace-step" } else { "" }));
    current.insert("sfx".into(), json!(if sfx { "audioldm2" } else { "" }));
    let mut emb: Vec<String> = names.iter().filter(|n| n.contains("embed")).cloned().collect();
    emb.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let embed: Vec<Value> = own_embed.into_iter().chain(emb.into_iter().map(|n| json!({ "value": n, "label": n }))).collect();
    let emb_now = at(cfg, &["housekeeping", "embedModel"]).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| "nomic-embed-text".into());
    current.insert(
        "embed".into(),
        embed.iter().find(|o| st(o, "value") == emb_now || st(o, "value").split(':').next() == Some(emb_now.as_str())).map(|o| o["value"].clone()).unwrap_or(json!("")),
    );
    let mut options = Map::new();
    options.insert("llm".into(), Value::Array(llms));
    for (k, v) in opts {
        options.insert(k, v);
    }
    options.insert("embed".into(), Value::Array(embed));
    json!({
        "jobs": JOBS.iter().map(|(id, label, what, kind)| json!({ "id": id, "label": label, "what": what, "kind": kind })).collect::<Vec<_>>(),
        "options": options,
        "current": current,
        "maestroRunning": !maestro.is_empty()
    })
}

/// GET /api/roles.
pub fn get_roles(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(roles(&b.cfg(), &b.machine))
}

/// platform.js cpuName: the processor's name without the maker's marks.
pub fn cpu_name(model: &str) -> String {
    let mut s = js::trim(model).to_string();
    for (p, all) in [(r"(?i)\((R|TM)\)", true), (r"(?i)\b(AMD|Intel)\s+", false), (r"(?i)\s+(w/|with)\s+Radeon.*$", false), (r"(?i)\s+\d+-Core\b.*$", false), (r"(?i)\s+(CPU|Processor)\b.*$", false), (r"\s+@.*$", false)] {
        s = if all { re(p).replace_all(&s, "").into_owned() } else { re(p).replace(&s, "").into_owned() };
    }
    js::trim(&js::squash_space(&s)).to_string()
}

/// platform.js specLine: the computer's name tag.
fn spec_line(cpu: &str, gpu: Option<&Value>, ram: Option<f64>) -> String {
    let g = gpu.cloned().unwrap_or(Value::Null);
    let n = |v: &Value| js::string(Some(v));
    if is_true(g.get("integrated")) && truthy(get(&g, "installedRamGB")) {
        let word = {
            let name = st(&g, "name");
            if re(r"(?i)Radeon|\bAMD\b").is_match(name) {
                "Radeon"
            } else if re("(?i)Arc").is_match(name) {
                "Arc"
            } else if re("(?i)Iris").is_match(name) {
                "Iris Xe"
            } else {
                "graphics"
            }
        };
        let r = js::number(get(&g, "reservedGraphicsGB"));
        let split = if is_true(g.get("auto")) || r.is_nan() || r < 2.0 { "shared with graphics as needed".to_string() } else { format!("{} GB set aside for graphics", if r == r.trunc() { js::num_text(r) } else { format!("{r:.1}") }) };
        return [cpu.to_string(), format!("{word} built-in"), format!("{} GB memory ({split})", n(&g["installedRamGB"]))].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" \u{b7} ");
    }
    if is_true(g.get("unified")) {
        let base = if truthy(get(&g, "name")) { n(&g["name"]) } else { cpu.to_string() };
        let base = re(r"\s*\(shared memory\)$").replace(&base, "").into_owned();
        let s = [base, ram.map(|r| format!("{} GB memory", js::num_text(r))).unwrap_or_default()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" \u{b7} ");
        return if s.is_empty() { "specs not read yet".into() } else { s };
    }
    let mut parts = Vec::new();
    if !cpu.is_empty() {
        parts.push(cpu.to_string());
    }
    if is_true(g.get("integrated")) {
        parts.push("built-in graphics".into());
    } else if truthy(get(&g, "name")) {
        let name = re(r"(?i)^GeForce\s+").replace(&re(r"(?i)^NVIDIA\s+").replace(&n(&g["name"]), ""), "").into_owned();
        parts.push(format!("{name}{}", if truthy(get(&g, "vramGB")) { format!(" {} GB", n(&g["vramGB"])) } else { String::new() }));
    }
    if let Some(r) = ram {
        parts.push(format!("{} GB RAM", js::num_text(r)));
    }
    if parts.is_empty() {
        "specs not read yet".into()
    } else {
        parts.join(" \u{b7} ")
    }
}

/// fit.js packFor: the starter set for this computer.
pub(crate) fn pack_for(packs: &[Value], vram: f64, integrated: bool, arm: bool, ram: f64) -> Option<Value> {
    let of = |want_arm: bool| packs.iter().filter(move |p| truthy(get(p, "arm")) == want_arm);
    if arm {
        let a: Vec<&Value> = of(true).collect();
        if !a.is_empty() {
            return a.iter().find(|p| ram >= js::number(get(p, "minRamGB"))).or(a.last()).map(|p| (*p).clone());
        }
    }
    let pc: Vec<&Value> = of(false).collect();
    if integrated {
        if let Some(p) = pc.iter().find(|p| truthy(get(p, "integrated"))) {
            return Some((*p).clone());
        }
    }
    let cards: Vec<&&Value> = pc.iter().filter(|p| !truthy(get(p, "integrated"))).collect();
    cards.iter().find(|p| vram >= js::number(get(p, "minVramGB"))).or(cards.last()).map(|p| (**p).clone())
}

/// ModelShop.hardware(), from the Machine.
pub fn hardware(cfg: &Value, m: &Machine) -> Value {
    let gpu = m.gpu.clone();
    let free = (m.disk_free)(&agent_dir(cfg)).map(|b| js::num(js::round(b as f64 / 1e9))).unwrap_or(Value::Null);
    let vram = gpu.as_ref().and_then(|g| g.get("vramGB")).filter(|v| !v.is_null()).or_else(|| cfg.get("gpuVramGB").filter(|v| !v.is_null())).cloned().unwrap_or(json!(0));
    let total = m.total_mem.unwrap_or(0) as f64;
    let ram = js::round(total / 1024f64.powi(3));
    let ram_v = if ram != 0.0 && !ram.is_nan() { js::num(ram) } else { Value::Null };
    let board = m.os() == "linux" && m.arch == "arm64";
    let integrated = gpu.as_ref().is_some_and(|g| truthy(get(g, "integrated")));
    let cat = catalog::current(cfg);
    let packs = cat["packs"].as_array().cloned().unwrap_or_default();
    let pack = pack_for(&packs, js::number(Some(&vram)), integrated, board, js::number(Some(&ram_v)));
    let cpu = cpu_name(&m.cpu_model);
    let shown = crate::host::shown_ram_gb(total).or(if ram != 0.0 { Some(ram) } else { None });
    let mut o = Map::new();
    o.insert("gpu".into(), gpu.clone().unwrap_or(Value::Null));
    o.insert("freeGB".into(), free);
    o.insert("vramGB".into(), if truthy(Some(&vram)) { vram.clone() } else { Value::Null });
    o.insert("ramGB".into(), ram_v);
    if let Some(g) = gpu.as_ref().filter(|g| truthy(get(g, "integrated")) && truthy(get(g, "installedRamGB"))) {
        for k in ["installedRamGB", "reservedGraphicsGB", "visibleRamGB"] {
            if let Some(v) = g.get(k) {
                o.insert(k.into(), v.clone());
            }
        }
    }
    o.insert("board".into(), if board { json!("arm") } else { Value::Null });
    o.insert("suggestedPack".into(), pack.and_then(|p| p.get("id").cloned()).unwrap_or(Value::Null));
    o.insert("cpu".into(), if cpu.is_empty() { Value::Null } else { json!(cpu) });
    o.insert("spec".into(), json!(spec_line(&cpu, gpu.as_ref(), shown)));
    Value::Object(o)
}

/// GET /api/hardware.
pub fn get_hardware(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(hardware(&b.cfg(), &b.machine))
}

/// GET /api/models/caps?name=<brain>.
pub fn get_caps(b: &Brain, c: &Call) -> Reply {
    let name = c.q("name").unwrap_or("");
    if !js::chars_ok(name, 1, 120, |ch| js::word(ch) || matches!(ch, '.' | ':' | '/' | '-')) {
        return Reply::err(400, "bad name");
    }
    let cfg = b.cfg();
    Reply::ok(json!({ "name": name, "caps": ollama_caps(&cfg, name, Duration::from_secs(30)) }))
}

/// GET /api/idle. Nothing runs in Rust before the cut-over: no turn, no queue, no download, no brain loaded. Quiet
/// time is server.js's quietFor: seconds since brain.lastActivity (this brain's start, then the last POST but
/// quitting), or since the chat desk's last activity (a turn's end, the queue) when that is later.
pub fn get_idle(b: &Brain, _c: &Call) -> Reply {
    let mut last = b.last_activity.load(std::sync::atomic::Ordering::SeqCst);
    if let Some(d) = b.agent.get() {
        last = last.max(d.last_activity());
    }
    let quiet = js::round((js::now_ms() - last as f64) / 1000.0);
    let cfg = b.cfg();
    let mut o = json!({ "idle": quiet >= 120.0, "busy": false, "waiting": 0, "downloading": false, "quietForSeconds": js::num(quiet), "loaded": [] });
    if let Some(e) = cfg.get("engine") {
        o["engine"] = e.clone();
    }
    Reply::ok(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_read_from_names() {
        assert_eq!(params_of("Qwen3.6 35B-A3B", "x.gguf"), Some(35.0));
        assert_eq!(params_of("", "/m/gemma-4-e4b-it.gguf"), Some(4.0));
        assert_eq!(params_of("", "/m/tiny-1.5b.gguf"), Some(1.5));
        assert_eq!(params_of("", "/m/abc7bx.gguf"), None);
        assert_eq!(params_of("", "/m/model.gguf"), None);
    }

    #[test]
    fn a_deleted_file_does_not_hide_another_copy() {
        let d = std::env::temp_dir().join(format!("lightsmith-copy-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let copy = js::ps(&d.join("M.gguf"));
        std::fs::write(&copy, "x").unwrap();
        let cfg = json!({ "bobModelsDir": js::ps(&d.join("models")) });
        let scan = json!({ "files": [{ "name": "M.gguf", "path": js::ps(&d.join("gone/M.gguf")) }, { "name": "m.gguf", "path": copy }] });
        let entry = json!({ "id": "m", "category": "chat", "files": [{ "role": "gguf", "saveAs": "M.gguf" }] });
        assert_eq!(locate(&cfg, &scan, &entry).get("gguf"), Some(&json!(copy)));
        std::fs::remove_dir_all(&d).unwrap();
        assert!(locate(&cfg, &scan, &entry).is_empty(), "neither is there");
    }

    #[test]
    fn a_split_model_with_a_separate_table_is_one_model() {
        use crate::engine::parts::tests::{deepseek, engram, temp};
        let d = ["models", "bob", "chat", "DS"].iter().fold(temp("one-model"), |p, x| p.join(x));
        std::fs::create_dir_all(&d).unwrap();
        let one = js::ps(&deepseek(&d));
        // Without its table it can be added, and says what it still needs.
        assert!(st(&inspect_model(&one).unwrap(), "needs").contains("file for DS-1214"));
        let table = js::ps(&engram(&d, "DS-1214-Engram-IQ4_NL.gguf", "DS-1214 Engram tables", 110_000_000_000));
        let files = scan(&json!({ "bobModelsDir": js::ps(&d.parent().unwrap().parent().unwrap()) }));
        assert_eq!(files.len(), 4, "the 4 KB first part is in the scan: {files:?}");
        let shown = whole_models(files.clone(), &[]);
        assert_eq!(shown.len(), 1, "{shown:?}");
        assert_eq!((st(&shown[0], "name"), st(&shown[0], "path"), st(&shown[0], "kind"), shown[0]["size"].as_u64()), ("DS-1214-IQ1_M (3 parts)", one.as_str(), "chat", Some(121_000_004_096)));
        assert!(whole_models(files, &[one.to_lowercase()]).is_empty(), "nothing is left over once it is on the list");
        // Any part stands for the whole.
        let seen = inspect_model(&one.replace("-00001-", "-00002-")).unwrap();
        assert_eq!((st(&seen, "file"), st(&seen, "name"), seen["sizeGB"].as_f64()), (one.as_str(), "DS-1214 GSQ-RCO IQ1_M", Some(231.0)));
        assert!(seen.get("needs").is_none());
        assert!(inspect_model(&table).unwrap_err().contains("belongs to another model"));
        let e = own_entry(&json!({ "id": "own-ds", "name": "DS", "gguf": one }));
        assert_eq!((e["sizeGB"].as_f64(), e["heldGB"].as_f64(), e["vramGB"].as_f64()), (Some(231.0), Some(121.0), Some(140.0)));
        std::fs::remove_file(d.join("DS-1214-IQ1_M-00003-of-00003.gguf")).unwrap();
        assert!(inspect_model(&one).unwrap_err().contains("part 3 of 3 is missing"));
        let _ = std::fs::remove_dir_all(temp("one-model"));
    }

    #[test]
    fn processor_names_lose_the_makers_marks() {
        assert_eq!(cpu_name("Intel(R) Xeon(R) Processor @ 2.30GHz"), "Xeon");
        assert_eq!(cpu_name("AMD Ryzen 7 7840U w/ Radeon 780M Graphics"), "Ryzen 7 7840U");
        assert_eq!(cpu_name("AMD Ryzen 9 7950X 16-Core Processor"), "Ryzen 9 7950X");
    }

    #[test]
    fn loose_files_are_sorted_by_folder_and_name() {
        assert_eq!(guess_kind("/x/models/bob/chat/Qwen3-4B.gguf"), "chat");
        assert_eq!(guess_kind("C:\\ComfyUI\\models\\vae\\ae.safetensors"), "images");
        assert_eq!(owner_of("/x/models/bob/chat/a.gguf"), "Bob");
        assert_eq!(owner_of("/x/.ollama/models/blobs/sha256-1"), "Ollama");
        assert_eq!(owner_of("/x/models/qwen3-4b/a.gguf"), "Bob");
    }

    #[test]
    fn spec_lines_read_like_nodes() {
        assert_eq!(spec_line("Xeon", None, Some(16.0)), "Xeon \u{b7} 16 GB RAM");
        assert_eq!(spec_line("Ryzen 7", Some(&json!({ "name": "NVIDIA GeForce RTX 4070", "vramGB": 12 })), Some(32.0)), "Ryzen 7 \u{b7} RTX 4070 12 GB \u{b7} 32 GB RAM");
    }

    #[test]
    fn the_starter_set_follows_the_card() {
        let packs = config::catalog()["packs"].as_array().unwrap().clone();
        assert_eq!(pack_for(&packs, 0.0, false, false, 16.0).unwrap()["id"], "cpu");
        assert_eq!(pack_for(&packs, 16.0, false, false, 16.0).unwrap()["id"], "big");
        assert_eq!(pack_for(&packs, 8.0, true, false, 16.0).unwrap()["id"], "shared");
        assert_eq!(pack_for(&packs, 0.0, false, true, 8.0).unwrap()["id"], "pi8");
    }

    /// Quiet time counts from the brain's start, then from the last POST but quitting (server.js quietFor); two
    /// minutes of it make Bob idle.
    #[test]
    fn quiet_time_counts_from_the_last_activity() {
        let root = std::env::temp_dir().join(format!("ls-idle-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let b = Brain::with_machine(crate::Home::new(root.join("config.json"), Some(root.clone()), &Value::Null), crate::Machine::test());
        let idle = || get_idle(&b, &Call::get("/api/idle")).body;
        assert_eq!((idle()["quietForSeconds"].clone(), idle()["idle"].clone()), (json!(0), json!(false)));
        let ago = |s: i64| b.last_activity.store(js::now_ms() as i64 - s * 1000, std::sync::atomic::Ordering::SeqCst);
        ago(300);
        assert_eq!((idle()["quietForSeconds"].clone(), idle()["idle"].clone()), (json!(300), json!(true)));
        b.activity("GET", "/api/status");
        b.activity("POST", "/api/quit");
        assert_eq!(idle()["quietForSeconds"], json!(300));
        b.activity("POST", "/api/settings");
        assert_eq!((idle()["quietForSeconds"].clone(), idle()["idle"].clone()), (json!(0), json!(false)));
        ago(119);
        assert_eq!(idle()["idle"], json!(false));
        let _ = std::fs::remove_dir_all(&root);
    }
}
