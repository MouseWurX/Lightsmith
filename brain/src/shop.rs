// The model shop's downloads (models.js ModelShop: the download list, downloadModel's run, piece-download.js), part
// of the cut-over group "model-writes". Every download starts from a click in Bob's window; Bob never downloads a
// model on his own.
//
// The list is Node's: inn/bob/downloads.json read once as loadDownloads leaves it at start (models::load_downloads),
// then held here while this brain runs and written back as saveDownloads writes it (one space). Downloads run on
// their own threads, one at a time (two with downloads.concurrent 2), each file asked for its size and checksum
// first, then fetched in one stream (resumed from its .part) or in 4 or 8 pieces at once (downloads.pieces), checked
// against its pinned size and sha256, and moved into place. Network hiccups get two more tries, after about 15
// seconds and a minute. A download stops on Pause or Cancel, or when nothing comes for two minutes (hang-guard.js
// quietGuard); there is no whole-request timeout.
//
// The web is asked through `outside::Fetch` (curl for real, a fake server in tests). With Ollama as the engine
// (config.json), a brain with an Ollama name is pulled through Ollama on this computer (pullOllama). Each download can
// say which slots it fills once it is in (the equip plan, equip-plan.json). Engines ("engine:<id>") come from their
// release pages (engine_install.rs, with Bob's own installers and the set-ups after a download, workshop.rs), one at a
// time. A brain that needs a Hugging Face account sends the saved HF_TOKEN to huggingface.co only (hf-sign-in.js:
// redirects followed by hand, the key dropped at the first hop to another host), ACE-Step's checkpoints go into its own
// folder at their repo paths, and a brain that comes only through Ollama fails with Node's words when Ollama isn't
// the engine.

use crate::config::{self, Machine};
use crate::js::{self, get, truthy};
use crate::outside::{Cut, Fetch, Opened, Outside};
use crate::{agent, models, Home};
use serde_json::{json, Map, Value};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// hang-guard.js QUIET_DOWNLOAD_MS: two minutes with nothing coming and a download stops (it resumes from there).
pub const QUIET: Duration = Duration::from_secs(120);
/// piece-download.js PIECE_MIN_BYTES: smaller files gain little from pieces.
pub const PIECE_MIN_BYTES: u64 = 256 * 1024 * 1024;
const PIECE_CHOICES: [u64; 2] = [4, 8];
const PIECE_DEFAULT: u64 = 4;

/// Why a download stopped when someone stopped it (ac.abort(reason)).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Stop {
    Pause,
    Cancel,
}

#[derive(Clone)]
struct Active {
    id: String,
    cut: Arc<Cut>,
    why: Arc<Mutex<Option<Stop>>>,
    pubv: Arc<Mutex<Value>>,
    /// An engine (one runs at a time: they unpack into shared folders and may stop llama-server).
    engine: bool,
}

/// What a download fetches: a catalogue brain (with its files looked up, or None through Ollama), or an engine.
enum What {
    Model(Value, Option<Vec<Value>>),
    Engine(String),
}

struct St {
    dl: Vec<Value>,
    active: Vec<Active>,
}

struct Inner {
    home: Home,
    machine: Machine,
    fetch: Arc<dyn Fetch>,
    /// The release lists and the programs an engine install runs (tar, unzip, the Windows trial).
    outside: Arc<dyn Outside>,
    agent: Arc<OnceLock<agent::live::Desk>>,
    st: Mutex<St>,
    /// The size from which a file comes in pieces (ModelShop.pieceMin; tests lower it).
    piece_min: u64,
    /// pumpDownloads' retry timer: a newer pump makes an older timer do nothing (clearTimeout).
    retry_gen: AtomicU64,
    /// The pinned downloads for Bob's installers and set-ups (releases::setup_pins).
    pins: Mutex<Arc<Value>>,
}

/// The download list and the downloads running now. Cheap to clone; clones share one list.
#[derive(Clone)]
pub struct Shop {
    inner: Arc<Inner>,
}

fn st(d: &Value, k: &str) -> String {
    d.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

fn now() -> f64 {
    js::now_ms()
}

/// retry.js jitter: a fixed wait, give or take a quarter.
fn jitter(ms: f64) -> f64 {
    let r = crate::agent::live::random_bytes(4);
    let rand = u32::from_le_bytes([r[0], r[1], r[2], r[3]]) as f64 / (u32::MAX as f64 + 1.0);
    (ms * (0.75 + rand * 0.5)).round().max(0.0)
}

/// models.js modelHostAllowed: https, and Hugging Face, ModelScope or GitHub.
pub fn model_host_allowed(u: &str) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"^(?:huggingface\.co|.+\.huggingface\.co|.+\.hf\.co|github\.com|.+\.githubusercontent\.com|(?:www\.)?modelscope\.cn)$").unwrap());
    url_parts(u).is_some_and(|(scheme, host, _)| scheme == "https" && re.is_match(&host_name(&host)))
}

/// (scheme, host with port, path and query) of an absolute address, or None.
pub(crate) fn url_parts(u: &str) -> Option<(String, String, String)> {
    let (scheme, rest) = u.split_once("://")?;
    if scheme.is_empty() || !scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
        return None;
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let host = rest[..end].rsplit('@').next().unwrap_or("").to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    let path = if end < rest.len() && rest.as_bytes()[end] == b'/' { rest[end..].to_string() } else { format!("/{}", &rest[end..]) };
    Some((scheme.to_ascii_lowercase(), host, path))
}

/// The host without its port (URL.hostname).
pub(crate) fn host_name(host: &str) -> String {
    if let Some(end) = host.strip_prefix('[').and_then(|h| h.find(']')) {
        return host[..end + 2].to_string();
    }
    match host.rsplit_once(':') {
        Some((h, p)) if p.bytes().all(|b| b.is_ascii_digit()) => h.to_string(),
        _ => host.to_string(),
    }
}

/// new URL(loc, base).href for the redirects a download meets: absolute, scheme-relative, from the root, or relative.
pub(crate) fn resolve_url(base: &str, loc: &str) -> String {
    if url_parts(loc).is_some() {
        return loc.to_string();
    }
    let Some((scheme, host, path)) = url_parts(base) else { return loc.to_string() };
    if let Some(rest) = loc.strip_prefix("//") {
        return format!("{scheme}://{rest}");
    }
    if loc.starts_with('/') {
        return format!("{scheme}://{host}{loc}");
    }
    let path = path.split(['?', '#']).next().unwrap_or("/");
    let dir = &path[..path.rfind('/').map(|i| i + 1).unwrap_or(0)];
    format!("{scheme}://{host}{dir}{loc}")
}

/// decodeURIComponent, leaving a broken escape as it is.
fn decode_uri(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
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

/// encodeURIComponent.
fn encode_uri(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// hf-sign-in.js withHfKey: the key goes along only to https://huggingface.co itself.
fn with_hf_key(url: &str, headers: &[(String, String)], token: &str) -> Vec<(String, String)> {
    let mut h = headers.to_vec();
    if !token.is_empty() && url_parts(url).is_some_and(|p| p.0 == "https" && host_name(&p.1) == "huggingface.co") {
        h.push(("authorization".into(), format!("Bearer {token}")));
    }
    h
}

/// ModelShop.dest: where a file of this entry goes. ACE-Step's music models go in its own checkpoints folder, at their
/// repo paths; everything else in the models folder by category.
fn dest(cfg: &Value, entry: &Value, f: &Value) -> Result<PathBuf, String> {
    if st(entry, "into") == "ace-checkpoints" && truthy(get(f, "path")) {
        let root = js::resolve(&crate::agent::making::ace_models_dir(cfg));
        let p = js::resolve(&root.join(st(f, "path")));
        if !p.starts_with(&root) || p == root {
            return Err("A catalog file pointed outside its folder.".into());
        }
        return Ok(p);
    }
    Ok(models::models_dir(cfg).join(st(entry, "category")).join(models::save_name_of(f)))
}

/// models.js linkError: what a failed link means, in plain words.
fn link_error(name: &str, status: u16, signed: bool) -> String {
    if signed && (status == 401 || status == 403) {
        return format!("Hugging Face said no to {name} ({status}). Open the model's page on huggingface.co while signed in to your Hugging Face account and accept its terms, then try again. If you already did, check that the HF_TOKEN in Locked secrets is a working \"Read\" key for that account.");
    }
    if status == 401 || status == 403 {
        return format!("This model needs a Hugging Face account to download ({name}, {status}). Bob doesn't sign in for you.");
    }
    format!("The link for {name} is broken ({status}).")
}

/// piece-download.js pieceCount: 4 unless the setting says Off (0) or 8; 1 (one stream) for a small file.
fn piece_count(cfg: &Value, size: u64, min: u64) -> u64 {
    let v = js::at(cfg, &["downloads", "pieces"]);
    let n = match v {
        None | Some(Value::Null) => PIECE_DEFAULT as f64,
        v => {
            let x = js::number(v);
            if x.is_nan() {
                0.0
            } else {
                x
            }
        }
    };
    if !PIECE_CHOICES.iter().any(|c| *c as f64 == n) || size < min {
        return 1;
    }
    n as u64
}

/// piece-download.js stateFileOf: the pieces note beside a .part file.
fn state_file_of(part: &Path) -> PathBuf {
    let s = js::ps(part);
    PathBuf::from(format!("{}.pieces.part", s.strip_suffix(".part").unwrap_or(&s)))
}

/// piece-download.js dropPieces: the half-done file and its pieces note.
pub fn drop_pieces(part: &Path) {
    let _ = std::fs::remove_file(part);
    let _ = std::fs::remove_file(state_file_of(part));
}

/// What stopped a fetch: an answer's status (a piece that got 404), or words.
#[derive(Debug)]
enum Failed {
    Status(u16),
    Words(String),
}

impl From<String> for Failed {
    fn from(s: String) -> Self {
        Failed::Words(s)
    }
}

/// The two-minute quiet guard on one request: poked by every byte, it cuts the request when nothing came for QUIET.
pub(crate) struct Quiet {
    last: Arc<Mutex<Instant>>,
    quiet: Arc<AtomicBool>,
    over: Arc<AtomicBool>,
}

impl Quiet {
    pub(crate) fn new(cut: Arc<Cut>, limit: Duration) -> Quiet {
        let q = Quiet { last: Arc::new(Mutex::new(Instant::now())), quiet: Arc::new(AtomicBool::new(false)), over: Arc::new(AtomicBool::new(false)) };
        let (last, quiet, over) = (q.last.clone(), q.quiet.clone(), q.over.clone());
        std::thread::spawn(move || {
            while !over.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(250).min(limit));
                if last.lock().unwrap().elapsed() >= limit && !over.load(Ordering::SeqCst) {
                    quiet.store(true, Ordering::SeqCst);
                    cut.cut();
                    return;
                }
            }
        });
        q
    }
    pub(crate) fn poke(&self) {
        *self.last.lock().unwrap() = Instant::now();
    }
    pub(crate) fn quiet(&self) -> bool {
        self.quiet.load(Ordering::SeqCst)
    }
}

