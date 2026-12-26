// Installing, updating, going back and removing Bob's engines: src/engines.js installEngine, installOverlay, grab,
// fetchMissing, goBackEngine and removeEngine, with app-control.js tryEngine and its blocks file. Part of the cut-over
// groups "model-writes" (an engine on the download list: "engine:<id>", "engine:<id>@newest" for the newest build,
// "engine:<id>@missing" for the files a kept update lacks) and "engine-writes" (POST /api/engines/back, /remove).
//
// The steps are Node's: the release found on GitHub (releases.rs find_release: the pinned or tested release, or the
// newest of the last 15 with a build for this computer), its file downloaded into a side folder beside the engine and
// checked against GitHub's sha256 (or Bob's own pin), unpacked with tar (unzip for a .zip on Linux), the program moved
// up from a subfolder, a llama.cpp-family build checked for its library files (an update with parts missing is kept
// aside, so only those need fetching), tried once on Windows before it takes the old one's place, then swapped in with
// the old build kept for Go back, and its marker (bob-<id>.json) written.
//
// What goes outside: GitHub's release list through `Outside::get` (as GET /api/engines/latest asks it), the files
// through `Fetch` (curl for real; tests send them to a fake server on this computer), tar, unzip and the Windows trial
// through `Outside::start`. Downloads have a connect timeout and the two-minute quiet guard (hang-guard.js
// quietGuard), never a whole-request timeout. Pause and Cancel cut the request.
//
// Engines Bob installs his own way (installOpenscad, installLibreOffice) are below; the Python workshops set up after
// their download (audio tools, Kokoro, Chatterbox, the 3D workshop) are workshop.rs. On Linux without the unzip
// program, a .zip is unpacked by Bob's own unzip (zip.rs), as Node's zip.js does.

use crate::config::Machine;
use crate::js::{self, get, truthy};
use crate::outside::{Cut, Fetch, Outside};
use crate::releases;
use crate::shop::{self, Quiet};
use crate::{Brain, Call, Reply};
use serde_json::{json, Value};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// What one install needs from the shop: the settings, the computer, the ways out, the stop button and the progress.
pub struct Job<'a> {
    pub cfg: &'a Value,
    pub m: &'a Machine,
    pub outside: &'a dyn Outside,
    pub fetch: &'a dyn Fetch,
    pub cut: &'a Arc<Cut>,
    /// The download's progress (models.js pub): done, total, file, phase.
    pub pubv: &'a Arc<Mutex<Value>>,
    pub tick: &'a (dyn Fn() + Sync),
    /// Whether the graphics card is NVIDIA's (the CUDA builds).
    pub nvidia: bool,
    /// The pinned downloads the installers and set-ups use (releases::setup_pins, Bob's own; tests pass their own).
    pub pins: &'a Value,
}

/// Where a job stopped: Node's error message.
type Res<T> = Result<T, String>;

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

fn agent_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(cfg["agentDir"].as_str().unwrap_or(""))
}

/// `p` with `more` added to its last part (folder + '.new').
fn plus(p: &Path, more: &str) -> PathBuf {
    let mut o: OsString = p.as_os_str().to_owned();
    o.push(more);
    PathBuf::from(o)
}

fn now_iso() -> String {
    js::iso_time(js::now_ms())
}

/// The error code Node puts in its words ("EBUSY", "EPERM"...), or the message.
fn io_code(e: &std::io::Error) -> String {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::NotFound => "ENOENT".into(),
        K::PermissionDenied => "EPERM".into(),
        K::AlreadyExists => "EEXIST".into(),
        K::DirectoryNotEmpty => "ENOTEMPTY".into(),
        K::ResourceBusy => "EBUSY".into(),
        _ => e.to_string(),
    }
}

/// fs.rmSync(p, { recursive: true, force: true }).
fn rm(p: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(p) {
        Err(_) => Ok(()),
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(p),
        Ok(_) => std::fs::remove_file(p),
    }
}

/// fs.readdirSync: names sorted (Node's order is the file system's).
fn names(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(d).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.sort();
    v
}

/// The engine as this computer sees it (engineFor), or None.
pub fn engine(m: &Machine, id: &str) -> Option<Value> {
    releases::engine_for(m, id)
}

/// sharedDir: engines that share a folder (the uv-based ones) can't be swapped, gone back or removed on their own.
pub fn shared_dir(m: &Machine, e: &Value) -> bool {
    crate::setup::engines_for(m).iter().filter(|x| x["dir"] == e["dir"]).count() > 1
}

fn folder_of(cfg: &Value, e: &Value) -> PathBuf {
    agent_dir(cfg).join(s(e, "dir"))
}

/// previousDir: the build kept from before the last update, for Go back.
pub fn previous_dir(cfg: &Value, e: &Value) -> PathBuf {
    plus(&folder_of(cfg, e), ".previous")
}

/// incompleteDir: the kept, incomplete update.
pub fn incomplete_dir(cfg: &Value, e: &Value) -> PathBuf {
    plus(&folder_of(cfg, e), ".incomplete")
}

/// installedMarker: bob-<id>.json in the engine's folder (or another folder), or None.
pub fn installed_marker(e: &Value, folder: &Path) -> Option<Value> {
    let t = std::fs::read_to_string(folder.join(format!("bob-{}.json", s(e, "id")))).ok()?;
    serde_json::from_str::<Value>(&t).ok().filter(|v| truthy(Some(v)))
}

/// The marker's version, or null (installedMarker(...)?.version || null).
fn version_of(mark: Option<&Value>) -> Value {
    match mark.and_then(|m| get(m, "version")) {
        Some(v) if truthy(Some(v)) => v.clone(),
        _ => Value::Null,
    }
}

const BLOCKED_FILE: &str = "engine-blocked.json";

/// engineBlocked: the build Bob went back from (by himself, or by hand), when it is this engine's.
pub fn engine_blocked(cfg: &Value, id: Option<&str>) -> Option<Value> {
    let r: Value = serde_json::from_str(&std::fs::read_to_string(agent_dir(cfg).join(BLOCKED_FILE)).ok()?).ok()?;
    (truthy(Some(&r)) && truthy(get(&r, "engine")) && id.is_none_or(|i| r["engine"] == i)).then_some(r)
}

fn clear_engine_blocked(cfg: &Value) {
    let _ = rm(&agent_dir(cfg).join(BLOCKED_FILE));
}

// ---------------------------------------------------------------- app-control.js: builds Windows stopped

fn blocks_file(cfg: &Value) -> PathBuf {
    let d = cfg["agentDir"].as_str().filter(|d| !d.is_empty()).unwrap_or(".");
    Path::new(d).join("engine-blocks.json")
}

fn read_blocks(cfg: &Value) -> serde_json::Map<String, Value> {
    std::fs::read_to_string(blocks_file(cfg)).ok().and_then(|t| serde_json::from_str::<Value>(t.trim_start_matches('\u{feff}')).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

/// app-control.js wasBlocked: whether the trial before a swap found that Windows stops this build.
pub fn was_blocked(cfg: &Value, id: &str, version: &str, print: &str) -> bool {
    let all = read_blocks(cfg);
    let Some(b) = all.get(id).filter(|b| truthy(Some(b))) else { return false };
    let bp = b.get("print").filter(|p| truthy(Some(p)));
    if !print.is_empty() {
        if let Some(bp) = bp {
            return js::string(Some(bp)) == print;
        }
    }
    !version.is_empty() && b.get("version").and_then(Value::as_str) == Some(version)
}

fn note_blocked(cfg: &Value, id: &str, mark: &Value, why: &str) {
    let mut all = read_blocks(cfg);
    let field = |k: &str| if truthy(get(mark, k)) { mark[k].clone() } else { json!("") };
    all.insert(id.into(), json!({ "version": field("version"), "print": field("print"), "at": now_iso(), "why": why }));
    let f = blocks_file(cfg);
    if let Some(d) = f.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(&f, crate::saving::spaced(&Value::Object(all), 2));
}

fn clear_blocked(cfg: &Value, id: &str) {
    let mut all = read_blocks(cfg);
    if all.remove(id).is_none() {
        return;
    }
    let _ = std::fs::write(blocks_file(cfg), crate::saving::spaced(&Value::Object(all), 2));
}

/// signedPe: whether a Windows program file carries an Authenticode signature; None when it isn't one.
pub fn signed_pe(b: &[u8]) -> Option<bool> {
    let u16le = |at: usize| b.get(at..at + 2).map(|x| u16::from_le_bytes([x[0], x[1]]));
    let u32le = |at: usize| b.get(at..at + 4).map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]));
    if b.len() < 0x40 || u16le(0)? != 0x5a4d {
        return None;
    }
    let pe = u32le(0x3c)? as usize;
    if pe + 24 > b.len() || u32le(pe)? != 0x0000_4550 {
        return None;
    }
    let opt = pe + 24;
    let dirs = match u16le(opt)? {
        0x20b => opt + 112,
        0x10b => opt + 96,
        _ => return None,
    };
    let count = u32le(dirs - 4)?;
    if count < 5 || dirs + 5 * 8 > b.len() {
        return Some(false);
    }
    Some(u32le(dirs + 32)? > 0 && u32le(dirs + 36)? > 0)
}

