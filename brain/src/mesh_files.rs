// Sending files, folders and models between the person's own Mesh devices (Bob's bob-net-files.js and
// net-files-routes.js). Off unless "Send files and models" (netFiles) is on, on both devices.
//
// Sending (Outbox): the person picks a file, a folder or a model, and a device. Only names and sizes go: an offer, with
// a one-time token. Nothing else travels until someone presses Yes on the card on that device.
// Receiving (Inbox): after Yes, THIS side pulls each file, up to CHUNK at a time, over the Mesh link (mesh_link.rs). It
// writes name.part, so a dropped line, Stop or a restart carries on from there. At the end the whole file's SHA-256 is
// checked against the sender's; only then does it get its real name. Nothing is ever written over, and nothing starts
// unless the drive keeps SPARE free after it.
// A model lands beside the others: in its catalogue folder when it is a catalogue model, else in OWN_DIR and on the
// list of your own models, with its card (.bob.json) and picture reader (mmproj).
// Speed: on Wi-Fi each side keeps under the Mesh speed cap (share.scutMbps, 400 Mbit/s unless picked); on a cable there
// is no cap. While Gaming, both sides wait.
//
// The paths, fields and saved files are Bob's, so Lightsmith and Bob can send to each other. Differences from Bob, all
// on purpose: a file already finished in a stopped folder isn't copied twice; a model split in parts goes with all of
// them; a full drive says so instead of "lost the line"; the sending window hears when a copy ends.

use crate::hash::Sha256;
use crate::js::{self, get, is_true};
use crate::mesh_link::{json_of, Device, Link};
use crate::outside::Cut;
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The drive room a copy always leaves free.
pub const SPARE: f64 = 10e9;
/// One pull asks for this much at most.
pub const CHUNK: u64 = 256 << 20;
/// The Yes card waits this long.
pub const ASK_MS: i64 = 10 * 60_000;
/// The sender keeps an offer this long, so a stopped copy can carry on.
pub const KEEP_MS: i64 = 3 * 24 * 3_600_000;
pub const MAX_FILES: usize = 8;
pub const MAX_FOLDER_FILES: usize = 2000;
pub const MAX_BYTES: u64 = 2_000_000_000_000;
/// Where files and folders land, in the home folder.
pub const FOLDER: &str = "From other devices";
/// Where models that aren't in the catalogue land, in the models folder.
pub const OWN_DIR: &str = "from-other-devices";
/// Pulls in a row that bring nothing new before the copy pauses itself.
const RETRIES: u32 = 12;

pub fn on(cfg: &Value) -> bool {
    is_true(get(cfg, "netFiles"))
}

const OFF_HERE: &str = "Sending files and models is off here. Turn on Settings, Mesh, Send files and models.";

fn off_there(name: &str) -> String {
    format!("{name} isn't taking files or models. On that device, turn on Settings, Mesh, Send files and models.")
}

// ---------------------------------------------------------------- names and sizes

/// Words from another device, made safe to show.
fn words(s: &str, n: usize) -> String {
    let s: String = s.chars().filter(|c| (*c as u32) > 0x1f && !"<>\"`".contains(*c)).collect();
    js::slice(js::trim(&js::squash_space(&s)), n)
}

/// cleanName: a plain file name that works on Windows, Mac and Linux, or "" when it can't be one.
pub fn clean_name(n: &str) -> String {
    let last = n.rsplit(['/', '\\']).next().unwrap_or("");
    let s: String = last.chars().filter(|c| (*c as u32) > 0x1f && !"<>:\"|?*".contains(*c)).collect();
    let s = js::trim(&s).trim_end_matches(['.', ' ']).to_string();
    if s.is_empty() || js::len16(&s) > 150 {
        return String::new();
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_lowercase();
    let numbered = |p: &str| stem.strip_prefix(p).is_some_and(|d| d.len() == 1 && d.as_bytes()[0].is_ascii_digit());
    if ["con", "prn", "aux", "nul"].contains(&stem.as_str()) || numbered("com") || numbered("lpt") {
        return String::new();
    }
    s
}

/// cleanRel: a path inside a sent folder ("photos/2026/a.jpg"). Every part must be a clean name as it is, so nothing
/// can climb out of the folder. "" when it isn't safe.
pub fn clean_rel(r: &str) -> String {
    let parts: Vec<&str> = r.split(['/', '\\']).collect();
    if parts.len() > 16 || js::len16(r) > 400 || parts.iter().any(|x| x.is_empty() || clean_name(x) != *x) {
        return String::new();
    }
    parts.join("/")
}

fn size_of(p: &Path) -> Option<u64> {
    std::fs::metadata(p).ok().filter(|m| m.is_file()).map(|m| m.len())
}
fn part_of(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".part");
    s.into()
}
fn mtime(m: &std::fs::Metadata) -> i64 {
    m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64)
}
fn base(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}
fn gb(b: f64) -> String {
    if b < 1e8 {
        format!("{} MB", (b / 1e6).ceil().max(1.0))
    } else if b < 10e9 {
        format!("{:.1} GB", b / 1e9)
    } else {
        format!("{:.0} GB", b / 1e9)
    }
}

/// What a folder holds (folderFiles): every file with its path inside, links and empty files left out.
#[derive(Debug, Default, PartialEq)]
pub struct Inside {
    pub files: Vec<(PathBuf, String)>,
    pub skipped: usize,
    pub too_many: bool,
}

pub fn folder_files(dir: &Path, max: usize) -> Inside {
    fn walk(d: &Path, rel: &str, max: usize, out: &mut Inside) {
        let mut list: Vec<_> = std::fs::read_dir(d).into_iter().flatten().flatten().collect();
        list.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
        for e in list {
            if out.too_many {
                return;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let r = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            match e.file_type() {
                Ok(t) if t.is_dir() => walk(&e.path(), &r, max, out),
                Ok(t) if t.is_file() && size_of(&e.path()).is_some_and(|s| s > 0) => {
                    if out.files.len() >= max {
                        out.too_many = true;
                        return;
                    }
                    out.files.push((e.path(), r));
                }
                _ => out.skipped += 1,
            }
        }
    }
    let mut out = Inside::default();
    walk(dir, "", max, &mut out);
    out
}

/// freeName: "name.ext", else "name (2).ext"... one that lands on no file and no half copy.
pub fn free_name(dir: &Path, name: &str) -> Option<String> {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    (1..1000).map(|i| if i == 1 { name.to_string() } else { format!("{stem} ({i}){ext}") }).find(|n| !js::exists(&dir.join(n)) && !js::exists(&part_of(&dir.join(n))))
}

/// A file about to be sent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Out {
    pub path: PathBuf,
    /// Its path inside the folder, for a folder.
    pub rel: String,
    /// "gguf", "mmproj" or "card" in a model; else "file".
    pub role: String,
    /// Known already (a catalogue file), or "".
    pub sha256: String,
}

fn is_gguf(p: &str) -> bool {
    p.to_ascii_lowercase().ends_with(".gguf")
}

/// brainFiles: the files that make up a model: the .gguf (every part of a split one), its card and its picture reader.
pub fn model_files(gguf: &Path, mmproj: Option<&Path>) -> Vec<Out> {
    let mut out: Vec<Out> = Vec::new();
    let mut add = |p: PathBuf, role: &str| {
        if size_of(&p).is_some_and(|s| s > 0) && !out.iter().any(|f| f.path == p) {
            out.push(Out { path: p, role: role.into(), ..Out::default() });
        }
    };
    let name = base(gguf);
    if !is_gguf(&name) {
        return out;
    }
    let dir = gguf.parent().unwrap_or(Path::new("")).to_path_buf();
    add(gguf.to_path_buf(), "gguf");
    // "x-00001-of-00004.gguf": the engine opens the first and needs the rest beside it.
    let split = regex::Regex::new(r"(?i)^(.*-)00001(-of-(\d{5})\.gguf)$").expect("a fixed pattern");
    if let Some(c) = split.captures(&name) {
        for i in 2..=c[3].parse::<u32>().unwrap_or(1).min(99) {
            add(dir.join(format!("{}{i:05}{}", &c[1], &c[2])), "file");
        }
    }
    let card_file = dir.join(format!("{}.bob.json", &name[..name.len() - 5]));
    let card = size_of(&card_file).filter(|s| *s <= 65536).and_then(|_| js::read_json(&card_file)).filter(Value::is_object);
    if card.is_some() {
        add(card_file, "card");
    }
    let named = card.as_ref().and_then(|c| c["mmproj"].as_str()).filter(|m| !m.is_empty() && base(Path::new(m)) == **m).map(|m| dir.join(m));
    if let Some(m) = mmproj.map(Path::to_path_buf).or(named).filter(|m| m.parent() == gguf.parent()) {
        add(m, "mmproj");
    }
    out
}