impl Drop for Quiet {
    fn drop(&mut self) {
        self.over.store(true, Ordering::SeqCst);
    }
}

/// A request's own cut: cut when the download is stopped, or by its own guard.
pub(crate) fn child_cut(parent: &Arc<Cut>) -> Arc<Cut> {
    let c = Cut::new();
    let k = c.clone();
    parent.on_cut(move || k.cut());
    c
}

/// Live progress for one download (models.js ticker): speed and time left, smoothed.
struct Ticker {
    pubv: Arc<Mutex<Value>>,
    started: f64,
    last_at: f64,
    last_done: f64,
    last_phase: String,
}

impl Ticker {
    /// One progress event. `queue` is given while the list is held (start), else read from the list.
    fn tick(&mut self, shop: &Shop, queue: Option<Vec<String>>) {
        let now = now();
        let ev = {
            let mut p = self.pubv.lock().unwrap();
            let phase = st(&p, "phase");
            let done = js::number(p.get("done"));
            if phase != self.last_phase {
                self.last_phase = phase.clone();
                p["phaseAt"] = js::num(now);
                self.last_at = now;
                self.last_done = done;
                p["rate"] = json!(0);
            }
            let dt = (now - self.last_at) / 1000.0;
            if dt >= 0.9 {
                let r = ((done - self.last_done) / dt).max(0.0);
                let rate = js::number(p.get("rate"));
                p["rate"] = js::num(if rate > 0.0 { rate * 0.7 + r * 0.3 } else { r });
                self.last_at = now;
                self.last_done = done;
            }
            let (rate, total) = (js::number(p.get("rate")), js::number(p.get("total")));
            p["eta"] = if phase == "downloading" && rate > 1e4 && total > done { js::num(((total - done) / rate).round()) } else { Value::Null };
            p["elapsed"] = js::num(((now - self.started) / 1000.0).round());
            let mut ev = json!({ "type": "download" });
            for (k, v) in p.as_object().into_iter().flatten() {
                ev[k] = v.clone();
            }
            ev
        };
        let queue: Vec<Value> = queue.unwrap_or_else(|| shop.after(&st(&ev, "id"))).into_iter().map(Value::String).collect();
        self.pubv.lock().unwrap()["queue"] = json!(queue);
        let mut ev = ev;
        ev["queue"] = json!(queue);
        shop.emit(ev);
    }
}

impl Shop {
    pub fn new(home: Home, machine: Machine, fetch: Arc<dyn Fetch>, outside: Arc<dyn Outside>, agent: Arc<OnceLock<agent::live::Desk>>) -> Shop {
        Shop::with_piece_min(home, machine, fetch, outside, agent, PIECE_MIN_BYTES)
    }

    pub fn with_piece_min(home: Home, machine: Machine, fetch: Arc<dyn Fetch>, outside: Arc<dyn Outside>, agent: Arc<OnceLock<agent::live::Desk>>, piece_min: u64) -> Shop {
        let cfg = config::load(&home, &machine);
        let dl = models::load_downloads(&cfg);
        Shop { inner: Arc::new(Inner { home, machine, fetch, outside, agent, st: Mutex::new(St { dl, active: Vec::new() }), piece_min, retry_gen: AtomicU64::new(0), pins: Mutex::new(Arc::new(crate::releases::setup_pins())) }) }
    }

    /// The pinned downloads Bob's installers and set-ups use (Bob's own unless a test passes others, as Node's tests
    /// pass `pins`).
    pub fn use_pins(&self, pins: Value) {
        *self.inner.pins.lock().unwrap() = Arc::new(pins);
    }

    fn cfg(&self) -> Value {
        config::load(&self.inner.home, &self.inner.machine)
    }

    /// The shop's events go to every window; a change to the list also tells the queue (server.js: a job may be
    /// waiting for a download).
    fn emit(&self, ev: Value) {
        if let Some(d) = self.inner.agent.get() {
            let list = ev["type"] == "downloads";
            d.broadcast(ev);
            if list {
                d.downloads_changed();
            }
        }
    }

    /// The ids waiting their turn after this one (the window's queue line).
    fn after(&self, id: &str) -> Vec<String> {
        self.inner.st.lock().unwrap().dl.iter().filter(|x| st(x, "state") == "queued" && st(x, "id") != id).map(|x| st(x, "id")).collect()
    }

    /// ModelShop.downloadsView, with the live progress of the ones running.
    fn view_of(s: &St) -> Vec<Value> {
        let list: Vec<Value> = s.dl.iter().map(|d| {
            let mut d = d.clone();
            config::strip_undef(&mut d);
            d
        }).collect();
        let mut out = models::downloads_view_of(list.clone());
        for (o, d) in out.iter_mut().zip(&list) {
            let Some(a) = s.active.iter().find(|a| d.get("id").and_then(Value::as_str) == Some(a.id.as_str())) else { continue };
            let p = a.pubv.lock().unwrap();
            o["phase"] = if truthy(get(&p, "phase")) { p["phase"].clone() } else { o["phase"].clone() };
            o["done"] = js::nullish(get(&p, "done"), js::nullish(get(d, "done"), &json!(0))).clone();
            o["total"] = js::nullish(get(&p, "total"), js::nullish(get(d, "total"), &json!(0))).clone();
            o["rate"] = if truthy(get(&p, "rate")) { p["rate"].clone() } else { json!(0) };
            o["eta"] = js::nullish(get(&p, "eta"), &Value::Null).clone();
        }
        out
    }

    pub fn view(&self) -> Vec<Value> {
        Shop::view_of(&self.inner.st.lock().unwrap())
    }

    /// ModelShop.job: the first one running, for older callers (GET /api/models "job").
    pub fn job(&self) -> Value {
        self.inner.st.lock().unwrap().active.first().map(|a| a.pubv.lock().unwrap().clone()).unwrap_or(Value::Null)
    }

    /// ModelShop.saveDownloads: the list with one space, then the downloads event.
    fn save(&self, s: &St) {
        let cfg = self.cfg();
        let list: Vec<Value> = s.dl.iter().map(|d| {
            let mut d = d.clone();
            config::strip_undef(&mut d);
            d
        }).collect();
        let _ = crate::saving::save_file(&models::downloads_file(&cfg), &crate::saving::spaced(&Value::Array(list), 1));
        self.emit(json!({ "type": "downloads", "items": Shop::view_of(s) }));
    }

    fn entry(cfg: &Value, id: &str) -> Option<Value> {
        crate::catalog::current(cfg)["models"].as_array()?.iter().find(|m| m["id"] == *id).cloned()
    }

    /// hf-sign-in.js gatedToken: the saved HF_TOKEN (the environment's first) for a brain marked gated while
    /// "Download brains that need a Hugging Face account" is on; "" for every other brain.
    fn hf_token(&self, cfg: &Value, entry: &Value) -> String {
        if !truthy(get(entry, "gated")) || cfg.get("hfGated") != Some(&json!(true)) {
            return String::new();
        }
        let m = &self.inner.machine;
        if let Some(v) = m.env("HF_TOKEN").filter(|v| !v.is_empty()) {
            return js::trim(v).to_string();
        }
        let data = PathBuf::from(js::string_or_empty(get(cfg, "dataDir")));
        let b = crate::secret_box::open_box(&data, m, self.inner.outside.as_ref());
        js::trim(&crate::secret_box::saved_key(&data, &b, "HF_TOKEN")).to_string()
    }

