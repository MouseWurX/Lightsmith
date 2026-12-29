// Models already on this computer's drives, linked into the models folder (Bob's model-find.js, Dec 14 2026).
//
// Nothing found is copied, moved or deleted. Each file gets a link in <models folder>/found/:
//   - a hard link when it is on the same drive (deleting the link never touches the file),
//   - else a file symbolic link (Windows allows it with Developer Mode on; Mac and Linux always),
//   - else no link: found/links.json remembers the file, and the model scan looks in its folder too.
// Folders are never linked: a file deleted through a folder link is the real file.
//
// How it looks: on Windows with voidtools Everything running and its es.exe command line there, one question to
// Everything's index. Otherwise a walk of every drive that skips system folders, code libraries and caches, with a time
// limit. Tests pass their own roots and programs, so the real drives are never read.
//
// POST /api/models/find-on-drives runs it from the Models page; `start` runs it once by itself, twenty seconds after
// the first start (no found/links.json yet), unless "findModelsAtStart" is false in config.json.

use crate::config::Machine;
use crate::js::{self, get};
use crate::models::models_dir;
use crate::outside::Outside;
use crate::engine::parts::{self, is_part};
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Raised when a look finds or links more than before, so a kept look from an older version is run again by itself.
/// 2: shared parts of split models, engines. 3: a catalogue model's missing part under another name.
/// 4: small first parts of split models.
const LOOK: u64 = 4;
const MIN_BYTES: u64 = 20_000_000;
const MAX_FILES: usize = 5000;
const MAX_DEPTH: u32 = 14;
const BUDGET: Duration = Duration::from_secs(5 * 60);
/// Folders never walked, compared in lower case: the system, the bins, code libraries, temporary files.
const SKIP_DIRS: &[&str] = &["windows", "$recycle.bin", "system volume information", "$windows.~bt", "$windows.~ws", "recovery", "perflogs", "node_modules", ".git", "__pycache__", "site-packages", "venv", ".venv", "temp", "tmp", "proc", "sys", "dev", "run", "snap"];
/// The dot folders that hold models: LM Studio's, Hugging Face's and Ollama's.
const DOT_OK: &[&str] = &[".lmstudio", ".cache", ".ollama"];

pub fn found_dir(cfg: &Value) -> PathBuf {
    models_dir(cfg).join("found")
}

/// found/links.json: the last look, or None before the first.
pub fn read_links(cfg: &Value) -> Option<Value> {
    js::read_json(&found_dir(cfg).join("links.json")).filter(|v| v.get("links").is_some_and(Value::is_array))
}

fn current(look: &Value) -> bool {
    look["look"].as_u64().unwrap_or(0) >= LOOK
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The folders of files that couldn't be linked: the model scan walks them too.
pub fn found_places(cfg: &Value) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for l in read_links(cfg).iter().flat_map(|v| v["links"].as_array().into_iter().flatten()).filter(|l| text(l, "how") == "place") {
        if let Some(d) = Path::new(text(l, "from")).parent().filter(|d| !d.as_os_str().is_empty()) {
            if !out.iter().any(|x| x == d) {
                out.push(d.to_path_buf());
            }
        }
    }
    out
}

fn is_model(name: &str) -> bool {
    let n = name.to_lowercase();
    n.ends_with(".gguf") || n.ends_with(".safetensors")
}

/// The tops of this computer's drives: C to Z on Windows, / elsewhere.
pub fn drive_roots(m: &Machine) -> Vec<PathBuf> {
    if m.platform != "win32" {
        return vec![PathBuf::from("/")];
    }
    ('C'..='Z').map(|c| PathBuf::from(format!("{c}:\\"))).filter(|p| p.is_dir()).collect()
}

/// Where Everything's command line may be.
const ES: [&str; 3] = ["es.exe", "C:\\Program Files\\Everything\\es.exe", "C:\\Program Files (x86)\\Everything\\es.exe"];

/// Everything's es.exe: every .gguf and .safetensors over 20 MB from its index. None when it isn't there or
/// Everything isn't running (es.exe fails then).
pub fn ask_everything(m: &Machine, o: &dyn Outside) -> Option<Vec<PathBuf>> {
    if m.platform != "win32" {
        return None;
    }
    let args: Vec<String> = ["-n", "20000", "ext:gguf;safetensors", "size:>20mb"].iter().map(|s| s.to_string()).collect();
    ES.iter()
        .find_map(|es| o.run(es, &args, Duration::from_secs(60)))
        .map(|out| out.lines().map(str::trim).filter(|l| is_model(l)).map(PathBuf::from).collect())
}