/// catalogHome: which catalogue model a file is, by its saved name and size: (category, id, its sha256 or "").
pub fn catalog_home(models: &[Value], name: &str, bytes: u64) -> Option<(String, String, String)> {
    let low = name.to_lowercase();
    for m in models {
        let cat = m["category"].as_str().unwrap_or("");
        if cat.is_empty() || !cat.chars().all(|c| js::word(c) || c == '-') || js::truthy(get(m, "into")) {
            continue;
        }
        for f in js::concat_list(get(m, "files")).iter().filter(|f| js::truthy(get(f, "url"))) {
            let size = js::number(get(f, "bytes"));
            if crate::models::save_name_of(f).to_lowercase() == low && (!js::truthy(get(f, "bytes")) || size == bytes as f64) {
                let sha = f["sha256"].as_str().filter(|s| js::truthy(get(f, "verify")) && is_hex(s, 64)).unwrap_or("");
                return Some((cat.into(), js::string(get(m, "id")), sha.into()));
            }
        }
    }
    None
}

fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |x, (p, q)| x | (p ^ q)) == 0
}

/// Bytes a second under the Mesh speed cap, or 0 for none (a cable).
pub fn cap_of(cfg: &Value, wifi: bool) -> f64 {
    if wifi {
        crate::mesh::speed_cap(cfg) * 1e6 / 8.0
    } else {
        0.0
    }
}

/// pacer: keeps a stream under a rate. `after(n)` says how long to wait once n more bytes went.
struct Pace {
    rate: f64,
    from: Instant,
    sent: f64,
}

impl Pace {
    fn new(rate: f64) -> Pace {
        Pace { rate, from: Instant::now(), sent: 0.0 }
    }
    fn after(&mut self, n: usize) -> Duration {
        self.sent += n as f64;
        if self.rate <= 0.0 {
            return Duration::ZERO;
        }
        let ahead = self.sent / self.rate - self.from.elapsed().as_secs_f64();
        if ahead > 0.02 {
            Duration::from_secs_f64(ahead)
        } else {
            Duration::ZERO
        }
    }
}

/// Waits, but no longer than until the copy is stopped.
fn nap(d: Duration, cut: &Cut) {
    let end = Instant::now() + d;
    while !cut.is_cut() {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return;
        }
        std::thread::sleep(left.min(Duration::from_millis(100)));
    }
}

// ---------------------------------------------------------------- what both sides reach

/// What file sending needs from the brain. Tests give their own.
pub struct Side {
    pub link: Arc<Link>,
    pub cfg: Box<dyn Fn() -> Value + Send + Sync>,
    /// inn/bob, where the two lists are kept.
    pub data_dir: PathBuf,
    /// The folder files and folders land in.
    pub folder: PathBuf,
    pub models_dir: PathBuf,
    pub broadcast: Box<dyn Fn(Value) + Send + Sync>,
    pub now: Box<dyn Fn() -> i64 + Send + Sync>,
    pub gaming: Box<dyn Fn() -> bool + Send + Sync>,
    /// Whether a call from this address of this computer's goes over Wi-Fi.
    pub wifi: Box<dyn Fn(&str) -> bool + Send + Sync>,
    /// The bytes free on the drive that holds a folder, or None when it can't be read.
    pub free: Box<dyn Fn(&Path) -> Option<u64> + Send + Sync>,
    /// The catalogue's models.
    pub catalog: Box<dyn Fn() -> Vec<Value> + Send + Sync>,
    /// Puts a model on the list of your own: name, .gguf, picture reader or "".
    pub add_own: Box<dyn Fn(&str, &Path, &str) + Send + Sync>,
    /// What this device calls itself in an offer.
    pub my_name: Box<dyn Fn() -> String + Send + Sync>,
    pub wait: Box<dyn Fn(Duration, &Cut) + Send + Sync>,
    pub hash: fn(&Path) -> std::io::Result<String>,
    pub chunk: u64,
    pub retries: u32,
}

impl Side {
    fn log(&self, text: &str) {
        crate::logbook::log(&(self.cfg)(), "mesh", text);
    }
    /// Tells a device something in the background; it doesn't matter if it is off.
    fn tell(self: &Arc<Self>, address: &str, path: &'static str, body: Value) {
        let me = self.clone();
        let address = address.to_string();
        std::thread::spawn(move || {
            if let Some(d) = me.link.device(&address) {
                let _ = me.link.call(&d, "POST", path, Some(&body), Duration::from_secs(5), &Cut::new());
            }
        });
    }
}

/// Writes a list beside, then over, so a crash can't leave half of it.
fn save_list(file: &Path, v: Value) {
    let part = part_of(file);
    let _ = file.parent().map(std::fs::create_dir_all);
    if std::fs::write(&part, v.to_string()).is_ok() {
        let _ = std::fs::rename(&part, file);
    }
}

fn str_of(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}

fn last_40<T>(l: &[T]) -> &[T] {
    &l[l.len().saturating_sub(40)..]
}

// ---------------------------------------------------------------- sending

#[derive(Debug, Clone, Default, PartialEq)]
struct OfferFile {
    path: PathBuf,
    name: String,
    bytes: u64,
    mtime: i64,
    role: String,
    sha256: String,
}

#[derive(Debug, Clone, Default)]
struct Offer {
    id: String,
    token: String,
    to: String,
    to_name: String,
    kind: String,
    title: String,
    files: Vec<OfferFile>,
    at: i64,
    /// offered, sending or paused.
    state: String,
    up_to: Vec<u64>,
}

impl Offer {
    fn total(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }
    fn json(&self) -> Value {
        let files: Vec<Value> = self.files.iter().map(|f| json!({ "path": js::ps(&f.path), "name": f.name, "bytes": f.bytes, "mtime": f.mtime, "role": f.role, "sha256": f.sha256 })).collect();
        json!({ "id": self.id, "token": self.token, "to": self.to, "toName": self.to_name, "kind": self.kind, "title": self.title, "files": files, "at": self.at, "state": self.state, "upTo": self.up_to })
    }
    fn read(v: &Value) -> Offer {
        let files: Vec<OfferFile> = js::concat_list(get(v, "files")).iter().map(|f| OfferFile { path: str_of(f, "path").into(), name: str_of(f, "name"), bytes: js::number(get(f, "bytes")) as u64, mtime: js::number(get(f, "mtime")) as i64, role: str_of(f, "role"), sha256: str_of(f, "sha256") }).collect();
        let mut up_to: Vec<u64> = js::concat_list(get(v, "upTo")).iter().map(|x| js::number(Some(x)) as u64).collect();
        up_to.resize(files.len(), 0);
        Offer { id: str_of(v, "id"), token: str_of(v, "token"), to: str_of(v, "to"), to_name: str_of(v, "toName"), kind: str_of(v, "kind"), title: str_of(v, "title"), files, at: js::number(get(v, "at")) as i64, state: str_of(v, "state"), up_to }
    }
}

#[derive(Clone)]
enum Hashed {
    Working,
    Is(String),
    Failed,
}
type HashKey = (PathBuf, u64, i64);

/// A refusal for the other device: status and body.
pub type No = (u16, Value);

pub struct Outbox {
    side: Arc<Side>,
    offers: Mutex<Vec<Offer>>,
    hashes: Arc<(Mutex<HashMap<HashKey, Hashed>>, Condvar)>,
    last: Mutex<Value>,
}

/// One piece of a file on its way to a device: `len` bytes of it, written by `write`.
pub struct Piece {
    pub len: u64,
    at: u64,
    file: File,
    rate: f64,
    offer: String,
    n: usize,
}

impl Outbox {
    fn new(side: Arc<Side>) -> Outbox {
        let now = (side.now)();
        let saved = js::read_json(&side.data_dir.join("bob-net-outbox.json"));
        let mut offers: Vec<Offer> = js::concat_list(saved.as_ref()).iter().map(Offer::read).filter(|o| !o.id.is_empty() && !o.token.is_empty() && now - o.at < KEEP_MS && ["offered", "sending", "paused"].contains(&o.state.as_str())).collect();
        for o in &mut offers {
            if o.state == "sending" {
                o.state = "paused".into();
            }
        }
        Outbox { side, offers: Mutex::new(offers), hashes: Arc::default(), last: Mutex::new(Value::Null) }
    }

    fn save(&self, l: &[Offer]) {
        save_list(&self.side.data_dir.join("bob-net-outbox.json"), last_40(l).iter().map(Offer::json).collect());
    }
    /// The window's Going out list changed.
    fn changed(&self, title: &str, to: &str, what: &str) {
        (self.side.broadcast)(json!({ "type": "net-file-out", "title": title, "to": to, "what": what }));
    }