    /// Why this port can't download an entry yet, or None.
    fn not_ported(cfg: &Value, d_kind: &str, entry: Option<&Value>) -> Option<&'static str> {
        if d_kind == "engine" {
            return None;
        }
        let entry = entry?;
        let _ = cfg;
        // Only ACE-Step's checkpoints go into a folder of their own; any other "into" is unknown to this port.
        if truthy(get(entry, "into")) && st(entry, "into") != "ace-checkpoints" {
            return Some("a download into an unknown folder");
        }
        None
    }

    /// ModelShop.describe: what goes on the list for an id, or why it can't (409), or that Rust can't yet (501).
    fn describe(&self, cfg: &Value, id: &str) -> Result<Value, (u16, String)> {
        if let Some(eid) = id.strip_prefix("engine:") {
            let eid = eid.strip_suffix("@newest").or_else(|| eid.strip_suffix("@missing")).unwrap_or(eid);
            let Some(e) = crate::setup::engines_for(&self.inner.machine).into_iter().find(|e| e["id"] == *eid) else {
                return Err((409, "No such engine.".into()));
            };
            return Ok(json!({ "id": id, "name": e["name"], "kind": "engine" }));
        }
        let entry = Shop::entry(cfg, id).ok_or((409, "No such model in the catalog.".to_string()))?;
        let blocked = models::gated_block(cfg, &self.inner.machine, &entry);
        if !blocked.is_empty() {
            return Err((409, blocked));
        }
        if let Some(why) = Shop::not_ported(cfg, "model", Some(&entry)) {
            return Err((501, format!("not ported yet: {why}")));
        }
        let via = via_ollama(cfg, &entry);
        Ok(json!({ "id": id, "name": entry["name"], "kind": "model", "total": js::num((js::number(get(&entry, "sizeGB")) * 1e9).round()), "viaOllama": via }))
    }

    /// ModelShop.download: put downloads on the list (the user already confirmed each one) and start what may start.
    /// The first one's progress, or its line on the list while it waits.
    pub fn download(&self, ids: &[String]) -> Result<Value, (u16, String)> {
        let cfg = self.cfg();
        let mut items = Vec::new();
        for id in ids {
            items.push(self.describe(&cfg, id)?);
        }
        {
            let mut s = self.inner.st.lock().unwrap();
            for it in &items {
                let id = st(it, "id");
                if let Some(have) = s.dl.iter_mut().find(|d| st(d, "id") == id && matches!(st(d, "state").as_str(), "queued" | "downloading" | "paused" | "failed")) {
                    if st(have, "state") != "downloading" {
                        have["state"] = json!("queued");
                        have["error"] = config::undef();
                        have["note"] = config::undef();
                        have["tries"] = json!(0);
                        have["retryAt"] = json!(0);
                    }
                    continue;
                }
                s.dl.retain(|d| st(d, "id") != id);
                let mut d = it.clone();
                d["state"] = json!("queued");
                d["addedAt"] = js::num(now());
                d["tries"] = json!(0);
                s.dl.push(d);
            }
            self.save(&s);
        }
        // The answer is the progress as start left it, taken before its thread could move it on: Node answers with
        // its pub object before startDownload's first wait, so the phase is still the one start set.
        let started = self.start_some();
        let first = st(&items[0], "id");
        if let Some((_, p)) = started.into_iter().find(|(id, _)| *id == first) {
            return Ok(p);
        }
        let s = self.inner.st.lock().unwrap();
        if let Some(a) = s.active.iter().find(|a| a.id == first) {
            return Ok(a.pubv.lock().unwrap().clone());
        }
        let mut v = Shop::view_of(&s).into_iter().find(|d| st(d, "id") == first).unwrap_or_else(|| json!({}));
        v["phase"] = json!("queued");
        v["queue"] = json!(ids[1..].to_vec());
        Ok(v)
    }

    /// ModelShop.pumpDownloads: start what may start now (one at a time, or two), and wake again for a retry.
    pub fn pump(&self) {
        self.start_some();
    }

    /// pump, giving back each download it started with its progress as start left it (id, progress).
    fn start_some(&self) -> Vec<(String, Value)> {
        let mut started = Vec::new();
        let gen = self.inner.retry_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let cfg = self.cfg();
        let concurrent = if js::at(&cfg, &["downloads", "concurrent"]) == Some(&json!(2)) { 2 } else { 1 };
        let mut soonest = f64::INFINITY;
        let mut s = self.inner.st.lock().unwrap();
        let mut i = 0;
        while i < s.dl.len() {
            if s.active.len() >= concurrent {
                break;
            }
            let d = &s.dl[i];
            if st(d, "state") != "queued" {
                i += 1;
                continue;
            }
            let retry = js::number(get(d, "retryAt"));
            if retry > 0.0 && retry > now() {
                soonest = soonest.min(retry);
                i += 1;
                continue;
            }
            let id = st(d, "id");
            // One engine at a time: they unpack into shared folders and may stop llama-server.
            if st(d, "kind") == "engine" {
                if s.active.iter().any(|a| a.engine) || crate::engine_install::engine(&self.inner.machine, engine_id(&id)).is_none() {
                    i += 1;
                    continue;
                }
                started.push((id, self.start(&mut s, i, None, &cfg)));
                i += 1;
                continue;
            }
            // Downloads Lightsmith can't make yet stay on the list, waiting (Ollama pulls...).
            let entry = Shop::entry(&cfg, &id);
            if entry.is_none() || Shop::not_ported(&cfg, &st(d, "kind"), entry.as_ref()).is_some() {
                i += 1;
                continue;
            }
            started.push((id, self.start(&mut s, i, entry, &cfg)));
            i += 1;
        }
        drop(s);
        if soonest.is_finite() {
            let me = self.clone();
            let wait = (soonest - now()).max(500.0);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(wait as u64));
                if me.inner.retry_gen.load(Ordering::SeqCst) == gen {
                    me.pump();
                }
            });
        }
        started
    }

    /// ModelShop.startDownload: the line goes to downloading, its progress starts, and the files are looked up (the
    /// part Node runs before its first wait, so the answer to the click already says "links"); the rest runs on its
    /// own thread.
    fn start(&self, s: &mut St, i: usize, entry: Option<Value>, cfg: &Value) -> Value {
        let id = st(&s.dl[i], "id");
        let queue: Vec<String> = s.dl.iter().filter(|x| st(x, "state") == "queued" && st(x, "id") != id).map(|x| st(x, "id")).collect();
        let d = &mut s.dl[i];
        let engine = entry.is_none();
        let ollama = entry.as_ref().is_some_and(|e| via_ollama(cfg, e));
        let pubv = Arc::new(Mutex::new(json!({
            "id": id, "name": d["name"], "done": 0, "total": if truthy(get(d, "total")) { d["total"].clone() } else { json!(0) }, "file": "",
            "phase": if engine { "finding" } else { "starting" }, "kind": d["kind"], "queue": queue,
            "steps": if engine { json!(["finding", "downloading", "checking", "unpacking", "done"]) } else if ollama { json!(["starting", "downloading", "checking", "done"]) } else { json!(["starting", "links", "downloading", "checking", "done"]) }
        })));
        d["state"] = json!("downloading");
        d["error"] = config::undef();
        d["note"] = config::undef();
        d["startedAt"] = js::num(now());
        let a = Active { id: id.clone(), cut: Cut::new(), why: Arc::new(Mutex::new(None)), pubv: pubv.clone(), engine };
        s.active.push(a.clone());
        let started = now();
        pubv.lock().unwrap()["startedAt"] = js::num(started);
        let ticker = Arc::new(Mutex::new(Ticker { pubv: pubv.clone(), started, last_at: started, last_done: 0.0, last_phase: String::new() }));
        self.save(s);
        // The list is held here, so the queue line is the one just worked out.
        ticker.lock().unwrap().tick(self, Some(queue.clone()));
        // Through Ollama, Node asks Ollama for its list first, so the answer still says "starting"; an engine says
        // "finding" (Node asks for the computer's hardware first).
        let what = match entry {
            None => What::Engine(id.strip_prefix("engine:").unwrap_or(&id).to_string()),
            Some(entry) if ollama => What::Model(entry, None),
            Some(entry) => {
                let todo = links_step(cfg, &entry, &pubv);
                ticker.lock().unwrap().tick(self, Some(queue));
                What::Model(entry, Some(todo))
            }
        };
        let answer = pubv.lock().unwrap().clone();
        let me = self.clone();
        std::thread::spawn(move || me.run(a, what, ticker));
        answer
    }

    /// ModelShop.runEngine: an engine installed, its tested build unless "@newest", or only the files a kept update
    /// lacks with "@missing". A brain engine is let go of first (a newer build can't replace files it holds open).
    fn run_engine(&self, cfg: &Value, eid0: &str, a: &Active, tick: &(dyn Fn() + Sync)) -> Result<(), String> {
        let newest = eid0.ends_with("@newest");
        let missing = eid0.ends_with("@missing");
        let eid = engine_id(eid0);
        if eid == "llamacpp" || eid == "brainengine" {
            if let Some(d) = self.inner.agent.get() {
                d.link().stop();
            }
        }
        let m = &self.inner.machine;
        let pins = self.inner.pins.lock().unwrap().clone();
        let job = crate::engine_install::Job { cfg, m, outside: self.inner.outside.as_ref(), fetch: self.inner.fetch.as_ref(), cut: &a.cut, pubv: &a.pubv, tick, nvidia: crate::releases::has_nvidia(m), pins: &pins };
        let (version, asset) = if missing {
            crate::engine_install::fetch_missing(&job, eid)?
        } else {
            let (v, a) = crate::engine_install::install_engine(&job, eid, newest)?;
            (json!(v), a)
        };
        let version = if version.is_null() { "null".to_string() } else { js::string(Some(&version)) };
        a.pubv.lock().unwrap()["note"] = json!(format!("{asset} ({version})"));
        Ok(())
    }

    /// The rest of startDownload, on its own thread.
    fn run(&self, a: Active, what: What, ticker: Arc<Mutex<Ticker>>) {
        let beat_over = Arc::new(AtomicBool::new(false));
        {
            let (me, t, over) = (self.clone(), ticker.clone(), beat_over.clone());
            std::thread::spawn(move || {
                while !over.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_secs(1));
                    if !over.load(Ordering::SeqCst) {
                        t.lock().unwrap().tick(&me, None);
                    }
                }
            });
        }
        let tick = || ticker.lock().unwrap().tick(self, None);
        let cfg = self.cfg();
        let (r, entry) = match what {
            What::Model(entry, Some(todo)) => (self.fetch_files(&cfg, &entry, &a, todo, &tick), Some(entry)),
            What::Model(entry, None) => (self.run_model_via_ollama(&cfg, &entry, &a, &tick), Some(entry)),
            What::Engine(eid) => (self.run_engine(&cfg, &eid, &a, &tick), None),
        };
        // 1.5.91: into its slots now, window open or not, and before "done" goes out (a job waiting for it starts then).
        if r.is_ok() && entry.is_some() {
            self.apply_equip();
        }
        let why = *a.why.lock().unwrap();
        {
            let mut s = self.inner.st.lock().unwrap();
            let p = a.pubv.lock().unwrap().clone();
            if let Some(d) = s.dl.iter_mut().find(|d| st(d, "id") == a.id) {
                match (&r, why) {
                    (Ok(()), _) => {
                        a.pubv.lock().unwrap()["phase"] = json!("done");
                        d["state"] = json!("done");
                        d["doneAt"] = js::num(now());
                        let total = if truthy(get(&p, "total")) { p["total"].clone() } else { p["done"].clone() };
                        d["total"] = total.clone();
                        d["done"] = total;
                        if truthy(get(&p, "note")) {
                            d["note"] = p["note"].clone();
                        }
                    }
                    (Err(_), Some(stop)) => {
                        d["done"] = p["done"].clone();
                        d["total"] = p["total"].clone();
                        if stop == Stop::Pause {
                            d["state"] = json!("paused");
                            a.pubv.lock().unwrap()["phase"] = json!("paused");
                            d["note"] = json!(if a.engine { "Paused. An engine starts over when resumed." } else { "Paused. Resume picks up where it stopped." });
                        } else {
                            d["state"] = json!("cancelled");
                            d["doneAt"] = js::num(now());
                            let mut pv = a.pubv.lock().unwrap();
                            pv["phase"] = json!("cancelled");
                            pv["error"] = json!("Cancelled.");
                            drop(pv);
                            if let Some(entry) = &entry {
                                drop_parts(&cfg, entry);
                            }
                            d["done"] = json!(0);
                        }
                    }
                    (Err(e), None) => {
                        d["done"] = p["done"].clone();
                        d["total"] = p["total"].clone();
                        let tries = js::number(get(d, "tries"));
                        let tries = if tries.is_nan() { 1.0 } else { tries + 1.0 };
                        d["tries"] = js::num(tries);
                        let err = js::slice(e, 300);
                        d["error"] = json!(err);
                        let mut pv = a.pubv.lock().unwrap();
                        if !hopeless(&err) && tries < 3.0 {
                            d["state"] = json!("queued");
                            d["retryAt"] = js::num(now() + jitter(if tries == 1.0 { 15e3 } else { 60e3 }));
                            pv["phase"] = json!("retrying");
                            pv["error"] = json!(format!("{err} Trying again in {}.", if tries == 1.0 { "15 seconds" } else { "a minute" }));
                        } else {
                            d["state"] = json!("failed");
                            d["doneAt"] = js::num(now());
                            pv["phase"] = json!("failed");
                            pv["error"] = json!(err);
                        }
                    }
                }
            }
        }
        tick();
        beat_over.store(true, Ordering::SeqCst);
        {
            let mut s = self.inner.st.lock().unwrap();
            s.active.retain(|x| !Arc::ptr_eq(&x.pubv, &a.pubv));
            self.save(&s);
        }
        self.pump();
    }

    /// ModelShop.runModel with Ollama as the engine: pulled through Ollama while it answers, else Bob's own files
    /// when the brain has them, else a plain reason.
    fn run_model_via_ollama(&self, cfg: &Value, entry: &Value, a: &Active, tick: &(dyn Fn() + Sync)) -> Result<(), String> {
        if models::ollama_names(cfg).is_some() {
            return self.pull_ollama(cfg, entry, a, tick);
        }
        if !js::concat_list(get(entry, "files")).is_empty() {
            let todo = links_step(cfg, entry, &a.pubv);
            return self.fetch_files(cfg, entry, a, todo, tick);
        }
        let name = st(entry, "name");
        Err(if models::ollama_on(cfg) { format!("{name} comes through Ollama, and Ollama isn't running.") } else { format!("{name} comes only through Ollama, and Ollama is off (Settings, Engines, Use Ollama too).") })
    }

    /// ModelShop.pullOllama: Ollama's /api/pull streamed (one JSON line per update), each layer's bytes added up so
    /// the bar covers the whole brain; "verifying" is the checking phase. Ten quiet minutes stop it (checking a big
    /// file can be quiet a while); Ollama resumes a pull itself.
    fn pull_ollama(&self, cfg: &Value, entry: &Value, a: &Active, tick: &(dyn Fn() + Sync)) -> Result<(), String> {
        {
            let mut p = a.pubv.lock().unwrap();
            p["file"] = entry.get("ollama").cloned().unwrap_or(Value::Null);
            p["phase"] = json!("downloading");
        }
        let cut = child_cut(&a.cut);
        let q = Quiet::new(cut.clone(), Duration::from_secs(600));
        let r = (|| -> Result<(), String> {
            if !models::ollama_on(cfg) {
                return Err("Ollama is off (Settings, Engines, Use Ollama too).".into());
            }
            let body = json!({ "model": entry.get("ollama").cloned().unwrap_or(Value::Null), "stream": true }).to_string();
            let mut res = post_stream(&format!("{}/api/pull", models::ollama_url(cfg)), &body, &cut)?;
            if !(200..300).contains(&res.status) {
                return Err(format!("Ollama said {}.", res.status));
            }
            let mut layers: Vec<(String, f64, f64)> = Vec::new();
            let mut last = Instant::now() - Duration::from_secs(1);
            let mut buf: Vec<u8> = Vec::new();
            let mut chunk = [0u8; 16 * 1024];
            loop {
                let n = res.body.read(&mut chunk).map_err(|_| "fetch failed".to_string())?;
                if n == 0 {
                    break;
                }
                q.poke();
                buf.extend_from_slice(&chunk[..n]);
                while let Some(nl) = buf.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = buf.drain(..=nl).collect();
                    let line = String::from_utf8_lossy(&line).trim().to_string();
                    if line.is_empty() {
                        continue;
                    }
                    let j: Value = serde_json::from_str(&line).map_err(|e| format!("Ollama sent something that isn't JSON ({e})."))?;
                    if truthy(get(&j, "error")) {
                        return Err(format!("Ollama: {}", js::string(get(&j, "error"))));
                    }
                    if truthy(get(&j, "total")) && truthy(get(&j, "digest")) {
                        let (dg, done, total) = (js::string(get(&j, "digest")), js::number(get(&j, "completed")), js::number(get(&j, "total")));
                        let done = if done.is_nan() { 0.0 } else { done };
                        match layers.iter_mut().find(|l| l.0 == dg) {
                            Some(l) => (l.1, l.2) = (done, total),
                            None => layers.push((dg, done, total)),
                        }
                        let mut p = a.pubv.lock().unwrap();
                        p["total"] = js::num(layers.iter().map(|l| l.2).sum());
                        p["done"] = js::num(layers.iter().map(|l| l.1).sum());
                    }
                    if js::string_or_empty(get(&j, "status")).contains("verifying") {
                        a.pubv.lock().unwrap()["phase"] = json!("checking");
                    }
                    if last.elapsed() > Duration::from_millis(500) {
                        last = Instant::now();
                        tick();
                    }
                }
            }
            Ok(())
        })();
        match r {
            Err(_) if q.quiet() && a.why.lock().unwrap().is_none() => Err("Ollama's download went quiet for 10 minutes. Try again; it picks up where it stopped.".into()),
            r => r,
        }
    }

    /// ModelShop.fetchFiles from the links step on: each file asked for its size and checksum, the disk checked, then
    /// each one fetched, checked and moved into place.
    fn fetch_files(&self, cfg: &Value, entry: &Value, a: &Active, mut todo: Vec<Value>, tick: &(dyn Fn() + Sync)) -> Result<(), String> {
        // ModelShop.runModel: a brain with no files of its own comes only through Ollama.
        if js::concat_list(get(entry, "files")).is_empty() {
            let name = st(entry, "name");
            return Err(if models::ollama_on(cfg) { format!("{name} comes through Ollama, and Ollama isn't running.") } else { format!("{name} comes only through Ollama, and Ollama is off (Settings, Engines, Use Ollama too).") });
        }
        loop {
            match self.fetch_round(cfg, entry, a, &todo, tick)? {
                Round::Done => return Ok(()),
                // The server ignored the Range request: this file starts again from nothing, and so does the round.
                Round::Again => todo = links_step(cfg, entry, &a.pubv),
            }
        }
    }

    fn fetch_round(&self, cfg: &Value, entry: &Value, a: &Active, todo: &[Value], tick: &(dyn Fn() + Sync)) -> Result<Round, String> {
        tick();
        let token = self.hf_token(cfg, entry);
        let token = token.as_str();
        let signed = !token.is_empty();
        let mut heads: Vec<(Value, u64, Option<String>)> = Vec::new();
        for f in todo {
            let url = st(f, "url");
            if !model_host_allowed(&url) {
                return Err(format!("I only download from Hugging Face, ModelScope and GitHub. {url} isn't one of those."));
            }
            if crate::model_safety::blocked_uploader(&url) {
                return Err(format!("{url} comes from an uploader known to ship harmful brains, so it won't be downloaded."));
            }
            let r = self.head_file(&url, &a.cut, token)?;
            let mut size = r.header("x-linked-size").map(js::str_number).filter(|n| *n != 0.0 && !n.is_nan())
                .or_else(|| if r.status == 200 { r.header("content-length").map(js::str_number) } else { None })
                .filter(|n| !n.is_nan()).unwrap_or(0.0);
            if r.status >= 400 {
                return Err(link_error(&config::file_name_of(&url), r.status, signed));
            }
            let mut linked = r.header("x-linked-etag").unwrap_or("").trim_start_matches("W/").replace('"', "");
            let bytes = js::number(get(f, "bytes"));
            let sha = st(f, "sha256");
            let is_sha = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
            if (bytes > 0.0 && size > 0.0 && size != bytes) || (!sha.is_empty() && is_sha(&linked) && linked != sha) {
                if let Some((s2, sha2)) = self.hf_file_info(&url, &a.cut, token) {
                    size = s2;
                    if let Some(x) = sha2 {
                        linked = x;
                    }
                }
            }
            let name = config::file_name_of(&url);
            if !sha.is_empty() && is_sha(&linked) && linked != sha {
                return Err(format!("{name} has changed on the website since this Bob was made, so I didn't download it. A newer Bob will have the new one."));
            }
            if bytes > 0.0 && size > 0.0 && size != bytes {
                return Err(format!("{name} is a different size on the website than this Bob expects, so I didn't download it. A newer Bob will have the new one."));
            }
            let want = if !sha.is_empty() { sha.clone() } else if js::is_true(get(f, "sizeOnly")) { String::new() } else { linked.clone() };
            let size = if size > 0.0 { size } else if bytes > 0.0 { bytes } else { 0.0 };
            heads.push((f.clone(), size as u64, Some(want).filter(|s| is_sha(s))));
        }
        let total: u64 = heads.iter().map(|h| h.1).sum();
        if let Some(free) = (self.inner.machine.disk_free)(&models::agent_dir(cfg)) {
            if total > 0 && (free as f64) < total as f64 * 1.05 {
                return Err(format!("Not enough disk space: need {:.1} GB.", total as f64 / 1e9));
            }
        }
        {
            let mut p = a.pubv.lock().unwrap();
            if total > 0 {
                p["total"] = json!(total);
            }
            p["done"] = json!(0);
        }
        let mut found = scan_held(cfg);
        for (i, (f, size, sha)) in heads.iter().enumerate() {
            let name = models::save_name_of(f);
            let url = st(f, "url");
            {
                let mut p = a.pubv.lock().unwrap();
                p["file"] = json!(name);
                p["fileIndex"] = json!(i + 1);
                p["phase"] = json!("downloading");
            }
            let fin = dest(cfg, entry, f)?;
            if let Some(dir) = fin.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            let part = PathBuf::from(format!("{}.part", js::ps(&fin)));
            let base = js::number(a.pubv.lock().unwrap().get("done")).max(0.0) as u64;
            let mut got = 0u64;
            let mut digest = String::new();
            let mut pieced = false;
            let resume_pieces = state_file_of(&part).exists() && part.exists();
            if *size > 0 && (resume_pieces || piece_count(cfg, *size, self.inner.piece_min) > 1) {
                a.pubv.lock().unwrap()["phase"] = json!("downloading");
                tick();
                let rq = child_cut(&a.cut);
                let q = Quiet::new(rq.clone(), QUIET);
                let last = Mutex::new(Instant::now() - Duration::from_secs(1));
                let on_bytes = |n: u64| {
                    q.poke();
                    a.pubv.lock().unwrap()["done"] = json!(base + n);
                    let mut l = last.lock().unwrap();
                    if l.elapsed() >= Duration::from_millis(500) {
                        *l = Instant::now();
                        drop(l);
                        tick();
                    }
                };
                let r = self.fetch_in_pieces(&part, *size, piece_count(cfg, *size, self.inner.piece_min).max(2), &url, token, &rq, &on_bytes);
                match r {
                    Ok(ok) => pieced = ok,
                    Err(e) => {
                        if q.quiet() && !a.cut.is_cut() {
                            return Err(format!("Download of {name} stopped coming (nothing for 2 minutes). Try again; it picks up where it stopped."));
                        }
                        return Err(match e {
                            Failed::Status(s) if matches!(s, 401 | 403 | 404) => link_error(&name, s, signed),
                            Failed::Status(s) => format!("Download of {name} failed ({s})."),
                            Failed::Words(w) => w,
                        });
                    }
                }
                drop(q);
                if pieced {
                    a.pubv.lock().unwrap()["phase"] = json!("checking");
                    tick();
                    got = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
                    if got != *size {
                        drop_pieces(&part);
                        return Err(format!("{name} came through the wrong size. I deleted it; try again."));
                    }
                    digest = crate::hash::sha256_file(&part).map_err(|e| e.to_string())?;
                }
            }
            if !pieced {
                let mut hash = crate::hash::Sha256::default();
                let mut have = 0u64;
                if part.exists() {
                    // Resume: re-hash what's already there.
                    a.pubv.lock().unwrap()["phase"] = json!("resuming");
                    tick();
                    let mut fh = std::fs::File::open(&part).map_err(|e| e.to_string())?;
                    let mut buf = vec![0u8; 1 << 20];
                    loop {
                        let n = fh.read(&mut buf).map_err(|e| e.to_string())?;
                        if n == 0 {
                            break;
                        }
                        hash.update(&buf[..n]);
                        have += n as u64;
                    }
                }
                let rq = child_cut(&a.cut);
                let q = Quiet::new(rq.clone(), QUIET);
                let headers = if have > 0 { vec![("range".to_string(), format!("bytes={have}-"))] } else { Vec::new() };
                let (mut res, at) = match self.fetch_follow(&url, &headers, &rq, token) {
                    Ok(x) => x,
                    Err(e) => {
                        return Err(if q.quiet() && !a.cut.is_cut() { format!("Download of {name} didn't start (nothing for 2 minutes). Try again; it picks up where it stopped.") } else { e });
                    }
                };
                if !model_host_allowed(&at) {
                    return Err("The download was redirected somewhere I don't trust. Stopped.".into());
                }
                if have > 0 && res.status == 200 {
                    let _ = std::fs::remove_file(&part);
                    return Ok(Round::Again);
                }
                if !(200..300).contains(&res.status) && res.status != 206 {
                    return Err(if matches!(res.status, 401 | 403 | 404) { link_error(&name, res.status, signed) } else { format!("Download of {name} failed ({}).", res.status) });
                }
                let mut out = std::fs::OpenOptions::new().create(true).append(have > 0).write(true).truncate(have == 0).open(&part).map_err(|e| e.to_string())?;
                let mut last = Instant::now() - Duration::from_secs(1);
                got = have;
                let mut buf = vec![0u8; 256 * 1024];
                loop {
                    let n = match res.body.read(&mut buf) {
                        Ok(n) => n,
                        Err(e) => {
                            if q.quiet() && !a.cut.is_cut() {
                                return Err(format!("Download of {name} stopped coming (nothing for 2 minutes). Try again; it picks up where it stopped."));
                            }
                            return Err(if a.cut.is_cut() { "This operation was aborted".into() } else { e.to_string() });
                        }
                    };
                    if n == 0 {
                        break;
                    }
                    q.poke();
                    hash.update(&buf[..n]);
                    got += n as u64;
                    out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                    a.pubv.lock().unwrap()["done"] = json!(base + got);
                    if last.elapsed() >= Duration::from_millis(500) {
                        last = Instant::now();
                        tick();
                    }
                }
                if rq.is_cut() {
                    if q.quiet() && !a.cut.is_cut() {
                        return Err(format!("Download of {name} stopped coming (nothing for 2 minutes). Try again; it picks up where it stopped."));
                    }
                    return Err("This operation was aborted".into());
                }
                drop(out);
                drop(q);
                a.pubv.lock().unwrap()["phase"] = json!("checking");
                tick();
                digest = hash.hex();
            }
            let bytes = js::number(get(f, "bytes"));
            if bytes > 0.0 && got as f64 != bytes {
                let _ = std::fs::remove_file(&part);
                return Err(format!("{name} came through the wrong size. I deleted it; try again."));
            }
            if let Some(sha) = sha {
                if &digest != sha {
                    let _ = std::fs::remove_file(&part);
                    return Err(format!("{name} came through damaged (checksum didn't match). I deleted it; try again."));
                }
            }
            std::fs::rename(&part, &fin).map_err(|e| e.to_string())?;
            record_brain_file(cfg, &fin, got, &digest);
            a.pubv.lock().unwrap()["done"] = json!(base + got);
            if let Some(files) = found.get_mut("files").and_then(Value::as_array_mut).filter(|_| !truthy(get(entry, "into"))) {
                files.push(json!({ "path": js::ps(&fin), "name": name, "size": got, "kind": entry["category"], "owner": "Bob" }));
            }
        }
        // 1.5.37: ACE-Step's own half-finished download (left before the files were fetched here) is only clutter now.
        if st(entry, "into") == "ace-checkpoints" {
            let _ = std::fs::remove_dir_all(crate::agent::making::ace_models_dir(cfg).join(".cache").join("huggingface"));
        }
        let _ = std::fs::write(Path::new(&js::string(get(cfg, "dataDir"))).join("model-scan.json"), crate::saving::spaced(&found, 1));
        Ok(Round::Done)
    }

    /// models.js headFile: HEAD a link, following up to 5 same-site redirects until a hop names the file's size.
    fn head_file(&self, url: &str, cut: &Arc<Cut>, token: &str) -> Result<Opened, String> {
        let mut u = url.to_string();
        let mut r = self.inner.fetch.open("HEAD", &u, &with_hf_key(&u, &[], token), cut)?;
        for _ in 0..5 {
            if ![301, 302, 307, 308].contains(&r.status) || r.header("x-linked-size").is_some() {
                return Ok(r);
            }
            let Some(loc) = r.header("location") else { return Ok(r) };
            let next = resolve_url(&u, loc);
            if url_parts(&next).map(|p| p.1) != url_parts(&u).map(|p| p.1) || !model_host_allowed(&next) {
                return Ok(r);
            }
            u = next;
            r = self.inner.fetch.open("HEAD", &u, &with_hf_key(&u, &[], token), cut)?;
        }
        Ok(r)
    }

    /// models.js hfFileInfo: (size, sha256) of a Hugging Face file from its repo's file list, or None.
    fn hf_file_info(&self, url: &str, cut: &Arc<Cut>, token: &str) -> Option<(f64, Option<String>)> {
        static RE: OnceLock<regex::Regex> = OnceLock::new();
        let re = RE.get_or_init(|| regex::Regex::new(r"^https://huggingface\.co/([\w.-]+/[\w.-]+)/resolve/([\w.-]+)/(.+)$").unwrap());
        let c = re.captures(url)?;
        let (repo, rev, file) = (&c[1], &c[2], &c[3]);
        let dir = file.rfind('/').map(|i| &file[..i]).unwrap_or("");
        let dir = if dir.is_empty() { String::new() } else { format!("/{}", dir.split('/').map(encode_uri).collect::<Vec<_>>().join("/")) };
        let (mut r, _) = self.fetch_follow(&format!("https://huggingface.co/api/models/{repo}/tree/{rev}{dir}"), &[], cut, token).ok()?;
        if !(200..300).contains(&r.status) {
            return None;
        }
        let mut text = String::new();
        r.body.read_to_string(&mut text).ok()?;
        let list: Value = serde_json::from_str(&text).ok()?;
        let want = decode_uri(file);
        let hit = list.as_array()?.iter().find(|x| x.get("path").and_then(Value::as_str) == Some(want.as_str()))?;
        let size = js::number(Some(js::nullish(js::at(hit, &["lfs", "size"]), js::nullish(get(hit, "size"), &Value::Null))));
        if !(size.is_finite() && size > 0.0) {
            return None;
        }
        let oid = js::at(hit, &["lfs", "oid"]).and_then(Value::as_str).unwrap_or("");
        let sha = (oid.len() == 64 && oid.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))).then(|| oid.to_string());
        Some((size, sha))
    }

    /// fetch(url, { redirect: 'follow' }): up to 20 redirects; the answer and the address it came from.
    /// With a Hugging Face key (a gated brain, hf-sign-in.js signedFetch): at most 8 redirects, each hop checked, and the
    /// key sent to huggingface.co only.
    fn fetch_follow(&self, url: &str, headers: &[(String, String)], cut: &Arc<Cut>, token: &str) -> Result<(Opened, String), String> {
        let mut u = url.to_string();
        let hops = if token.is_empty() { 20 } else { 8 };
        for _ in 0..=hops {
            if !token.is_empty() && !model_host_allowed(&u) {
                return Err("The download was redirected somewhere I don't trust. Stopped.".into());
            }
            let r = self.inner.fetch.open("GET", &u, &with_hf_key(&u, headers, token), cut)?;
            let loc = if [301, 302, 303, 307, 308].contains(&r.status) { r.header("location").map(str::to_string) } else { None };
            match loc {
                Some(l) => u = resolve_url(&u, &l),
                None => return Ok((r, u)),
            }
        }
        Err(if token.is_empty() { "fetch failed".into() } else { "The download was redirected too many times. Stopped.".into() })
    }

    /// ModelShop.openRange: one HTTP Range request for a piece, with the same host check as one stream.
    fn open_range(&self, url: &str, range: &str, cut: &Arc<Cut>, token: &str) -> Result<Opened, Failed> {
        let (res, at) = self.fetch_follow(url, &[("range".to_string(), range.to_string())], cut, token)?;
        if !model_host_allowed(&at) {
            return Err(Failed::Words("The download was redirected somewhere I don't trust. Stopped.".into()));
        }
        Ok(res)
    }

    /// piece-download.js fetchInPieces: Ok(true) when the whole file is in `part`, Ok(false) when the server ignored
    /// ranges (nothing is kept then). The pieces note is saved as it goes, so a stopped download resumes.
    #[allow(clippy::too_many_arguments)]
    fn fetch_in_pieces(&self, part: &Path, size: u64, pieces: u64, url: &str, token: &str, cut: &Arc<Cut>, on_bytes: &(dyn Fn(u64) + Sync)) -> Result<bool, Failed> {
        let state_file = state_file_of(part);
        let mut list = if part.exists() { read_state(&state_file, size) } else { None };
        if list.is_none() {
            // An older one-stream .part (no note) is a run of good bytes from 0: keep it and split the rest.
            let mut have = 0;
            if part.exists() && !state_file.exists() {
                have = std::fs::metadata(part).map(|m| m.len()).unwrap_or(0).min(size);
            } else {
                let _ = std::fs::remove_file(part);
            }
            let mut l = if have > 0 { vec![Piece { start: 0, end: have, got: have }] } else { Vec::new() };
            l.extend(split_ranges(have, size, pieces));
            list = Some(l);
        }
        let list = Arc::new(Mutex::new(list.unwrap()));
        let save = || {
            let l = list.lock().unwrap();
            let v = json!({ "size": size, "pieces": l.iter().map(|p| json!({ "start": p.start, "end": p.end, "got": p.got })).collect::<Vec<_>>() });
            let _ = std::fs::write(&state_file, crate::saving::compact(&v));
        };
        save();
        let fh = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(part).map_err(|e| Failed::Words(e.to_string()))?;
        let fh = Mutex::new(fh);
        let inner = child_cut(cut);
        let no_ranges = AtomicBool::new(false);
        let first: Mutex<Option<Failed>> = Mutex::new(None);
        let last_save = Mutex::new(Instant::now());
        let n = list.lock().unwrap().len();
        std::thread::scope(|sc| {
            for idx in 0..n {
                let (list, fh, inner, no_ranges, first, last_save, save) = (&list, &fh, &inner, &no_ranges, &first, &last_save, &save);
                sc.spawn(move || {
                    let one = || -> Result<(), Failed> {
                        let mut attempt = 1;
                        loop {
                            let (start, got, end) = {
                                let l = list.lock().unwrap();
                                (l[idx].start, l[idx].got, l[idx].end)
                            };
                            if start + got >= end {
                                return Ok(());
                            }
                            let from = start + got;
                            let r: Result<(), Failed> = (|| {
                                let mut res = self.open_range(url, &format!("bytes={from}-{}", end - 1), inner, token)?;
                                // 206 is a range answer. A 200 is the whole file: fine for a piece that starts at 0, but
                                // anywhere else the server ignored the range, so pieces can't work here.
                                if res.status == 200 && from != 0 {
                                    no_ranges.store(true, Ordering::SeqCst);
                                    inner.cut();
                                    return Ok(());
                                }
                                if res.status != 206 && res.status != 200 {
                                    return Err(Failed::Status(res.status));
                                }
                                let mut buf = vec![0u8; 256 * 1024];
                                loop {
                                    let k = res.body.read(&mut buf).map_err(|e| Failed::Words(e.to_string()))?;
                                    if k == 0 {
                                        break;
                                    }
                                    let (at, want) = {
                                        let l = list.lock().unwrap();
                                        (l[idx].start + l[idx].got, l[idx].end - (l[idx].start + l[idx].got))
                                    };
                                    let take = (k as u64).min(want) as usize;
                                    if take > 0 {
                                        let mut f = fh.lock().unwrap();
                                        f.seek(SeekFrom::Start(at)).and_then(|_| f.write_all(&buf[..take])).map_err(|e| Failed::Words(e.to_string()))?;
                                        drop(f);
                                        let total = {
                                            let mut l = list.lock().unwrap();
                                            l[idx].got += take as u64;
                                            l.iter().map(|p| p.got).sum::<u64>()
                                        };
                                        on_bytes(total);
                                    }
                                    let due = last_save.lock().unwrap().elapsed() > Duration::from_secs(2);
                                    if due {
                                        *last_save.lock().unwrap() = Instant::now();
                                        save();
                                    }
                                    let l = list.lock().unwrap();
                                    if l[idx].start + l[idx].got >= l[idx].end {
                                        break;
                                    }
                                }
                                Ok(())
                            })();
                            if no_ranges.load(Ordering::SeqCst) {
                                return Ok(());
                            }
                            match r {
                                Ok(()) => {
                                    let l = list.lock().unwrap();
                                    if l[idx].start + l[idx].got >= l[idx].end {
                                        return Ok(());
                                    }
                                    // The answer ended early: ask again from where it stopped.
                                    if inner.is_cut() {
                                        return Err(Failed::Words("This operation was aborted".into()));
                                    }
                                }
                                Err(e) => {
                                    let status_final = matches!(e, Failed::Status(s) if s != 429 && s < 500);
                                    if inner.is_cut() || attempt >= 3 || status_final {
                                        return Err(e);
                                    }
                                    std::thread::sleep(Duration::from_millis(500 * attempt as u64));
                                }
                            }
                            attempt += 1;
                        }
                    };
                    if let Err(e) = one() {
                        let mut f = first.lock().unwrap();
                        if f.is_none() {
                            *f = Some(e);
                            drop(f);
                            inner.cut();
                        }
                    }
                });
            }
        });
        drop(fh);
        if no_ranges.load(Ordering::SeqCst) {
            drop_pieces(part);
            return Ok(false);
        }
        save();
        if let Some(e) = first.into_inner().unwrap() {
            return Err(e);
        }
        let _ = std::fs::remove_file(&state_file);
        Ok(true)
    }

    // ---------------------------------------------------------------- the list's buttons

    /// ModelShop.pause: a running one stops (its .part is kept), or one waiting its turn is set aside.
    pub fn pause(&self, id: &str) -> bool {
        let mut s = self.inner.st.lock().unwrap();
        if let Some(a) = s.active.iter().find(|a| a.id == id).cloned() {
            drop(s);
            *a.why.lock().unwrap() = Some(Stop::Pause);
            a.cut.cut();
            return true;
        }
        let Some(d) = s.dl.iter_mut().find(|d| st(d, "id") == id && st(d, "state") == "queued") else { return false };
        d["state"] = json!("paused");
        d["note"] = json!("Paused before it started.");
        self.save(&s);
        true
    }

    /// ModelShop.resume: back in line, and started when its turn comes.
    pub fn resume(&self, id: &str) -> Result<bool, String> {
        let cfg = self.cfg();
        {
            let mut s = self.inner.st.lock().unwrap();
            let Some(d) = s.dl.iter_mut().find(|d| st(d, "id") == id && matches!(st(d, "state").as_str(), "paused" | "failed")) else { return Ok(false) };
            let why = if st(d, "kind") == "engine" { None } else { Shop::not_ported(&cfg, &st(d, "kind"), Shop::entry(&cfg, id).as_ref()) };
            if let Some(why) = why {
                return Err(why.to_string());
            }
            d["state"] = json!("queued");
            d["error"] = config::undef();
            d["note"] = config::undef();
            d["retryAt"] = json!(0);
            d["tries"] = json!(0);
            self.save(&s);
        }
        self.pump();
        Ok(true)
    }

    /// ModelShop.cancel: one (its half-done files deleted), or everything not finished when no id is given.
    pub fn cancel(&self, id: Option<&str>) -> bool {
        let cfg = self.cfg();
        let mut s = self.inner.st.lock().unwrap();
        let ids: Vec<String> = match id {
            Some(i) => vec![i.to_string()],
            None => s.dl.iter().filter(|d| matches!(st(d, "state").as_str(), "queued" | "downloading" | "paused")).map(|d| st(d, "id")).collect(),
        };
        let mut any = false;
        let mut stop = Vec::new();
        for x in ids {
            if let Some(a) = s.active.iter().find(|a| a.id == x) {
                stop.push(a.clone());
                any = true;
                continue;
            }
            let Some(d) = s.dl.iter_mut().find(|y| st(y, "id") == x && matches!(st(y, "state").as_str(), "queued" | "paused" | "failed")) else { continue };
            d["state"] = json!("cancelled");
            d["doneAt"] = js::num(now());
            d["done"] = json!(0);
            if let Some(entry) = Shop::entry(&cfg, &x) {
                drop_parts(&cfg, &entry);
            }
            any = true;
        }
        if any {
            self.save(&s);
        }
        drop(s);
        for a in stop {
            *a.why.lock().unwrap() = Some(Stop::Cancel);
            a.cut.cut();
        }
        any
    }

    /// ModelShop.moveDownload: one that hasn't finished goes in front of another (or to the end with no "before").
    pub fn move_to(&self, id: &str, before: Option<&str>) -> bool {
        {
            let mut s = self.inner.st.lock().unwrap();
            let open = |d: &Value| matches!(st(d, "state").as_str(), "queued" | "paused" | "downloading" | "failed");
            let Some(from) = s.dl.iter().position(|d| st(d, "id") == id && open(d)) else { return false };
            if before == Some(id) {
                return false;
            }
            let d = s.dl.remove(from);
            let at = before.and_then(|b| s.dl.iter().position(|x| st(x, "id") == b && open(x)));
            match at {
                Some(i) => s.dl.insert(i, d),
                None => s.dl.push(d),
            }
            self.save(&s);
        }
        self.pump();
        true
    }

    /// ModelShop.removeDownload.
    pub fn remove(&self, id: &str) -> bool {
        let mut s = self.inner.st.lock().unwrap();
        let n = s.dl.len();
        s.dl.retain(|d| !(st(d, "id") == id && matches!(st(d, "state").as_str(), "done" | "cancelled" | "failed")));
        let changed = s.dl.len() != n;
        if changed {
            self.save(&s);
        }
        changed
    }

    /// ModelShop.clearDownloads.
    pub fn clear(&self) -> bool {
        let mut s = self.inner.st.lock().unwrap();
        s.dl.retain(|d| !matches!(st(d, "state").as_str(), "done" | "cancelled"));
        self.save(&s);
        true
    }

    /// The 501 a download of these ids would answer (describe's not-ported reasons), before anything changes.
    pub fn refused(&self, ids: &[String]) -> Option<String> {
        let cfg = self.cfg();
        ids.iter().find_map(|id| match self.describe(&cfg, id) {
            Err((501, why)) => Some(why),
            _ => None,
        })
    }

    /// One entry of the download list by its id (shop.dl.find), as it is now.
    pub fn entry_of(&self, id: &str) -> Option<Value> {
        self.inner.st.lock().unwrap().dl.iter().find(|d| d["id"] == *id).cloned()
    }

    /// How many downloads run now (shop.active.size).
    pub fn running(&self) -> usize {
        self.inner.st.lock().unwrap().active.len()
    }

    /// The download list's states by id (brain-queue.js downloadReady reads shop.dl).
    pub fn states(&self) -> Vec<(String, String)> {
        self.inner.st.lock().unwrap().dl.iter().map(|d| (st(d, "id"), st(d, "state"))).collect()
    }

    /// shop.describe(x).name, or the id when it can't be described (waitForDownload's nameOf).
    pub fn name_of(&self, id: &str) -> String {
        let cfg = self.cfg();
        if let Some(eid) = id.strip_prefix("engine:") {
            let eid = eid.strip_suffix("@newest").or_else(|| eid.strip_suffix("@missing")).unwrap_or(eid);
            return crate::setup::engines_for(&self.inner.machine).iter().find(|e| e["id"] == *eid).map(|e| js::string(get(e, "name"))).unwrap_or_else(|| id.to_string());
        }
        match Shop::entry(&cfg, id) {
            Some(e) if models::gated_block(&cfg, &self.inner.machine, &e).is_empty() => js::string(get(&e, "name")),
            _ => id.to_string(),
        }
    }

    // ---------------------------------------------------------------- the equip plan (1.5.91)

    /// ModelShop.planEquip: { modelId: [slot ids] } added to equip-plan.json, each model filled in once it is here.
    pub fn plan_equip(&self, map: &Value) -> Value {
        let cfg = self.cfg();
        let mut p = load_equip(&cfg);
        if let Some(m) = map.as_object() {
            for (id, slots) in m {
                if Shop::entry(&cfg, id).is_none() {
                    continue;
                }
                let ok: Vec<String> = js::concat_list(Some(slots).filter(|v| truthy(Some(v)))).iter().map(|x| js::string(Some(x))).filter(|x| SLOTS.iter().any(|s| s.0 == x)).collect();
                if !ok.is_empty() {
                    let mut all: Vec<String> = js::concat_list(p.get(id)).iter().map(|x| js::string(Some(x))).collect();
                    for x in ok {
                        if !all.contains(&x) {
                            all.push(x);
                        }
                    }
                    let mut seen = Vec::new();
                    all.retain(|x| if seen.contains(x) { false } else { seen.push(x.clone()); true });
                    p.insert(id.clone(), json!(all));
                }
            }
        }
        save_equip(&cfg, &p);
        Value::Object(p)
    }

    /// ModelShop.applyEquip: the slots of every planned model that is on this computer now filled, as the window's
    /// Equip fills them (server.js equipHook), and the model taken off the plan. What was filled, [{ id, slot, value }],
    /// and the "equipped" event when something was.
    pub fn apply_equip(&self) -> Vec<Value> {
        let cfg = self.cfg();
        let mut plan = load_equip(&cfg);
        let ids: Vec<String> = plan.keys().cloned().collect();
        if ids.is_empty() {
            return Vec::new();
        }
        let m = &self.inner.machine;
        let ollama = models::Ollama::read(&cfg);
        let mut roles: Option<Value> = None;
        let mut done = Vec::new();
        for id in ids {
            let cfg = self.cfg();
            let Some(entry) = Shop::entry(&cfg, &id) else {
                plan.shift_remove(&id);
                continue;
            };
            if models::status_of(&cfg, m, &models::found(&cfg), &entry, &ollama)["state"] != "installed" {
                continue;
            }
            let roles = roles.get_or_insert_with(|| models::roles(&cfg, m)).clone();
            for sid in js::concat_list(plan.get(&id)).iter().map(|x| js::string(Some(x))) {
                let (how, kind) = match SLOTS.iter().find(|s| s.0 == sid) {
                    Some(s) => (s.1.to_string(), s.2.to_string()),
                    None => ("job".to_string(), models::JOBS.iter().find(|j| j.0 == sid).map(|j| j.3.to_string()).unwrap_or_else(|| sid.clone())),
                };
                let mut value = slot_value(&kind, &entry, &roles);
                if value.is_empty() && kind != "llm" {
                    value = st(&entry, "id");
                }
                if value.is_empty() {
                    continue;
                }
                if self.equip_hook(&sid, &how, &value).is_ok() {
                    done.push(json!({ "id": id, "slot": sid, "value": value }));
                }
            }
            plan.shift_remove(&id);
        }
        save_equip(&self.cfg(), &plan);
        if !done.is_empty() {
            self.emit(json!({ "type": "equipped", "items": done }));
        }
        done
    }

    /// server.js equipHook: one slot saved as the window's Equip saves it. A session brain merges into sessionBrains,
    /// the topic matcher goes into housekeeping, and the rest is ModelShop.setRole with its logbook line.
    fn equip_hook(&self, slot: &str, how: &str, value: &str) -> Result<(), ()> {
        let (home, m) = (&self.inner.home, &self.inner.machine);
        let mut s = config::Settings::open(home, m);
        match how {
            "brain" => s.save(&json!({ "sessionBrains": { slot: value } })).map(|_| ()).map_err(|_| ()),
            "embed" => {
                let mut hk = crate::housekeeping::hk_settings(&s.cfg);
                hk["embedModel"] = json!(value);
                s.save(&json!({ "housekeeping": config::clean_housekeeping(&hk) })).map(|_| ()).map_err(|_| ())
            }
            _ => {
                crate::model_writes::set_role(m, &mut s, slot, value).map_err(|_| ())?;
                crate::logbook::log(&s.cfg, "settings", &format!("{slot} -> {value} (put in its slot when its download finished)"));
                Ok(())
            }
        }
    }
}