/// Everything's list of installed Lamplights (their notes), for `adopt_engine`; empty without it.
fn everything_engines(m: &Machine, o: &dyn Outside) -> Vec<PathBuf> {
    if m.platform != "win32" {
        return Vec::new();
    }
    let args: Vec<String> = ["-n", "50", ENGINE_NOTE].iter().map(|s| s.to_string()).collect();
    ES.iter().find_map(|es| o.run(es, &args, Duration::from_secs(60))).map(|out| out.lines().map(|l| PathBuf::from(l.trim())).filter(|p| p.file_name().is_some_and(|n| n == ENGINE_NOTE)).collect()).unwrap_or_default()
}

/// Whether a path is a folder or inside it, compared as Windows does (case left out).
fn under(p: &Path, dir: &Path) -> bool {
    let low = |p: &Path| PathBuf::from(js::ps(&js::resolve(p)).to_lowercase());
    low(p).starts_with(low(dir))
}

/// Walks the roots for model files over 20 MB, never into `mine`. True with the list when it stopped early: past
/// `budget`, too many files, or `stop`.
pub fn walk_drives(roots: &[PathBuf], mine: &Path, budget: Duration, stop: &dyn Fn() -> bool) -> (Vec<PathBuf>, bool) {
    let end = Instant::now() + budget;
    let mut files = Vec::new();
    let mut todo: Vec<(PathBuf, u32)> = roots.iter().rev().map(|r| (r.clone(), 0)).collect();
    while let Some((dir, depth)) = todo.pop() {
        if Instant::now() >= end || files.len() >= MAX_FILES || stop() {
            return (files, true);
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let Ok(t) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            let p = dir.join(e.file_name());
            // A link to a folder is not a folder here, so it is never followed: no loops, no drive walked twice.
            if t.is_dir() {
                let low = name.to_lowercase();
                let skip = SKIP_DIRS.contains(&low.as_str()) || (low.starts_with('.') && !DOT_OK.contains(&low.as_str())) || under(&p, mine);
                if !skip && depth < MAX_DEPTH {
                    todo.push((p, depth + 1));
                }
            } else if name == ENGINE_NOTE || is_model(&name) && big_enough(&p) {
                files.push(p);
            }
        }
    }
    (files, false)
}

/// Which file this is: its drive, its number there and its size. Two names with the same answer are one file.
type FileId = (u64, u64, u64);

#[cfg(unix)]
fn file_id(p: &Path) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).ok().map(|m| (m.dev(), m.ino(), m.len()))
}

#[cfg(windows)]
fn file_id(p: &Path) -> Option<FileId> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION};
    let f = std::fs::File::open(p).ok()?;
    let mut i: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // Safe: the handle is open for the whole call and `i` is a plain record the call fills in.
    if unsafe { GetFileInformationByHandle(f.as_raw_handle() as _, &mut i) } == 0 {
        return None;
    }
    let two = |hi: u32, lo: u32| (u64::from(hi) << 32) | u64::from(lo);
    Some((u64::from(i.dwVolumeSerialNumber), two(i.nFileIndexHigh, i.nFileIndexLow), two(i.nFileSizeHigh, i.nFileSizeLow)))
}

fn soft_link(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    return std::os::windows::fs::symlink_file(from, to);
    #[cfg(not(windows))]
    return std::os::unix::fs::symlink(from, to);
}

type Linker = fn(&Path, &Path) -> std::io::Result<()>;

/// The two ways to link, so a test can refuse one as another drive or Windows does.
pub struct Links {
    pub hard: Linker,
    pub soft: Linker,
}

pub const LINKS: Links = Links { hard: |a, b| std::fs::hard_link(a, b), soft: soft_link };

/// Whether a file is large enough to be a model, or a small part of one that is.
fn big_enough(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && (m.len() >= MIN_BYTES || parts::large(p, MIN_BYTES)))
}