    /// Offers files to a device. Only names and sizes go. Ok(offer id, device name, whether it was offered already).
    pub fn send(&self, address: &str, kind: &str, title: &str, files: &[Out]) -> Result<(String, String, bool), String> {
        if !on(&(self.side.cfg)()) {
            return Err(OFF_HERE.into());
        }
        let d = self.side.link.device(address).ok_or("That device isn't on your Mesh list.")?;
        let folder = kind == "folder";
        if files.len() > if folder { MAX_FOLDER_FILES } else { MAX_FILES } {
            return Err(if folder { format!("That folder has more than {MAX_FOLDER_FILES} files. Zip it first and send the zip.") } else { format!("Up to {MAX_FILES} files can go at once.") });
        }
        let mut list: Vec<OfferFile> = Vec::new();
        for f in files {
            let shown = base(&f.path);
            let m = std::fs::metadata(&f.path).ok().filter(|m| m.is_file() && js::is_abs(&js::ps(&f.path))).ok_or(format!("{} isn't on this computer.", if shown.is_empty() { "That file" } else { &shown }))?;
            if m.len() == 0 {
                return Err(format!("{shown} is empty."));
            }
            let name = if folder { clean_rel(&f.rel) } else { clean_name(&shown) };
            if name.is_empty() {
                return Err(format!("{} has a name another computer can't use. Rename it first.", if folder { &f.rel } else { &shown }));
            }
            if list.iter().any(|x| x.name.to_lowercase() == name.to_lowercase()) {
                return Err(format!("Two of those files are both called {name} (only the capitals differ). Rename one first."));
            }
            let role = if ["gguf", "mmproj", "card"].contains(&f.role.as_str()) { f.role.clone() } else { "file".into() };
            list.push(OfferFile { path: f.path.clone(), name, bytes: m.len(), mtime: mtime(&m), role, sha256: if is_hex(&f.sha256, 64) { f.sha256.clone() } else { String::new() } });
        }
        if list.is_empty() {
            return Err("Pick a file first.".into());
        }
        if kind == "brain" && !list.iter().any(|f| f.role == "gguf") {
            return Err("A model needs its .gguf file.".into());
        }
        if list.iter().map(|f| f.bytes).sum::<u64>() > MAX_BYTES {
            return Err("That is more than can go at once (2 TB).".into());
        }
        let now = (self.side.now)();
        let title = Some(words(title, 80)).filter(|t| !t.is_empty()).unwrap_or_else(|| list[0].name.clone());
        let o = {
            let mut all = self.offers.lock().unwrap();
            // The same files to the same device while that offer is open are the same offer, not a second card.
            if let Some(x) = all.iter().find(|x| x.to == d.address && x.kind == kind && (x.state != "offered" || now - x.at < ASK_MS) && x.files.len() == list.len() && x.files.iter().zip(&list).all(|(a, b)| (&a.path, a.bytes, a.mtime) == (&b.path, b.bytes, b.mtime))) {
                return Ok((x.id.clone(), x.to_name.clone(), true));
            }
            let o = Offer { id: token(8)?, token: token(24)?, to: d.address.clone(), to_name: d.label().into(), kind: kind.into(), title, up_to: vec![0; list.len()], files: list, at: now, state: "offered".into() };
            all.push(o.clone());
            o
        };
        if let Err(e) = self.offer(&d, &o) {
            self.offers.lock().unwrap().retain(|x| x.id != o.id);
            return Err(e);
        }
        self.save(&self.offers.lock().unwrap());
        self.hash_all(&o); // ready by the time the copy is done
        self.side.log(&format!("offered {}{} ({}) to {}", if kind == "brain" { "the model " } else { "" }, o.title, gb(o.total() as f64), o.to_name));
        Ok((o.id, o.to_name, false))
    }

    fn offer(&self, d: &Device, o: &Offer) -> Result<(), String> {
        let files: Vec<Value> = o.files.iter().map(|f| json!({ "name": f.name, "bytes": f.bytes, "role": f.role })).collect();
        let body = json!({ "id": o.id, "token": o.token, "from": words(&(self.side.my_name)(), 40), "kind": o.kind, "title": o.title, "files": files });
        // A folder has a door of its own: an older Bob answers 404 there instead of taking its files flat.
        let path = if o.kind == "folder" { "/api/bob-net/files/offer-folder" } else { "/api/bob-net/files/offer" };
        match self.side.link.call(d, "POST", path, Some(&body), Duration::from_secs(15), &Cut::new()) {
            Err(e) => {
                // It may have arrived all the same: take it back, so no card is left with nothing behind it.
                self.side.tell(&d.address, "/api/bob-net/files/stop", json!({ "id": o.id, "token": o.token }));
                Err(format!("{} can't be reached: {e}.", o.to_name))
            }
            Ok(r) => {
                let status = r.status;
                let j = json_of(r);
                if status == 404 || status == 501 {
                    Err(format!("{} runs an older version that can't take {} yet. Update it first.", o.to_name, if o.kind == "folder" { "folders" } else { "files" }))
                } else if status == 409 || is_true(get(&j, "off")) {
                    Err(off_there(&o.to_name))
                } else if status == 200 && is_true(get(&j, "ok")) {
                    Ok(())
                } else {
                    Err(Some(words(&str_of(&j, "error"), 300)).filter(|e| !e.is_empty()).unwrap_or_else(|| format!("{} didn't take it.", o.to_name)))
                }
            }
        }
    }

    fn find<'a>(l: &'a mut [Offer], id: &str, tok: &str) -> Option<&'a mut Offer> {
        l.iter_mut().find(|o| o.id == id).filter(|o| same(&o.token, tok))
    }

    /// Works out every file's sha256 in the background, one after the other.
    fn hash_all(&self, o: &Offer) {
        let (files, hashes, hash) = (o.files.clone(), self.hashes.clone(), self.side.hash);
        std::thread::spawn(move || files.iter().for_each(|f| hash_one(&hashes, hash, f)));
    }

    /// GET /api/bob-net/files/get: a piece of a file for the device that said Yes, or why not. `mine`: this computer's
    /// address the call came in on.
    pub fn piece(&self, id: &str, tok: &str, n: usize, at: Option<u64>, len: u64, mine: &str) -> Result<Piece, No> {
        let cfg = (self.side.cfg)();
        let mut all = self.offers.lock().unwrap();
        let o = Self::find(&mut all, id, tok).ok_or((410, json!({ "error": "That copy was stopped or is too old.", "gone": true })))?;
        if !on(&cfg) {
            return Err((409, json!({ "error": "Send files and models was switched off on the sending device.", "off": true })));
        }
        if (self.side.gaming)() {
            return Err((503, json!({ "error": "The sending device is gaming: the copy waits.", "wait": "gaming" })));
        }
        let bad = || (400, json!({ "error": "bad piece" }));
        let f = o.files.get(n).ok_or_else(bad)?;
        let at = at.filter(|a| *a < f.bytes).ok_or_else(bad)?;
        let gone = || (410, json!({ "error": format!("{} changed or is gone on the sending device.", f.name), "gone": true }));
        // Changed since it was offered: the pieces would not fit together.
        let m = std::fs::metadata(&f.path).ok().filter(|m| m.len() == f.bytes && (f.mtime == 0 || mtime(m) == f.mtime)).ok_or_else(gone)?;
        let mut file = File::open(&f.path).map_err(|_| gone())?;
        file.seek(SeekFrom::Start(at)).map_err(|_| gone())?;
        let len = if len == 0 { CHUNK } else { len.min(CHUNK) }.min(m.len() - at);
        o.state = "sending".into();
        Ok(Piece { len, at, file, rate: cap_of(&cfg, (self.side.wifi)(mine)), offer: id.into(), n })
    }

    /// Writes a piece out, under the speed cap. Ends early when the other device goes.
    pub fn write(&self, mut p: Piece, out: &mut dyn Write) -> std::io::Result<()> {
        let mut buf = vec![0u8; 1 << 20];
        let (mut left, mut at) = (p.len, p.at);
        let mut pace = Pace::new(p.rate);
        while left > 0 {
            let most = left.min(buf.len() as u64) as usize;
            let n = p.file.read(&mut buf[..most])?;
            if n == 0 {
                return Err(std::io::Error::other("the file got shorter"));
            }
            out.write_all(&buf[..n])?;
            left -= n as u64;
            at += n as u64;
            if let Some(o) = self.offers.lock().unwrap().iter_mut().find(|o| o.id == p.offer) {
                o.up_to[p.n] = o.up_to[p.n].max(at);
            } else {
                return Err(std::io::Error::other("stopped")); // Stop sending, half-way through a piece
            }
            nap(pace.after(n), &Cut::default());
        }
        Ok(())
    }

    /// GET /api/bob-net/files/hash: a file's sha256, or { pending } while it is worked out (waits up to `wait` for it).
    pub fn hash_answer(&self, id: &str, tok: &str, n: usize, wait: Duration) -> (u16, Value) {
        let f = {
            let mut all = self.offers.lock().unwrap();
            let Some(o) = Self::find(&mut all, id, tok) else { return (410, json!({ "error": "That copy was stopped or is too old.", "gone": true })) };
            let Some(f) = o.files.get(n) else { return (400, json!({ "error": "bad file" })) };
            f.clone()
        };
        if !f.sha256.is_empty() {
            return (200, json!({ "sha256": f.sha256 }));
        }
        let key = (f.path.clone(), f.bytes, f.mtime);
        let (hashes, hash, name) = (self.hashes.clone(), self.side.hash, f.name.clone());
        std::thread::spawn(move || hash_one(&hashes, hash, &f));
        let (m, c) = &*self.hashes;
        let end = Instant::now() + wait;
        let mut s = m.lock().unwrap();
        loop {
            match s.get(&key) {
                Some(Hashed::Is(h)) => return (200, json!({ "sha256": h })),
                Some(Hashed::Failed) => {
                    s.remove(&key);
                    return (500, json!({ "error": format!("{name} couldn't be read on the sending device.") }));
                }
                _ => {}
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return (200, json!({ "pending": true }));
            }
            s = c.wait_timeout(s, left).unwrap().0;
        }
    }

    /// POST /api/bob-net/files/said: how it went on the other device (done, no, stopped, failed).
    pub fn said(&self, id: &str, tok: &str, what: &str) -> (u16, Value) {
        let mut all = self.offers.lock().unwrap();
        let Some(o) = Self::find(&mut all, id, tok) else { return (410, json!({ "gone": true })) };
        if !["done", "no", "stopped", "failed"].contains(&what) {
            return (400, json!({ "error": "bad word" }));
        }
        let (title, to) = (o.title.clone(), o.to_name.clone());
        *self.last.lock().unwrap() = json!({ "id": id, "title": title, "to": to, "what": what, "at": (self.side.now)() });
        if what == "stopped" {
            o.state = "paused".into();
        } else {
            all.retain(|x| x.id != id);
            self.side.log(&match what {
                "done" => format!("{to} has its copy of {title}"),
                "no" => format!("{to} said no to {title}"),
                _ => format!("{to} couldn't finish {title}"),
            });
        }
        self.save(&all);
        drop(all);
        self.changed(&title, &to, what);
        (200, json!({ "ok": true }))
    }

    /// Stop sending: the offer is taken back, so the other device can't carry on.
    pub fn stop(&self, id: &str) -> Result<(), String> {
        let mut all = self.offers.lock().unwrap();
        let i = all.iter().position(|o| o.id == id).ok_or("That copy is already over.")?;
        let o = all.remove(i);
        self.save(&all);
        drop(all);
        self.side.tell(&o.to, "/api/bob-net/files/stop", json!({ "id": o.id, "token": o.token }));
        self.side.log(&format!("stopped sending {} to {}", o.title, o.to_name));
        Ok(())
    }

    pub fn view(&self) -> Value {
        self.offers.lock().unwrap().iter().map(|o| json!({ "id": o.id, "to": o.to_name, "kind": o.kind, "title": o.title, "state": o.state, "total": o.total(), "sent": o.up_to.iter().sum::<u64>(), "at": o.at })).collect()
    }
}

