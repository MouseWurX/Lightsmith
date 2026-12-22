// Lending and borrowing a graphics card between Mesh devices (Bob's share-card.js), so one model too big for a card is
// loaded across several of them (llama.cpp's RPC server, Lamplight's ggml-rpc-server). Both halves are off until
// switched on in Settings, Devices: they open this computer's card to another device, and send the model's weights and
// numbers (never a chat or a file) to it.
//
// Lending ("Share this computer's GPU", share.lendCard): a paired device asks through the door (its passcode, over
// Tailscale or the home network). The card server then starts on 127.0.0.1 only, behind a gate on port 50052 that lets
// in the asking device and nobody else (mesh_gate.rs). It stops when that device lets go, after three minutes without
// a word from it, and within 20 seconds when this computer needs the card (Gaming, a game, memory running low, the
// switch going off): the asking device hears it at its next word and loads again without the card.
//
// Borrowing ("Split large models", share.spread): when a model that is too big is loaded, every listed device is asked
// for its card and the ones that say yes go to the engine (--rpc). None: the model loads here as always.
//
// Two differences from Bob: only the device that has the lend can keep it open or close it, and another device asking
// while the card is lent is told "in use" instead of cutting the first one off.

use crate::card_use::{self, CardUse};
use crate::engine::card_server::{OnText, Server};
use crate::engine::extras::{card_gb, Env};
use crate::engine::{apu_fit, server::Spread};
use crate::mesh::{self, HomeIp};
use crate::mesh_gate::{self, Gate};
use crate::mesh_link::{host_of, Device};
use crate::mesh_log::LinkLog;
use crate::mesh_seal::{self, Keys, LenderSeal};
use crate::{js, Brain, Call, Reply};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The gate another device reaches, and the card server itself on 127.0.0.1.
pub const RPC_PORT: u16 = 50052;
pub const INNER_PORT: u16 = 50053;
/// The most a lender spends filling its card's store from its own copy of a model, and the disk room it always leaves.
const SEED_FOR: Duration = Duration::from_secs(20 * 60);
const SEED_SPARE: f64 = 10e9;
/// A lent card with less room than this on built-in graphics isn't worth it.
const LEND_MIN_MB: f64 = 1536.0;
/// Free memory below this on a lent card, or a new program taking this much of it, means something else needs it.
const SQUEEZE_MB: f64 = 768.0;
const GAME_MB: f64 = 512.0;
const APU_FLOOR_MB: f64 = 1024.0;
const HEAD_BYTES: usize = 1 << 20;
const SCAN_MAX: usize = 3000;
const MB: f64 = 1048576.0;
const GB: f64 = 1073741824.0;

/// How long things take; tests shorten them.
#[derive(Clone, Copy)]
pub struct Times {
    /// A lent card with no word from the other device for this long is closed.
    pub idle: Duration,
    /// How often the lent card is looked at, and how often a borrower says it still uses one.
    pub watch: Duration,
    /// What the other device has to finish before a card taken back stops.
    pub grace: Duration,
    /// No banner from the card server, still running: it counts as started.
    pub banner: Duration,
    /// How long memory a lend just let go of is waited for.
    pub room: Duration,
    /// A device whose card failed isn't asked again for this long.
    pub down: Duration,
}
impl Default for Times {
    fn default() -> Self {
        let s = Duration::from_secs;
        Times { idle: s(180), watch: s(5), grace: s(20), banner: s(5), room: s(3), down: s(600) }
    }
}

// ---------------------------------------------------------------- settings

fn share<'a>(cfg: &'a Value, k: &str) -> &'a Value {
    &cfg["share"][k]
}
pub fn scut_on(cfg: &Value) -> bool {
    share(cfg, "scut") == true
}
/// SCUT packets are sealed unless that is switched off.
fn seal_on(cfg: &Value) -> bool {
    scut_on(cfg) && share(cfg, "scutSeal") != false
}
/// SCUT makes up for what Wi-Fi loses. A cable at both ends loses next to nothing, so it uses the engine's own link.
fn scut_on_link(cfg: &Value, wired: bool) -> bool {
    scut_on(cfg) && !wired
}
/// What either engine is started with for the link: SCUT, its limit, and how often the link's counters are written.
fn link_env(cfg: &Value, wired: bool, lend: bool) -> Env {
    let mut e = Env::new();
    if scut_on_link(cfg, wired) {
        e.insert("GGML_RPC_SCUT".into(), "1".into());
        e.insert("GGML_RPC_SCUT_MBPS".into(), mesh::speed_cap(cfg).to_string());
        if lend {
            e.insert("GGML_RPC_SCUT_PUBLIC_PORT".into(), RPC_PORT.to_string());
        }
    }
    e.insert("GGML_RPC_STATS".into(), if live(cfg) { "2" } else { "10" }.into());
    e
}
/// Live link monitor: the engine writes the link's counters every two seconds instead of ten.
fn live(cfg: &Value) -> bool {
    share(cfg, "linkDebug") == true
}
/// Lending is on, and the door it is asked through has a passcode. `passcode`: the opened one's length counts.
pub fn lend_on(cfg: &Value, passcode: &str) -> bool {
    share(cfg, "lendCard") == true && cfg["remote"]["enabled"] == true && js::len16(passcode) >= 6
}
fn home_first(cfg: &Value) -> bool {
    share(cfg, "homeNet") != false
}
fn spread_of(cfg: &Value) -> &str {
    match share(cfg, "spread").as_str() {
        Some(s @ ("toobig" | "big")) => s,
        _ => "off",
    }
}

/// Whether a model of this size goes over other cards. "toobig": bigger than this card and memory hold together, 8 GB
/// kept for the system. "big": anything that doesn't fit this card alone (only on a real card, whose size is known).
pub fn wants_spread(cfg: &Value, size_gb: f64, ram_gb: f64) -> bool {
    let how = spread_of(cfg);
    if how == "off" || size_gb.is_nan() || size_gb <= 0.0 {
        return false;
    }
    let shared = cfg["sharedGraphics"] == true;
    let card = card_gb(cfg);
    if how == "big" && card > 0.0 && !shared {
        return size_gb > card * 0.9;
    }
    size_gb > if shared { 0.0 } else { card * 0.9 } + (ram_gb - 8.0).max(0.0)
}

/// What a lent card on built-in graphics really has: (room, how much the borrower's engine leaves free), in MB. A real
/// card reports its own memory truly: None.
fn lend_room(cfg: &Value, free_bytes: f64) -> Option<(f64, f64)> {
    if cfg["sharedGraphics"] != true {
        return None;
    }
    let or0 = |n: f64| if n.is_finite() { n } else { 0.0 };
    let carve = (or0(js::number(cfg.get("reservedGraphicsGB"))) * GB - 0.5 * GB).max(0.0);
    let budget = card_gb(cfg) * GB;
    let room = (carve + free_bytes - apu_fit::keep_bytes(cfg) - apu_fit::DRIVER_BYTES).max(0.0);
    let room_mb = (if budget > 0.0 { budget.min(room) } else { room } / MB).floor();
    Some((room_mb, if budget > 0.0 { ((budget / MB).ceil() - room_mb).max(0.0) } else { 0.0 }))
}

/// This computer's address and theirs on a home network both are on, in their order (their quickest path first).
fn pick_home(mine: &[HomeIp], theirs: &[String]) -> Option<(String, String)> {
    theirs.iter().filter(|t| mesh::is_home_ip(t)).find_map(|t| mine.iter().find(|m| mesh::same_net(&m.address, t, &m.netmask)).map(|m| (m.address.clone(), t.clone())))
}

/// The engine build in a folder, from the marker its installer leaves; "" when there is none.
pub fn engine_stamp(dir: &Path) -> String {
    let mut names: Vec<PathBuf> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
    names.sort();
    names
        .iter()
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("bob-") && n.ends_with(".json")))
        .filter_map(|p| std::fs::read_to_string(p).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok()))
        .find_map(|v| v["version"].as_str().filter(|v| !v.is_empty()).map(|v| js::slice(v, 80)))
        .unwrap_or_default()
}

/// Why two engines can't share a model, or "". `theirs` None: a device too old to say. An engine set up by hand has no
/// stamp, and isn't checked.
fn engine_mismatch(mine: &str, theirs: Option<&str>) -> String {
    match theirs {
        _ if mine.is_empty() => String::new(),
        Some(t) if t.is_empty() || t == mine => String::new(),
        Some(t) => format!("its engine is {t} and this one is {mine}; update so both run the same one"),
        None => format!("it runs an older version that can't say which engine it has (this one is {mine}); update it"),
    }
}

/// Hands, Autonomy and Screen use as the borrower tells the lender: only when one is on.
fn clean_powers(p: Option<&Value>) -> Option<Value> {
    let p = p?;
    let on = |k: &str| p[k] == true;
    (on("hands") || on("autonomy") || on("screen")).then(|| json!({ "hands": on("hands"), "autonomy": on("autonomy"), "screen": on("screen") }))
}
fn powers_of(hs: &Value) -> Option<Value> {
    if hs["enabled"] != true || hs["held"] == true {
        return None;
    }
    let hands = hs.as_object().is_some_and(|o| o.values().any(|v| v.is_object() && v["on"] == true));
    clean_powers(Some(&json!({ "hands": hands, "autonomy": hs["free"] == true, "screen": hs["apps"]["on"] == true || hs["browser"]["on"] == true })))
}
fn powers_words(p: &Value) -> String {
    [("hands", "Hands"), ("autonomy", "Autonomy"), ("screen", "Screen use")].iter().filter(|(k, _)| p[*k] == true).map(|(_, w)| *w).collect::<Vec<_>>().join(", ")
}

// ---------------------------------------------------------------- the model file both devices may have

/// The model a borrower is about to spread: its file's name, size and the hash of its first megabyte.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelFile {
    file: String,
    bytes: u64,
    head: String,
}

fn is_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn base_name(p: &str) -> &str {
    p.rsplit(['/', '\\']).next().unwrap_or("")
}
fn is_gguf(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".gguf")
}

impl ModelFile {
    pub fn of(file: &Path) -> Option<ModelFile> {
        let bytes = std::fs::metadata(file).ok()?.len();
        Self::clean(&json!({ "file": file.to_string_lossy(), "bytes": bytes, "head": head_hash(file) }))
    }
    fn clean(v: &Value) -> Option<ModelFile> {
        let file = js::slice(base_name(v["file"].as_str()?), 200);
        let bytes = v["bytes"].as_f64().filter(|b| *b >= 1.0 && *b < 2e12)? as u64;
        let head = v["head"].as_str().filter(|h| is_hash(h)).unwrap_or("").to_string();
        is_gguf(&file).then_some(ModelFile { file, bytes, head })
    }
    fn json(&self) -> Value {
        json!({ "file": self.file, "bytes": self.bytes, "head": self.head })
    }
    /// What it is remembered by once its weights are in the card's store.
    fn key(&self) -> String {
        if self.head.is_empty() {
            format!("{}:{}", self.file, self.bytes)
        } else {
            format!("{}:{}", self.bytes, self.head)
        }
    }
}