/// equip.js allSlots (SLOTS, then HELPERS): id, where the choice is saved (how) and the kind of model it takes.
pub const SLOTS: &[(&str, &str, &str)] = &[
    ("bob", "job", "llm"),
    ("small", "brain", "llm"),
    ("gaming", "brain", "llm"),
    ("deep", "brain", "llm"),
    ("rent", "rent", "rent"),
    ("tinker", "job", "llm"),
    ("reviewer", "job", "llm"),
    ("office", "brain", "llm"),
    ("eyes", "job", "llm"),
    ("voice", "job", "voice"),
    ("speech", "job", "speech"),
    ("image", "job", "images"),
    ("edit", "job", "edit"),
    ("video", "job", "video"),
    ("music", "job", "music"),
    ("sfx", "job", "sfx"),
    ("embed", "embed", "embed"),
    ("ledger", "job", "llm"),
    ("scout", "job", "llm"),
    ("painter", "job", "llm"),
    ("housekeeping", "job", "llm"),
];

fn equip_file(cfg: &Value) -> PathBuf {
    Path::new(&js::string(get(cfg, "dataDir"))).join("equip-plan.json")
}

/// ModelShop.loadEquip: the plan, or {} when it can't be read.
fn load_equip(cfg: &Value) -> Map<String, Value> {
    std::fs::read_to_string(equip_file(cfg)).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

/// ModelShop.saveEquip: two spaces, or the file deleted when nothing is planned.
fn save_equip(cfg: &Value, p: &Map<String, Value>) {
    if p.is_empty() {
        let _ = std::fs::remove_file(equip_file(cfg));
    } else {
        let _ = std::fs::write(equip_file(cfg), crate::saving::spaced(&Value::Object(p.clone()), 2));
    }
}

/// equip.js slotValue: the choice on this computer that is this catalogue model (by id, or by its Ollama name).
fn slot_value(kind: &str, entry: &Value, roles: &Value) -> String {
    let bare = |v: &str| v.strip_suffix(":latest").unwrap_or(v).to_string();
    let ollama = entry.get("ollama").filter(|v| truthy(Some(v))).map(|v| bare(&js::string(Some(v))));
    js::concat_list(roles.pointer(&format!("/options/{kind}")))
        .into_iter()
        .find(|o| {
            let v = js::string(get(o, "value"));
            o.get("value") == entry.get("id") || ollama.as_ref().is_some_and(|n| [n.clone(), format!("ollama:{n}")].contains(&bare(&v)))
        })
        .map(|o| o.get("value").filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default())
        .unwrap_or_default()
}

impl agent::live::Downloads for Shop {
    fn states(&self) -> Vec<(String, String)> {
        Shop::states(self)
    }
    fn name_of(&self, id: &str) -> String {
        Shop::name_of(self, id)
    }
}

enum Round {
    Done,
    Again,
}

/// ModelShop.viaOllama: native only by default; pulling through Ollama is the opt-in path, only while Ollama is the
/// engine written by hand into config.json.
fn via_ollama(cfg: &Value, entry: &Value) -> bool {
    truthy(get(entry, "ollama")) && cfg.get("engine").and_then(Value::as_str) == Some("ollama")
}

/// A POST with a JSON body to Ollama on this computer, its answer read as it comes (chunked or not). A connect timeout
/// only; the request ends when `cut` is cut.
pub(crate) fn post_stream(url: &str, body: &str, cut: &Arc<Cut>) -> Result<Opened, String> {
    use std::net::ToSocketAddrs;
    let rest = url.strip_prefix("http://").ok_or("fetch failed")?;
    let (host, path) = rest.split_once('/').map(|(h, p)| (h, format!("/{p}"))).unwrap_or((rest, "/".into()));
    let addr = host.to_socket_addrs().map_err(|_| "fetch failed".to_string())?.next().ok_or("fetch failed")?;
    let mut s = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|_| "fetch failed".to_string())?;
    let k = s.try_clone().map_err(|e| e.to_string())?;
    cut.on_cut(move || {
        let _ = k.shutdown(std::net::Shutdown::Both);
    });
    let req = format!("POST {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}", body.len());
    s.write_all(req.as_bytes()).map_err(|_| "fetch failed".to_string())?;
    let mut r = std::io::BufReader::new(s);
    let mut status = 0u16;
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        if std::io::BufRead::read_line(&mut r, &mut line).map_err(|_| "fetch failed".to_string())? == 0 {
            return Err("fetch failed".into());
        }
        let line = line.trim_end();
        if status == 0 {
            status = line.split_whitespace().nth(1).and_then(|x| x.parse().ok()).ok_or("fetch failed")?;
            continue;
        }
        if line.is_empty() {
            if (100..200).contains(&status) {
                status = 0;
                continue;
            }
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let chunked = headers.iter().any(|(k, v)| k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked"));
    let body: Box<dyn Read + Send> = if chunked { Box::new(Chunked { r, left: 0, over: false }) } else { Box::new(r) };
    Ok(Opened { status, headers, body })
}

/// A chunked HTTP body, read as plain bytes.
struct Chunked<R: std::io::BufRead> {
    r: R,
    left: usize,
    over: bool,
}

impl<R: std::io::BufRead> Read for Chunked<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.over || buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            let mut line = String::new();
            if self.r.read_line(&mut line)? == 0 {
                return Err(std::io::Error::other("cut off"));
            }
            if line.trim().is_empty() {
                line.clear();
                if self.r.read_line(&mut line)? == 0 {
                    return Err(std::io::Error::other("cut off"));
                }
            }
            self.left = usize::from_str_radix(line.trim().split(';').next().unwrap_or(""), 16).map_err(|_| std::io::Error::other("bad chunk"))?;
            if self.left == 0 {
                self.over = true;
                return Ok(0);
            }
        }
        let want = self.left.min(buf.len());
        let n = self.r.read(&mut buf[..want])?;
        if n == 0 {
            return Err(std::io::Error::other("cut off"));
        }
        self.left -= n;
        Ok(n)
    }
}