/// Whether a link's name is free. A link whose file was deleted would hold its name for good, so it is taken away: only
/// the link, and only when its file is certainly not there.
fn name_free(link: &Path) -> bool {
    let Ok(l) = link.symlink_metadata() else { return true };
    let gone = l.is_symlink() && std::fs::metadata(link).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    gone && std::fs::remove_file(link).is_ok()
}

/// Links the files into `into`, one line each: { from, link, how } with how "hard", "symlink", "already", "place" (read
/// where it is) or "name-taken" (another file has that name; it is left alone).
pub fn link_files(files: &[PathBuf], into: &Path, mine: &Path, with: &Links) -> Vec<Value> {
    let _ = std::fs::create_dir_all(into);
    let mut out = Vec::new();
    // One file with several names is linked once, except a part of a split model: builds that share a part each keep it
    // under their own name, and the engine opens it by that name.
    let mut seen: HashSet<(FileId, String)> = HashSet::new();
    for f in files {
        let from = js::resolve(f);
        if under(&from, mine) {
            continue;
        }
        let Some(id) = file_id(&from) else { continue };
        let Some(name) = from.file_name() else { continue };
        let low = name.to_string_lossy().to_lowercase();
        if !seen.insert((id, if is_part(&low) { low } else { String::new() })) {
            continue;
        }
        let link = into.join(name);
        // Hugging Face's cache lists its files as links with a relative target: the file itself is linked, or the new
        // link would point nowhere.
        let real = if from.is_symlink() { std::fs::canonicalize(&from).unwrap_or_else(|_| from.clone()) } else { from.clone() };
        let how = if !name_free(&link) {
            if file_id(&link) == Some(id) { "already" } else { "name-taken" }
        } else if (with.hard)(&real, &link).is_ok() {
            "hard"
        } else if (with.soft)(&real, &link).is_ok() {
            "symlink"
        } else {
            "place"
        };
        out.push(json!({ "from": js::ps(&from), "link": if how == "place" { String::new() } else { js::ps(&link) }, "how": how }));
    }
    out
}

/// One look, kept in found/links.json.
pub fn find_and_link(cfg: &Value, listed: Option<Vec<PathBuf>>, roots: &[PathBuf], budget: Duration, stop: &dyn Fn() -> bool) -> Value {
    let started = js::iso_time(js::now_ms());
    let (into, mine) = (found_dir(cfg), models_dir(cfg));
    let (files, via, cut) = match listed.filter(|l| !l.is_empty()) {
        Some(l) => (l.into_iter().filter(|p| big_enough(p)).collect(), "everything", false),
        None => {
            let (files, cut) = walk_drives(roots, &mine, budget, stop);
            (files, "walk", cut)
        }
    };
    let (engines, files): (Vec<PathBuf>, Vec<PathBuf>) = files.into_iter().partition(|p| p.file_name().is_some_and(|n| n == ENGINE_NOTE));
    let links = link_files(&files, &into, &mine, &LINKS);
    let done = json!({ "look": LOOK, "at": js::iso_time(js::now_ms()), "started": started, "via": via, "cut": cut, "found": files.len(), "links": links, "engines": engines.iter().map(|p| js::ps(p)).collect::<Vec<_>>() });
    let _ = crate::saving::save_file(&into.join("links.json"), &crate::saving::spaced(&done, 1));
    done
}

/// What a look found, in words.
pub fn summary(r: &Value) -> String {
    let n = |how: &str| r["links"].as_array().into_iter().flatten().filter(|l| text(l, "how") == how).count();
    let found = r["found"].as_u64().unwrap_or(0);
    let mut bits = vec![format!("Found {found} model file{} on your drives{}.", if found == 1 { "" } else { "s" }, if text(r, "via") == "everything" { " (from Everything's index)" } else { "" })];
    let linked = n("hard") + n("symlink");
    if linked > 0 {
        bits.push(format!("Linked {linked} into the models folder (nothing copied)."));
    }
    match n("already") {
        0 => {}
        1 => bits.push("1 was linked already.".into()),
        k => bits.push(format!("{k} were linked already.")),
    }
    match n("place") {
        0 => {}
        1 => bits.push("1 couldn't be linked, so it is read where it is.".into()),
        k => bits.push(format!("{k} couldn't be linked, so they are read where they are.")),
    }
    match n("name-taken") {
        0 => {}
        1 => bits.push("1 shares its name with another file and was left out.".into()),
        k => bits.push(format!("{k} share a name with another file and were left out.")),
    }
    if r["cut"] == json!(true) {
        bits.push("The search stopped at its limit. Find on my drives searches again.".into());
    }
    bits.join(" ")
}