fn head_hash(file: &Path) -> String {
    use std::io::Read;
    let mut b = Vec::new();
    match std::fs::File::open(file).and_then(|f| f.take(HEAD_BYTES as u64).read_to_end(&mut b)) {
        Ok(_) => crate::hash::sha256_hex(&b),
        Err(_) => String::new(),
    }
}

fn ggufs_in(dir: &Path, depth: usize, out: &mut Vec<PathBuf>, seen: &mut usize) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        *seen += 1;
        if *seen > SCAN_MAX {
            return;
        }
        let Ok(t) = e.file_type() else { continue };
        if t.is_dir() && depth > 0 {
            ggufs_in(&e.path(), depth - 1, out, seen);
        } else if t.is_file() && is_gguf(&e.file_name().to_string_lossy()) {
            out.push(e.path());
        }
    }
}

/// This computer's own copy of a model: in the models folder (three folders deep) and beside the files picked by hand,
/// nowhere else. A copy under another name counts when its size and first megabyte match. A wrong match costs only
/// time: the borrower still offers every weight's hash first, and only the same contents are taken from here.
fn find_own(cfg: &Value, m: &ModelFile) -> Option<PathBuf> {
    let whole = |p: &Path| std::fs::metadata(p).is_ok_and(|x| x.len() == m.bytes) && !PathBuf::from(format!("{}.part", p.display())).exists();
    let same = |p: &Path| m.head.is_empty() || head_hash(p) == m.head;
    let picked: Vec<PathBuf> = cfg["llamacpp"]["models"].as_object().into_iter().flat_map(|o| o.values()).filter_map(|v| v.as_str().or_else(|| v["gguf"].as_str())).map(PathBuf::from).collect();
    let root = match cfg["bobModelsDir"].as_str().filter(|d| !d.is_empty()) {
        Some(d) => PathBuf::from(d),
        None => Path::new(cfg["agentDir"].as_str().unwrap_or(".")).join("models").join("bob"),
    };
    let mut tries = picked.clone();
    tries.extend(std::fs::read_dir(&root).into_iter().flatten().flatten().map(|e| e.path().join(&m.file)));
    if let Some(p) = tries.iter().find(|p| p.file_name().is_some_and(|n| *n == *m.file) && whole(p) && same(p)) {
        return Some(p.clone());
    }
    if m.head.is_empty() {
        return None;
    }
    let mut dirs = vec![root];
    for d in picked.iter().filter_map(|p| p.parent()) {
        if !dirs.iter().any(|x| x == d) {
            dirs.push(d.to_path_buf());
        }
    }
    let (mut found, mut seen) = (Vec::new(), 0);
    for d in &dirs {
        ggufs_in(d, 3, &mut found, &mut seen);
    }
    found.into_iter().find(|p| whole(p) && same(p))
}