/// fetchFiles' first steps: the files not here yet, and the links phase.
fn links_step(cfg: &Value, entry: &Value, pubv: &Arc<Mutex<Value>>) -> Vec<Value> {
    let located = models::locate(cfg, &models::found(cfg), entry);
    let todo: Vec<Value> = js::concat_list(get(entry, "files")).into_iter().filter(|f| !located.contains_key(&js::string(get(f, "role")))).collect();
    let mut p = pubv.lock().unwrap();
    p["phase"] = json!("links");
    p["fileCount"] = json!(todo.len());
    todo
}

/// The scan Node holds (this.found): model-scan.json as last written, or nothing found yet.
fn scan_held(cfg: &Value) -> Value {
    js::read_json_strict(&Path::new(&js::string(get(cfg, "dataDir"))).join("model-scan.json")).filter(|v| v.is_object()).unwrap_or_else(|| json!({ "at": null, "files": [] }))
}

/// ModelShop.dropParts: a cancelled download's half-done files and their pieces notes.
pub fn drop_parts(cfg: &Value, entry: &Value) {
    if truthy(get(entry, "into")) {
        return;
    }
    for f in js::concat_list(get(entry, "files")) {
        let dest = models::models_dir(cfg).join(st(entry, "category")).join(models::save_name_of(&f));
        drop_pieces(Path::new(&format!("{}.part", js::ps(&dest))));
    }
}