fn token(n: usize) -> Result<String, String> {
    let mut b = vec![0u8; n];
    getrandom::getrandom(&mut b).map_err(|_| "The system gave no random numbers, so nothing was offered.".to_string())?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn hash_one(hashes: &(Mutex<HashMap<HashKey, Hashed>>, Condvar), hash: fn(&Path) -> std::io::Result<String>, f: &OfferFile) {
    if !f.sha256.is_empty() {
        return;
    }
    let key = (f.path.clone(), f.bytes, f.mtime);
    {
        let mut m = hashes.0.lock().unwrap();
        if m.contains_key(&key) {
            return;
        }
        m.insert(key.clone(), Hashed::Working);
    }
    let h = hash(&f.path).map_or(Hashed::Failed, Hashed::Is);
    hashes.0.lock().unwrap().insert(key, h);
    hashes.1.notify_all();
}

// ---------------------------------------------------------------- receiving

#[derive(Debug, Clone, Default)]
struct InFile {
    name: String,
    bytes: u64,
    role: String,
    dest: PathBuf,
    /// Here already: copied and checked, or the same file was there before.
    have: bool,
}

#[derive(Debug, Clone, Default)]
struct Item {
    id: String,
    token: String,
    from: String,
    from_name: String,
    kind: String,
    title: String,
    files: Vec<InFile>,
    total: u64,
    done: u64,
    at: i64,
    /// asking, declined, copying, checking, waiting, paused, stopped, failed or done.
    state: String,
    why: String,
    rate: f64,
    /// The sender took it back.
    gone: bool,
    /// A model that isn't in the catalogue.
    own: bool,
    /// A folder's own folder here.
    root: PathBuf,
}

impl Item {
    fn json(&self) -> Value {
        let files: Vec<Value> = self.files.iter().map(|f| json!({ "name": f.name, "bytes": f.bytes, "role": f.role, "dest": js::ps(&f.dest), "have": f.have })).collect();
        json!({ "id": self.id, "token": self.token, "from": self.from, "fromName": self.from_name, "kind": self.kind, "title": self.title, "files": files, "total": self.total, "done": self.done, "at": self.at, "state": self.state, "why": self.why, "gone": self.gone, "own": self.own, "root": js::ps(&self.root) })
    }
    fn read(v: &Value) -> Item {
        let files = js::concat_list(get(v, "files")).iter().map(|f| InFile { name: str_of(f, "name"), bytes: js::number(get(f, "bytes")) as u64, role: str_of(f, "role"), dest: str_of(f, "dest").into(), have: is_true(get(f, "have")) }).collect();
        let n = |k: &str| v[k].as_f64().unwrap_or(0.0);
        Item { id: str_of(v, "id"), token: str_of(v, "token"), from: str_of(v, "from"), from_name: str_of(v, "fromName"), kind: str_of(v, "kind"), title: str_of(v, "title"), files, total: n("total") as u64, done: n("done") as u64, at: n("at") as i64, state: str_of(v, "state"), why: str_of(v, "why"), rate: 0.0, gone: is_true(get(v, "gone")), own: is_true(get(v, "own")), root: str_of(v, "root").into() }
    }
    /// What the window shows (the net-file event).
    fn view(&self) -> Value {
        let place = if self.state != "done" {
            String::new()
        } else if self.kind == "folder" {
            js::ps(&self.root)
        } else {
            self.files.first().and_then(|f| f.dest.parent()).map(js::ps).unwrap_or_default()
        };
        json!({ "id": self.id, "from": self.from_name, "kind": self.kind, "title": self.title, "state": self.state, "why": self.why, "total": self.total, "done": self.done, "rate": self.rate, "where": place, "own": self.own, "gone": self.gone })
    }
    fn moving(&self) -> bool {
        ["copying", "checking", "waiting"].contains(&self.state.as_str())
    }
    /// The bytes still to come.
    fn left(&self) -> u64 {
        self.files.iter().filter(|f| !f.have).map(|f| f.bytes - if f.dest.as_os_str().is_empty() { 0 } else { size_of(&part_of(&f.dest)).unwrap_or(0).min(f.bytes) }).sum()
    }
}

/// Why a copy ended before its end.
enum End {
    /// Stop, or the copy was thrown away: its state is set already.
    Cut,
    /// Pauses it, with these words.
    Pause(String),
}

pub struct Inbox {
    side: Arc<Side>,
    items: Mutex<Vec<Item>>,
    /// The copies going on: id -> how to stop it.
    runs: Mutex<HashMap<String, Arc<Cut>>>,
    /// Held by a copy while it has its .part file open, so a new run or a clean-up waits for the old one to let go.
    hands: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    said_at: Mutex<HashMap<String, Instant>>,
}

impl Inbox {
    fn new(side: Arc<Side>) -> Inbox {
        let now = (side.now)();
        let saved = js::read_json(&side.data_dir.join("bob-net-inbox.json"));
        let mut items: Vec<Item> = js::concat_list(saved.as_ref()).iter().map(Item::read).filter(|i| !i.id.is_empty() && !(i.state == "asking" && now - i.at > ASK_MS)).collect();
        for i in &mut items {
            if i.moving() {
                i.state = "paused".into();
                i.why = "Lightsmith was closed during the copy.".into();
            }
        }
        Inbox { side, items: Mutex::new(items), runs: Mutex::default(), hands: Mutex::default(), said_at: Mutex::default() }
    }

    fn save(&self, l: &[Item]) {
        save_list(&self.side.data_dir.join("bob-net-inbox.json"), last_40(l).iter().map(Item::json).collect());
    }

    /// POST /api/bob-net/files/offer (and offer-folder) from a Mesh device: shows the Yes card. Nothing is fetched yet.
    pub fn receive(&self, b: &Value, ip: &str, folder: bool) -> (u16, Value) {
        let no = |code: u16, e: &str| (code, json!({ "error": e }));
        if !on(&(self.side.cfg)()) {
            return (409, json!({ "error": off_there("That device"), "off": true }));
        }
        let Some(d) = self.side.link.device_from(ip, &words(&str_of(b, "from"), 40)) else { return no(403, "This device isn't on the Mesh list there. Pair the two first.") };
        let (id, tok) = (str_of(b, "id"), str_of(b, "token"));
        if !is_hex(&id, 16) || !is_hex(&tok, 48) {
            return no(400, "bad offer");
        }
        let kind = match (folder, b["kind"].as_str()) {
            (true, Some("folder")) => "folder",
            (true, _) | (false, Some("folder")) => return no(400, "bad offer"),
            (false, Some("brain")) => "brain",
            _ => "file",
        };
        let all = js::concat_list(get(b, "files"));
        if all.len() > if folder { MAX_FOLDER_FILES } else { MAX_FILES } {
            return no(400, "too many files");
        }
        let mut files: Vec<InFile> = Vec::new();
        let mut names = std::collections::HashSet::new();
        for f in &all {
            let name = if folder { clean_rel(&str_of(f, "name")) } else { clean_name(&str_of(f, "name")) };
            let Some(bytes) = f["bytes"].as_u64().filter(|x| *x > 0 && *x <= MAX_BYTES && !name.is_empty()) else { return no(400, "bad file in the offer") };
            if !names.insert(name.to_lowercase()) {
                return no(400, "two files with one name");
            }
            let role = f["role"].as_str().filter(|r| kind == "brain" && ["gguf", "mmproj", "card"].contains(r)).unwrap_or("file").to_string();
            files.push(InFile { name, bytes, role, ..InFile::default() });
        }
        if files.is_empty() {
            return no(400, "The offer has no files.");
        }
        if kind == "brain" && (!files.iter().any(|f| f.role == "gguf" && is_gguf(&f.name)) || files.iter().any(|f| f.role == "card" && f.bytes > 65536)) {
            return no(400, "That isn't a model.");
        }
        let total: u64 = files.iter().map(|f| f.bytes).sum();
        if total > MAX_BYTES {
            return no(400, "too big");
        }
        let now = (self.side.now)();
        let title = Some(words(&str_of(b, "title"), 80)).filter(|t| !t.is_empty()).unwrap_or_else(|| files[0].name.clone());
        let it = Item { id: id.clone(), token: tok, from: d.address.clone(), from_name: words(d.label(), 40), kind: kind.into(), title, files, total, at: now, state: "asking".into(), ..Item::default() };
        let mut gone = Vec::new();
        {
            let mut l = self.items.lock().unwrap();
            if l.iter().any(|x| x.id == id) {
                return (200, json!({ "ok": true, "id": id }));
            }
            // The same offer from the same device again shows one card: a waiting one is swapped, a running one stays.
            let twin = |x: &Item| x.from == it.from && x.kind == it.kind && x.files.len() == it.files.len() && x.files.iter().zip(&it.files).all(|(a, b)| a.name == b.name && a.bytes == b.bytes);
            if l.iter().any(|x| twin(x) && x.moving()) {
                return no(400, "That is already being copied from this device.");
            }
            l.retain(|x| {
                let drop = twin(x) && x.state == "asking";
                if drop {
                    gone.push(x.id.clone());
                }
                !drop
            });
            l.push(it.clone());
            self.save(&l);
        }
        for g in gone {
            self.card_gone(&g);
        }
        (self.side.broadcast)(self.card(&it));
        self.side.log(&format!("{} offers {}{} ({}): waiting for Yes", it.from_name, if kind == "brain" { "the model " } else { "" }, it.title, gb(total as f64)));
        (200, json!({ "ok": true, "id": id }))
    }

    fn card_gone(&self, id: &str) {
        (self.side.broadcast)(json!({ "type": "net-file-gone", "id": id }));
    }

    /// The Yes card. `room`: the bytes the drive keeps free after the copy, -1 when that can't be read.
    fn card(&self, it: &Item) -> Value {
        let files: Vec<Value> = it.files.iter().take(8).map(|f| json!({ "name": f.name, "bytes": f.bytes })).collect();
        json!({ "type": "net-file-ask", "id": it.id, "from": it.from_name, "kind": it.kind, "title": it.title, "total": it.total, "count": it.files.len(), "files": files, "room": js::num(self.room(it).unwrap_or(-1.0)) })
    }

    /// The cards still waiting for an answer, for a window that opens now.
    pub fn waiting(&self) -> Vec<Value> {
        let now = (self.side.now)();
        let l: Vec<Item> = self.items.lock().unwrap().iter().filter(|i| i.state == "asking" && now - i.at < ASK_MS).cloned().collect();
        l.iter().map(|i| self.card(i)).collect()
    }

    fn room(&self, it: &Item) -> Option<f64> {
        let dir = if it.kind == "brain" { &self.side.models_dir } else { &self.side.folder };
        // A folder that isn't made yet is on the drive its nearest folder is on.
        dir.ancestors().find_map(|d| (self.side.free)(d)).map(|f| (f as f64 - it.left() as f64).max(0.0))
    }

    /// plan: where each file goes. Never on top of another file.
    fn plan(&self, it: &mut Item) -> Result<(), String> {
        let made = |d: &Path| std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", js::ps(d)));
        match it.kind.as_str() {
            "folder" => {
                if it.root.as_os_str().is_empty() {
                    made(&self.side.folder)?;
                    let want = Some(clean_name(&it.title)).filter(|n| !n.is_empty()).unwrap_or("Folder".into());
                    it.root = self.side.folder.join(free_name(&self.side.folder, &want).ok_or("no free name")?);
                }
                for f in &mut it.files {
                    let rel = clean_rel(&f.name);
                    if rel.is_empty() {
                        return Err(format!("bad name {}", f.name));
                    }
                    f.dest = rel.split('/').fold(it.root.clone(), |p, x| p.join(x));
                    made(f.dest.parent().unwrap_or(&it.root))?;
                    // The folder is this copy's own, and a file only gets its real name once it was checked.
                    f.have = size_of(&f.dest) == Some(f.bytes);
                }
            }
            "file" => {
                made(&self.side.folder)?;
                for f in &mut it.files {
                    if f.dest.as_os_str().is_empty() {
                        f.dest = self.side.folder.join(free_name(&self.side.folder, &f.name).ok_or("no free name")?);
                    }
                }
            }
            _ => {
                if it.files.iter().all(|f| !f.dest.as_os_str().is_empty()) {
                    return Ok(());
                }
                let g = it.files.iter().find(|f| f.role == "gguf").ok_or("no .gguf file")?;
                let home = catalog_home(&(self.side.catalog)(), &g.name, g.bytes);
                let own_dir = self.side.models_dir.join(OWN_DIR);
                let mut dir = home.as_ref().map_or(own_dir.clone(), |h| self.side.models_dir.join(&h.0));
                it.own = home.is_none();
                if it.files.iter().any(|f| size_of(&dir.join(&f.name)).is_some_and(|s| s != f.bytes) || js::exists(&part_of(&dir.join(&f.name)))) {
                    let want = Some(clean_name(&format!("{} from {}", it.title, it.from_name))).filter(|n| !n.is_empty()).unwrap_or(it.id.clone());
                    dir = own_dir.join(free_name(&own_dir, &want).ok_or("no free name")?);
                    it.own = true;
                }
                made(&dir)?;
                for f in &mut it.files {
                    f.dest = dir.join(&f.name);
                    f.have = size_of(&f.dest) == Some(f.bytes); // the same file is here already
                }
            }
        }
        Ok(())
    }

    /// Yes or No on the card.
    pub fn answer(self: &Arc<Self>, id: &str, yes: bool) -> Result<(), String> {
        let now = (self.side.now)();
        {
            let mut l = self.items.lock().unwrap();
            let it = l.iter_mut().find(|i| i.id == id && i.state == "asking").ok_or("That card is too old now.")?;
            let late = now - it.at > ASK_MS;
            if !yes || late {
                it.state = "declined".into();
                let it = it.clone();
                self.save(&l);
                drop(l);
                self.card_gone(id);
                self.tell(&it, "no");
                return if yes { Err("That card is too old now. Ask for it to be sent again.".into()) } else { Ok(()) };
            }
        }
        self.card_gone(id);
        self.start(id)
    }

    fn start(self: &Arc<Self>, id: &str) -> Result<(), String> {
        if !on(&(self.side.cfg)()) {
            return Err(OFF_HERE.into());
        }
        let mut l = self.items.lock().unwrap();
        let it = l.iter_mut().find(|i| i.id == id).ok_or("That copy is already over.")?;
        let mut runs = self.runs.lock().unwrap();
        if runs.contains_key(id) {
            return Ok(());
        }
        let stuck = match self.plan(it) {
            Err(e) => Some(("failed", format!("There is no place for it: {e}"))),
            Ok(()) => self.room(it).filter(|r| *r < SPARE).map(|r| ("paused", format!("Not enough room: {} more would leave {} free, and {} always stays free.", gb(it.left() as f64), if r > 0.0 { gb(r) } else { "nothing".into() }, gb(SPARE)))),
        };
        if let Some((state, why)) = stuck {
            it.state = state.into();
            it.why = why.clone();
            let v = it.clone();
            self.save(&l);
            drop(l);
            self.progress(&v, true);
            return Err(why);
        }
        it.state = "copying".into();
        it.why.clear();
        it.rate = 0.0;
        let v = it.clone();
        let cut = Cut::new();
        runs.insert(id.into(), cut.clone());
        drop(runs);
        self.save(&l);
        drop(l);
        self.progress(&v, true);
        let me = self.clone();
        std::thread::spawn(move || me.run_all(v, cut));
        Ok(())
    }

    /// Carry on with a paused or stopped copy.
    pub fn resume(self: &Arc<Self>, id: &str) -> Result<(), String> {
        {
            let l = self.items.lock().unwrap();
            let it = l.iter().find(|i| i.id == id && ["paused", "stopped"].contains(&i.state.as_str())).ok_or("There is nothing to carry on.")?;
            if it.gone {
                return Err(format!("{} took it back. Ask for it to be sent again.", it.from_name));
            }
        }
        self.start(id)
    }

    /// Ends a copy that is going on. With the list locked, so the copy can't change the state after this.
    fn cut(&self, id: &str) {
        if let Some(c) = self.runs.lock().unwrap().remove(id) {
            c.cut();
        }
    }

    /// Stop on this side: the half copy stays, so it can carry on.
    pub fn stop(&self, id: &str) -> Result<(), String> {
        let mut l = self.items.lock().unwrap();
        let it = l.iter_mut().find(|i| i.id == id).ok_or("That copy is already over.")?;
        self.cut(id);
        if it.moving() || ["paused", "asking"].contains(&it.state.as_str()) {
            it.state = "stopped".into();
            it.why.clear();
        }
        let v = it.clone();
        self.save(&l);
        drop(l);
        self.progress(&v, true);
        self.tell(&v, "stopped");
        Ok(())
    }

    /// POST /api/bob-net/files/stop: the sender took the offer back.
    pub fn sender_stopped(&self, id: &str, tok: &str) -> (u16, Value) {
        let mut l = self.items.lock().unwrap();
        let Some(it) = l.iter_mut().find(|i| i.id == id && same(&i.token, tok)) else { return (404, json!({ "error": "no such copy" })) };
        self.cut(id);
        let asked = it.state == "asking";
        if !["done", "declined"].contains(&it.state.as_str()) {
            it.state = "stopped".into();
            it.why = format!("{} stopped sending it.", it.from_name);
            it.gone = true;
        }
        let v = it.clone();
        if asked {
            l.retain(|i| i.id != id); // nothing was copied: the card just goes
        }
        self.save(&l);
        drop(l);
        if asked {
            self.card_gone(id);
        } else if v.state == "stopped" {
            self.progress(&v, true);
        }
        (200, json!({ "ok": true }))
    }

    /// Throws the half copy away and forgets it. A finished copy only leaves the list.
    pub fn forget(self: &Arc<Self>, id: &str) {
        let mut l = self.items.lock().unwrap();
        let Some(i) = l.iter().position(|x| x.id == id) else { return };
        self.cut(id);
        let it = l.remove(i);
        self.save(&l);
        drop(l);
        if it.state == "done" {
            return;
        }
        let hand = self.hand(id);
        let me = self.clone();
        std::thread::spawn(move || {
            let _held = hand.lock();
            for f in it.files.iter().filter(|f| !f.have && !f.dest.as_os_str().is_empty()) {
                let _ = std::fs::remove_file(part_of(&f.dest));
            }
            if it.kind == "folder" && !it.root.as_os_str().is_empty() {
                drop_empty(&it.root);
            }
            me.hands.lock().unwrap().remove(&it.id);
        });
    }

    fn hand(&self, id: &str) -> Arc<Mutex<()>> {
        self.hands.lock().unwrap().entry(id.into()).or_default().clone()
    }

    fn tell(&self, it: &Item, what: &str) {
        self.side.tell(&it.from, "/api/bob-net/files/said", json!({ "id": it.id, "token": it.token, "what": what }));
    }

    /// How a copy goes, to the windows: at most once a second unless `now`.
    fn progress(&self, it: &Item, now: bool) {
        {
            let mut s = self.said_at.lock().unwrap();
            if !now && s.get(&it.id).is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
                return;
            }
            s.insert(it.id.clone(), Instant::now());
        }
        let mut v = it.view();
        v["type"] = json!("net-file");
        (self.side.broadcast)(v);
    }

    pub fn view(&self) -> Value {
        let now = (self.side.now)();
        self.items.lock().unwrap().iter().filter(|i| i.state != "declined" && !(i.state == "asking" && now - i.at > ASK_MS)).map(Item::view).collect()
    }

    /// Changes a copy from its own thread, unless it was stopped.
    fn set(&self, id: &str, cut: &Cut, now: bool, f: impl FnOnce(&mut Item)) -> Result<(), End> {
        let mut l = self.items.lock().unwrap();
        let it = l.iter_mut().find(|i| i.id == id).filter(|_| !cut.is_cut()).ok_or(End::Cut)?;
        f(it);
        let due = now || self.said_at.lock().unwrap().get(id).is_none_or(|t| t.elapsed() >= Duration::from_secs(1));
        let v = due.then(|| it.clone());
        drop(l);
        if let Some(v) = v {
            self.progress(&v, true);
        }
        Ok(())
    }

    fn run_all(self: Arc<Self>, it: Item, cut: Arc<Cut>) {
        let hand = self.hand(&it.id);
        let end = {
            let _held = hand.lock();
            self.copy(&it, &cut)
        };
        // Its place among the running ones goes first, so a window that hears "paused" can press Carry on at once.
        {
            let mut r = self.runs.lock().unwrap();
            if r.get(&it.id).is_some_and(|c| Arc::ptr_eq(c, &cut)) {
                r.remove(&it.id);
            }
        }
        let done = match end {
            Err(End::Cut) => return,
            Err(End::Pause(why)) => self.set(&it.id, &cut, true, |i| {
                i.state = "paused".into();
                i.why = why;
                i.rate = 0.0;
            }),
            Ok(()) => {
                if it.kind == "brain" && it.own {
                    let path = |r: &str| it.files.iter().find(|f| f.role == r).map(|f| f.dest.clone()).unwrap_or_default();
                    let name = if is_gguf(&it.title) { &it.title[..it.title.len() - 5] } else { &it.title };
                    (self.side.add_own)(name, &path("gguf"), &js::ps(&path("mmproj")));
                }
                self.tell(&it, "done");
                self.side.log(&format!("copied {}{} from {} ({}), checked", if it.kind == "brain" { "the model " } else { "" }, it.title, it.from_name, gb(it.total as f64)));
                self.set(&it.id, &cut, true, |i| {
                    i.state = "done".into();
                    i.done = i.total;
                    i.why.clear();
                    i.rate = 0.0;
                })
            }
        };
        if done.is_ok() {
            self.save(&self.items.lock().unwrap());
        }
    }

    fn copy(&self, it: &Item, cut: &Arc<Cut>) -> Result<(), End> {
        let mut before: u64 = it.files.iter().filter(|f| f.have).map(|f| f.bytes).sum();
        let mut saved = Instant::now();
        for n in 0..it.files.len() {
            if it.files[n].have {
                continue;
            }
            let dest = self.pull(it, n, before, cut)?;
            before += it.files[n].bytes;
            self.set(&it.id, cut, false, |i| {
                i.files[n].dest = dest;
                i.files[n].have = true;
            })?;
            // A folder's finished files are known by their size (plan), so the list needn't be saved for each of 2000.
            if it.kind != "folder" || saved.elapsed() > Duration::from_secs(5) {
                self.save(&self.items.lock().unwrap());
                saved = Instant::now();
            }
        }
        Ok(())
    }

    fn ask(&self, it: &Item, path: &str, cut: &Arc<Cut>) -> Result<crate::outside::Opened, Result<String, End>> {
        let d = self.side.link.device(&it.from).ok_or_else(|| Err(End::Pause(format!("{} isn't on the Mesh list any more.", it.from_name))))?;
        self.side.link.call(&d, "GET", path, None, Duration::from_secs(15), cut).map_err(Ok)
    }

    /// Copies file `n` and checks it. Gives the path it has now.
    fn pull(&self, it: &Item, n: usize, before: u64, cut: &Arc<Cut>) -> Result<PathBuf, End> {
        let f = &it.files[n];
        let part = part_of(&f.dest);
        let disk = |e: std::io::Error| End::Pause(format!("{} couldn't be written here: {e}.", f.name));
        let q = format!("id={}&token={}&n={n}", it.id, it.token);
        let mut at = size_of(&part).unwrap_or(0);
        if at > f.bytes {
            std::fs::remove_file(&part).map_err(disk)?;
            at = 0;
        }
        let mut h = Sha256::default();
        if at > 0 {
            self.set(&it.id, cut, true, |i| {
                i.state = "checking".into();
                i.why = "Reading what is here already".into();
            })?;
            read_into(&part, at, &mut h, cut).map_err(disk)?;
        }
        let mut file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&part).map_err(disk)?;
        file.seek(SeekFrom::Start(at)).map_err(disk)?;
        let mut fails = 0;
        let (began, from) = (Instant::now(), at);
        let mut buf = vec![0u8; 1 << 20];
        while at < f.bytes {
            if cut.is_cut() {
                return Err(End::Cut);
            }
            if (self.side.gaming)() {
                self.set(&it.id, cut, false, |i| {
                    i.state = "waiting".into();
                    i.why = "Gaming is on here: the copy waits.".into();
                    i.rate = 0.0;
                })?;
                (self.side.wait)(Duration::from_secs(10), cut);
                continue;
            }
            let len = self.side.chunk.min(f.bytes - at);
            let was = at;
            let lost = match self.ask(it, &format!("/api/bob-net/files/get?{q}&at={at}&len={len}"), cut) {
                Err(Err(end)) => return Err(end),
                Err(Ok(e)) => e,
                Ok(r) if r.status == 503 => {
                    let gaming = json_of(r)["wait"] == "gaming";
                    self.set(&it.id, cut, true, |i| {
                        i.state = "waiting".into();
                        i.why = if gaming { format!("{} is gaming: the copy waits.", i.from_name) } else { format!("{} asked to wait.", i.from_name) };
                        i.rate = 0.0;
                    })?;
                    (self.side.wait)(Duration::from_secs(30), cut);
                    continue;
                }
                Ok(r) if r.status == 410 || r.status == 409 => return Err(self.refused(it, r)),
                Ok(r) if r.status != 200 => format!("it answered {}", r.status),
                Ok(mut r) => {
                    self.set(&it.id, cut, false, |i| {
                        i.state = "copying".into();
                        i.why.clear();
                    })?;
                    let mine = self.side.link.near_mine(&it.from).into_iter().next().unwrap_or_default();
                    let mut pace = Pace::new(cap_of(&(self.side.cfg)(), (self.side.wifi)(&mine)));
                    let end = was + len;
                    loop {
                        let most = (end - at).min(buf.len() as u64) as usize;
                        if most == 0 {
                            break String::new();
                        }
                        match r.body.read(&mut buf[..most]) {
                            Ok(0) => break "it sent nothing more".into(),
                            Err(e) => break e.to_string(),
                            Ok(got) => {
                                file.write_all(&buf[..got]).map_err(disk)?;
                                h.update(&buf[..got]);
                                at += got as u64;
                                let secs = began.elapsed().as_secs_f64();
                                self.set(&it.id, cut, false, |i| {
                                    i.done = before + at;
                                    if secs > 1.0 {
                                        i.rate = ((at - from) as f64 / secs).round();
                                    }
                                })?;
                                (self.side.wait)(pace.after(got), cut);
                            }
                        }
                    }
                }
            };
            if at > was {
                fails = 0;
            }
            if lost.is_empty() {
                continue;
            }
            if cut.is_cut() {
                return Err(End::Cut);
            }
            fails += 1;
            if fails > self.side.retries {
                return Err(End::Pause(format!("The line to {} dropped ({}).", it.from_name, words(&lost, 80))));
            }
            self.set(&it.id, cut, true, |i| {
                i.state = "waiting".into();
                i.why = format!("The line dropped. Trying again ({fails} of {}).", self.side.retries);
                i.rate = 0.0;
            })?;
            (self.side.wait)(Duration::from_millis((2000u64 << fails.min(5)).min(60_000)), cut);
        }
        file.sync_all().map_err(disk)?;
        drop(file);
        // The whole file is here: check it against the sender's.
        self.set(&it.id, cut, true, |i| {
            i.state = "checking".into();
            i.why = "Checking the copy".into();
            i.rate = 0.0;
        })?;
        let theirs = self.their_hash(it, n, &q, cut)?;
        if h.hex() != theirs {
            let _ = std::fs::remove_file(&part);
            return Err(End::Pause(format!("{} didn't match the original on {}, so the copy was thrown away.", f.name, it.from_name)));
        }
        let mut dest = f.dest.clone();
        if js::exists(&dest) {
            let dir = dest.parent().map(Path::to_path_buf).unwrap_or_default();
            let name = free_name(&dir, &base(&dest)).ok_or_else(|| End::Pause(format!("There is no free name for {}.", f.name)))?;
            dest = dir.join(name);
        }
        if cut.is_cut() {
            return Err(End::Cut);
        }
        std::fs::rename(&part, &dest).map_err(disk)?;
        Ok(dest)
    }

    fn their_hash(&self, it: &Item, n: usize, q: &str, cut: &Arc<Cut>) -> Result<String, End> {
        let mut lost = 0;
        // A 2 TB file takes hours to read on a slow drive, so "still working it out" is waited for.
        for _ in 0..20_000 {
            if cut.is_cut() {
                return Err(End::Cut);
            }
            let wait = match self.ask(it, &format!("/api/bob-net/files/hash?{q}"), cut) {
                Err(Err(end)) => return Err(end),
                Ok(r) if r.status == 410 => return Err(self.refused(it, r)),
                Ok(r) => {
                    let j = json_of(r);
                    if let Some(h) = j["sha256"].as_str().filter(|h| is_hex(h, 64)) {
                        return Ok(h.into());
                    }
                    if is_true(get(&j, "pending")) {
                        lost = 0;
                        5
                    } else {
                        lost += 1;
                        15
                    }
                }
                Err(Ok(_)) => {
                    lost += 1;
                    15
                }
            };
            if lost > self.side.retries {
                break;
            }
            (self.side.wait)(Duration::from_secs(wait), cut);
        }
        Err(End::Pause(format!("{} never said what {} should be.", it.from_name, it.files[n].name)))
    }

    /// The sender says the copy is over (its own words, made safe).
    fn refused(&self, it: &Item, r: crate::outside::Opened) -> End {
        let gone = r.status == 410;
        let why = words(&str_of(&json_of(r), "error"), 200);
        if gone {
            if let Some(i) = self.items.lock().unwrap().iter_mut().find(|i| i.id == it.id) {
                i.gone = true;
            }
        }
        End::Pause(if why.is_empty() { format!("{} stopped sending it.", it.from_name) } else { why })
    }
}