/// Where the card server keeps the weights it was sent, as the engine finds it (llama.cpp's cache folder, then rpc).
fn store_dir(env: &dyn Fn(&str) -> Option<String>, platform: &str, home: &Path) -> PathBuf {
    let set = |k: &str| env(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(d) = set("LLAMA_CACHE") {
        return d.join("rpc");
    }
    let base = match platform {
        "win32" => set("LOCALAPPDATA").unwrap_or_else(|| home.join("AppData").join("Local")),
        "darwin" => home.join("Library").join("Caches"),
        _ => set("XDG_CACHE_HOME").unwrap_or_else(|| home.join(".cache")),
    };
    base.join("llama.cpp").join("rpc")
}

// ---------------------------------------------------------------- lending

/// What lending needs from this computer. Tests pass a made-up one.
pub trait LendHost: Send + Sync {
    fn cfg(&self) -> Value;
    /// The passcode of this computer's door, opened.
    fn passcode(&self) -> String;
    fn data_dir(&self) -> PathBuf;
    /// The card server's program: found or not, and where.
    fn tool(&self) -> (bool, PathBuf);
    /// Every IPv4 address this computer has.
    fn own_ips(&self) -> Vec<HomeIp>;
    /// What holds the card for a game, or the Gaming session: "" when nothing does.
    fn gaming(&self) -> bool;
    /// A model of this computer's own is loaded.
    fn holds_own(&self) -> bool;
    /// Unloads it when nothing is answering; whether it did.
    fn free_own(&self) -> bool;
    fn free_mem(&self) -> f64;
    fn read_card(&self) -> Option<CardUse>;
    fn link_kind(&self, own: &str) -> &'static str;
    fn keys(&self) -> Keys;
    /// Free bytes on the drive the card's store is on, when they can be read.
    fn store_free(&self) -> Option<f64>;
    fn start(&self, exe: &Path, args: &[String], env: &Env, on_text: OnText) -> Result<Box<dyn Server>, String>;
    /// Fills the card's store from a file here; whether it worked.
    fn seed(&self, exe: &Path, file: &Path, stopped: &dyn Fn() -> bool) -> bool;
    fn gate(&self, ask: &mesh_gate::Ask) -> Result<Option<Gate>, String>;
    fn log(&self, text: &str);
    /// What the borrowing device's model may do changed (the strip in the window).
    fn powers(&self, powers: Option<&Value>, to: &str);
    /// The card is lent to a device now, or (None) no longer.
    fn lent(&self, _to: Option<&str>) {}
}

/// One ask for the card, cleaned.
#[derive(Clone, Default, Debug)]
pub struct LendAsk {
    /// This computer's address the ask came in on, and the asking device's.
    pub at: String,
    pub from_ip: String,
    pub name: String,
    /// The device's home-network addresses, quickest path first, and the ones on a cable.
    pub home: Vec<String>,
    pub wired: Vec<String>,
    pub model: Option<ModelFile>,
    pub seal: Option<Value>,
}

/// The card, lent.
struct Lend {
    id: u64,
    server: Box<dyn Server>,
    _gate: Option<Gate>,
    host: String,
    allow: String,
    via: &'static str,
    wired: bool,
    margin: f64,
    seal: LenderSeal,
    seal_id: String,
    name: String,
    /// Every address the device that has it may speak from.
    ips: Vec<String>,
    last: Instant,
    since: i64,
    leaving: Option<(String, Instant)>,
    powers: Option<Value>,
    /// The programs on the card when the lend began.
    before: Option<Vec<String>>,
}

pub struct Lender {
    host: Arc<dyn LendHost>,
    times: Times,
    st: Mutex<Option<Lend>>,
    /// The address whose ask is being answered now; one at a time.
    opening: Mutex<Option<String>>,
    opened: Condvar,
    ids: AtomicU64,
    /// Set by `close`, so an ask still filling the store ends too.
    dropped: AtomicU64,
    guard: card_use::Guard,
}

fn no(why: &str) -> Value {
    json!({ "ok": false, "why": why, "error": why })
}
fn failed(text: String) -> Value {
    json!({ "ok": false, "why": "failed", "error": text })
}
fn gb1(mb: f64) -> f64 {
    (mb / 102.4).round() / 10.0
}

impl Lender {
    pub fn new(host: Arc<dyn LendHost>, times: Times) -> Arc<Lender> {
        Arc::new(Lender { host, times, st: Mutex::new(None), opening: Mutex::new(None), opened: Condvar::new(), ids: AtomicU64::new(0), dropped: AtomicU64::new(0), guard: Default::default() })
    }

    /// The Gaming session, or a game on the card.
    fn gaming(&self) -> bool {
        self.host.gaming()
    }

    /// Why this ask can't be met, or "".
    fn refusal(&self, at: &str) -> &'static str {
        let cfg = self.host.cfg();
        if !lend_on(&cfg, &self.host.passcode()) {
            return "off";
        }
        if self.gaming() {
            return "gaming";
        }
        let own = self.host.own_ips().iter().any(|m| m.address == at);
        if !(own && (mesh::is_tailscale_ip(at) || (mesh::home_on(&cfg) && mesh::is_home_ip(at)))) {
            return "not tailscale";
        }
        if !self.host.tool().0 {
            return "no tool";
        }
        ""
    }

    fn refused(&self, why: &str) -> Value {
        if why == "no tool" {
            let words = crate::voice::tables()["labTools"]["rpc"]["missing"].as_str().unwrap_or(why);
            return json!({ "ok": false, "why": why, "error": words });
        }
        no(why)
    }

    /// The engine build the card server is from, told to the borrower: both ends must run the same one.
    fn engine(&self) -> String {
        let (found, exe) = self.host.tool();
        exe.parent().filter(|_| found).map(engine_stamp).unwrap_or_default()
    }

    /// { lending, to, via, since, leaving?, powers? }
    pub fn view(&self) -> Value {
        match &*self.st.lock().unwrap() {
            None => json!({ "lending": false }),
            Some(l) => {
                let mut v = json!({ "lending": true, "to": l.name, "via": l.via, "since": l.since });
                if let Some((why, _)) = &l.leaving {
                    v["leaving"] = json!(why);
                }
                if let Some(p) = &l.powers {
                    v["powers"] = p.clone();
                }
                v
            }
        }
    }

    pub fn lending(&self) -> bool {
        self.st.lock().unwrap().is_some()
    }

    fn mine(l: &Lend, ip: &str) -> bool {
        l.ips.iter().any(|x| x == ip)
    }

    /// The answer for a device that has the card already.
    fn again(l: &Lend) -> Value {
        let mut r = json!({ "ok": true, "host": l.host, "port": RPC_PORT, "via": l.via });
        if l.wired {
            r["wired"] = json!(true);
        }
        if l.margin > 0.0 {
            r["marginMB"] = json!(l.margin as u64);
        }
        if let Some(s) = l.seal.reply.as_ref().and_then(|r| r["salt"].as_str()) {
            r["seal"] = json!({ "salt": s });
        }
        r
    }

    /// A paired device asks for the card. This can take as long as filling the card's store does (20 minutes at most).
    pub fn open(self: &Arc<Self>, ask: &LendAsk) -> Value {
        // One ask at a time. The same device asking again (it stopped and loaded again) waits for its first one.
        {
            let mut o = self.opening.lock().unwrap();
            while let Some(who) = &*o {
                if *who != ask.from_ip {
                    return no("in use");
                }
                o = self.opened.wait(o).unwrap();
            }
            *o = Some(ask.from_ip.clone());
        }
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.open_now(ask))).unwrap_or_else(|_| failed("Sharing the card failed.".into()));
        *self.opening.lock().unwrap() = None;
        self.opened.notify_all();
        r
    }

    fn open_now(self: &Arc<Self>, ask: &LendAsk) -> Value {
        let why = self.refusal(&ask.at);
        if !why.is_empty() {
            return self.refused(why);
        }
        if ask.from_ip.is_empty() {
            return failed("It couldn't be told which device was asking.".into());
        }
        let cfg = self.host.cfg();
        let homes: Vec<HomeIp> = self.host.own_ips().into_iter().filter(|m| mesh::is_home_ip(&m.address)).collect();
        let theirs = &ask.home[..ask.home.len().min(8)];
        let near = if home_first(&cfg) { pick_home(&homes, theirs) } else { None };
        let (host, allow) = near.clone().unwrap_or_else(|| (ask.at.clone(), ask.from_ip.clone()));
        let via = if near.is_some() || mesh::is_home_ip(&host) { "home" } else { "tailscale" };
        let wired = near.is_some() && ask.wired.contains(&allow) && is_wired(self.host.link_kind(&host));
        let sealing = seal_on(&cfg);
        let had = {
            let mut st = self.st.lock().unwrap();
            if let Some(l) = st.as_mut() {
                if !Self::mine(l, &ask.from_ip) && l.server.running() {
                    self.host.log(&format!("lent graphics card: told {} it is in use by {}", or_other(&ask.name), or_other(&l.name)));
                    return no("in use");
                }
                // A card server started with another link key can't agree on SCUT with this ask: it starts again.
                let same_seal = match &ask.seal {
                    Some(s) if sealing => s["newKey"] != true && !l.seal_id.is_empty() && s["kid"] == l.seal_id.as_str(),
                    _ => true,
                };
                if l.host == host && l.allow == allow && l.wired == wired && same_seal && l.leaving.is_none() && l.server.running() {
                    l.last = Instant::now();
                    return Self::again(l);
                }
            }
            st.is_some()
        };
        self.close();
        let dropped = self.dropped.load(Ordering::SeqCst);
        if self.host.holds_own() {
            if share(&cfg, "lendFreesOwn") != true {
                self.host.log(&format!("lent graphics card: said no to {}, a model is loaded here (turn on \"Lending may unload my model\" to allow it)", or_other(&ask.name)));
                return no("own brain");
            }
            if self.host.free_own() {
                self.host.log("lent graphics card: unloaded this computer's own model first, so the card has room");
            }
        }
        let mut room = lend_room(&cfg, self.host.free_mem());
        let began = Instant::now();
        // Memory a lend just let go of takes a moment to come back on built-in graphics.
        while had && room.is_some_and(|r| r.0 < LEND_MIN_MB) && began.elapsed() < self.times.room {
            std::thread::sleep(Duration::from_millis(250).min(self.times.room));
            room = lend_room(&cfg, self.host.free_mem());
        }
        if let Some((mb, _)) = room.filter(|r| r.0 < LEND_MIN_MB) {
            self.host.log(&format!("lent graphics card: said no, only about {} GB could be spared (built-in graphics share this computer's memory)", gb1(mb)));
            return no("no room");
        }
        let seeded = ask.model.as_ref().map(|m| self.seed(&cfg, m, dropped)).unwrap_or("");
        // Gaming started, or the switch went off, while the store filled.
        let why = self.refusal(&ask.at);
        if !why.is_empty() {
            return self.refused(why);
        }
        if self.dropped.load(Ordering::SeqCst) != dropped {
            return no("off");
        }
        let log = self.host.clone();
        let seal = self.host.keys().lender(sealing, ask.seal.as_ref(), &ask.from_ip, &mesh_seal::new_salt(), &|t| log.log(t));
        let (_, exe) = self.host.tool();
        let mut env = link_env(&cfg, wired, true);
        if let Some(k) = &seal.key {
            env.insert("GGML_RPC_SCUT_KEY".into(), k.clone());
        }
        let log = self.host.clone();
        let mut link = LinkLog::new(&cfg, &self.host.data_dir(), "lent card", Box::new(move |t| log.log(t)));
        let out: Arc<Mutex<String>> = Arc::default();
        let out2 = out.clone();
        let args = ["-H", "127.0.0.1", "-p", &INNER_PORT.to_string(), "-c"].map(String::from);
        let started = self.host.start(
            &exe,
            &args,
            &env,
            Box::new(move |d| {
                link.feed(d);
                let mut o = out2.lock().unwrap();
                o.push_str(d);
                *o = crate::runner::tail(&o, 4000);
            }),
        );
        let last = |out: &Mutex<String>| out.lock().unwrap().trim().lines().next_back().map(|l| format!(" ({})", js::slice(l.trim(), 160))).unwrap_or_default();
        let mut server = match started {
            Ok(s) => s,
            Err(e) => return failed(format!("The card server didn't start ({e}).")),
        };
        let began = Instant::now();
        let ready = regex::RegexBuilder::new("endpoint|starting rpc server|accepting").case_insensitive(true).build().expect("a fixed pattern");
        while server.running() && !ready.is_match(&out.lock().unwrap()) && began.elapsed() < self.times.banner {
            std::thread::sleep(Duration::from_millis(25));
        }
        if !server.running() {
            return failed(format!("The card server didn't start{}.", last(&out)));
        }
        let gate = match self.host.gate(&mesh_gate::Ask { host: host.clone(), port: RPC_PORT, allow: allow.clone(), inner: INNER_PORT, udp: scut_on_link(&cfg, wired) }) {
            Ok(g) => g,
            Err(e) => {
                server.stop();
                return failed(format!("The card's gate didn't open on {host}:{RPC_PORT} ({}).", js::slice(&e, 120)));
            }
        };
        let scut = gate.as_ref().is_some_and(|g| g.udp);
        let mut ips = vec![ask.from_ip.clone(), allow.clone()];
        ips.extend(theirs.iter().filter(|a| mesh::is_home_ip(a)).cloned());
        let seal_id = match (&seal.reply, seal.sealed) {
            (Some(r), true) => r["linkKey"].as_str().map(mesh_seal::key_id).unwrap_or_else(|| ask.seal.as_ref().and_then(|s| s["kid"].as_str()).unwrap_or("").to_string()),
            _ => String::new(),
        };
        self.host.log(&format!(
            "lent graphics card to {} over {} ({host}:{RPC_PORT}, only {allow} let in{}{})",
            or_other(&ask.name),
            if via == "home" { "the home network" } else { "Tailscale" },
            match (scut, seal.sealed) {
                (true, true) => ", SCUT ready, sealed",
                (true, false) => ", SCUT ready",
                _ => "",
            },
            room.map(|r| format!(", about {} GB to spare", gb1(r.0))).unwrap_or_default()
        ));
        let id = self.ids.fetch_add(1, Ordering::SeqCst) + 1;
        let lend = Lend { id, server, _gate: gate, host, allow, via, wired, margin: room.map_or(0.0, |r| r.1), seal, seal_id, name: ask.name.clone(), ips, last: Instant::now(), since: js::now_ms() as i64, leaving: None, powers: None, before: None };
        let mut r = Self::again(&lend);
        if !seeded.is_empty() {
            r["seeded"] = json!(seeded);
        }
        if let Some(s) = &lend.seal.reply {
            r["seal"] = s.clone();
        }
        let to = lend.name.clone();
        *self.st.lock().unwrap() = Some(lend);
        self.host.lent(Some(&to));
        self.watch(id);
        r
    }

    /// Looks after one lend until it ends: the server still running, the other device still there, the card still free.
    fn watch(self: &Arc<Self>, id: u64) {
        let me = self.clone();
        std::thread::spawn(move || {
            let before: Vec<String> = me.host.read_card().map(|c| c.others.into_iter().map(|o| o.name).collect()).unwrap_or_default();
            if let Some(l) = me.st.lock().unwrap().as_mut().filter(|l| l.id == id) {
                l.before = Some(before);
            }
            let mut looked = Instant::now();
            loop {
                std::thread::sleep(me.times.watch.min(Duration::from_millis(250)));
                let end = {
                    let mut st = me.st.lock().unwrap();
                    let Some(l) = st.as_mut().filter(|l| l.id == id) else { return };
                    if !l.server.running() {
                        Some("the card server stopped")
                    } else if l.leaving.as_ref().is_some_and(|(_, at)| at.elapsed() >= me.times.grace) {
                        Some("")
                    } else if l.leaving.is_none() && l.last.elapsed() >= me.times.idle {
                        Some("no word from the other device for three minutes, closed")
                    } else {
                        None
                    }
                };
                if let Some(why) = end {
                    if !why.is_empty() {
                        me.host.log(&format!("lent graphics card: {why}"));
                    }
                    me.close_only(id);
                    return;
                }
                if looked.elapsed() >= me.times.watch {
                    looked = Instant::now();
                    let why = me.squeezed();
                    if !why.is_empty() {
                        me.give_back(&why);
                    }
                }
            }
        });
    }

    /// Why this computer needs its card back now, or "".
    fn squeezed(&self) -> String {
        if self.gaming() {
            return "gaming".into();
        }
        let cfg = self.host.cfg();
        if !lend_on(&cfg, &self.host.passcode()) {
            return "off".into();
        }
        // Built-in graphics: the lend itself uses this computer's memory, so only nearly running out counts.
        if cfg["sharedGraphics"] == true {
            let mb = self.host.free_mem() / MB;
            if mb < APU_FLOOR_MB {
                return format!("only {} MB of memory left on this computer", mb.round());
            }
        }
        let Some(c) = self.host.read_card() else { return String::new() };
        let before = self.st.lock().unwrap().as_ref().and_then(|l| l.before.clone());
        if let Some(b) = before {
            if let Some(g) = c.others.iter().find(|o| o.mb >= GAME_MB && !b.contains(&o.name)) {
                return format!("{} started on the card", g.name);
            }
        }
        if c.free_mb < SQUEEZE_MB {
            return format!("only {} MB left on the card", c.free_mb.round());
        }
        String::new()
    }

    /// Hands the card back: the other device hears it at its next word, and the server stops after the grace time.
    pub fn give_back(&self, why: &str) {
        let mut st = self.st.lock().unwrap();
        let Some(l) = st.as_mut().filter(|l| l.leaving.is_none()) else { return };
        l.leaving = Some((why.to_string(), Instant::now()));
        let plain = match why {
            "gaming" => "this computer is gaming",
            "off" => "lending was switched off",
            w => w,
        };
        self.host.log(&format!("lent graphics card: taking it back ({plain}); {} carries on without it", or_other(&l.name)));
    }

    /// The device still uses the card: (still lent to it, why it is being taken back). `powers` as it said them.
    pub fn keep(&self, ip: &str, powers: Option<&Value>) -> Value {
        if !self.st.lock().unwrap().as_ref().is_some_and(|l| Self::mine(l, ip)) {
            return json!({ "ok": false });
        }
        if let Some(p) = powers {
            self.set_powers(clean_powers(Some(p)));
        }
        let cfg = self.host.cfg();
        if self.gaming() {
            self.give_back("gaming");
        } else if !lend_on(&cfg, &self.host.passcode()) {
            self.give_back("off");
        }
        let mut st = self.st.lock().unwrap();
        let Some(l) = st.as_mut() else { return json!({ "ok": false }) };
        if let Some((why, _)) = &l.leaving {
            return json!({ "ok": false, "leaving": why });
        }
        l.last = Instant::now();
        json!({ "ok": l.server.running() })
    }

    fn set_powers(&self, p: Option<Value>) {
        let (changed, to) = {
            let mut st = self.st.lock().unwrap();
            let Some(l) = st.as_mut() else { return };
            let changed = l.powers != p;
            l.powers = p.clone();
            (changed, l.name.clone())
        };
        if changed {
            self.host.powers(p.as_ref(), &to);
        }
    }

    /// The device lets go of the card.
    pub fn let_go(&self, ip: &str) {
        let id = self.st.lock().unwrap().as_ref().filter(|l| Self::mine(l, ip)).map(|l| l.id);
        if let Some(id) = id {
            self.close_only(id);
        } else if self.opening.lock().unwrap().as_deref() == Some(ip) {
            self.dropped.fetch_add(1, Ordering::SeqCst); // it stopped loading while the store filled
        }
    }

    fn close_only(&self, id: u64) {
        let l = {
            let mut st = self.st.lock().unwrap();
            if st.as_ref().is_none_or(|l| l.id != id) {
                return;
            }
            st.take()
        };
        self.end(l);
    }

    /// Ends whatever is lent, now.
    pub fn close(&self) {
        self.dropped.fetch_add(1, Ordering::SeqCst);
        let l = self.st.lock().unwrap().take();
        self.end(l);
    }

    fn end(&self, l: Option<Lend>) {
        let Some(mut l) = l else { return };
        l._gate = None;
        l.server.stop();
        if l.powers.is_some() {
            self.host.powers(None, &l.name);
        }
        self.host.lent(None);
    }

    fn seeded_file(&self) -> PathBuf {
        self.host.data_dir().join("seeded-brains.json")
    }

    /// Fills the card's store from this computer's own copy of the model, once per model, so the first load doesn't
    /// send gigabytes over the network. Never when less than 10 GB of disk would be left, or the room can't be read.
    fn seed(&self, cfg: &Value, m: &ModelFile, dropped: u64) -> &'static str {
        let mut known: Vec<String> = std::fs::read_to_string(self.seeded_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let key = m.key();
        if known.contains(&key) {
            return "already";
        }
        let Some(file) = find_own(cfg, m) else { return "no copy" };
        let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if self.host.store_free().is_none_or(|f| f < m.bytes as f64 + SEED_SPARE) {
            self.host.log(&format!("lent graphics card: not loading {name} from this computer's own copy, as that wouldn't leave 10 GB of disk space"));
            return "no room";
        }
        self.host.log(&format!("lent graphics card: loading {name} from this computer's own copy first, so it doesn't cross the network"));
        let (_, exe) = self.host.tool();
        let stopped = || self.dropped.load(Ordering::SeqCst) != dropped || self.gaming();
        if !self.host.seed(&exe, &file, &stopped) {
            self.host.log(&format!("lent graphics card: couldn't load {name} from this computer's own copy, so it comes over the network"));
            return "failed";
        }
        known.push(key);
        let from = known.len().saturating_sub(50);
        let _ = std::fs::write(self.seeded_file(), json!(known[from..]).to_string());
        self.host.log(&format!("lent graphics card: {name} is in this card's store"));
        "seeded"
    }

    /// What holds the card for a game now, read at most every five seconds (another device's asks wait on it).
    pub fn game_on_card(&self) -> String {
        let h = self.host.clone();
        self.guard.busy(move || h.read_card())
    }
}