/// The exit codes Windows gives a program whose library an app control policy stopped.
const BLOCK_EXIT: [u32; 8] = [0xC000_0428, 0xC000_0361, 0xC000_0362, 0xC000_0363, 0xC000_0364, 0xC000_0365, 0xC000_0366, 0xC000_0372];

/// countDevices: the graphics devices llama-server --list-devices names.
fn count_devices(out: &str) -> usize {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"(?i)^\s*(CUDA|Vulkan|ROCm|HIP|SYCL|Metal|MUSA|CANN|OpenCL)\d*\s*:").unwrap());
    out.split('\n').map(|l| l.trim_end_matches('\r')).filter(|l| re.is_match(l)).count()
}

/// runOnce: (ok, blocked, what it printed).
fn run_once(o: &dyn Outside, m: &Machine, exe: &Path, args: &[&str]) -> (bool, bool, String) {
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    let env = m.env.clone().into_iter().collect();
    match o.start(&js::ps(exe), &args, &env, &[], Duration::from_secs(30)) {
        Err(words) => (false, ["UNKNOWN", "EPERM", "EACCES"].iter().any(|c| words.ends_with(&format!(" {c}"))), String::new()),
        Ok(r) => {
            let out = format!("{}{}", String::from_utf8_lossy(&r.stdout), String::from_utf8_lossy(&r.stderr));
            let blocked = r.code.is_some_and(|c| BLOCK_EXIT.contains(&(c as u32)));
            (r.code == Some(0), blocked, out)
        }
    }
}

fn blocked_words(name: &str) -> String {
    format!("Windows stopped the new {name} before it could run. That's Smart App Control: it blocks program files Windows hasn't seen before unless they're signed, and this build isn't signed yet. I kept the {name} you have, so nothing changed. I won't fetch this build again by myself. Once a signed build is out, I'll get that one.")
}

fn lost_card_words(name: &str) -> String {
    format!("The new {name} ran, but it couldn't see your graphics card, and the one you have can. Windows has probably stopped its card library (Smart App Control blocks files it hasn't seen before unless they're signed). I kept the {name} you have, so nothing changed.")
}

/// tryEngine: a new llama.cpp-family build tried in its side folder before it takes the old one's place (Windows
/// only, and only a real Windows program). Err((why, words)) when Windows stops it or it lost the graphics card.
fn try_engine(o: &dyn Outside, m: &Machine, stage: &Path, e: &Value, old: Option<&Path>) -> Result<(), (&'static str, String)> {
    let exe_name = s(e, "exe");
    if m.platform != "win32" || !exe_name.eq_ignore_ascii_case("llama-server.exe") {
        return Ok(());
    }
    let exe = stage.join(&exe_name);
    if !exe.exists() {
        return Ok(());
    }
    let head = std::fs::File::open(&exe).ok().map(|mut f| {
        let mut b = vec![0u8; 4096];
        let n = f.read(&mut b).unwrap_or(0);
        b.truncate(n);
        b
    });
    if head.as_deref().and_then(signed_pe).is_none() {
        return Ok(());
    }
    let name = s(e, "name");
    let (_, blocked, now) = run_once(o, m, &exe, &["--list-devices"]);
    if blocked {
        return Err(("blocked", blocked_words(&name)));
    }
    if let Some(old) = old.filter(|d| d.join(&exe_name).exists()) {
        let (ok, _, was) = run_once(o, m, &old.join(&exe_name), &["--list-devices"]);
        if ok && count_devices(&was) > 0 && count_devices(&now) == 0 {
            return Err(("lost-card", lost_card_words(&name)));
        }
    }
    Ok(())
}

/// trialOrKeep: the trial passed (any earlier block of this engine is forgotten), or the side folder goes, the build
/// is remembered and the reason comes back.
fn trial_or_keep(job: &Job, e: &Value, stage: &Path, folder: &Path, mark: &Value) -> Res<()> {
    let id = s(e, "id");
    match try_engine(job.outside, job.m, stage, e, folder.exists().then_some(folder)) {
        Ok(()) => {
            clear_blocked(job.cfg, &id);
            Ok(())
        }
        Err((why, words)) => {
            let _ = rm(stage);
            note_blocked(job.cfg, &id, mark, why);
            Err(words)
        }
    }
}

// ---------------------------------------------------------------- folders

/// swapIn: the new build takes the engine's place in one step; the old one moves to <folder>.previous (unless
/// keep is false).
pub fn swap_in(folder: &Path, stage: &Path, keep: bool) -> std::io::Result<()> {
    let prev = plus(folder, ".previous");
    if folder.exists() {
        if keep {
            rm(&prev)?;
            std::fs::rename(folder, &prev)?;
        } else {
            rm(folder)?;
        }
    }
    if let Err(e) = std::fs::rename(stage, folder) {
        if keep && prev.exists() && !folder.exists() {
            let _ = std::fs::rename(&prev, folder);
        }
        return Err(e);
    }
    Ok(())
}

/// copyTree: one folder copied onto another, library links kept as they are; with overwrite false, what is there
/// already stays.
pub fn copy_tree(from: &Path, to: &Path, overwrite: bool) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for name in names(from) {
        let (a, b) = (from.join(&name), to.join(&name));
        let ty = std::fs::symlink_metadata(&a)?.file_type();
        let there = std::fs::symlink_metadata(&b).ok();
        if ty.is_dir() {
            if let Some(t) = &there {
                if !t.is_dir() {
                    if !overwrite {
                        continue;
                    }
                    std::fs::remove_file(&b)?;
                }
            }
            copy_tree(&a, &b, overwrite)?;
            continue;
        }
        if there.is_some() && !overwrite {
            continue;
        }
        if there.is_some() {
            rm(&b)?;
        }
        if ty.is_symlink() {
            let target = std::fs::read_link(&a)?;
            #[cfg(unix)]
            std::os::unix::fs::symlink(&target, &b)?;
            #[cfg(windows)]
            std::os::windows::fs::symlink_file(&target, &b)?;
        } else {
            std::fs::copy(&a, &b)?;
        }
    }
    Ok(())
}

/// flatten: some downloads put the programs in a subfolder (Release\, build/bin/); they move up next to each other.
fn flatten(folder: &Path, exe_names: &[String]) -> std::io::Result<()> {
    fn find(d: &Path, depth: u32, exe_names: &[String]) -> Option<PathBuf> {
        for n in names(d) {
            let p = d.join(&n);
            let ty = std::fs::symlink_metadata(&p).ok()?.file_type();
            if ty.is_file() && exe_names.contains(&n) {
                return Some(d.to_path_buf());
            }
            if ty.is_dir() && depth < 3 {
                if let Some(r) = find(&p, depth + 1, exe_names) {
                    return Some(r);
                }
            }
        }
        None
    }
    let Some(at) = find(folder, 0, exe_names) else { return Ok(()) };
    if at == folder {
        return Ok(());
    }
    for n in names(&at) {
        std::fs::rename(at.join(&n), folder.join(&n))?;
    }
    Ok(())
}