/// Feeds a file's first `n` bytes to a hash.
fn read_into(p: &Path, n: u64, h: &mut Sha256, cut: &Cut) -> std::io::Result<()> {
    let mut f = File::open(p)?.take(n);
    let mut buf = vec![0u8; 4 << 20];
    loop {
        let got = f.read(&mut buf)?;
        if got == 0 || cut.is_cut() {
            return Ok(());
        }
        h.update(&buf[..got]);
    }
}

/// Removes the empty folders a thrown-away copy made, and the folder itself when nothing is left in it.
fn drop_empty(d: &Path) {
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            drop_empty(&e.path());
        }
    }
    let _ = std::fs::remove_dir(d); // refuses a folder that holds something
}

// ---------------------------------------------------------------- the brain's own, and the routes

/// Both sides of file sending, as the brain holds them.
pub struct MeshFiles {
    pub inbox: Arc<Inbox>,
    pub outbox: Arc<Outbox>,
}

impl MeshFiles {
    pub fn new(side: Side) -> MeshFiles {
        let side = Arc::new(side);
        MeshFiles { inbox: Arc::new(Inbox::new(side.clone())), outbox: Arc::new(Outbox::new(side)) }
    }
}

impl Brain {
    /// Sending files and models between Mesh devices, made on first use.
    pub fn mesh_files(&self) -> Arc<MeshFiles> {
        self.mesh_files.get_or_init(|| Arc::new(MeshFiles::new(side_of(self)))).clone()
    }
}