fn or_other(name: &str) -> &str {
    if name.is_empty() {
        "another device"
    } else {
        name
    }
}
fn is_wired(kind: &str) -> bool {
    matches!(kind, "cable" | "usbnet" | "usb4")
}
fn strings(v: &Value, most: usize) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(|s| js::slice(s, 60)).take(most).collect()
}

/// POST /api/lend/card { action: "open" | "keep" | "close", ... }, from a paired device through the door.
pub fn post_card(b: &Brain, c: &Call) -> Reply {
    let body = c.body.clone().unwrap_or(Value::Null);
    let l = b.cards().lender.clone();
    match body["action"].as_str() {
        Some("keep") => Reply::ok(l.keep(&c.from, body.get("powers"))),
        Some("close") => {
            l.let_go(&c.from);
            Reply::ok(json!({ "ok": true }))
        }
        Some("open") => {
            let engine = l.engine();
            let name = mesh::clean_name(body.get("from"));
            let theirs = body["engine"].as_str().unwrap_or("");
            if !theirs.is_empty() && !engine.is_empty() && theirs != engine {
                l.host.log(&format!("lent graphics card: said no to {}, the engines differ (this one {engine}, theirs {})", or_other(&name), js::slice(theirs, 80)));
                return Reply::ok(json!({ "ok": false, "why": "engine", "engine": engine, "error": format!("Different engines: this one is {engine}.") }));
            }
            if lend_on(&l.host.cfg(), &l.host.passcode()) && !l.lending() && !l.game_on_card().is_empty() {
                return Reply::ok(no("gaming"));
            }
            let ask = LendAsk { at: c.at.clone(), from_ip: c.from.clone(), name, home: strings(&body["home"], 8), wired: strings(&body["wired"], 8), model: ModelFile::clean(&body["brain"]), seal: mesh_seal::clean_ask(body.get("seal")) };
            let mut r = l.open(&ask);
            if r["ok"] == true {
                if let Some(p) = body.get("powers") {
                    l.set_powers(clean_powers(Some(p)));
                }
            }
            r["engine"] = json!(engine);
            Reply::ok(r)
        }
        _ => Reply::err(400, "action: open, keep or close"),
    }
}

/// GET /api/lend/powers: what the model this computer's card helps run may do over there.
pub fn get_powers(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "This can only be read on this computer.");
    }
    let v = b.cards.get().map(|c| c.lender.view()).unwrap_or(Value::Null);
    Reply::ok(json!({ "powers": v["powers"], "to": v["to"].as_str().map(or_other).unwrap_or("") }))
}

// ---------------------------------------------------------------- borrowing

/// What borrowing needs from this computer and the Mesh.
pub trait BorrowHost: Send + Sync {
    fn cfg(&self) -> Value;
    fn data_dir(&self) -> PathBuf;
    /// This computer's memory, in GB.
    fn ram_gb(&self) -> f64;
    fn devices(&self) -> Vec<Device>;
    /// POST /api/lend/card to a device: (status, answer). `long`: it may fill its card's store first.
    fn call(&self, d: &Device, body: &Value, long: bool) -> Result<(u16, Value), String>;
    fn home_ips(&self) -> Vec<HomeIp>;
    /// This computer's addresses towards a device, quickest first.
    fn near_mine(&self, address: &str) -> Vec<String>;
    fn link_kind(&self, own: &str) -> &'static str;
    /// Hands, Autonomy and Screen use here.
    fn powers(&self) -> Option<Value>;
    /// The engine build here.
    fn engine(&self) -> String;
    fn name(&self) -> String;
    fn keys(&self) -> Keys;
    fn log(&self, text: &str);
    /// A lent card was taken back: the model loads again without it once nothing is answering.
    fn lost(&self);
}

#[derive(Clone, Debug)]
struct Lent {
    device: Device,
    via: &'static str,
    /// Where the engine reaches it (host:port).
    at: String,
    /// Its SCUT key for this lend, "off" for none with it, "" with sealing off.
    key: String,
    margin: u64,
    wired: bool,
    lost: bool,
}

#[derive(Default)]
struct Borrowed {
    using: Vec<Lent>,
    /// A device whose card failed, or whose home path did, until when.
    down: HashMap<String, Instant>,
    home_down: HashMap<String, Instant>,
}

pub struct Borrower {
    host: Arc<dyn BorrowHost>,
    times: Times,
    st: Mutex<Borrowed>,
    /// Raised by `close`, so an ask still out when the model stopped can't bring its cards back.
    gen: AtomicU64,
}

/// Why a device didn't lend its card, in plain words.
fn lend_no(why: &str) -> &'static str {
    match why {
        "own brain" => "a model is loaded there, and \"Lending may unload my model\" is off",
        "off" => "lending is off there",
        "gaming" => "it is gaming",
        "in use" => "its card is lent to another device",
        "no room" => "its memory is too full right now",
        "not tailscale" => "asked on an address it doesn't lend on",
        "no tool" => "its card server is missing",
        "failed" => "it couldn't start",
        "engine" => "it runs a different engine build",
        _ => "",
    }
}

impl Borrower {
    pub fn new(host: Arc<dyn BorrowHost>, times: Times) -> Arc<Borrower> {
        Arc::new(Borrower { host, times, st: Mutex::default(), gen: AtomicU64::new(0) })
    }

    /// One device asked for its card: Ok(what it lent), or Err(why not, in words; "" to say nothing).
    fn ask(&self, d: &Device, model: Option<&ModelFile>, engine: &str) -> Result<Lent, String> {
        let cfg = self.host.cfg();
        let here = self.host.home_ips();
        let quick = self.host.near_mine(&d.address);
        let home_down = self.st.lock().unwrap().home_down.get(&d.address).is_some_and(|t| *t > Instant::now());
        let mut home: Vec<String> = if home_first(&cfg) && !home_down { here.iter().map(|m| m.address.clone()).collect() } else { vec![] };
        home.sort_by_key(|a| quick.iter().position(|q| q == a).unwrap_or(99));
        let wired: Vec<&String> = home.iter().filter(|a| is_wired(self.host.link_kind(a))).collect();
        let keys = self.host.keys();
        let seal = seal_on(&cfg).then(|| keys.ask(&d.address));
        let mut body = json!({ "action": "open", "from": self.host.name(), "engine": engine, "powers": self.host.powers(), "home": home, "wired": wired });
        if let Some(m) = model {
            body["brain"] = m.json();
        }
        if let Some(s) = &seal {
            body["seal"] = s.clone();
        }
        let (status, j) = self.host.call(d, &body, model.is_some()).map_err(|e| if e == "passcode not accepted" { "the passcode was turned down".into() } else { "not reachable".to_string() })?;
        let port = j["port"].as_u64().filter(|p| (1..65536).contains(p));
        let theirs = j["engine"].as_str();
        let (true, true, Some(port)) = (status == 200, j["ok"] == true, port) else {
            let why = j["why"].as_str().unwrap_or("");
            return Err(match (why, theirs) {
                ("engine", Some(t)) if !t.is_empty() => engine_mismatch(engine, theirs),
                _ if !lend_no(why).is_empty() => lend_no(why).into(),
                _ if status == 401 => "the passcode was turned down".into(),
                _ => "said no".into(),
            });
        };
        let diff = engine_mismatch(engine, theirs);
        if !diff.is_empty() {
            self.give(d);
            return Err(diff);
        }
        let key = seal.as_ref().map(|s| keys.borrower(&d.address, j.get("seal"), Some(s))).unwrap_or_default();
        if key == "off" {
            self.host.log(&if j["seal"]["unknownKey"] == true {
                format!("{} couldn't keep a new SCUT key, so its card uses the usual link this time; the next lend agrees one", d.label())
            } else {
                format!("{} doesn't seal SCUT packets, so its card uses the usual link", d.label())
            });
        }
        let margin = j["marginMB"].as_f64().unwrap_or(0.0).ceil().clamp(0.0, 1048576.0) as u64;
        let at_host = j["host"].as_str().unwrap_or("").to_string();
        let lent = |via, wired| Lent { device: d.clone(), via, at: format!("{at_host}:{port}"), key: key.clone(), margin, wired, lost: false };
        if j["via"] == "home" {
            // Its gate must be on a home network this computer is on too.
            if let Some(m) = here.iter().find(|m| mesh::is_home_ip(&at_host) && mesh::same_net(&m.address, &at_host, &m.netmask)) {
                return Ok(lent("home", j["wired"] == true && is_wired(self.host.link_kind(&m.address))));
            }
        } else {
            let known = [host_of(&d.address), host_of(&d.ts)];
            if known.contains(&at_host) || (mesh::is_tailscale_ip(&at_host) && !known.iter().any(|k| mesh::is_tailscale_ip(k))) {
                return Ok(lent("tailscale", false));
            }
        }
        self.give(d);
        Err("it answered from an address this computer doesn't know it by".into())
    }