/// makeRunnable: off Windows, every program and library in the folder gets its "may run" bit.
fn make_runnable(folder: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        static LIB: OnceLock<regex::Regex> = OnceLock::new();
        let lib = LIB.get_or_init(|| regex::Regex::new(r"(?i)\.(dylib|so(\.\d+)*)$").unwrap());
        for n in names(folder) {
            let p = folder.join(&n);
            if !std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_file()) {
                continue;
            }
            // path.extname: the last dot that isn't one of the leading dots.
            let has_ext = n.rfind('.').is_some_and(|i| i > 0 && !n[..i].chars().all(|c| c == '.'));
            if has_ext && !lib.is_match(&n) && !n.contains(".so.") {
                continue;
            }
            let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755));
        }
    }
    #[cfg(not(unix))]
    let _ = folder;
}

/// liftLibraries: on Linux the CUDA runtime download may keep its libraries in a subfolder; they move up next to the
/// engine.
fn lift_libraries(folder: &Path) {
    static SO: OnceLock<regex::Regex> = OnceLock::new();
    let so = SO.get_or_init(|| regex::Regex::new(r"\.so(\.\d+)*$").unwrap());
    fn walk(d: &Path, depth: u32, folder: &Path, so: &regex::Regex) {
        for n in names(d) {
            let p = d.join(&n);
            let Ok(md) = std::fs::symlink_metadata(&p) else { continue };
            if md.is_dir() && depth < 3 {
                walk(&p, depth + 1, folder, so);
            } else if depth > 0 && so.is_match(&n) && !folder.join(&n).exists() {
                let _ = std::fs::rename(&p, folder.join(&n));
            }
        }
    }
    walk(folder, 0, folder, so);
}

/// dropVulkanOverCuda: Lamplight's own Vulkan files stay out over the CUDA download, its CUDA files over any other.
pub fn drop_vulkan_over_cuda(dir: &Path, base_name: &str) -> Vec<String> {
    let re = if base_name.to_ascii_lowercase().contains("cuda") {
        r"(?i)^(ggml-vulkan\.dll|libggml-vulkan\.so(\.\d+)*|lamplight-vulkan\.json)$"
    } else if !base_name.is_empty() {
        r"(?i)^(ggml-cuda.*\.dll|libggml-cuda.*\.so(\.\d+)*)$"
    } else {
        return vec![];
    };
    let re = regex::Regex::new(re).unwrap();
    let out: Vec<String> = names(dir).into_iter().filter(|n| re.is_match(n)).collect();
    for n in &out {
        let _ = rm(&dir.join(n));
    }
    out
}

const PARTS: [(&str, &str); 3] = [("exe", "the engine program (llama-server)"), ("llama", "the llama.cpp library files (ggml)"), ("runtime", "the CUDA runtime files")];

/// missingParts: what a llama.cpp-based engine's folder lacks ([] = complete); other engines aren't checked.
pub fn missing_parts(folder: &Path, e: &Value, os: &str) -> Vec<String> {
    let exe = s(e, "exe");
    if exe != "llama-server" && exe != "llama-server.exe" {
        return vec![];
    }
    let list = names(folder);
    let has = |re: &str| {
        let re = regex::Regex::new(re).unwrap();
        list.iter().any(|n| re.is_match(n))
    };
    let lib = match os {
        "win" => r"(?i)^ggml.*\.dll$",
        "mac" => r"^libggml.*\.dylib$",
        _ => r"^libggml.*\.so(\.\d+)*$",
    };
    let (cuda_lib, cudart) = if os == "win" { (r"(?i)^ggml-cuda.*\.dll$", r"(?i)^cudart64_.*\.dll$") } else { (r"^libggml-cuda.*\.so(\.\d+)*$", r"^libcudart\.so(\.\d+)*$") };
    let mut out = vec![];
    if !list.contains(&exe) {
        out.push("exe".to_string());
    }
    if !has(lib) {
        out.push("llama".into());
    }
    if os != "mac" && has(cuda_lib) && !has(cudart) {
        out.push("runtime".into());
    }
    out
}

/// partsText: the missing parts in plain words.
pub fn parts_text(parts: &[String]) -> String {
    parts.iter().map(|p| PARTS.iter().find(|(k, _)| k == p).map(|(_, w)| w.to_string()).unwrap_or_else(|| p.clone())).collect::<Vec<_>>().join(" and ")
}

/// incompleteUpdate: the kept update's note, when it says something is missing.
pub fn incomplete_update(cfg: &Value, e: &Value) -> Option<Value> {
    let t = std::fs::read_to_string(incomplete_dir(cfg, e).join("bob-incomplete.json")).ok()?;
    let j: Value = serde_json::from_str(t.trim_start_matches('\u{feff}')).ok()?;
    j["missing"].as_array().is_some_and(|a| !a.is_empty()).then_some(j)
}

/// holdIncomplete: the update with parts missing is kept aside and the old engine stays; the reason offers the
/// download of the missing files.
fn hold_incomplete(cfg: &Value, e: &Value, stage: &Path, missing: &[String], mark: &Value) -> String {
    let dir = incomplete_dir(cfg, e);
    let _ = rm(&dir);
    let kept = std::fs::rename(stage, &dir).and_then(|_| std::fs::write(dir.join("bob-incomplete.json"), crate::saving::spaced(&json!({ "id": e["id"], "missing": missing, "mark": mark, "at": now_iso() }), 2)));
    if kept.is_err() {
        let _ = rm(stage);
    }
    let name = s(e, "name");
    format!("The new {name} download is missing {}, so I didn't put it in: it couldn't run a brain. I kept the {name} you have, so nothing changed. Press Download the missing files on {name} in Settings, Engines, and I'll fetch only those.", parts_text(missing))
}

// ---------------------------------------------------------------- downloading one file

/// hostAllowed (models.js): https, and Hugging Face or GitHub. Engines and Bob's own updates come only from there.
pub fn host_allowed(u: &str) -> bool {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"^(?:huggingface\.co|.+\.huggingface\.co|.+\.hf\.co|github\.com|.+\.githubusercontent\.com)$").unwrap());
    shop::url_parts(u).is_some_and(|(scheme, host, _)| scheme == "https" && re.is_match(&shop::host_name(&host)))
}

/// unpackCommand: tar reads zip and tar.gz on Windows and macOS (bsdtar); Linux's GNU tar doesn't read zip, unzip does.
pub fn unpack_command(name: &str, file: &Path, folder: &Path, os: &str) -> (String, Vec<String>) {
    if os == "linux" && name.to_ascii_lowercase().ends_with(".zip") {
        return ("unzip".into(), vec!["-o".into(), "-q".into(), js::ps(file), "-d".into(), js::ps(folder)]);
    }
    ("tar".into(), vec!["-xf".into(), js::ps(file), "-C".into(), js::ps(folder)])
}

fn set_pub(job: &Job, f: impl FnOnce(&mut Value)) {
    f(&mut job.pubv.lock().unwrap());
}

/// grab: one release file downloaded into `folder`, checked against its sha256, and unpacked there (or, with unpack
/// false, kept as a file, whose path comes back).
pub fn grab(job: &Job, asset: &Value, folder: &Path, unpack: bool) -> Res<Option<PathBuf>> {
    grab_from(job, asset, folder, unpack, &host_allowed)
}

/// fetch with redirect 'follow': up to 20 redirects followed by hand, each one asked with a connect timeout and no
/// whole-request timeout. The answer and the address it came from (res.url).
pub fn open_follow(fetch: &dyn Fetch, url: &str, headers: &[(String, String)], cut: &Arc<Cut>) -> Res<(crate::outside::Opened, String)> {
    let mut u = url.to_string();
    for _ in 0..=20 {
        let r = fetch.open("GET", &u, headers, cut)?;
        let loc = if [301, 302, 303, 307, 308].contains(&r.status) { r.header("location").map(str::to_string) } else { None };
        match loc {
            Some(l) => u = shop::resolve_url(&u, &l),
            None => return Ok((r, u)),
        }
    }
    Err("fetch failed".into())
}