fn side_of(b: &Brain) -> Side {
    let cfg = b.cfg();
    // The brain holds this and this holds a twin of the brain, for as long as the app runs.
    let me = Arc::new(b.twin());
    let desk = b.desk().clone();
    let (a, n, w, c, o) = (me.clone(), me.clone(), me.clone(), me.clone(), me.clone());
    let disk = b.machine.disk_free;
    Side {
        link: b.mesh_link(),
        data_dir: PathBuf::from(str_of(&cfg, "dataDir")),
        folder: crate::models::agent_dir(&cfg).join(FOLDER),
        models_dir: crate::models::models_dir(&cfg),
        cfg: Box::new(move || me.cfg()),
        broadcast: Box::new(move |v| desk.broadcast(v)),
        now: Box::new(|| js::now_ms() as i64),
        gaming: Box::new(move || crate::agent::live::gaming(&a.cfg())),
        wifi: Box::new(move |mine| crate::mesh_links::on_wifi(mine, &w.links())),
        free: Box::new(disk),
        catalog: Box::new(move || js::concat_list(get(&crate::catalog::current(&c.cfg()), "models"))),
        add_own: Box::new(move |name, gguf, mmproj| add_own(&o, name, &js::ps(gguf), mmproj)),
        my_name: Box::new(move || Some(str_of(&n.cfg(), "windowsName")).filter(|x| !x.is_empty()).unwrap_or_else(|| crate::mesh_pair::my_name(&n))),
        wait: Box::new(nap),
        hash: crate::hash::sha256_file,
        chunk: CHUNK,
        retries: RETRIES,
    }
}