/// Finishes catalogue models that are only partly here when the missing file is on this computer under another name (two
/// builds share their second part, and it was downloaded for one of them). Size alone is not proof, as altered builds
/// have the original's size, so the file is read and its SHA-256 compared with the catalogue's. Only files of exactly
/// the right size are read. Gives the names linked.
fn link_missing_parts(cfg: &Value, models: &[Value], stop: &dyn Fn() -> bool) -> Vec<String> {
    let scan = crate::models::found(cfg);
    let mut sums: HashMap<PathBuf, Option<String>> = HashMap::new();
    let mut out = Vec::new();
    for e in models {
        let have = crate::models::locate(cfg, &scan, e);
        let files = js::concat_list(get(e, "files"));
        if have.is_empty() || have.len() >= files.len() {
            continue;
        }
        for f in files.iter().filter(|f| !have.contains_key(text(f, "role"))) {
            let (Some(bytes), sum) = (f["bytes"].as_u64().filter(|b| *b >= MIN_BYTES), text(f, "sha256")) else { continue };
            let link = found_dir(cfg).join(crate::models::save_name_of(f));
            if sum.is_empty() || !name_free(&link) {
                continue;
            }
            let twin = scan["files"].as_array().into_iter().flatten().map(|x| PathBuf::from(text(x, "path"))).find(|p| {
                std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() == bytes) && sums.entry(p.clone()).or_insert_with(|| sha256_of(p, stop)).as_deref().is_some_and(|s| s.eq_ignore_ascii_case(sum))
            });
            let Some(twin) = twin else { continue };
            let real = std::fs::canonicalize(&twin).unwrap_or(twin);
            if (LINKS.hard)(&real, &link).is_ok() || (LINKS.soft)(&real, &link).is_ok() {
                out.push(crate::models::save_name_of(f));
            }
        }
    }
    out
}

/// A file's SHA-256, read in pieces; None when it can't be read or `stop` says so.
fn sha256_of(p: &Path, stop: &dyn Fn() -> bool) -> Option<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = crate::hash::Sha256::default();
    let mut buf = vec![0u8; 16 << 20];
    loop {
        if stop() {
            return None;
        }
        match f.read(&mut buf).ok()? {
            0 => return Some(h.hex()),
            n => h.update(&buf[..n]),
        }
    }
}

/// One look at a time. A second caller waits for the one running and gets its answer.
static LOOKING: Mutex<()> = Mutex::new(());
static LOOKS: AtomicU64 = AtomicU64::new(0);

fn look(b: &Brain) -> Value {
    let before = LOOKS.load(Ordering::SeqCst);
    let _one = LOOKING.lock().unwrap_or_else(|e| e.into_inner());
    let cfg = b.cfg();
    if LOOKS.load(Ordering::SeqCst) != before {
        if let Some(r) = read_links(&cfg) {
            return r;
        }
    }
    let r = find_and_link(&cfg, ask_everything(&b.machine, b.outside.as_ref()), &drive_roots(&b.machine), BUDGET, &|| b.loops.quitting());
    LOOKS.fetch_add(1, Ordering::SeqCst);
    let mut notes: Vec<PathBuf> = r["engines"].as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect();
    if text(&r, "via") == "everything" {
        notes.extend(everything_engines(&b.machine, b.outside.as_ref()));
    }
    if adopt_engine(&cfg, &b.machine, &notes) {
        crate::logbook::log(&cfg, "engines", "Lamplight was already on this computer and was copied into this home.");
    }
    crate::models::rescan(&cfg);
    let parts = link_missing_parts(&cfg, crate::catalog::current(&cfg)["models"].as_array().map_or(&[], Vec::as_slice), &|| b.loops.quitting());
    if !parts.is_empty() {
        crate::models::rescan(&cfg);
        crate::logbook::log(&cfg, "models", &format!("Already here under another name, now linked: {}.", parts.join(", ")));
    }
    crate::logbook::log(&cfg, "models", &summary(&r));
    r
}