    /// Gives a card back, in the background.
    fn give(&self, d: &Device) {
        let (host, d) = (self.host.clone(), d.clone());
        std::thread::spawn(move || host.call(&d, &json!({ "action": "close" }), false));
    }

    fn keep_all(&self) {
        let using = self.st.lock().unwrap().using.clone();
        for u in using.iter().filter(|u| !u.lost) {
            // A call that didn't get through says nothing about the card: the next one asks again.
            let Ok((200, j)) = self.host.call(&u.device, &json!({ "action": "keep", "powers": self.host.powers() }), false) else { continue };
            if j["ok"] != false {
                continue;
            }
            let why = js::slice(j["leaving"].as_str().unwrap_or("its card server stopped"), 80);
            {
                let mut st = self.st.lock().unwrap();
                let Some(x) = st.using.iter_mut().find(|x| x.device.address == u.device.address && x.at == u.at && !x.lost) else { continue };
                x.lost = true;
                st.down.insert(u.device.address.clone(), Instant::now() + self.times.down);
            }
            self.host.log(&format!("{} needs its graphics card back ({why}), so the model loads again without it", u.device.label()));
            self.host.lost();
        }
    }

    /// The names of the devices whose cards the running model uses.
    pub fn names(&self) -> Vec<String> {
        self.st.lock().unwrap().using.iter().filter(|u| !u.lost).map(|u| js::slice(u.device.label(), 40)).take(16).collect()
    }

    fn all_wired(&self) -> bool {
        let st = self.st.lock().unwrap();
        !st.using.is_empty() && st.using.iter().all(|u| u.wired)
    }
}

/// One model is never split over cabled and Wi-Fi devices together: the slow link would hold the whole model back. A
/// cable wins; a device left out still takes whole tasks.
fn one_kind(lent: Vec<Lent>) -> (Vec<Lent>, Vec<Lent>) {
    let (wired, other): (Vec<Lent>, Vec<Lent>) = lent.into_iter().partition(|u| u.wired);
    if wired.is_empty() {
        (other, wired)
    } else {
        (wired, other)
    }
}

/// A borrower as the engine holds it.
pub struct Loader(pub Arc<Borrower>);

impl Spread for Loader {
    fn wants(&self, size_gb: f64) -> bool {
        wants_spread(&self.0.host.cfg(), size_gb, self.0.host.ram_gb())
    }

    fn open(&self, file: &Path) -> Vec<String> {
        let me = &self.0;
        self.close();
        let gen = me.gen.load(Ordering::SeqCst);
        let model = ModelFile::of(file);
        let engine = me.host.engine();
        let all = me.host.devices();
        let mut skipped: Vec<String> = Vec::new();
        let (down, up): (Vec<Device>, Vec<Device>) = {
            let st = me.st.lock().unwrap();
            all.into_iter().partition(|d| st.down.get(&d.address).is_some_and(|t| *t > Instant::now()))
        };
        skipped.extend(down.iter().map(|d| format!("{} (its card failed or was taken back a few minutes ago)", d.label())));
        let asked = up.len();
        let got: Vec<(Device, Result<Lent, String>)> = std::thread::scope(|s| {
            let runs: Vec<_> = up.iter().map(|d| (d, s.spawn(|| me.ask(d, model.as_ref(), &engine)))).collect();
            runs.into_iter().map(|(d, r)| (d.clone(), r.join().unwrap_or_else(|_| Err("asking it failed".into())))).collect()
        });
        let mut lent = Vec::new();
        for (d, r) in got {
            match r {
                Ok(l) => lent.push(l),
                Err(why) => skipped.push(format!("{} ({why})", d.label())),
            }
        }
        let (use_, left) = one_kind(lent);
        for u in &left {
            me.give(&u.device);
            skipped.push(format!("{} (on {}, and devices on a cable are sharing this model; it still takes tasks)", u.device.label(), if u.via == "home" { "Wi-Fi" } else { "Tailscale" }));
        }
        {
            // The model was stopped or loaded again while the devices were answering: their cards go straight back.
            let mut st = me.st.lock().unwrap();
            if me.gen.load(Ordering::SeqCst) != gen {
                drop(st);
                use_.iter().for_each(|u| me.give(&u.device));
                return vec![];
            }
            st.using = use_.clone();
        }
        if !skipped.is_empty() {
            me.host.log(&format!("split a model: skipped {}", skipped.join(", ")));
        }
        if use_.is_empty() {
            me.host.log(if asked > 0 { "split a model: no other device lent its card, so it loads here" } else { "split a model: no other device to ask, so it loads here" });
            return vec![];
        }
        let over: Vec<String> = use_.iter().map(|u| format!("{} ({})", u.device.label(), if u.via != "home" { "Tailscale" } else if u.wired { "home network, cable" } else { "home network" })).collect();
        let tcp = if scut_on(&me.host.cfg()) && me.all_wired() { "; the usual link on the cable (SCUT is for Wi-Fi)" } else { "" };
        me.host.log(&format!("split a model over {}{tcp}", over.join(", ")));
        let me = me.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(me.times.watch);
            if me.gen.load(Ordering::SeqCst) != gen {
                return;
            }
            me.keep_all();
        });
        use_.into_iter().map(|u| u.at).collect()
    }

    fn margins(&self) -> Vec<u64> {
        self.0.st.lock().unwrap().using.iter().map(|u| u.margin).collect()
    }

    fn live(&self) -> bool {
        live(&self.0.host.cfg())
    }

    fn env(&self) -> Env {
        let cfg = self.0.host.cfg();
        let mut e = link_env(&cfg, self.0.all_wired(), false);
        if seal_on(&cfg) {
            let keys: Vec<(String, String)> = self.0.st.lock().unwrap().using.iter().filter(|u| !u.key.is_empty()).map(|u| (u.at.clone(), u.key.clone())).collect();
            if !keys.is_empty() {
                e.insert("GGML_RPC_SCUT_KEYS".into(), mesh_seal::keys_env(&keys));
            }
        }
        e
    }

    fn link_log(&self) -> LinkLog {
        let h = self.0.host.clone();
        LinkLog::new(&h.cfg(), &h.data_dir(), "borrowed card", Box::new(move |t| h.log(t)))
    }

    fn failed(&self, route: bool) {
        {
            let mut st = self.0.st.lock().unwrap();
            let until = Instant::now() + self.0.times.down;
            for u in st.using.clone() {
                // Only a failure to reach it tries the other way (home network, then Tailscale) next time.
                if route && u.via == "home" { &mut st.home_down } else { &mut st.down }.insert(u.device.address, until);
            }
        }
        self.close();
    }

    fn close(&self) {
        self.0.gen.fetch_add(1, Ordering::SeqCst);
        let was = std::mem::take(&mut self.0.st.lock().unwrap().using);
        was.iter().for_each(|u| self.0.give(&u.device));
    }

    fn log(&self, text: &str) {
        self.0.host.log(text);
    }
}

// ---------------------------------------------------------------- this computer

/// The card's two sides on this computer, shared by every twin of a brain.
pub struct Cards {
    pub lender: Arc<Lender>,
    pub borrower: Arc<Borrower>,
}

/// The real brain behind both sides. Its twin holds neither the desk nor the cards themselves, so nothing holds itself.
struct Here {
    b: Brain,
    desk: std::sync::Weak<std::sync::OnceLock<crate::agent::live::Desk>>,
    name: std::sync::OnceLock<String>,
    reloading: Arc<AtomicBool>,
}

impl Here {
    fn with_desk<T>(&self, f: impl FnOnce(&crate::agent::live::Desk) -> T) -> Option<T> {
        self.desk.upgrade()?.get().map(f)
    }
    fn whole_cfg(&self) -> Value {
        let mut c = self.b.cfg();
        let raw = mesh::raw_config(&self.b);
        c["share"] = mesh::with_saved_share(&self.b, &raw)["share"].clone();
        c
    }
    fn say(&self, text: &str) {
        crate::logbook::log(&self.b.cfg(), "bob-net", text);
    }
}

impl LendHost for Here {
    fn cfg(&self) -> Value {
        self.whole_cfg()
    }
    fn passcode(&self) -> String {
        mesh::passcodes(&mesh::raw_config(&self.b), &self.b.locked_box()).1
    }
    fn data_dir(&self) -> PathBuf {
        self.b.home.data_dir.clone()
    }
    fn tool(&self) -> (bool, PathBuf) {
        crate::lab_pages::find_tool(&self.b.cfg(), &self.b.machine, "rpc")
    }
    fn own_ips(&self) -> Vec<HomeIp> {
        mesh::own_ipv4s(&self.b)
    }
    fn gaming(&self) -> bool {
        crate::status::current_session(&self.b.cfg())["id"] == "light"
    }
    fn holds_own(&self) -> bool {
        self.with_desk(|d| d.link().current().is_some() || d.link().beside_current().is_some()).unwrap_or(false)
    }
    fn free_own(&self) -> bool {
        self.with_desk(|d| {
            if d.busy() {
                return false;
            }
            d.link().unload_all();
            d.link().drop_beside();
            true
        })
        .unwrap_or(false)
    }
    fn free_mem(&self) -> f64 {
        (self.b.machine.free_mem)().unwrap_or(0) as f64
    }
    fn read_card(&self) -> Option<CardUse> {
        card_use::read(&self.b.machine.platform, self.b.outside.as_ref())
    }
    fn link_kind(&self, own: &str) -> &'static str {
        crate::mesh_links::kind_of(&self.b, own)
    }
    fn keys(&self) -> Keys {
        Keys::of(&self.b)
    }
    fn store_free(&self) -> Option<f64> {
        let dir = store_dir(&|k| std::env::var(k).ok(), &self.b.machine.platform, &self.b.machine.home_dir);
        let there = dir.ancestors().find(|d| d.is_dir())?;
        if self.b.machine.platform != "win32" {
            return crate::host::disk_free(there).map(|f| f as f64);
        }
        // The folder goes in by the environment, never into the script's own text.
        let mut env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
        env.insert("LIGHTSMITH_DIR".into(), there.to_string_lossy().into_owned());
        let args = ["-NoProfile", "-NonInteractive", "-Command", "[System.IO.DriveInfo]::new([System.IO.Path]::GetPathRoot($env:LIGHTSMITH_DIR)).AvailableFreeSpace"].map(String::from);
        let ran = self.b.outside.start("powershell.exe", &args, &env, &[], Duration::from_secs(15)).ok()?;
        String::from_utf8_lossy(&ran.stdout).trim().parse().ok()
    }
    fn start(&self, exe: &Path, args: &[String], env: &Env, on_text: OnText) -> Result<Box<dyn Server>, String> {
        crate::engine::card_server::start(exe, args, env, on_text)
    }
    fn seed(&self, exe: &Path, file: &Path, stopped: &dyn Fn() -> bool) -> bool {
        let args = ["--seed".to_string(), file.to_string_lossy().into_owned(), "-c".into()];
        crate::engine::card_server::run(exe, &args, &Env::new(), SEED_FOR, stopped) == Some(0)
    }
    fn gate(&self, ask: &mesh_gate::Ask) -> Result<Option<Gate>, String> {
        let cfg = self.b.cfg();
        mesh_gate::open(ask, Arc::new(move |t| crate::logbook::log(&cfg, "bob-net", t))).map(Some).map_err(|e| e.to_string())
    }
    fn log(&self, text: &str) {
        self.say(text);
    }
    fn lent(&self, to: Option<&str>) {
        self.with_desk(|d| d.broadcast(json!({ "type": "card-lent", "to": to.map(or_other).unwrap_or("") })));
    }
    fn powers(&self, powers: Option<&Value>, to: &str) {
        self.with_desk(|d| d.broadcast(json!({ "type": "lend-powers", "powers": powers, "to": to })));
        if let Some(p) = powers {
            self.say(&format!("the model this card helps {} run has {} on", or_other(to), powers_words(p)));
        }
    }
}