fn add_own(b: &Brain, name: &str, gguf: &str, mmproj: &str) {
    let list = crate::config::clean_own_models(b.cfg().get("ownModels"));
    if list.iter().any(|o| str_of(o, "gguf").to_lowercase() == gguf.to_lowercase()) {
        return;
    }
    let mut all = list.clone();
    all.push(json!({ "id": crate::models::own_id(name, &list), "name": name, "gguf": gguf, "mmproj": mmproj }));
    let next = crate::config::clean_own_models(Some(&Value::Array(all)));
    if next.len() > list.len() {
        if let Err(e) = crate::config::Settings::open(&b.home, &b.machine).save(&json!({ "ownModels": next })) {
            crate::logbook::log(&b.cfg(), "mesh", &format!("{name} is here, but couldn't be put on the model list: {e}"));
        }
    }
}

/// copyableBrains: the installed models that can be copied, with their size. Not the meaning-search ones.
fn models_to_copy(b: &Brain) -> Vec<Value> {
    let l = crate::models::list(&b.cfg(), &b.machine);
    js::concat_list(get(&l, "models")).iter().filter(|m| m["status"]["state"] == "installed" && m["category"] != "embed" && !js::truthy(get(m, "into"))).filter_map(|m| {
        let files = located(m)?;
        let bytes: u64 = files.iter().filter_map(|f| size_of(&f.path)).sum();
        Some(json!({ "id": m["id"], "name": name_of(m), "bytes": bytes }))
    }).collect()
}

fn name_of(m: &Value) -> String {
    Some(str_of(m, "name")).filter(|n| !n.is_empty()).unwrap_or_else(|| str_of(m, "id"))
}

/// An installed model's files.
fn located(m: &Value) -> Option<Vec<Out>> {
    let at = &m["status"]["located"];
    let gguf = at["gguf"].as_str().filter(|g| !g.is_empty())?;
    Some(model_files(Path::new(gguf), at["mmproj"].as_str().filter(|x| !x.is_empty()).map(Path::new))).filter(|f| !f.is_empty())
}