/// POST /api/models/find-on-drives: { found, text }. Answers when the look is done.
pub fn post(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Models can only be searched for on this computer itself.");
    }
    let cfg = b.cfg();
    // First-run setup takes a finished look as it is; a look by an older version is run again.
    let once = c.body.as_ref().is_some_and(|v| v["once"] == json!(true));
    let r = read_links(&cfg).filter(|l| once && current(l) && l["cut"] != json!(true)).unwrap_or_else(|| look(b));
    Reply::ok(json!({ "found": r["found"], "text": summary(&r), "left": left_gb(&cfg) }))
}

/// Per catalogue model that is only partly here, the GB its other files still take (first-run setup's totals).
fn left_gb(cfg: &Value) -> Value {
    let scan = crate::models::found(cfg);
    let mut out = serde_json::Map::new();
    for e in crate::catalog::current(cfg)["models"].as_array().into_iter().flatten() {
        let have = crate::models::locate(cfg, &scan, e);
        let files = js::concat_list(get(e, "files"));
        if have.is_empty() || have.len() >= files.len() {
            continue;
        }
        let left: f64 = files.iter().filter(|f| !have.contains_key(text(f, "role"))).map(|f| f["bytes"].as_f64().unwrap_or(0.0)).sum();
        out.insert(text(e, "id").into(), json!(left / 1e9));
    }
    Value::Object(out)
}

/// The note Lightsmith and Bob leave beside an installed Lamplight.
const ENGINE_NOTE: &str = "bob-brainengine.json";

/// An installed Lamplight elsewhere on the drives (another home's), copied into this home when it has none, so it isn't
/// downloaded again. The newest is taken, when it is at least the version this Lightsmith names; a kept previous version or a half-finished update is not. The one found is
/// only read. True when one was put in.
pub fn adopt_engine(cfg: &Value, m: &Machine, notes: &[PathBuf]) -> bool {
    let Some(e) = crate::setup::engines_for(m).into_iter().find(|e| text(e, "id") == "brainengine") else { return false };
    let home = PathBuf::from(text(cfg, "agentDir"));
    let to = home.join(text(&e, "dir"));
    if text(cfg, "agentDir").is_empty() || to.exists() {
        return false;
    }
    // An older one than this Lightsmith names lacks what its models need: that one is downloaded instead.
    let oldest = crate::releases::brain_engine_pin(m).map_or(0, |(tag, _)| crate::engine::args::be_number(&tag));
    let number = |dir: &Path| js::read_json(&dir.join(ENGINE_NOTE)).map_or(0, |n| crate::engine::args::be_number(text(&n, "version")));
    let best = notes
        .iter()
        .filter_map(|n| n.parent())
        .filter(|d| !d.extension().is_some_and(|x| ["previous", "incomplete", "copying"].iter().any(|k| x == *k)))
        .filter(|d| ["", "bin", "Release"].iter().any(|s| d.join(s).join(text(&e, "exe")).is_file()))
        .map(|d| (number(d), d))
        .filter(|(n, _)| *n > 0 && *n >= oldest)
        .max_by_key(|(n, _)| *n);
    let Some((_, from)) = best else { return false };
    // Copied under another name first, so a copy cut short is never taken for an engine.
    let part = home.join(format!("{}.copying", text(&e, "dir")));
    let _ = std::fs::remove_dir_all(&part);
    let ok = copy_dir(from, &part).and_then(|_| std::fs::rename(&part, &to)).is_ok();
    if !ok {
        let _ = std::fs::remove_dir_all(&part);
    }
    ok
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let (t, dest) = (e.file_type()?, to.join(e.file_name()));
        if t.is_dir() {
            copy_dir(&e.path(), &dest)?;
        } else {
            std::fs::copy(e.path(), dest)?;
        }
    }
    Ok(())
}

/// Whether the first look runs by itself: no look yet (or only one by an older version), not switched off, and never in a test or a temporary home.
pub fn first_look_due(b: &Brain, cfg: &Value) -> bool {
    !crate::models::trial_home(b, cfg) && get(cfg, "findModelsAtStart") != Some(&json!(false)) && !read_links(cfg).is_some_and(|l| current(&l))
}