/// The engine's id in a download id: "engine:llamacpp@newest" is llamacpp.
fn engine_id(id: &str) -> &str {
    let e = id.strip_prefix("engine:").unwrap_or(id);
    e.strip_suffix("@newest").or_else(|| e.strip_suffix("@missing")).unwrap_or(e)
}

/// The errors not worth another try: a damaged file, a missing link, a full disk...
fn hopeless(e: &str) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"(?i)checksum|is missing the|still missing|isn't one of those|different size on the website|changed on the website|no checksum|Not enough disk|No such|redirected|won't install|Python|Smart App Control|Hugging Face account|link .* is broken").unwrap()).is_match(e)
}

/// engine-care.js recordBrainFile: a .gguf's size and checksum, so it is checked again before it loads if it changes.
fn record_brain_file(cfg: &Value, file: &Path, bytes: u64, sha256: &str) {
    if !js::ps(file).to_lowercase().ends_with(".gguf") || !truthy(get(cfg, "dataDir")) {
        return;
    }
    let f = Path::new(&js::string(get(cfg, "dataDir"))).join("brain-files.json");
    let mut all = js::read_json(&f).filter(Value::is_object).unwrap_or_else(|| json!({}));
    let mtime = std::fs::metadata(file).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| (d.as_secs_f64() * 1000.0).round()).unwrap_or(0.0);
    let mut rec = Map::new();
    rec.insert("bytes".into(), json!(bytes));
    if sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        rec.insert("sha256".into(), json!(sha256));
    }
    rec.insert("mtimeMs".into(), js::num(mtime));
    rec.insert("at".into(), json!(js::iso_time(now())));
    all[js::ps(&js::resolve(file))] = Value::Object(rec);
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = PathBuf::from(format!("{}.{}.tmp", js::ps(&f), std::process::id()));
    if std::fs::write(&tmp, crate::saving::spaced(&all, 1)).is_ok() {
        let _ = std::fs::rename(&tmp, &f);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Piece {
    start: u64,
    end: u64,
    got: u64,
}

/// piece-download.js splitRanges: n ranges covering from..size, the last taking what's left.
fn split_ranges(from: u64, size: u64, n: u64) -> Vec<Piece> {
    if size <= from {
        return Vec::new();
    }
    let each = (size - from).div_ceil(n);
    let mut out = Vec::new();
    let mut s = from;
    while s < size {
        out.push(Piece { start: s, end: (s + each).min(size), got: 0 });
        s += each;
    }
    out
}

/// piece-download.js readState: the pieces note, if it fits this file.
fn read_state(file: &Path, size: u64) -> Option<Vec<Piece>> {
    let j = js::read_json_strict(file)?;
    if j.get("size").and_then(Value::as_u64) != Some(size) {
        return None;
    }
    let list = j.get("pieces")?.as_array()?;
    if list.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for p in list {
        let (s, e, g) = (p.get("start")?.as_u64()?, p.get("end")?.as_u64()?, p.get("got")?.as_u64()?);
        if s + g > e {
            return None;
        }
        out.push(Piece { start: s, end: e, got: g });
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hugging_face_key_goes_to_hugging_face_only() {
        let h = with_hf_key("https://huggingface.co/a/b/resolve/c/x.gguf", &[("range".into(), "bytes=0-".into())], "hf_made_up");
        assert_eq!(h, vec![("range".to_string(), "bytes=0-".to_string()), ("authorization".to_string(), "Bearer hf_made_up".to_string())]);
        assert_eq!(with_hf_key("https://cdn-lfs.hf.co/x", &[], "hf_made_up"), vec![]);
        assert_eq!(with_hf_key("http://huggingface.co/x", &[], "hf_made_up"), vec![]);
        assert_eq!(with_hf_key("https://huggingface.co/x", &[], ""), vec![]);
        assert!(link_error("x.gguf", 403, true).starts_with("Hugging Face said no to x.gguf (403)."));
        assert!(link_error("x.gguf", 403, false).contains("needs a Hugging Face account"));
        assert_eq!(link_error("x.gguf", 404, true), "The link for x.gguf is broken (404).");
    }

    #[test]
    fn ace_steps_files_go_into_its_own_folder() {
        let cfg = json!({ "agentDir": "/home/a", "audio": { "aceModelsDir": "/ace/checkpoints" }, "dataDir": "/home/a/inn/bob" });
        let entry = json!({ "id": "ace-step-music", "into": "ace-checkpoints", "category": "music" });
        assert_eq!(dest(&cfg, &entry, &json!({ "path": "vae/config.json" })).unwrap(), js::resolve(Path::new("/ace/checkpoints/vae/config.json")));
        assert_eq!(dest(&cfg, &entry, &json!({ "path": "../out.json" })).unwrap_err(), "A catalog file pointed outside its folder.");
    }

    #[test]
    fn hosts_and_addresses() {
        assert!(model_host_allowed("https://huggingface.co/a/b/resolve/main/x.gguf"));
        assert!(model_host_allowed("https://cdn-lfs.hf.co/x"));
        assert!(model_host_allowed("https://www.modelscope.cn/x"));
        assert!(!model_host_allowed("http://huggingface.co/x"));
        assert!(!model_host_allowed("https://evil.example/huggingface.co"));
        assert!(!model_host_allowed("https://huggingface.co.evil.example/x"));
        assert_eq!(resolve_url("https://huggingface.co/a/b/resolve/main/x.gguf", "/c/d"), "https://huggingface.co/c/d");
        assert_eq!(resolve_url("https://huggingface.co/a/b", "c"), "https://huggingface.co/a/c");
        assert_eq!(resolve_url("https://huggingface.co/a/b", "https://cdn-lfs.hf.co/z"), "https://cdn-lfs.hf.co/z");
        assert_eq!(decode_uri("a%20b%2Fc%zz"), "a b/c%zz");
        assert_eq!(encode_uri("a b/c"), "a%20b%2Fc");
    }

    #[test]
    fn pieces_split_and_count() {
        assert_eq!(split_ranges(0, 10, 4), vec![Piece { start: 0, end: 3, got: 0 }, Piece { start: 3, end: 6, got: 0 }, Piece { start: 6, end: 9, got: 0 }, Piece { start: 9, end: 10, got: 0 }]);
        assert!(split_ranges(10, 10, 4).is_empty());
        let min = PIECE_MIN_BYTES;
        assert_eq!(piece_count(&json!({}), min, min), 4);
        assert_eq!(piece_count(&json!({}), min - 1, min), 1);
        assert_eq!(piece_count(&json!({ "downloads": { "pieces": 0 } }), min, min), 1);
        assert_eq!(piece_count(&json!({ "downloads": { "pieces": 8 } }), min, min), 8);
        assert_eq!(piece_count(&json!({ "downloads": { "pieces": 6 } }), min, min), 1);
        assert_eq!(state_file_of(Path::new("/m/x.gguf.part")), PathBuf::from("/m/x.gguf.pieces.part"));
    }

    #[test]
    fn hopeless_errors_are_not_tried_again() {
        assert!(hopeless("The link for x.gguf is broken (404)."));
        assert!(hopeless("x.gguf came through damaged (checksum didn't match). I deleted it; try again."));
        assert!(!hopeless("Download of x.gguf failed (503)."));
    }
}