const FROM_DEVICES: &str = "Only another of your Mesh devices can ask for this.";
const HERE_ONLY: &str = "Files and models can only be sent from this computer itself.";

fn plain(v: Option<&str>, n: usize) -> String {
    js::slice(v.unwrap_or(""), n)
}
fn body(c: &Call) -> Value {
    c.body.clone().filter(Value::is_object).unwrap_or_else(|| json!({}))
}
fn said(r: (u16, Value)) -> Reply {
    Reply::json(r.0, r.1)
}
fn did(r: Result<(), String>) -> Reply {
    match r {
        Ok(()) => Reply::ok(json!({ "ok": true })),
        Err(e) => Reply::json(400, json!({ "ok": false, "error": e })),
    }
}
/// Whole numbers only: "" and "1.5" are None.
fn whole(c: &Call, k: &str) -> Option<u64> {
    c.q(k).filter(|s| s.len() < 16).and_then(|s| s.parse().ok())
}

/// GET /api/bob-net/files/get, from the device that said Yes.
pub fn device_get(b: &Brain, c: &Call) -> Reply {
    if c.local {
        return Reply::err(403, FROM_DEVICES);
    }
    let out = b.mesh_files().outbox.clone();
    let n = whole(c, "n").map_or(usize::MAX, |n| n as usize);
    let p = match out.piece(&plain(c.q("id"), 80), &plain(c.q("token"), 80), n, whole(c, "at"), whole(c, "len").unwrap_or(0), &c.at) {
        Ok(p) => p,
        Err(no) => return said(no),
    };
    let len = p.len.to_string();
    Reply::stream_with_head(200, "application/octet-stream", &[("content-length", len.as_str()), ("cache-control", "no-store")], move |write| {
        let _ = out.write(p, &mut Pipe(write));
    })
}

/// A streamed answer as something to write into.
struct Pipe<'a>(crate::Write<'a>);

impl Write for Pipe<'_> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        if (self.0)(b.to_vec()) {
            Ok(b.len())
        } else {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// GET /api/bob-net/files/hash. Bob waits 15 seconds for an answer, so this says "still working it out" before that.
pub fn device_hash(b: &Brain, c: &Call) -> Reply {
    if c.local {
        return Reply::err(403, FROM_DEVICES);
    }
    let n = whole(c, "n").map_or(usize::MAX, |n| n as usize);
    said(b.mesh_files().outbox.hash_answer(&plain(c.q("id"), 80), &plain(c.q("token"), 80), n, Duration::from_secs(8)))
}

/// POST /api/bob-net/files/offer and offer-folder.
pub fn device_offer(b: &Brain, c: &Call) -> Reply {
    if c.local {
        return Reply::err(403, FROM_DEVICES);
    }
    said(b.mesh_files().inbox.receive(&body(c), &c.from, c.path.ends_with("-folder")))
}

/// POST /api/bob-net/files/said.
pub fn device_said(b: &Brain, c: &Call) -> Reply {
    if c.local {
        return Reply::err(403, FROM_DEVICES);
    }
    let v = body(c);
    said(b.mesh_files().outbox.said(&plain(v["id"].as_str(), 40), &plain(v["token"].as_str(), 80), &plain(v["what"].as_str(), 20)))
}

/// POST /api/bob-net/files/stop.
pub fn device_stop(b: &Brain, c: &Call) -> Reply {
    if c.local {
        return Reply::err(403, FROM_DEVICES);
    }
    let v = body(c);
    said(b.mesh_files().inbox.sender_stopped(&plain(v["id"].as_str(), 40), &plain(v["token"].as_str(), 80)))
}

/// GET /api/net-files: everything the Mesh screen shows about files and models. `door` is Lightsmith's own: whether the
/// other devices can reach this one at all.
pub fn window_view(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, HERE_ONLY);
    }
    let f = b.mesh_files();
    let bobs: Vec<Value> = b.mesh_link().devices().iter().map(|d| json!({ "name": d.name, "address": d.address })).collect();
    let last = f.outbox.last.lock().unwrap().clone();
    let cfg = b.cfg();
    let mut v = json!({ "on": on(&cfg), "door": is_true(js::at(&cfg, &["remote", "enabled"])), "bobs": bobs, "inbox": f.inbox.view(), "outbox": f.outbox.view(), "last": last, "folder": js::ps(&f.inbox.side.folder) });
    // Finding the models reads the drive, so a window that only follows a copy leaves them out.
    if c.q("models") != Some("0") {
        v["brains"] = json!(models_to_copy(b));
    }
    Reply::ok(v)
}

/// POST /api/net-files/pick: the system's own file or folder picker.
pub fn window_pick(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, HERE_ONLY);
    }
    let folder = body(c)["folder"] == true;
    let r = if folder { crate::window_routes::pick_folder(b, "send") } else { crate::own_models::pick_file("any", &b.machine.platform, &*b.outside) };
    Reply::ok(match r {
        Ok(p) => json!({ (if folder { "folder" } else { "file" }): p }),
        Err(e) => json!({ "error": e }),
    })
}

/// POST /api/net-files/send: { address, brain | folder | file, asFile }.
pub fn window_send(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, HERE_ONLY);
    }
    let v = body(c);
    match send_from(b, &v) {
        Ok((id, to, again)) => {
            let mut r = json!({ "ok": true, "id": id, "to": to });
            if again {
                r["again"] = json!(true);
            }
            Reply::ok(r)
        }
        Err(e) => Reply::json(400, json!({ "ok": false, "error": e })),
    }
}

fn send_from(b: &Brain, v: &Value) -> Result<(String, String, bool), String> {
    let out = b.mesh_files().outbox.clone();
    let address = plain(v["address"].as_str(), 300);
    let s = |k: &str| v[k].as_str().filter(|x| !x.is_empty() && js::len16(x) <= 2000);
    if let Some(id) = s("brain") {
        let cfg = b.cfg();
        let l = crate::models::list(&cfg, &b.machine);
        let m = js::concat_list(get(&l, "models")).into_iter().find(|m| m["id"] == id && m["status"]["state"] == "installed");
        let (m, mut files) = m.and_then(|m| located(&m).map(|f| (m, f))).ok_or("That model isn't on this computer.")?;
        // A catalogue file was checked when it was downloaded: its sha256 is known, so nobody waits for it.
        let cat = js::concat_list(get(&crate::catalog::current(&cfg), "models"));
        for f in &mut files {
            f.sha256 = size_of(&f.path).and_then(|n| catalog_home(&cat, &base(&f.path), n)).map(|h| h.2).unwrap_or_default();
        }
        return out.send(&address, "brain", &name_of(&m), &files);
    }
    // A folder typed where a file was asked for is a folder all the same.
    if let Some(dir) = s("folder").or_else(|| s("file").filter(|f| js::is_abs(f) && Path::new(f).is_dir())) {
        if !js::is_abs(dir) {
            return Err("Pick a folder first.".into());
        }
        let dir = Path::new(dir);
        let inside = folder_files(dir, MAX_FOLDER_FILES);
        if inside.too_many {
            return Err(format!("That folder has more than {MAX_FOLDER_FILES} files. Zip it first and send the zip."));
        }
        if inside.files.is_empty() {
            return Err("That folder has no files in it to send.".into());
        }
        let files: Vec<Out> = inside.files.into_iter().map(|(path, rel)| Out { path, rel, ..Out::default() }).collect();
        return out.send(&address, "folder", &base(dir), &files);
    }
    let file = s("file").filter(|f| js::is_abs(f)).ok_or("Pick a file first.")?;
    // A .gguf goes as a model (with its card and picture reader) unless asked otherwise, so it lands with the others.
    if is_gguf(file) && v["asFile"] != true {
        let own = crate::config::clean_own_models(b.cfg().get("ownModels")).into_iter().find(|o| str_of(o, "gguf").to_lowercase() == file.to_lowercase()).unwrap_or(Value::Null);
        let name = base(Path::new(file));
        let title = own["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&name[..name.len() - 5]);
        let mm = own["mmproj"].as_str().filter(|m| !m.is_empty()).map(Path::new);
        return out.send(&address, "brain", title, &model_files(Path::new(file), mm));
    }
    out.send(&address, "file", "", &[Out { path: file.into(), ..Out::default() }])
}

/// POST /api/net-files/answer, stop, resume and forget: { id }, with yes or side ("out" for one being sent).
pub fn window_act(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, HERE_ONLY);
    }
    let v = body(c);
    let id = plain(v["id"].as_str(), 40);
    let f = b.mesh_files();
    match c.path.rsplit('/').next().unwrap_or("") {
        // Always 200: the card shows the words, as Bob's does.
        "answer" => {
            let mut r = did(f.inbox.answer(&id, v["yes"] == true));
            r.status = 200;
            r
        }
        "resume" => did(f.inbox.resume(&id)),
        "forget" => {
            f.inbox.forget(&id);
            did(Ok(()))
        }
        _ if v["side"] == "out" => did(f.outbox.stop(&id)),
        _ => did(f.inbox.stop(&id)),
    }
}

#[cfg(test)]
mod tests;