impl BorrowHost for Here {
    fn cfg(&self) -> Value {
        self.whole_cfg()
    }
    fn data_dir(&self) -> PathBuf {
        self.b.home.data_dir.clone()
    }
    fn ram_gb(&self) -> f64 {
        self.b.machine.total_mem.unwrap_or(0) as f64 / 1e9
    }
    fn devices(&self) -> Vec<Device> {
        self.b.mesh_link().devices()
    }
    fn call(&self, d: &Device, body: &Value, long: bool) -> Result<(u16, Value), String> {
        let (link, cut) = (self.b.mesh_link(), crate::outside::Cut::new());
        let r = if long { link.call_long(d, "POST", "/api/lend/card", Some(body), SEED_FOR + Duration::from_secs(15), &cut) } else { link.call(d, "POST", "/api/lend/card", Some(body), Duration::from_secs(8), &cut) }?;
        Ok((r.status, crate::mesh_link::json_of(r)))
    }
    fn home_ips(&self) -> Vec<HomeIp> {
        self.b.mesh_link().home_ips()
    }
    fn near_mine(&self, address: &str) -> Vec<String> {
        self.b.mesh_link().near_mine(address)
    }
    fn link_kind(&self, own: &str) -> &'static str {
        crate::mesh_links::kind_of(&self.b, own)
    }
    fn powers(&self) -> Option<Value> {
        powers_of(&crate::hands::settings(&self.b.cfg()))
    }
    fn engine(&self) -> String {
        crate::engine::args::exe_path(&self.b.cfg(), &self.b.machine.platform).parent().map(engine_stamp).unwrap_or_default()
    }
    fn name(&self) -> String {
        self.name.get_or_init(|| js::slice(self.b.outside.run("hostname", &[], Duration::from_secs(5)).unwrap_or_default().trim(), 40)).clone()
    }
    fn keys(&self) -> Keys {
        Keys::of(&self.b)
    }
    fn log(&self, text: &str) {
        self.say(text);
    }
    fn lost(&self) {
        // The reply being written isn't cut: the model loads again once it is done.
        if self.reloading.swap(true, Ordering::SeqCst) {
            return;
        }
        let (desk, flag) = (self.desk.clone(), self.reloading.clone());
        std::thread::spawn(move || {
            loop {
                let Some(cell) = desk.upgrade() else { break };
                let Some(d) = cell.get() else { break };
                if !d.working_now() {
                    flag.store(false, Ordering::SeqCst);
                    d.link().card_taken_back();
                    return;
                }
                drop(cell);
                std::thread::sleep(Duration::from_millis(500));
            }
            flag.store(false, Ordering::SeqCst);
        });
    }
}