/// grab with its own list of trusted hosts (grab's `allowed`): OpenSCAD's, The Document Foundation's archive, and
/// Bob's own releases for the 3D add-ons. The first address and the one the download ends at are both checked.
pub fn grab_from(job: &Job, asset: &Value, folder: &Path, unpack: bool, allowed: &dyn Fn(&str) -> bool) -> Res<Option<PathBuf>> {
    let url = s(asset, "browser_download_url");
    let name = js::string(get(asset, "name"));
    if !allowed(&url) {
        return Err("That download isn't from where it should be. Stopped.".into());
    }
    let zip = folder.join(format!("{name}.part"));
    let cut = shop::child_cut(job.cut);
    let q = Quiet::new(cut.clone(), shop::QUIET);
    let headers = vec![("user-agent".to_string(), "Bob".to_string())];
    let (mut res, u) = open_follow(job.fetch, &url, &headers, &cut)?;
    if !(200..300).contains(&res.status) {
        return Err(format!("Download failed ({}).", res.status));
    }
    if !allowed(&u) {
        return Err("The download was redirected somewhere I don't trust. Stopped.".into());
    }
    let mut hash = crate::hash::Sha256::default();
    let mut out = std::fs::File::create(&zip).map_err(|e| e.to_string())?;
    let base = js::number(job.pubv.lock().unwrap().get("done"));
    let base = if base.is_finite() { base } else { 0.0 };
    let mut got = 0u64;
    let mut last = 0.0;
    set_pub(job, |p| {
        p["file"] = json!(name);
        p["phase"] = json!("downloading");
    });
    (job.tick)();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = match res.body.read(&mut buf) {
            Ok(n) => n,
            Err(e) => {
                drop(out);
                if q.quiet() && !job.cut.is_cut() {
                    return Err("The download stopped coming (nothing for 2 minutes). Try again.".into());
                }
                return Err(if job.cut.is_cut() { "This operation was aborted".into() } else { e.to_string() });
            }
        };
        if n == 0 {
            break;
        }
        q.poke();
        hash.update(&buf[..n]);
        got += n as u64;
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        set_pub(job, |p| p["done"] = js::num(base + got as f64));
        if js::now_ms() - last > 500.0 {
            last = js::now_ms();
            (job.tick)();
        }
    }
    if job.cut.is_cut() {
        return Err("This operation was aborted".into());
    }
    drop(q);
    out.flush().map_err(|e| e.to_string())?;
    drop(out);
    set_pub(job, |p| p["phase"] = json!("checking"));
    (job.tick)();
    let want = {
        let d = if truthy(get(asset, "digest")) { js::string(get(asset, "digest")) } else if truthy(get(asset, "pinnedSha256")) { js::string(get(asset, "pinnedSha256")) } else { String::new() };
        d.strip_prefix("sha256:").map(str::to_string).unwrap_or(d)
    };
    if want.len() != 64 || !want.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        let _ = rm(&zip);
        return Err(format!("GitHub gave no checksum for {name}, so I won't install it."));
    }
    if hash.hex() != want {
        let _ = rm(&zip);
        return Err(format!("{name} came through damaged (checksum didn't match)."));
    }
    if !unpack {
        let done = folder.join(&name);
        std::fs::rename(&zip, &done).map_err(|e| e.to_string())?;
        return Ok(Some(done));
    }
    set_pub(job, |p| p["phase"] = json!("unpacking"));
    (job.tick)();
    let os = job.m.os();
    let (prog, args) = unpack_command(&name, &zip, folder, os);
    // Linux without the unzip program: Bob's own unzip (zip.rs) into a side folder, then the files are moved in.
    if prog == "unzip" && job.m.on_path("unzip").is_none() {
        let tmp = plus(folder, ".unzip");
        let _ = rm(&tmp);
        crate::zip::unzip(&zip, &tmp)?;
        copy_tree(&tmp, folder, true).map_err(|e| e.to_string())?;
        let _ = rm(&tmp);
        let _ = rm(&zip);
        return Ok(None);
    }
    let env = job.m.env.clone().into_iter().collect();
    let ran = job.outside.start(&prog, &args, &env, &[], Duration::from_secs(300));
    let failed = match ran {
        Err(words) => Some(words),
        Ok(r) if r.code != Some(0) => Some(format!("Command failed: {prog} {}\n{}", args.join(" "), String::from_utf8_lossy(&r.stderr))),
        Ok(_) => None,
    };
    if let Some(why) = failed {
        return Err(format!("Couldn't unpack {name}: {why}"));
    }
    let _ = rm(&zip);
    Ok(None)
}

/// runtime(asset): the CUDA runtime file that goes with an NVIDIA build (Windows and x64 Linux llama.cpp, Windows
/// stable-diffusion.cpp), or None.
fn runtime_for(m: &Machine, e: &Value, asset_name: &str) -> Option<regex::Regex> {
    let id = s(e, "id");
    let os = m.os();
    let key_arm = os == "linux" && m.arch == "arm64";
    let cuda = |pat: &str| regex::Regex::new(pat).unwrap().captures(asset_name).and_then(|c| c.get(1)).map(|v| regex::escape(v.as_str()));
    match (id.as_str(), os) {
        ("llamacpp", "win") => cuda(r"cuda-?(\d+(?:\.\d+)?)").map(|v| regex::Regex::new(&format!(r"^cudart-.*cuda-?{v}-x64\.zip$")).unwrap()),
        ("llamacpp", "linux") if !key_arm => cuda(r"ubuntu-cuda-?(\d+(?:\.\d+)?)-x64").map(|v| regex::Regex::new(&format!(r"^cudart-.*ubuntu-cuda-?{v}-x64\.(?:zip|tar\.gz)$")).unwrap()),
        ("sdcpp", "win") => Some(regex::Regex::new(r"^cudart-.*-x64\.zip$").unwrap()),
        _ => None,
    }
}

fn find_asset(rel: &Value, re: &regex::Regex) -> Option<Value> {
    rel["assets"].as_array()?.iter().find(|a| re.is_match(&js::string(get(a, "name")))).cloned()
}

fn size_of(a: Option<&Value>) -> f64 {
    a.map(|a| js::number(get(a, "size"))).filter(|n| n.is_finite()).unwrap_or(0.0)
}

fn exe_names(e: &Value) -> Vec<String> {
    std::iter::once(s(e, "exe")).chain(e["aka"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from))).collect()
}

fn bundled_engine(cfg: &Value) -> bool {
    js::read_json_strict(&agent_dir(cfg).join("llama.cpp").join("bob-llamacpp.json")).is_some_and(|v| v["bundled"] == true)
}