/// The first look, in the background. A look cut short because Lightsmith closed runs again at the next start.
pub fn first_look(b: &Brain) {
    if !first_look_due(b, &b.cfg()) {
        return;
    }
    look(b);
    if b.loops.quitting() {
        let _ = std::fs::remove_file(found_dir(&b.cfg()).join("links.json"));
    } else if let Some(d) = b.agent.get() {
        // The Models page reads its lists again.
        d.broadcast(json!({ "type": "settings-changed" }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outside::WebReply;

    struct Tmp(PathBuf);
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn tmp(tag: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("ls-find-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Tmp(js::resolve(&d))
    }

    /// A sparse file of so many megabytes.
    fn big(p: &Path, mb: u64) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        crate::engine::gguf::stretch(&std::fs::File::create(p).unwrap(), mb * 1_000_000).unwrap();
    }

    fn cfg(root: &Path) -> Value {
        json!({ "bobModelsDir": js::ps(&root.join("home/models/bob")), "agentDir": js::ps(&root.join("home")) })
    }

    fn how(r: &Value, name: &str) -> String {
        r["links"].as_array().unwrap().iter().find(|l| text(l, "from").ends_with(name)).map(|l| text(l, "how").to_string()).unwrap_or_default()
    }

    /// Bob's run-model-find-test.js: what the walk finds and skips, the links it makes, and a second look.
    #[test]
    fn the_drives_are_walked_and_linked_without_copying() {
        let t = tmp("walk");
        let drive = t.0.join("drive");
        for (p, mb) in [("Models/qwen4.gguf", 21), ("Models/flux.safetensors", 21), ("Models/tiny.gguf", 1), ("Models/half.gguf.part", 21), ("Windows/sys.gguf", 21), ("proj/node_modules/x.gguf", 21), (".secret/hidden.gguf", 21), (".lmstudio/models/a/lm.gguf", 21), ("home/models/bob/chat/mine.gguf", 21)] {
            big(&drive.join(p), mb);
        }
        let c = cfg(&drive);
        let r = find_and_link(&c, None, &[drive.clone()], BUDGET, &|| false);
        assert_eq!((r["found"].clone(), text(&r, "via"), r["cut"].clone()), (json!(3), "walk", json!(false)));
        for n in ["qwen4.gguf", "flux.safetensors", "lm.gguf"] {
            assert_eq!(how(&r, n), "hard", "{n}");
        }
        assert_eq!(summary(&r), "Found 3 model files on your drives. Linked 3 into the models folder (nothing copied).");
        let link = found_dir(&c).join("qwen4.gguf");
        assert_eq!(file_id(&link), file_id(&drive.join("Models/qwen4.gguf")), "the same file");
        // Deleting the link leaves the file; the next look links it again and leaves the rest.
        std::fs::remove_file(&link).unwrap();
        assert!(drive.join("Models/qwen4.gguf").exists());
        let r = find_and_link(&c, None, &[drive.clone()], BUDGET, &|| false);
        assert_eq!((how(&r, "qwen4.gguf").as_str(), how(&r, "lm.gguf").as_str()), ("hard", "already"));
        assert_eq!(read_links(&c), Some(r));
        // Past its time, or told to stop, it says it was cut short.
        assert!(walk_drives(&[drive.clone()], &models_dir(&c), Duration::ZERO, &|| false).1);
        let cut = find_and_link(&c, None, &[drive], BUDGET, &|| true);
        assert_eq!(summary(&cut), "Found 0 model files on your drives. The search stopped at its limit. Find on my drives searches again.");
    }

    #[test]
    fn a_file_that_cannot_be_linked_is_read_where_it_is() {
        let t = tmp("links");
        let c = cfg(&t.0);
        let (into, mine) = (found_dir(&c), models_dir(&c));
        let no: Linker = |_, _| Err(std::io::ErrorKind::PermissionDenied.into());
        let far = t.0.join("other").join("far.gguf");
        big(&far, 21);
        #[cfg(unix)]
        {
            let r = link_files(&[far.clone()], &into, &mine, &Links { hard: no, soft: LINKS.soft });
            assert_eq!(r[0]["how"], "symlink");
            // The model scan counts a file link like the file.
            assert!(crate::models::scan(&c).iter().any(|f| text(f, "name") == "far.gguf"));
            // Its file deleted, the dead link gives its name to another file; a link that works keeps it.
            let other = t.0.join("another").join("far.gguf");
            big(&other, 22);
            assert_eq!(link_files(&[other.clone()], &into, &mine, &LINKS)[0]["how"], "name-taken");
            std::fs::remove_file(&far).unwrap();
            assert_eq!(link_files(&[other.clone()], &into, &mine, &LINKS)[0]["how"], "hard");
            assert_eq!(std::fs::metadata(into.join("far.gguf")).unwrap().len(), 22_000_000);
            big(&far, 21);
            std::fs::remove_file(into.join("far.gguf")).unwrap();
            // A relative link, as Hugging Face's cache keeps them: its file is linked, not the link.
            big(&t.0.join("hub/blobs/abc"), 21);
            std::fs::create_dir_all(t.0.join("hub/snapshots")).unwrap();
            std::os::unix::fs::symlink("../blobs/abc", t.0.join("hub/snapshots/hf.gguf")).unwrap();
            assert_eq!(link_files(&[t.0.join("hub/snapshots/hf.gguf")], &into, &mine, &LINKS)[0]["how"], "hard");
            assert_eq!(std::fs::metadata(into.join("hf.gguf")).unwrap().len(), 21_000_000);
        }
        let r = link_files(&[far.clone()], &into, &mine, &Links { hard: no, soft: no });
        assert_eq!((r[0]["how"].clone(), r[0]["link"].clone()), (json!("place"), json!("")));
        assert!(!into.join("far.gguf").exists());
        std::fs::write(into.join("links.json"), json!({ "found": 1, "links": r }).to_string()).unwrap();
        assert_eq!(found_places(&c), vec![t.0.join("other")]);
        assert!(crate::models::scan(&c).iter().any(|f| text(f, "path") == js::ps(&far)), "its folder is scanned");
        // Another file already has the name: left alone.
        big(&into.join("far.gguf"), 22);
        assert_eq!(link_files(&[far], &into, &mine, &LINKS)[0]["how"], "name-taken");
        assert_eq!(std::fs::metadata(into.join("far.gguf")).unwrap().len(), 22_000_000);
    }

    #[test]
    fn a_small_first_part_is_found_with_the_rest() {
        let t = tmp("find-first");
        big(&t.0.join("M-00002-of-00002.gguf"), 21);
        std::fs::write(t.0.join("M-00001-of-00002.gguf"), "small").unwrap();
        std::fs::write(t.0.join("small.gguf"), "small").unwrap();
        std::fs::write(t.0.join("S-00001-of-00002.gguf"), "small").unwrap();
        let (files, _) = walk_drives(&[t.0.clone()], &t.0.join("mine"), Duration::from_secs(9), &|| false);
        assert_eq!(files.len(), 2, "{files:?}");
    }

    /// Two builds of a model share their second part (one file, a name in each folder): each gets its own link.
    #[test]
    fn a_shared_part_is_linked_under_every_name() {
        let t = tmp("parts");
        let c = cfg(&t.0);
        let d = t.0.join("drive");
        big(&d.join("a/M-A-00002-of-00002.gguf"), 21);
        std::fs::create_dir_all(d.join("b")).unwrap();
        std::fs::hard_link(d.join("a/M-A-00002-of-00002.gguf"), d.join("b/M-B-00002-of-00002.gguf")).unwrap();
        big(&d.join("a/whole.gguf"), 21);
        std::fs::hard_link(d.join("a/whole.gguf"), d.join("b/whole-again.gguf")).unwrap();
        let r = find_and_link(&c, None, &[d], BUDGET, &|| false);
        let into = found_dir(&c);
        assert!(into.join("M-A-00002-of-00002.gguf").exists() && into.join("M-B-00002-of-00002.gguf").exists());
        assert!(current(&r) && !current(&json!({ "links": [] })), "an older version's look is run again");
        assert_eq!(r["links"].as_array().unwrap().len(), 3, "a whole model with two names is linked once");
    }

    /// A catalogue model's missing part is found under another name by its checksum, never by its size alone.
    #[test]
    fn a_missing_part_under_another_name_is_linked_by_its_checksum() {
        let t = tmp("twin");
        let mut c = cfg(&t.0);
        c["dataDir"] = json!(js::ps(&t.0));
        let d = t.0.join("drive");
        big(&d.join("A-00001-of-00002.gguf"), 21);
        big(&d.join("Other-00002-of-00002.gguf"), 22);
        find_and_link(&c, None, &[d.clone()], BUDGET, &|| false);
        crate::models::rescan(&c);
        let model = |sum: &str| json!({ "id": "a", "category": "chat", "files": [
            { "role": "main", "saveAs": "A-00001-of-00002.gguf", "bytes": 21_000_000 },
            { "role": "part2", "saveAs": "A-00002-of-00002.gguf", "bytes": 22_000_000, "sha256": sum }
        ] });
        let sum = sha256_of(&d.join("Other-00002-of-00002.gguf"), &|| false).unwrap();
        let link = found_dir(&c).join("A-00002-of-00002.gguf");
        assert!(link_missing_parts(&c, &[model(&"0".repeat(64))], &|| false).is_empty() && !link.exists(), "same size, other file");
        assert_eq!(link_missing_parts(&c, &[model(&sum)], &|| false), ["A-00002-of-00002.gguf"]);
        assert_eq!(file_id(&link), file_id(&d.join("Other-00002-of-00002.gguf")));
        crate::models::rescan(&c);
        assert_eq!(crate::models::locate(&c, &crate::models::found(&c), &model(&sum)).len(), 2, "the model is complete");
    }

    /// A Lamplight in another home is copied in once; a kept previous version is not taken, nor one over an engine here.
    #[test]
    fn an_engine_in_another_home_is_used() {
        let t = tmp("engine");
        let drive = t.0.join("drive");
        let mut m = Machine::test();
        m.platform = "win32".into();
        m.arch = "x64".into();
        for (d, v) in [("Old/brain-engine", "brain-engine-30b12359"), ("Bob/brain-engine", "lamplight-951b12359"), ("Bob/brain-engine.previous", "lamplight-960b12359")] {
            std::fs::create_dir_all(drive.join(d).join("lib")).unwrap();
            std::fs::write(drive.join(d).join("llama-server.exe"), v).unwrap();
            std::fs::write(drive.join(d).join("lib/x.dll"), "x").unwrap();
            std::fs::write(drive.join(d).join(ENGINE_NOTE), json!({ "version": v }).to_string()).unwrap();
        }
        let c = cfg(&t.0);
        let r = find_and_link(&c, None, &[drive.clone()], BUDGET, &|| false);
        assert_eq!(r["found"], 0, "an engine is not a model");
        let notes: Vec<PathBuf> = r["engines"].as_array().unwrap().iter().map(|p| PathBuf::from(p.as_str().unwrap())).collect();
        assert_eq!(notes.len(), 3);
        let old: Vec<PathBuf> = notes.iter().filter(|n| n.to_string_lossy().contains("Old")).cloned().collect();
        assert!(!adopt_engine(&c, &m, &old), "too old for the models of today");
        assert!(adopt_engine(&c, &m, &notes));
        let to = t.0.join("home/brain-engine");
        assert_eq!(std::fs::read_to_string(to.join("llama-server.exe")).unwrap(), "lamplight-951b12359");
        assert!(to.join("lib/x.dll").exists() && drive.join("Bob/brain-engine/llama-server.exe").exists());
        assert!(!adopt_engine(&c, &m, &notes), "one is here now");
    }

    struct Es(Option<&'static str>);
    impl Outside for Es {
        fn run(&self, _f: &str, a: &[String], _t: Duration) -> Option<String> {
            assert!(a.iter().any(|x| x == "ext:gguf;safetensors") && a.iter().any(|x| x == "size:>20mb"));
            self.0.map(String::from)
        }
        fn get(&self, _u: &str, _h: &[(String, String)]) -> Result<WebReply, String> {
            Err("no web here".into())
        }
    }

    #[test]
    fn everything_is_asked_on_windows_only() {
        let mut m = Machine::test();
        let listed = Some("C:\\M\\a.gguf\r\nC:\\M\\b.safetensors\r\nC:\\M\\c.txt\r\n");
        assert_eq!(ask_everything(&m, &Es(listed)), None);
        m.platform = "win32".into();
        assert_eq!(ask_everything(&m, &Es(None)), None, "no es.exe, or Everything isn't running");
        assert_eq!(ask_everything(&m, &Es(listed)), Some(vec![PathBuf::from("C:\\M\\a.gguf"), PathBuf::from("C:\\M\\b.safetensors")]));
    }
}