impl Brain {
    /// Lending and borrowing on this computer, made on first use.
    pub fn cards(&self) -> Arc<Cards> {
        self.cards
            .get_or_init(|| {
                let mut b = self.twin();
                b.agent = Default::default();
                b.cards = Default::default();
                let here = Arc::new(Here { b, desk: Arc::downgrade(&self.agent), name: Default::default(), reloading: Default::default() });
                Arc::new(Cards { lender: Lender::new(here.clone(), Times::default()), borrower: Borrower::new(here, Times::default()) })
            })
            .clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card_use::Holder;
    use crate::secret_box::LockedBox;

    fn keys(tag: &str) -> (PathBuf, Keys) {
        static N: AtomicU64 = AtomicU64::new(0);
        let d = std::env::temp_dir().join(format!("ls-mesh-card-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let k = Keys::new(&d, true, Arc::new(LockedBox::with_key([7; 32], "test")));
        (d, k)
    }
    fn ip(a: &str, m: &str) -> HomeIp {
        HomeIp { address: a.into(), netmask: m.into() }
    }

    /// The lending computer, made up. Its card server prints a banner and runs until stopped.
    struct Desk {
        cfg: Mutex<Value>,
        dir: PathBuf,
        keys: Keys,
        card: Mutex<Option<CardUse>>,
        own: Mutex<bool>,
        free: Mutex<f64>,
        alive: Arc<AtomicBool>,
        said: Mutex<Vec<String>>,
        starts: Mutex<Vec<Env>>,
        gates: Mutex<Vec<mesh_gate::Ask>>,
        powers: Mutex<Vec<Value>>,
        seeds: Mutex<Vec<PathBuf>>,
        broken: bool,
    }
    struct Kid(Arc<AtomicBool>);
    impl Server for Kid {
        fn running(&mut self) -> bool {
            self.0.load(Ordering::SeqCst)
        }
        fn code(&mut self) -> Option<i32> {
            None
        }
        fn stop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }
    impl LendHost for Desk {
        fn cfg(&self) -> Value {
            self.cfg.lock().unwrap().clone()
        }
        fn passcode(&self) -> String {
            "123456".into()
        }
        fn data_dir(&self) -> PathBuf {
            self.dir.clone()
        }
        fn tool(&self) -> (bool, PathBuf) {
            (self.cfg()["noTool"] != true, self.dir.join("ggml-rpc-server"))
        }
        fn own_ips(&self) -> Vec<HomeIp> {
            vec![ip("192.168.1.5", "255.255.255.0"), ip("100.64.0.1", "255.255.255.255"), ip("127.0.0.1", "255.0.0.0")]
        }
        fn gaming(&self) -> bool {
            self.cfg()["session"] == "light"
        }
        fn holds_own(&self) -> bool {
            *self.own.lock().unwrap()
        }
        fn free_own(&self) -> bool {
            std::mem::replace(&mut *self.own.lock().unwrap(), false)
        }
        fn free_mem(&self) -> f64 {
            *self.free.lock().unwrap()
        }
        fn read_card(&self) -> Option<CardUse> {
            self.card.lock().unwrap().clone()
        }
        fn link_kind(&self, own: &str) -> &'static str {
            if own == "192.168.1.5" { "cable" } else { "" }
        }
        fn keys(&self) -> Keys {
            self.keys.clone()
        }
        fn store_free(&self) -> Option<f64> {
            self.cfg()["disk"].as_f64()
        }
        fn start(&self, _: &Path, args: &[String], env: &Env, mut on: OnText) -> Result<Box<dyn Server>, String> {
            assert_eq!(args.join(" "), "-H 127.0.0.1 -p 50053 -c", "the card server listens on this computer only");
            if self.broken {
                on("no usable device\n");
                return Ok(Box::new(Kid(Arc::default())));
            }
            self.starts.lock().unwrap().push(env.clone());
            self.alive.store(true, Ordering::SeqCst);
            on("Starting RPC server v3\n");
            Ok(Box::new(Kid(self.alive.clone())))
        }
        fn seed(&self, _: &Path, file: &Path, _: &dyn Fn() -> bool) -> bool {
            self.seeds.lock().unwrap().push(file.into());
            true
        }
        fn gate(&self, ask: &mesh_gate::Ask) -> Result<Option<Gate>, String> {
            self.gates.lock().unwrap().push(ask.clone());
            Ok(None)
        }
        fn log(&self, t: &str) {
            self.said.lock().unwrap().push(t.into());
        }
        fn powers(&self, p: Option<&Value>, _: &str) {
            self.powers.lock().unwrap().push(p.cloned().unwrap_or(Value::Null));
        }
    }

    fn desk(share: Value) -> Desk {
        let (dir, keys) = keys("lend");
        Desk {
            cfg: Mutex::new(json!({ "share": share, "remote": { "enabled": true, "home": true }, "timeZone": "UTC", "gpuVramGB": 16, "disk": 1e12 })),
            dir,
            keys,
            card: Mutex::new(Some(CardUse { free_mb: 9000.0, total_mb: Some(16000.0), others: vec![] })),
            own: Mutex::new(false),
            free: Mutex::new(20.0 * GB),
            alive: Arc::default(),
            said: Mutex::default(),
            starts: Mutex::default(),
            gates: Mutex::default(),
            powers: Mutex::default(),
            seeds: Mutex::default(),
            broken: false,
        }
    }
    fn quick() -> Times {
        let ms = Duration::from_millis;
        Times { idle: ms(60_000), watch: ms(20), grace: ms(150), banner: ms(300), room: ms(50), down: ms(60_000) }
    }
    fn lender(d: Desk) -> (Arc<Desk>, Arc<Lender>) {
        let d = Arc::new(d);
        (d.clone(), Lender::new(d, quick()))
    }
    fn ask() -> LendAsk {
        LendAsk { at: "100.64.0.1".into(), from_ip: "100.64.0.2".into(), name: "Den".into(), home: vec!["192.168.1.9".into()], ..Default::default() }
    }
    fn until(f: impl Fn() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(5), "timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_card_is_lent_on_the_home_network_to_that_device_only() {
        let (d, l) = lender(desk(json!({ "lendCard": true })));
        let r = l.open(&ask());
        assert_eq!(r, json!({ "ok": true, "host": "192.168.1.5", "port": 50052, "via": "home" }));
        let g = d.gates.lock().unwrap()[0].clone();
        assert_eq!((g.host.as_str(), g.allow.as_str(), g.inner, g.udp), ("192.168.1.5", "192.168.1.9", 50053, false));
        assert_eq!(d.starts.lock().unwrap()[0], Env::from([("GGML_RPC_STATS".into(), "10".into())]));
        assert_eq!((l.view()["to"].clone(), l.view()["via"].clone()), (json!("Den"), json!("home")));
        // Asking again keeps the same lend; another device is told it is in use and can't close it.
        l.open(&ask());
        assert_eq!(d.starts.lock().unwrap().len(), 1);
        let other = LendAsk { from_ip: "100.64.0.7".into(), home: vec![], ..ask() };
        assert_eq!(l.open(&other)["why"], "in use");
        assert_eq!(l.keep("100.64.0.7", None)["ok"], false);
        l.let_go("100.64.0.7");
        assert!(l.lending() && d.alive.load(Ordering::SeqCst));
        // The device itself may speak from either of its addresses.
        assert_eq!(l.keep("192.168.1.9", None), json!({ "ok": true }));
        l.let_go("100.64.0.2");
        assert!(!l.lending() && !d.alive.load(Ordering::SeqCst));
        assert_eq!(l.view(), json!({ "lending": false }));
        // On no shared network, or with the home network off: over Tailscale.
        d.cfg.lock().unwrap()["share"]["homeNet"] = json!(false);
        assert_eq!(l.open(&ask())["via"], "tailscale");
        assert_eq!(d.gates.lock().unwrap()[1].allow, "100.64.0.2");
        l.close();
    }

    #[test]
    fn it_says_no_when_it_should() {
        let why = |share: Value, more: &[(&str, Value)], at: &str| {
            let d = desk(share);
            for (k, v) in more {
                d.cfg.lock().unwrap()[*k] = v.clone();
            }
            let (d, l) = lender(d);
            let r = l.open(&LendAsk { at: at.into(), ..ask() });
            assert!(d.starts.lock().unwrap().is_empty());
            r["why"].as_str().unwrap_or("").to_string()
        };
        let on = || json!({ "lendCard": true });
        assert_eq!(why(json!({}), &[], "100.64.0.1"), "off");
        assert_eq!(why(on(), &[("remote", json!({ "enabled": false }))], "100.64.0.1"), "off");
        assert_eq!(why(on(), &[("session", json!("light"))], "100.64.0.1"), "gaming");
        assert_eq!(why(on(), &[], "127.0.0.1"), "not tailscale");
        assert_eq!(why(on(), &[], "8.8.8.8"), "not tailscale");
        assert_eq!(why(on(), &[("noTool", json!(true))], "100.64.0.1"), "no tool");
        let (d, l) = lender(Desk { broken: true, ..desk(on()) });
        let r = l.open(&ask());
        assert!(r["error"].as_str().unwrap().contains("no usable device") && !l.lending(), "{r}");
        assert!(d.gates.lock().unwrap().is_empty());
    }

    #[test]
    fn a_model_loaded_here_goes_only_when_that_is_allowed() {
        let (d, l) = lender(desk(json!({ "lendCard": true })));
        *d.own.lock().unwrap() = true;
        assert_eq!(l.open(&ask())["why"], "own brain");
        assert!(*d.own.lock().unwrap());
        d.cfg.lock().unwrap()["share"]["lendFreesOwn"] = json!(true);
        assert_eq!(l.open(&ask())["ok"], true);
        assert!(!*d.own.lock().unwrap());
        l.close();
    }

    #[test]
    fn built_in_graphics_say_what_they_really_have() {
        let d = desk(json!({ "lendCard": true }));
        for (k, v) in [("sharedGraphics", json!(true)), ("gpuVramGB", json!(16))] {
            d.cfg.lock().unwrap()[k] = v;
        }
        *d.free.lock().unwrap() = 6.0 * GB;
        let (d, l) = lender(d);
        // 6 GB free, less 1 GB kept and 0.75 for the driver: 4.25 GB of the 16 the graphics claim.
        assert_eq!(l.open(&ask())["marginMB"], json!(16384 - 4352));
        l.close();
        *d.free.lock().unwrap() = 2.0 * GB;
        assert_eq!(l.open(&ask())["why"], "no room");
    }

    #[test]
    fn the_card_comes_back_for_a_game_after_the_grace_time() {
        let (d, l) = lender(desk(json!({ "lendCard": true })));
        l.open(&ask());
        until(|| l.st.lock().unwrap().as_ref().unwrap().before.is_some());
        d.card.lock().unwrap().as_mut().unwrap().others = vec![Holder { name: "BigGame".into(), mb: 4000.0 }];
        until(|| l.view().get("leaving").is_some());
        assert_eq!(l.keep("100.64.0.2", None), json!({ "ok": false, "leaving": "BigGame started on the card" }));
        assert!(d.alive.load(Ordering::SeqCst), "the reply being written can finish");
        until(|| !l.lending());
        assert!(!d.alive.load(Ordering::SeqCst));
        // Memory running low, and the switch going off, do the same.
        *d.card.lock().unwrap() = Some(CardUse { free_mb: 9000.0, ..Default::default() });
        l.open(&ask());
        d.card.lock().unwrap().as_mut().unwrap().free_mb = 300.0;
        until(|| l.view()["leaving"] == "only 300 MB left on the card");
        l.close();
        d.card.lock().unwrap().as_mut().unwrap().free_mb = 9000.0;
        l.open(&ask());
        d.cfg.lock().unwrap()["share"]["lendCard"] = json!(false);
        assert_eq!(l.keep("100.64.0.2", None)["leaving"], "off");
        l.close();
    }

    #[test]
    fn it_closes_after_silence_or_when_its_server_stops() {
        let d = Arc::new(desk(json!({ "lendCard": true })));
        let l = Lender::new(d.clone(), Times { idle: Duration::from_millis(120), ..quick() });
        l.open(&ask());
        until(|| !l.lending());
        assert!(d.said.lock().unwrap().iter().any(|t| t.contains("no word from the other device")));
        let l = Lender::new(d.clone(), quick());
        l.open(&ask());
        d.alive.store(false, Ordering::SeqCst);
        until(|| !l.lending());
        assert!(d.said.lock().unwrap().iter().any(|t| t.contains("the card server stopped")));
    }

    #[test]
    fn what_the_borrowed_model_may_do_is_shown_and_cleared() {
        let (d, l) = lender(desk(json!({ "lendCard": true })));
        l.open(&ask());
        l.keep("100.64.0.2", Some(&json!({ "hands": true, "autonomy": false, "x": 1 })));
        l.keep("100.64.0.2", Some(&json!({ "hands": true })));
        assert_eq!(l.view()["powers"], json!({ "hands": true, "autonomy": false, "screen": false }));
        l.close();
        assert_eq!(*d.powers.lock().unwrap(), [json!({ "hands": true, "autonomy": false, "screen": false }), Value::Null]);
        let hs = json!({ "enabled": true, "free": true, "files": { "on": true }, "browser": { "on": false } });
        assert_eq!(powers_of(&hs), Some(json!({ "hands": true, "autonomy": true, "screen": false })));
        assert_eq!(powers_of(&json!({ "enabled": true, "held": true, "free": true })), None);
    }

    #[test]
    fn scut_is_sealed_and_stays_off_a_cable() {
        let (d, l) = lender(desk(json!({ "lendCard": true, "scut": true })));
        let mut a = ask();
        a.seal = mesh_seal::clean_ask(Some(&json!({ "want": true, "newKey": true })));
        let r = l.open(&a);
        let link = r["seal"]["linkKey"].as_str().unwrap().to_string();
        let env = d.starts.lock().unwrap()[0].clone();
        assert_eq!((env["GGML_RPC_SCUT"].as_str(), env["GGML_RPC_SCUT_MBPS"].as_str(), env["GGML_RPC_SCUT_PUBLIC_PORT"].as_str()), ("1", "400", "50052"));
        assert_eq!(env["GGML_RPC_SCUT_KEY"], mesh_seal::lend_key(&link, r["seal"]["salt"].as_str().unwrap()));
        assert!(d.gates.lock().unwrap()[0].udp);
        // The same key asks again: the same lend and salt, and the key doesn't travel again.
        a.seal = mesh_seal::clean_ask(Some(&json!({ "want": true, "kid": mesh_seal::key_id(&link) })));
        let again = l.open(&a);
        assert_eq!(again["seal"], json!({ "salt": r["seal"]["salt"] }));
        // A cable at both ends: the engine's own link.
        a.wired = vec!["192.168.1.9".into()];
        assert_eq!(l.open(&a)["wired"], true);
        assert!(!d.starts.lock().unwrap()[1].contains_key("GGML_RPC_SCUT") && !d.gates.lock().unwrap()[1].udp);
        l.close();
        assert_eq!([json!({}), json!({ "scutMbps": 100 }), json!({ "scutMbps": 100, "scutMbpsChosen": true }), json!({ "scutMbps": 300 }), json!({ "scutMbps": 7 })].map(|s| mesh::speed_cap(&json!({ "share": s }))), [400.0, 400.0, 100.0, 300.0, 400.0]);
    }

    #[test]
    fn the_store_is_filled_once_from_this_computers_own_copy() {
        let d = desk(json!({ "lendCard": true }));
        let models = d.dir.join("m");
        std::fs::create_dir_all(models.join("x")).unwrap();
        let theirs = d.dir.join("Big-Q4.gguf");
        std::fs::write(&theirs, vec![7u8; 5000]).unwrap();
        std::fs::write(models.join("x/other-name.gguf"), vec![7u8; 5000]).unwrap();
        std::fs::write(models.join("x/same-size.gguf"), vec![8u8; 5000]).unwrap();
        d.cfg.lock().unwrap()["bobModelsDir"] = json!(models);
        let (d, l) = lender(d);
        let mut a = ask();
        a.model = ModelFile::of(&theirs);
        assert_eq!(l.open(&a)["seeded"], "seeded");
        assert_eq!(*d.seeds.lock().unwrap(), [models.join("x/other-name.gguf")]);
        l.close();
        assert_eq!(l.open(&a)["seeded"], "already");
        l.close();
        let _ = std::fs::remove_file(d.dir.join("seeded-brains.json"));
        for disk in [json!(6e9), Value::Null] {
            d.cfg.lock().unwrap()["disk"] = disk;
            assert_eq!(l.open(&a)["seeded"], "no room", "10 GB of disk always stays free");
            l.close();
        }
        std::fs::write(&theirs, vec![9u8; 5000]).unwrap();
        a.model = ModelFile::of(&theirs);
        assert_eq!(l.open(&a)["seeded"], "no copy");
        l.close();
        assert!(ModelFile::clean(&json!({ "file": "../../x.txt", "bytes": 5 })).is_none());
        assert_eq!(ModelFile::clean(&json!({ "file": "..\\a/b.gguf", "bytes": 5, "head": "x" })).unwrap(), ModelFile { file: "b.gguf".into(), bytes: 5, head: String::new() });
        assert_eq!(store_dir(&|k| (k == "LLAMA_CACHE").then(|| "/c".into()), "linux", Path::new("/h")), Path::new("/c/rpc"));
        assert_eq!(store_dir(&|_| None, "darwin", Path::new("/h")), Path::new("/h/Library/Caches/llama.cpp/rpc"));
    }

    // ---- borrowing

    type Answer = Box<dyn Fn(&str, &Value) -> Result<(u16, Value), String> + Send + Sync>;
    struct Asker {
        cfg: Value,
        dir: PathBuf,
        keys: Keys,
        answer: Answer,
        seen: Mutex<Vec<(String, Value)>>,
        said: Mutex<Vec<String>>,
        lost: AtomicU64,
        devices: Vec<Device>,
    }
    impl BorrowHost for Asker {
        fn cfg(&self) -> Value {
            self.cfg.clone()
        }
        fn data_dir(&self) -> PathBuf {
            self.dir.clone()
        }
        fn ram_gb(&self) -> f64 {
            32.0
        }
        fn devices(&self) -> Vec<Device> {
            self.devices.clone()
        }
        fn call(&self, d: &Device, body: &Value, _: bool) -> Result<(u16, Value), String> {
            self.seen.lock().unwrap().push((d.name.clone(), body.clone()));
            (self.answer)(&d.name, body)
        }
        fn home_ips(&self) -> Vec<HomeIp> {
            vec![ip("192.168.1.10", "255.255.255.0"), ip("169.254.0.1", "255.255.0.0")]
        }
        fn near_mine(&self, _: &str) -> Vec<String> {
            vec!["169.254.0.1".into(), "192.168.1.10".into()]
        }
        fn link_kind(&self, own: &str) -> &'static str {
            if own == "169.254.0.1" { "usb4" } else { "wifi" }
        }
        fn powers(&self) -> Option<Value> {
            None
        }
        fn engine(&self) -> String {
            "lamplight-51".into()
        }
        fn name(&self) -> String {
            "Desk".into()
        }
        fn keys(&self) -> Keys {
            self.keys.clone()
        }
        fn log(&self, t: &str) {
            self.said.lock().unwrap().push(t.into());
        }
        fn lost(&self) {
            self.lost.fetch_add(1, Ordering::SeqCst);
        }
    }
    fn borrower(share: Value, answer: Answer) -> (Arc<Asker>, Loader) {
        let (dir, keys) = keys("borrow");
        let dev = |n: &str, a: &str| Device { name: n.into(), address: a.into(), ..Default::default() };
        let a = Arc::new(Asker { cfg: json!({ "share": share, "gpuVramGB": 16, "timeZone": "UTC" }), dir, keys, answer, seen: Mutex::default(), said: Mutex::default(), lost: AtomicU64::new(0), devices: vec![dev("Den", "100.64.0.2:7777"), dev("Go", "100.64.0.3:7777")] });
        (a.clone(), Loader(Borrower::new(a, quick())))
    }
    fn said(a: &Asker) -> String {
        a.said.lock().unwrap().join("\n")
    }
    fn closes(a: &Asker, n: &str) -> usize {
        a.seen.lock().unwrap().iter().filter(|(d, b)| d == n && b["action"] == "close").count()
    }
    fn lent(host: &str, via: &str) -> Result<(u16, Value), String> {
        Ok((200, json!({ "ok": true, "host": host, "port": 50052, "via": via, "engine": "lamplight-51" })))
    }

    #[test]
    fn only_a_model_too_big_is_split() {
        let cfg = |s: &str, card: f64, shared: bool| json!({ "share": { "spread": s }, "gpuVramGB": card, "sharedGraphics": shared });
        assert!(!wants_spread(&cfg("off", 16.0, false), 500.0, 32.0));
        // 14.4 GB of the card and 24 of memory.
        assert!(!wants_spread(&cfg("toobig", 16.0, false), 38.0, 32.0) && wants_spread(&cfg("toobig", 16.0, false), 39.0, 32.0));
        assert!(!wants_spread(&cfg("big", 16.0, false), 14.0, 32.0) && wants_spread(&cfg("big", 16.0, false), 15.0, 32.0));
        // Built-in graphics, or a card nobody can size, fall back to "too big for this computer".
        assert!(!wants_spread(&cfg("big", 16.0, true), 20.0, 32.0) && wants_spread(&cfg("big", 0.0, false), 25.0, 32.0));
        assert!(!wants_spread(&cfg("big", 16.0, false), f64::NAN, 32.0));
    }

    #[test]
    fn cards_are_asked_for_kept_and_given_back() {
        let (a, l) = borrower(json!({ "spread": "big" }), Box::new(|d, b| match (d, b["action"].as_str().unwrap()) {
            ("Den", "open") => {
                assert_eq!((&b["home"], &b["wired"], &b["from"], &b["engine"]), (&json!(["169.254.0.1", "192.168.1.10"]), &json!(["169.254.0.1"]), &json!("Desk"), &json!("lamplight-51")));
                Ok((200, json!({ "ok": true, "host": "192.168.1.20", "port": 50052, "via": "home", "marginMB": 900.2, "engine": "lamplight-51" })))
            }
            (_, "open") => lent("100.64.0.3", "tailscale"),
            _ => Ok((200, json!({ "ok": true }))),
        }));
        assert_eq!(l.open(Path::new("none.gguf")), ["192.168.1.20:50052", "100.64.0.3:50052"]);
        assert_eq!((l.margins(), l.0.names()), (vec![901, 0], vec!["Den".to_string(), "Go".into()]));
        assert_eq!(l.env(), Env::from([("GGML_RPC_STATS".into(), "10".into())]));
        until(|| a.seen.lock().unwrap().iter().filter(|(_, b)| b["action"] == "keep").count() >= 2);
        l.close();
        until(|| closes(&a, "Den") == 1 && closes(&a, "Go") == 1);
        assert!(l.0.names().is_empty() && said(&a).contains("split a model over Den (home network), Go (Tailscale)"), "{}", said(&a));
    }

    #[test]
    fn a_cable_wins_and_the_rest_are_let_go() {
        let (a, l) = borrower(json!({ "spread": "big", "scut": true }), Box::new(|d, b| match (d, b["action"] == "open") {
            ("Den", true) => Ok((200, json!({ "ok": true, "host": "169.254.0.9", "port": 50052, "via": "home", "wired": true, "engine": "lamplight-51" }))),
            (_, true) => lent("100.64.0.3", "tailscale"),
            _ => Ok((200, json!({ "ok": true }))),
        }));
        assert_eq!(l.open(Path::new("x")), ["169.254.0.9:50052"]);
        until(|| closes(&a, "Go") == 1);
        assert!(!l.env().contains_key("GGML_RPC_SCUT") && said(&a).contains("devices on a cable are sharing"), "{}", said(&a));
        l.close();
    }

    #[test]
    fn each_device_that_does_not_lend_is_named_with_why() {
        let (a, l) = borrower(json!({ "spread": "big" }), Box::new(|d, b| match (d, b["action"] == "open") {
            ("Den", true) => Ok((200, json!({ "ok": false, "why": "gaming" }))),
            (_, true) => Ok((200, json!({ "ok": true, "host": "100.64.0.3", "port": 50052, "via": "tailscale", "engine": "lamplight-49" }))),
            _ => Err("x".into()),
        }));
        assert!(l.open(Path::new("x")).is_empty());
        let s = said(&a);
        assert!(s.contains("Den (it is gaming)") && s.contains("Go (its engine is lamplight-49 and this one is lamplight-51") && s.contains("so it loads here"), "{s}");
        until(|| closes(&a, "Go") == 1);
        let (a, l) = borrower(json!({ "spread": "big" }), Box::new(|d, _| if d == "Den" { Err("no route".into()) } else { lent("8.8.8.8", "home") }));
        assert!(l.open(Path::new("x")).is_empty() && said(&a).contains("Den (not reachable)") && said(&a).contains("an address this computer doesn't know"));
    }

    #[test]
    fn a_card_taken_back_is_left_out_of_the_next_load() {
        let (a, l) = borrower(json!({ "spread": "big" }), Box::new(|d, b| match (d, b["action"].as_str().unwrap()) {
            ("Den", "open") => lent("100.64.0.2", "tailscale"),
            (_, "open") => lent("100.64.0.3", "tailscale"),
            ("Den", "keep") => Ok((200, json!({ "ok": false, "leaving": "BigGame started on the card" }))),
            // Out of reach for a moment: the card isn't given up for that.
            ("Go", "keep") => Err("timeout".into()),
            _ => Ok((200, json!({ "ok": true }))),
        }));
        assert_eq!(l.open(Path::new("x")).len(), 2);
        until(|| a.lost.load(Ordering::SeqCst) == 1);
        assert_eq!(l.0.names(), ["Go"]);
        assert_eq!(l.open(Path::new("x")), ["100.64.0.3:50052"]);
        assert_eq!(a.lost.load(Ordering::SeqCst), 1);
        l.failed(true);
        assert!(l.open(Path::new("x")).is_empty(), "one that failed over Tailscale rests too");
    }

    #[test]
    fn a_home_path_that_failed_tries_tailscale_next() {
        let (_, l) = borrower(json!({ "spread": "big" }), Box::new(|d, b| match (d, b["home"].as_array().map(Vec::len)) {
            ("Den", Some(2)) => lent("192.168.1.20", "home"),
            ("Den", Some(0)) => lent("100.64.0.2", "tailscale"),
            _ => Err("off".into()),
        }));
        assert_eq!(l.open(Path::new("x")), ["192.168.1.20:50052"]);
        l.failed(true);
        assert_eq!(l.open(Path::new("x")), ["100.64.0.2:50052"]);
        l.close();
    }

    #[test]
    fn a_model_stopped_while_devices_answer_borrows_nothing() {
        let (a, l) = borrower(json!({ "spread": "big" }), Box::new(|_, b| {
            if b["action"] == "open" {
                std::thread::sleep(Duration::from_millis(200));
            }
            lent("100.64.0.2", "tailscale")
        }));
        let l = Arc::new(l);
        let l2 = l.clone();
        let t = std::thread::spawn(move || l2.open(Path::new("x")));
        until(|| !a.seen.lock().unwrap().is_empty());
        l.close();
        assert!(t.join().unwrap().is_empty() && l.0.names().is_empty());
        until(|| closes(&a, "Den") == 1);
    }

    #[test]
    fn both_ends_come_to_the_same_scut_key() {
        let (d, len) = lender(desk(json!({ "lendCard": true, "scut": true })));
        let len2 = len.clone();
        let (_, l) = borrower(json!({ "spread": "big", "scut": true }), Box::new(move |n, b| {
            if n != "Den" || b["action"] != "open" {
                return Err("off".into());
            }
            let mut r = len2.open(&LendAsk { seal: mesh_seal::clean_ask(b.get("seal")), home: vec!["192.168.1.10".into()], ..ask() });
            r["engine"] = json!("lamplight-51");
            Ok((200, r))
        }));
        assert_eq!(l.open(Path::new("x")), ["192.168.1.5:50052"]);
        let key = d.starts.lock().unwrap()[0]["GGML_RPC_SCUT_KEY"].clone();
        assert_eq!(l.env()["GGML_RPC_SCUT_KEYS"], format!("192.168.1.5:50052={key}"));
        assert_eq!(l.env()["GGML_RPC_SCUT"], "1");
        len.close();
    }

    #[test]
    fn an_engines_stamp_is_its_markers_version() {
        let (d, _) = keys("stamp");
        assert_eq!(engine_stamp(&d), "");
        std::fs::write(d.join("bob-brainengine.json"), "\u{feff}{\"version\":\"lamplight-51b1\"}").unwrap();
        assert_eq!(engine_stamp(&d), "lamplight-51b1");
        assert_eq!((engine_mismatch("a", Some("a")), engine_mismatch("", Some("b")), engine_mismatch("a", Some(""))), (String::new(), String::new(), String::new()));
        assert!(engine_mismatch("a", None).contains("older version"));
    }
}