fn exe_name(name: &str, os: &str) -> String {
    if os == "win" {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

/// installEngine: an engine downloaded, checked and put in place. Ok((version, asset)).
pub fn install_engine(job: &Job, id: &str, newest: bool) -> Res<(String, String)> {
    let e0 = engine(job.m, id).ok_or("No such engine.")?;
    let name = s(&e0, "name");
    if e0["labOnly"] == true && job.cfg.get("computerLab") == Some(&json!(false)) {
        return Err(format!("{name} is for the Computer Science Lab. Turn the Lab on first."));
    }
    // 1.5.83: the tested release unless the newest build was asked for.
    let pick = if !newest && truthy(get(&e0, "tested")) { s(&e0, "tested") } else { String::new() };
    let mut e = e0.clone();
    if !pick.is_empty() {
        e["tag"] = json!(pick);
    }
    let os = job.m.os();
    let folder = folder_of(job.cfg, &e0);
    let replacing = (id == "llamacpp" && bundled_engine(job.cfg)) || (!shared_dir(job.m, &e0) && e0["after"] != true && crate::setup::engine_exe(job.cfg, job.m, &e0).is_some() && folder.exists());
    if truthy(get(&e, "unavailable")) {
        return Err(s(&e, "unavailable"));
    }
    if e["install"] == true && os != "win" && e["anyOS"] != true {
        return Err(format!("{name} can't be fetched on this replicant matrix. Install it yourself and Bob finds it."));
    }
    if e["install"] == true {
        return match id {
            "libreoffice" => install_libreoffice(job),
            "openscad" => install_openscad(job),
            _ => Err("No such engine.".into()),
        };
    }
    if !s(&e, "base").is_empty() {
        return install_overlay(job, &e);
    }
    let sha = s(&e, "sha256");
    if e["needsPin"] == true && !(!s(&e, "tag").is_empty() && sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())) {
        return Err(format!("{name} isn't pinned to a checked version in this build of Bob yet, so I won't download it. If it's already on your replicant matrix, I use that one."));
    }
    let (rel, mut asset) = releases::find_release(job.outside, job.m, &e, job.nvidia)?;
    let asset_name = js::string(get(&asset, "name"));
    let rt = if job.nvidia { runtime_for(job.m, &e, &asset_name).and_then(|re| find_asset(&rel, &re)) } else { None };
    set_pub(job, |p| {
        p["total"] = js::num(js::number(get(&asset, "size")) + size_of(rt.as_ref()));
        p["done"] = json!(0);
    });
    let stage = if replacing { plus(&folder, ".new") } else { folder.clone() };
    let _ = rm(&plus(&folder, ".new"));
    std::fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    if !sha.is_empty() {
        asset["pinnedSha256"] = json!(sha);
    }
    let steps = || -> Res<()> {
        grab(job, &asset, &stage, true)?;
        if let Some(rt) = &rt {
            grab(job, rt, &stage, true)?;
        }
        flatten(&stage, &exe_names(&e)).map_err(|e| e.to_string())?;
        if os == "linux" && rt.is_some() {
            lift_libraries(&stage);
        }
        if os != "win" {
            make_runnable(&stage);
        }
        Ok(())
    };
    if let Err(err) = steps() {
        if replacing {
            let _ = rm(&stage);
        }
        return Err(err);
    }
    let tag = js::string(get(&rel, "tag_name"));
    let mark = json!({ "version": rel["tag_name"], "asset": asset["name"], "print": releases::asset_print(&asset), "at": now_iso() });
    let missing = missing_parts(&stage, &e, os);
    if !missing.is_empty() {
        return Err(hold_incomplete(job.cfg, &e, &stage, &missing, &mark));
    }
    let _ = rm(&incomplete_dir(job.cfg, &e));
    if replacing {
        let _ = std::fs::write(stage.join(format!("bob-{id}.json")), crate::saving::spaced(&mark, 2));
        trial_or_keep(job, &e, &stage, &folder, &mark)?;
        if let Err(err) = swap_in(&folder, &stage, true) {
            let _ = rm(&stage);
            return Err(format!("{name} is in use right now ({}). Press Unload everything (or wait for the brain to go idle), then Try again.", io_code(&err)));
        }
    }
    if crate::setup::engine_exe(job.cfg, job.m, &e).is_none() {
        return Err(format!("{name} unpacked, but {} isn't in it. The release layout may have changed.", s(&e, "exe")));
    }
    if e["after"] == true {
        crate::workshop::after(job, id)?;
    }
    // Older stable-diffusion.cpp builds call the program sd.exe.
    let (sd_cli, sd_old) = (folder.join(exe_name("sd-cli", os)), folder.join(exe_name("sd", os)));
    if id == "sdcpp" && !sd_cli.exists() && sd_old.exists() {
        std::fs::copy(&sd_old, &sd_cli).map_err(|e| e.to_string())?;
    }
    let _ = std::fs::write(folder.join(format!("bob-{id}.json")), crate::saving::spaced(&json!({ "version": rel["tag_name"], "asset": asset["name"], "print": releases::asset_print(&asset), "at": now_iso() }), 2));
    if engine_blocked(job.cfg, Some(id)).is_some_and(|b| b["manual"] == true) {
        clear_engine_blocked(job.cfg);
    }
    Ok((tag, asset_name))
}

// ---------------------------------------------------------------- Bob's own installers (OpenSCAD, LibreOffice)

/// OPENSCAD_HOSTS: OpenSCAD comes only from its own file server.
pub fn openscad_allowed(u: &str) -> bool {
    shop::url_parts(u).is_some_and(|(scheme, host, _)| scheme == "https" && shop::host_name(&host) == "files.openscad.org")
}

/// TDF_HOSTS: LibreOffice comes from The Document Foundation's own archive, not GitHub.
pub fn tdf_allowed(u: &str) -> bool {
    shop::url_parts(u).is_some_and(|(scheme, host, _)| scheme == "https" && matches!(shop::host_name(&host).as_str(), "downloadarchive.documentfoundation.org" | "download.documentfoundation.org"))
}

fn is_sha(v: &str) -> bool {
    v.len() == 64 && v.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// path.basename(new URL(u).pathname): the file name, as the address writes it.
fn url_file(u: &str) -> String {
    shop::url_parts(u).map(|(_, _, p)| p.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("").to_string()).unwrap_or_default()
}

const SCAD_SELF: &str = "Install it from openscad.org yourself and Bob finds it by himself.";

/// scadPinFor: this computer's pinned OpenSCAD download, when its host and checksum are right.
fn scad_pin_for(pins: &Value, key: &str) -> Option<Value> {
    let p = pins["openscad"].get(key).filter(|p| truthy(Some(p)))?;
    (openscad_allowed(&s(p, "url")) && is_sha(&s(p, "sha256"))).then(|| p.clone())
}

/// installOpenscad: the pinned official download for this computer, checked against its sha256. Windows: the zip,
/// unpacked by Bob's own unzip into a side folder that then becomes his openscad folder. Linux: the AppImage, kept as it is and marked runnable.
fn install_openscad(job: &Job) -> Res<(String, String)> {
    let os = job.m.os();
    let key = match os {
        "win" => "win-x64",
        "linux" if job.m.arch == "arm64" => "linux-arm64",
        "linux" => "linux-x64",
        _ => "",
    };
    let pin = (!key.is_empty()).then(|| scad_pin_for(job.pins, key)).flatten().ok_or_else(|| format!("OpenSCAD isn't pinned to a checked download for this replicant matrix in this build of Bob yet, so I won't download it. {SCAD_SELF}"))?;
    let folder = agent_dir(job.cfg).join("openscad");
    let tmp = agent_dir(job.cfg).join("openscad-download");
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let bytes = if truthy(get(&pin, "bytes")) { pin["bytes"].clone() } else { json!(0) };
    set_pub(job, |p| {
        p["total"] = bytes.clone();
        p["done"] = json!(0);
    });
    let url = s(&pin, "url");
    let asset_name = url_file(&url);
    let file = grab_from(job, &json!({ "name": asset_name, "browser_download_url": url, "size": pin["bytes"], "pinnedSha256": pin["sha256"] }), &tmp, false, &openscad_allowed)?.ok_or("fetch failed")?;
    set_pub(job, |p| p["phase"] = json!("unpacking"));
    (job.tick)();
    rm(&folder).map_err(|e| e.to_string())?;
    if js::ps(&file).to_ascii_lowercase().ends_with(".zip") {
        // A deliberate difference from Node (see PORT.md): Bob's unzip wants a folder that isn't there yet, and Node
        // makes this one first, so its install always fails. Unpacked into a side folder, then moved into place, as
        // grab does.
        let side = plus(&folder, ".unzip");
        let _ = rm(&side);
        crate::zip::unzip(&file, &side)?;
        if std::fs::rename(&side, &folder).is_err() {
            copy_tree(&side, &folder, true).map_err(|e| e.to_string())?;
            let _ = rm(&side);
        }
    } else {
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let to = folder.join(file.file_name().unwrap_or_default());
        std::fs::rename(&file, &to).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&to, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
        }
    }
    let _ = rm(&tmp);
    if !crate::setup::openscad_is_own(job.cfg, job.m) {
        return Err(format!("OpenSCAD unpacked, but its program isn't where I expected. {SCAD_SELF}"));
    }
    let version = js::string(get(job.pins["openscad"].get(key).unwrap_or(&Value::Null), "version"));
    let _ = std::fs::write(folder.join("bob-openscad.json"), crate::saving::spaced(&json!({ "version": version, "asset": asset_name, "at": now_iso() }), 2));
    Ok((version, asset_name))
}

/// msiexecArgs as Node passes them, verbatim: quotes round the values only (msiexec refuses a whole quoted
/// "TARGETDIR=C:\Some Folder" with 1639).
pub fn msiexec_line(msi: &Path, folder: &Path) -> String {
    format!("/a \"{}\" /qn TARGETDIR=\"{}\"", js::ps(msi), js::ps(folder))
}

/// installLibreOffice: the official installer (pinned version and sha256) from TDF's archive, unpacked into Bob's
/// folder with msiexec /a (an "administrative image": files only, no install, no admin rights, no Start menu entries).
fn install_libreoffice(job: &Job) -> Res<(String, String)> {
    let pin = job.pins.get("office").filter(|p| p.is_object()).cloned().unwrap_or_else(|| json!({}));
    if !truthy(get(&pin, "version")) || !tdf_allowed(&s(&pin, "url")) || !is_sha(&s(&pin, "sha256")) {
        return Err("LibreOffice isn't pinned to a checked version in this build of Bob yet, so I won't download it. You can install it yourself from libreoffice.org (or use OpenOffice): I find either by myself.".into());
    }
    let folder = agent_dir(job.cfg).join("libreoffice");
    let tmp = agent_dir(job.cfg).join("libreoffice-download");
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    let bytes = if truthy(get(&pin, "bytes")) { pin["bytes"].clone() } else { json!(0) };
    set_pub(job, |p| {
        p["total"] = bytes.clone();
        p["done"] = json!(0);
    });
    let url = s(&pin, "url");
    let asset_name = url_file(&url);
    let msi = grab_from(job, &json!({ "name": asset_name, "browser_download_url": url, "size": pin["bytes"], "pinnedSha256": pin["sha256"] }), &tmp, false, &tdf_allowed)?.ok_or("fetch failed")?;
    set_pub(job, |p| p["phase"] = json!("unpacking"));
    (job.tick)();
    rm(&folder).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let sys = job.m.env("SystemRoot").filter(|v| !v.is_empty()).unwrap_or("C:\\Windows");
    let exe = js::ps(&Path::new(sys).join("System32").join("msiexec.exe"));
    let line = msiexec_line(&msi, &folder);
    let env = job.m.env.clone();
    // execFile's err.code: the exit code, or the error's code when it couldn't start; its message when it was stopped.
    let failed = match job.outside.start_line(&exe, &line, &env, Duration::from_secs(20 * 60)) {
        Err(words) => Some(words.rsplit(' ').next().unwrap_or("").to_string()),
        Ok(r) => match r.code {
            Some(0) => None,
            Some(c) => Some(c.to_string()),
            None => Some(format!("Command failed: {exe} {line}\n")),
        },
    };
    if let Some(code) = failed {
        return Err(format!("Windows couldn't unpack LibreOffice ({code}). You can install it from libreoffice.org instead: I find it by myself."));
    }
    let _ = rm(&tmp);
    if !crate::setup::find_office(job.cfg, job.m).is_some_and(|o| o.where_ == "own") {
        return Err("LibreOffice unpacked, but soffice.exe isn't where I expected. You can install it from libreoffice.org instead: I find it by myself.".into());
    }
    let version = s(&pin, "version");
    let _ = std::fs::write(folder.join("bob-libreoffice.json"), crate::saving::spaced(&json!({ "version": pin["version"], "asset": asset_name, "at": now_iso() }), 2));
    Ok((version, asset_name))
}

/// installOverlay: Brain Engine, a few files on top of llama.cpp's tested build, put together in a side folder that
/// takes the engine's place in one step.
/// The engine Lamplight's files go over. Its CUDA file names the CUDA libraries it was built with, so the table can
/// say which of the base's NVIDIA builds fits ("baseNvidia"); on Linux that is CUDA 12, not the base's newest.
fn base_of(m: &Machine, e: &Value, base_id: &str) -> Option<Value> {
    let mut b = engine(m, base_id)?;
    if let Some(p) = get(e, "baseNvidia").filter(|p| p.is_array()) {
        b["nvidia"] = p.clone();
    }
    Some(b)
}

fn install_overlay(job: &Job, e: &Value) -> Res<(String, String)> {
    let name = s(e, "name");
    let os = job.m.os();
    if s(e, "tag").is_empty() {
        return Err(format!("{name} isn't pinned to a release in this build of Bob, so I won't download it."));
    }
    let b0 = base_of(job.m, e, &s(e, "base")).ok_or("No such engine.")?;
    let mut b = b0.clone();
    b["tag"] = if truthy(get(&b0, "tested")) { b0["tested"].clone() } else { b0["tag"].clone() };
    let bname = s(&b, "name");
    if !truthy(get(&b, "tag")) {
        return Err(format!("{name} needs {bname}'s tested build, and this Bob doesn't name one."));
    }
    let (base_rel, base_asset) = releases::find_release(job.outside, job.m, &b, job.nvidia)?;
    let (own_rel, own_asset) = releases::find_release(job.outside, job.m, e, job.nvidia)?;
    let own_tag = js::string(get(&own_rel, "tag_name"));
    if !truthy(get(&own_rel, "prerelease")) && !own_tag.starts_with("brain-engine-") && !own_tag.starts_with("lamplight-") {
        return Err(format!("{name}'s release isn't the one I expect. Stopped."));
    }
    let base_name = js::string(get(&base_asset, "name"));
    let rt = if job.nvidia { runtime_for(job.m, &b, &base_name).and_then(|re| find_asset(&base_rel, &re)) } else { None };
    set_pub(job, |p| {
        p["total"] = js::num(js::number(get(&base_asset, "size")) + size_of(rt.as_ref()) + js::number(get(&own_asset, "size")));
        p["done"] = json!(0);
    });
    let folder = folder_of(job.cfg, e);
    let stage = plus(&folder, ".new");
    let over = plus(&stage, ".own");
    let _ = rm(&stage);
    std::fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    let bexe = s(&b, "exe");
    let exe = s(e, "exe");
    let steps = || -> Res<()> {
        grab(job, &base_asset, &stage, true)?;
        if let Some(rt) = &rt {
            grab(job, rt, &stage, true)?;
        }
        flatten(&stage, std::slice::from_ref(&bexe)).map_err(|e| e.to_string())?;
        if !stage.join(&bexe).exists() {
            return Err(format!("{bname}'s download ({base_name}) has no {bexe} in it, so I kept the {name} you have."));
        }
        if os == "linux" && rt.is_some() {
            lift_libraries(&stage);
        }
        let _ = rm(&over);
        std::fs::create_dir_all(&over).map_err(|e| e.to_string())?;
        grab(job, &own_asset, &over, true)?;
        flatten(&over, std::slice::from_ref(&exe)).map_err(|e| e.to_string())?;
        drop_vulkan_over_cuda(&over, &base_name);
        copy_tree(&over, &stage, true).map_err(|e| e.to_string())?;
        let _ = rm(&over);
        if os != "win" {
            make_runnable(&stage);
        }
        if !stage.join(&exe).exists() {
            return Err(format!("{name} unpacked, but {exe} isn't in it. The release layout may have changed."));
        }
        Ok(())
    };
    if let Err(err) = steps() {
        let _ = rm(&stage);
        let _ = rm(&over);
        return Err(err);
    }
    let mark = json!({ "version": own_rel["tag_name"], "base": base_rel["tag_name"], "asset": own_asset["name"], "print": releases::asset_print(&own_asset), "at": now_iso() });
    let missing = missing_parts(&stage, e, os);
    if !missing.is_empty() {
        return Err(hold_incomplete(job.cfg, e, &stage, &missing, &mark));
    }
    std::fs::write(stage.join(format!("bob-{}.json", s(e, "id"))), crate::saving::spaced(&mark, 2)).map_err(|e| e.to_string())?;
    let _ = rm(&incomplete_dir(job.cfg, e));
    trial_or_keep(job, e, &stage, &folder, &mark)?;
    if let Err(err) = swap_in(&folder, &stage, true) {
        let _ = rm(&stage);
        return Err(format!("{name} is in use right now ({}). Wait for the Lab job to finish (or press Unload everything), then try again.", io_code(&err)));
    }
    Ok((own_tag, js::string(get(&own_asset, "name"))))
}

/// fetchMissing: only the parts the kept update lacks, from the same releases; what is there already stays. Complete,
/// it takes the old engine's place (the old one kept for Go back); still not, it stays aside.
pub fn fetch_missing(job: &Job, id: &str) -> Res<(Value, String)> {
    let e = engine(job.m, id).ok_or("No such engine.")?;
    let name = s(&e, "name");
    let os = job.m.os();
    let held = incomplete_update(job.cfg, &e);
    let dir = incomplete_dir(job.cfg, &e);
    let Some(held) = held else { return Err(format!("There's no unfinished {name} update waiting for files.")) };
    let held_missing: Vec<String> = held["missing"].as_array().into_iter().flatten().map(|x| js::string(Some(x))).collect();
    if held_missing.iter().any(|m| m == "exe") {
        let _ = rm(&dir);
        return Err(format!("The {name} download had no engine program in it, so there's nothing to finish. Press Check for updates to get it again."));
    }
    let base_id = if s(&e, "base").is_empty() { s(&e, "id") } else { s(&e, "base") };
    let b0 = base_of(job.m, &e, &base_id).ok_or("No such engine.")?;
    let or_tag = |b0: &Value| if truthy(get(b0, "tested")) { b0["tested"].clone() } else { b0["tag"].clone() };
    let first = if !s(&e, "base").is_empty() { or_tag(&b0) } else { js::at(&held, &["mark", "version"]).cloned().unwrap_or(Value::Null) };
    let mut b = b0.clone();
    b["tag"] = if truthy(Some(&first)) { first } else { or_tag(&b0) };
    let (rel, asset) = releases::find_release(job.outside, job.m, &b, job.nvidia)?;
    let asset_name = js::string(get(&asset, "name"));
    let rt = if job.nvidia { runtime_for(job.m, &b, &asset_name).and_then(|re| find_asset(&rel, &re)) } else { None };
    let tmp = plus(&dir, ".fetch");
    let bexe = s(&b, "exe");
    let add = |a: &Value| -> Res<()> {
        let _ = rm(&tmp);
        std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        let r = (|| -> Res<()> {
            grab(job, a, &tmp, true)?;
            flatten(&tmp, std::slice::from_ref(&bexe)).map_err(|e| e.to_string())?;
            if os == "linux" {
                lift_libraries(&tmp);
            }
            copy_tree(&tmp, &dir, false).map_err(|e| e.to_string())
        })();
        let _ = rm(&tmp);
        r
    };
    let needs_llama = held_missing.iter().any(|m| m == "llama");
    set_pub(job, |p| {
        p["done"] = json!(0);
        p["total"] = js::num(if needs_llama { size_of(Some(&asset)) } else { 0.0 } + size_of(rt.as_ref()));
    });
    if needs_llama {
        add(&asset)?;
    }
    if missing_parts(&dir, &e, os).iter().any(|m| m == "runtime") {
        let Some(rt) = &rt else { return Err(format!("{}'s release has no CUDA runtime file for this build.", s(&b, "name"))) };
        add(rt)?;
    }
    if os != "win" {
        make_runnable(&dir);
    }
    let missing = missing_parts(&dir, &e, os);
    if !missing.is_empty() {
        let mut note = held.clone();
        note["missing"] = json!(missing);
        note["at"] = json!(now_iso());
        let _ = std::fs::write(dir.join("bob-incomplete.json"), crate::saving::spaced(&note, 2));
        return Err(format!("{name} is still missing {} after fetching, so I left the one you have in place.", parts_text(&missing)));
    }
    let mut mark = if held["mark"].is_object() { held["mark"].clone() } else { json!({}) };
    mark["at"] = json!(now_iso());
    std::fs::write(dir.join(format!("bob-{id}.json")), crate::saving::spaced(&mark, 2)).map_err(|e| e.to_string())?;
    let folder = folder_of(job.cfg, &e);
    let held_mark = held.get("mark").cloned().unwrap_or(Value::Null);
    trial_or_keep(job, &e, &dir, &folder, &held_mark)?;
    if let Err(err) = swap_in(&folder, &dir, true) {
        return Err(format!("{name} is in use right now ({}). Press Unload everything, then press Download the missing files again.", io_code(&err)));
    }
    let _ = rm(&folder.join("bob-incomplete.json"));
    let version = match js::at(&held, &["mark", "version"]) {
        Some(v) if truthy(Some(v)) => v.clone(),
        _ => Value::Null,
    };
    let got = if needs_llama { asset_name } else { rt.as_ref().map(|r| js::string(get(r, "name"))).unwrap_or_default() };
    Ok((version, got))
}

// ---------------------------------------------------------------- Go back and Remove

/// goBackEngine: the build kept from before the last update and the one in use change places (pressing it again
/// undoes it). Gone back by hand, the build left is held (engine-blocked.json, manual) until Try again.
pub fn go_back(cfg: &Value, m: &Machine, id: &str) -> Res<Value> {
    let e = engine(m, id).ok_or("No such engine.")?;
    let name = s(&e, "name");
    if shared_dir(m, &e) {
        return Err(format!("{name} shares its folder with other engines, so it has no build to go back to."));
    }
    let folder = folder_of(cfg, &e);
    let prev = previous_dir(cfg, &e);
    let tmp = plus(&folder, ".swap");
    if !prev.exists() {
        return Err(format!("There's no earlier {name} build kept on this replicant matrix."));
    }
    let before = installed_marker(&e, &folder);
    let _ = rm(&tmp);
    let swapped = (|| -> std::io::Result<()> {
        if folder.exists() {
            std::fs::rename(&folder, &tmp)?;
        }
        std::fs::rename(&prev, &folder)?;
        if tmp.exists() {
            std::fs::rename(&tmp, &prev)?;
        }
        Ok(())
    })();
    if let Err(err) = swapped {
        if !folder.exists() && tmp.exists() {
            let _ = std::fs::rename(&tmp, &folder);
        }
        return Err(format!("{name} is in use right now ({}). Press Unload everything, then try again.", io_code(&err)));
    }
    if engine_blocked(cfg, Some(id)).is_some() {
        clear_engine_blocked(cfg);
    } else {
        let now = installed_marker(&e, &folder);
        let field = |m: Option<&Value>, k: &str| m.and_then(|m| get(m, k)).filter(|v| truthy(Some(v))).cloned().unwrap_or(json!(""));
        let rec = json!({ "engine": id, "version": field(before.as_ref(), "version"), "print": field(before.as_ref(), "print"), "previous": field(now.as_ref(), "version"), "windows": false, "manual": true, "why": "Went back by hand in Settings, Engines.", "at": now_iso() });
        let _ = std::fs::write(agent_dir(cfg).join(BLOCKED_FILE), crate::saving::spaced(&rec, 2));
    }
    Ok(json!({ "version": version_of(installed_marker(&e, &folder).as_ref()), "previous": version_of(installed_marker(&e, &prev).as_ref()) }))
}

/// removeEngine: Bob's own copy of an engine goes, with the earlier build kept for Go back and a kept update. A copy
/// found elsewhere, or one that shares a folder, is never touched.
pub fn remove(cfg: &Value, m: &Machine, id: &str) -> Res<Value> {
    let e = engine(m, id).ok_or("No such engine.")?;
    let name = s(&e, "name");
    if shared_dir(m, &e) || e["install"] == true {
        return Err(format!("{name} shares its folder with other parts of Bob, so it can't be removed on its own here."));
    }
    let found = crate::setup::engines_for(m).into_iter().find(|x| x["id"] == id).map(|x| crate::setup::found_of(cfg, m, &x)).unwrap_or_default();
    if !found.is_empty() {
        return Err(format!("The {name} Bob uses isn't his own copy, so he leaves it alone."));
    }
    let folder = folder_of(cfg, &e);
    if !folder.exists() && !previous_dir(cfg, &e).exists() {
        return Err(format!("{name} isn't here."));
    }
    if let Err(err) = rm(&folder) {
        return Err(format!("{name} is in use right now ({}). Press Unload everything, then try again.", io_code(&err)));
    }
    let _ = rm(&previous_dir(cfg, &e));
    let _ = rm(&incomplete_dir(cfg, &e));
    Ok(json!({ "removed": id }))
}

/// POST /api/engines/back and /api/engines/remove { id } (server.js): this computer only; a brain engine is let go
/// of first. 409 with the reason when it can't.
pub fn post_back_or_remove(b: &Brain, c: &Call) -> Reply {
    if !c.local {
        return Reply::err(403, "Engines can only be changed on this replicant matrix itself.");
    }
    let body = c.body.clone().unwrap_or(Value::Null);
    let id = match body.get("id") {
        Some(v) if truthy(Some(v)) => js::string(Some(v)),
        _ => String::new(),
    };
    let brain_engine = id == "llamacpp" || id == "brainengine";
    if brain_engine {
        b.stop_engines();
    }
    let cfg = b.cfg();
    let out = if c.path.ends_with("/back") { go_back(&cfg, &b.machine, &id) } else { remove(&cfg, &b.machine, &id) };
    match out {
        Ok(mut v) => {
            v["restart"] = json!(brain_engine);
            Reply::ok(v)
        }
        Err(e) => Reply::err(409, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("ls-einst-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn missing_parts_read_as_node_reads_them() {
        let d = temp("parts");
        let e = json!({ "exe": "llama-server" });
        assert_eq!(missing_parts(&d, &e, "linux"), vec!["exe".to_string(), "llama".into()]);
        std::fs::write(d.join("llama-server"), "x").unwrap();
        std::fs::write(d.join("libggml-cuda.so"), "x").unwrap();
        assert_eq!(missing_parts(&d, &e, "linux"), vec!["runtime".to_string()]);
        std::fs::write(d.join("libcudart.so.12"), "x").unwrap();
        assert!(missing_parts(&d, &e, "linux").is_empty());
        assert!(missing_parts(&d, &json!({ "exe": "sd-cli" }), "linux").is_empty());
        assert_eq!(parts_text(&["llama".into(), "runtime".into()]), "the llama.cpp library files (ggml) and the CUDA runtime files");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// llama.cpp b12359 has two Ubuntu CUDA builds; Lamplight's Linux files load only with the CUDA 12 one's libraries.
    #[test]
    fn lamplight_goes_over_the_cuda_build_its_files_need() {
        let assets: Vec<Value> = ["llama-b12359-bin-ubuntu-cuda-13.5-x64.tar.gz", "cudart-llama-b12359-bin-ubuntu-cuda-12.8-x64.tar.gz", "llama-b12359-bin-ubuntu-cuda-12.8-x64.tar.gz", "llama-b12359-bin-ubuntu-x64.tar.gz"].iter().map(|n| json!({ "name": n })).collect();
        let m = Machine::test();
        let lamplight = engine(&m, "brainengine").unwrap();
        let base = base_of(&m, &lamplight, "llamacpp").unwrap();
        let pick = |e: &Value, nvidia: bool| releases::pick_asset(&assets, e, nvidia).unwrap()["name"].clone();
        assert_eq!(pick(&base, true), "llama-b12359-bin-ubuntu-cuda-12.8-x64.tar.gz");
        assert_eq!(pick(&base, false), "llama-b12359-bin-ubuntu-x64.tar.gz");
        // llama.cpp on its own still takes the newest.
        assert_eq!(pick(&engine(&m, "llamacpp").unwrap(), true), "llama-b12359-bin-ubuntu-cuda-13.5-x64.tar.gz");
        let rt = runtime_for(&m, &base, "llama-b12359-bin-ubuntu-cuda-12.8-x64.tar.gz").unwrap();
        assert!(rt.is_match("cudart-llama-b12359-bin-ubuntu-cuda-12.8-x64.tar.gz"));
    }

    #[test]
    fn runtimes_follow_the_cuda_version() {
        let mut m = Machine::test();
        m.platform = "win32".into();
        let e = json!({ "id": "llamacpp" });
        let re = runtime_for(&m, &e, "llama-b1-bin-win-cuda-12.4-x64.zip").unwrap();
        assert!(re.is_match("cudart-llama-bin-win-cuda-12.4-x64.zip") && !re.is_match("cudart-llama-bin-win-cuda-13.1-x64.zip"));
        m.platform = "linux".into();
        let re = runtime_for(&m, &e, "llama-b1-bin-ubuntu-cuda-12.4-x64.tar.gz").unwrap();
        assert!(re.is_match("cudart-llama-bin-ubuntu-cuda-12.4-x64.tar.gz"));
        m.arch = "arm64".into();
        assert!(runtime_for(&m, &e, "llama-b1-bin-ubuntu-cuda-12.4-x64.tar.gz").is_none());
        assert!(runtime_for(&Machine::test(), &json!({ "id": "sdcpp" }), "x").is_none());
    }

    #[test]
    fn hosts_and_unpacking() {
        assert!(host_allowed("https://github.com/a/b/releases/download/x/y.zip"));
        assert!(host_allowed("https://release-assets.githubusercontent.com/x"));
        assert!(!host_allowed("https://modelscope.cn/x") && !host_allowed("http://github.com/x") && !host_allowed("https://evil.example/x"));
        let (p, a) = unpack_command("x.zip", Path::new("/t/x.zip.part"), Path::new("/t"), "linux");
        assert_eq!((p.as_str(), a.len()), ("unzip", 5));
        assert_eq!(unpack_command("x.zip", Path::new("x"), Path::new("t"), "win").0, "tar");
    }

    #[test]
    fn pe_signatures() {
        assert_eq!(signed_pe(b"not a program"), None);
        let mut b = vec![0u8; 512];
        b[0] = b'M';
        b[1] = b'Z';
        b[0x3c] = 0x80;
        b[0x80..0x84].copy_from_slice(b"PE\0\0");
        let opt = 0x80 + 24;
        b[opt..opt + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        let dirs = opt + 112;
        b[dirs - 4..dirs].copy_from_slice(&16u32.to_le_bytes());
        assert_eq!(signed_pe(&b), Some(false));
        b[dirs + 32..dirs + 36].copy_from_slice(&0x100u32.to_le_bytes());
        b[dirs + 36..dirs + 40].copy_from_slice(&0x10u32.to_le_bytes());
        assert_eq!(signed_pe(&b), Some(true));
        assert_eq!(count_devices("ggml_vulkan: x\nAvailable devices:\n  CUDA0: NVIDIA (8000 MiB)\n  Vulkan0: AMD\r\n"), 2);
    }

    #[test]
    fn the_vulkan_and_cuda_files_stay_out_where_they_cannot_load() {
        let d = temp("vk");
        for n in ["ggml-vulkan.dll", "lamplight-vulkan.json", "ggml-cuda.dll", "llama-server.exe"] {
            std::fs::write(d.join(n), "x").unwrap();
        }
        assert_eq!(drop_vulkan_over_cuda(&d, "llama-b1-bin-win-cuda-12.4-x64.zip"), vec!["ggml-vulkan.dll".to_string(), "lamplight-vulkan.json".into()]);
        assert_eq!(drop_vulkan_over_cuda(&d, "llama-b1-bin-win-vulkan-x64.zip"), vec!["ggml-cuda.dll".to_string()]);
        assert!(drop_vulkan_over_cuda(&d, "").is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn flatten_and_lift_move_files_up() {
        let d = temp("flat");
        std::fs::create_dir_all(d.join("build/bin")).unwrap();
        std::fs::write(d.join("build/bin/llama-server"), "x").unwrap();
        std::fs::write(d.join("build/bin/libllama.so"), "x").unwrap();
        flatten(&d, &["llama-server".into()]).unwrap();
        assert!(d.join("llama-server").exists() && d.join("libllama.so").exists());
        std::fs::create_dir_all(d.join("cuda/lib")).unwrap();
        std::fs::write(d.join("cuda/lib/libcudart.so.12"), "x").unwrap();
        lift_libraries(&d);
        assert!(d.join("libcudart.so.12").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
