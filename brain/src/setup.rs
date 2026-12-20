// First-run and Settings, Engines: which of Bob's engines are here and whether they start, and what Bob can do on this
// computer right now.
//   GET /api/engines/check   each core engine run once with --help (engines.js checkEngine)
//   GET /api/capabilities    hearing, pictures, video, edits, voice, music, sound effects, 3D, workshop (capabilities.js)
// and, for GET /api/models, the Engines list (engines.js engineStatus, engineChoices).
//
// The engine list's fixed facts per kind of computer come from Bob's code (data/engines.json, written by
// tools/engine-tables.mjs); what is installed is read here from Bob's folders, fresh on every call. Bob has no GET
// /api/setup routes: first-run setup reads /api/engines/check, /api/hardware and /api/models, and its one write
// (POST /api/setup/answer) stays Node's.

use crate::config::{catalog_file_for, Machine};
use crate::js::{self, at, get, is_true, truthy};
use crate::{Brain, Call, Reply};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

fn engines_table() -> &'static Value {
    static T: OnceLock<Value> = OnceLock::new();
    T.get_or_init(|| serde_json::from_str(include_str!("../data/engines.json")).expect("engines.json is valid"))
}

/// engines.js engineFor's key: 'win', 'mac' or 'linux', and arm64 Linux on its own.
fn computer_key(m: &Machine) -> String {
    let arch = if m.arch == "arm64" { "arm64" } else { "x64" };
    let arch = if m.os() == "win" { "x64" } else { arch };
    format!("{}-{arch}", m.os())
}

/// The engine list as this computer sees it.
pub fn engines_for(m: &Machine) -> Vec<Value> {
    engines_table()["computers"][computer_key(m)].as_array().cloned().unwrap_or_default()
}

fn agent_dir(cfg: &Value) -> PathBuf {
    PathBuf::from(cfg["agentDir"].as_str().unwrap_or(""))
}
fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}
fn exists_str(p: Option<&Value>) -> bool {
    truthy(p) && js::exists(Path::new(&js::string(p)))
}
fn is_file(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file())
}
/// fs.readdirSync: the names in a folder, sorted as libuv gives them.
fn kids(d: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(d).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.sort();
    v
}
fn path_dirs(m: &Machine) -> Vec<String> {
    let p = m.env("PATH").or_else(|| m.env("Path")).unwrap_or("");
    let sep = if m.platform == "win32" { ';' } else { ':' };
    p.split(sep).filter(|d| !d.is_empty()).map(String::from).collect()
}
pub(crate) fn venv_python(m: &Machine, dir: &Path) -> PathBuf {
    if m.os() == "win" {
        dir.join("Scripts").join("python.exe")
    } else {
        dir.join("bin").join("python")
    }
}

// ---------------------------------------------------------------- what is set up (audio.js, tts.js, model3d.js)

pub(crate) fn workshop_dir(cfg: &Value) -> PathBuf {
    agent_dir(cfg).join("audio-workshop")
}
fn workshop_marker(cfg: &Value) -> Option<Value> {
    js::read_json_strict(&workshop_dir(cfg).join("ready.json"))
}

/// audio.js audioReady: (music, sfx).
pub fn audio_ready(cfg: &Value, m: &Machine) -> (bool, bool) {
    let a = &cfg["audio"];
    if truthy(get(a, "python")) || truthy(get(a, "aceUrl")) {
        return (truthy(get(a, "aceUrl")) || truthy(get(a, "python")), truthy(get(a, "python")));
    }
    let Some(mk) = workshop_marker(cfg) else { return (false, false) };
    let python = if truthy(get(a, "python")) { PathBuf::from(js::string(get(a, "python"))) } else { venv_python(m, &workshop_dir(cfg).join("venv")) };
    (truthy(get(&mk, "music")) && js::exists(&workshop_dir(cfg).join("ace-step-1.5").join("pyproject.toml")), truthy(get(&mk, "sfx")) && js::exists(&python))
}

/// audio.js voicesReady: (kokoro, chatterbox).
pub fn voices_ready(cfg: &Value, m: &Machine) -> (bool, bool) {
    if let Some(vp) = at(cfg, &["audio", "voicePython"]).filter(|v| truthy(Some(v))) {
        return (truthy(get(vp, "kokoro")), truthy(get(vp, "chatterbox")));
    }
    let mk = workshop_marker(cfg).unwrap_or(json!({}));
    let py = |which: &str| match at(cfg, &["audio", "voicePython", which]).filter(|v| truthy(Some(v))) {
        Some(p) => PathBuf::from(js::string(Some(p))),
        None => venv_python(m, &workshop_dir(cfg).join(format!("venv-{which}"))),
    };
    (truthy(get(&mk, "kokoro")) && js::exists(&py("kokoro")), truthy(get(&mk, "chatterbox")) && js::exists(&py("chatterbox")))
}

/// tts.js ttsReady.
pub(crate) fn tts_ready(cfg: &Value, m: &Machine) -> bool {
    let t = &cfg["tts"];
    match s(t, "provider") {
        "kokoro" => voices_ready(cfg, m).0 && exists_str(get(t, "model")) && exists_str(get(t, "voices")),
        "chatterbox" => voices_ready(cfg, m).1,
        "piper" => {
            let exe = if truthy(get(t, "exe")) { PathBuf::from(js::string(get(t, "exe"))) } else { agent_dir(cfg).join("piper").join(m.exe_name("piper")) };
            let conf = if truthy(get(t, "config")) { js::string(get(t, "config")) } else { format!("{}.json", js::string(get(t, "model"))) };
            js::exists(&exe) && exists_str(get(t, "model")) && js::exists(Path::new(&conf))
        }
        _ => false,
    }
}

/// model3d.js model3dReady.
pub(crate) fn model3d_ready(cfg: &Value, m: &Machine) -> bool {
    let shop = agent_dir(cfg).join("3d-workshop");
    let models = match cfg["bobModelsDir"].as_str().filter(|s| !s.is_empty()) {
        Some(d) => PathBuf::from(d).join("3d"),
        None => agent_dir(cfg).join("models").join("3d"),
    };
    // readJson there parses with a byte-order mark dropped; a missing or bad marker is "not ready".
    let ready = js::read_json(&shop.join("ready.json")).is_some_and(|j| truthy(get(&j, "ready")));
    ready && js::exists(&venv_python(m, &shop.join("venv"))) && js::exists(&models.join("TRELLIS.2-4B").join("bob-pipeline.json"))
}

// ---------------------------------------------------------------- helpers found on the computer (office.js, parts3d.js)

pub(crate) struct Found {
    pub(crate) exe: String,
    pub(crate) where_: &'static str,
    pub(crate) name: String,
    pub(crate) version: String,
    /// The folder it was found in (office.js findOffice's dir; '' for the others).
    pub(crate) dir: String,
}

/// office.js findFfmpeg.
pub(crate) fn find_ffmpeg(cfg: &Value, m: &Machine) -> Option<Found> {
    let f = |exe: String, w| Some(Found { exe, where_: w, name: String::new(), version: String::new(), dir: String::new() });
    if let Some(e) = m.env("BOB_FFMPEG").filter(|e| !e.is_empty() && js::exists(Path::new(e))) {
        return f(e.into(), "set");
    }
    let exe = if m.os() == "win" { "ffmpeg.exe" } else { "ffmpeg" };
    for d in [agent_dir(cfg).join("ffmpeg"), agent_dir(cfg).join("ffmpeg").join("bin")] {
        if js::exists(&d.join(exe)) {
            return f(js::ps(&d.join(exe)), "own");
        }
    }
    for d in path_dirs(m) {
        let p = Path::new(&d).join(exe);
        if js::exists(&p) {
            return f(js::ps(&p), "pc");
        }
    }
    None
}

/// office.js versionIn: "25.8.2.2" from version.ini or versionrc.
fn office_version(dir: &Path, read: &dyn Fn(&Path) -> Option<String>) -> String {
    let re = regex::Regex::new(r"(?mi)^(?:MsiProductVersion|ProductVersion|OOOBaseVersion)=(\d+(?:\.\d+)+)").expect("a fixed pattern");
    for f in ["version.ini", "versionrc"] {
        if let Some(t) = read(&dir.join(f)) {
            if let Some(c) = re.captures(&t) {
                return c[1].trim().to_string();
            }
        }
    }
    String::new()
}

/// office.js findOffice (name, version, where).
pub(crate) fn find_office(cfg: &Value, m: &Machine) -> Option<Found> {
    let win = m.os() == "win";
    if let Some(e) = m.env("BOB_SOFFICE").filter(|e| !e.is_empty() && js::exists(Path::new(e))) {
        return Some(Found { exe: e.into(), where_: "set", name: "LibreOffice".into(), version: String::new(), dir: js::ps(Path::new(e).parent().unwrap_or(Path::new(""))) });
    }
    let own = agent_dir(cfg).join("libreoffice");
    let mut list: Vec<(PathBuf, &'static str)> = Vec::new();
    if truthy(get(cfg, "officePath")) {
        list.push((Path::new(&js::string(get(cfg, "officePath"))).parent().map(Path::to_path_buf).unwrap_or_default(), "set"));
    }
    let mut deep = Vec::new();
    fn walk(d: &Path, depth: u32, found: &mut Vec<PathBuf>) {
        let mut ents: Vec<_> = match std::fs::read_dir(d) {
            Ok(r) => r.flatten().collect(),
            Err(_) => return,
        };
        ents.sort_by_key(|e| e.file_name());
        for e in ents {
            if !e.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let p = e.path();
            if e.file_name().to_string_lossy().to_lowercase() == "program" {
                found.push(p);
            } else if depth < 3 {
                walk(&p, depth + 1, found);
            }
        }
    }
    walk(&own, 0, &mut deep);
    for d in [own.clone(), own.join("program"), own.join("LibreOffice").join("program")].into_iter().chain(deep) {
        list.push((d, "own"));
    }
    if win || m.env("BOB_FAKE_WIN").is_some_and(|v| !v.is_empty()) {
        let bases: Vec<PathBuf> = [m.env("ProgramFiles"), m.env("ProgramW6432"), m.env("ProgramFiles(x86)")]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .chain(m.env("LOCALAPPDATA").filter(|s| !s.is_empty()).map(|l| Path::new(l).join("Programs")))
            .collect();
        for b in bases {
            for n in ["LibreOffice", "OpenOffice 4", "OpenOffice.org 3"] {
                list.push((b.join(n).join("program"), "pc"));
            }
        }
        for b in [PathBuf::from("C:\\PortableApps"), m.home_dir.join("PortableApps")] {
            list.push((b.join("LibreOfficePortable").join("App").join("libreoffice").join("program"), "pc"));
        }
    } else {
        for d in ["/usr/lib/libreoffice/program", "/opt/libreoffice/program", "/usr/lib64/libreoffice/program", "/Applications/LibreOffice.app/Contents/MacOS"] {
            list.push((PathBuf::from(d), "pc"));
        }
        list.push((m.home_dir.join("Applications").join("LibreOffice.app").join("Contents").join("MacOS"), "pc"));
        list.push((PathBuf::from("/Applications/OpenOffice.app/Contents/MacOS"), "pc"));
    }
    for (dir, w) in list {
        // The computer's own places ("pc") are asked through the Machine; Bob's own folders are read directly.
        let exists = |p: &Path| if w == "pc" { (m.outside_exists)(p) } else { js::exists(p) };
        let read = |p: &Path| if w == "pc" { (m.outside_read)(p) } else { std::fs::read_to_string(p).ok() };
        let Some(soffice) = ["soffice.exe", "soffice", "soffice.bin"].iter().map(|n| dir.join(n)).find(|p| exists(p)) else { continue };
        // A Python beside it, or (Mac, Linux) the system's python3: there always is one off Windows.
        let py = ["python.exe", "python", "python3"].iter().any(|n| exists(&dir.join(n))) || (dir.ends_with("Contents/MacOS") && exists(&dir.join("..").join("Resources").join("python"))) || !win;
        if !py {
            continue;
        }
        let open = js::ps(&dir).to_lowercase().contains("openoffice");
        return Some(Found { exe: js::ps(&soffice), where_: w, name: if open { "Apache OpenOffice".into() } else { "LibreOffice".into() }, version: office_version(&dir, &read), dir: js::ps(&dir) });
    }
    None
}

/// parts3d.js findOpenscad.
pub(crate) fn find_openscad(cfg: &Value, m: &Machine) -> Option<Found> {
    let f = |exe: PathBuf, w| Some(Found { exe: js::ps(&exe), where_: w, name: String::new(), version: String::new(), dir: String::new() });
    if let Some(e) = m.env("BOB_OPENSCAD").filter(|e| !e.is_empty() && is_file(Path::new(e))) {
        return f(e.into(), "set");
    }
    let os = m.os();
    let names: &[&str] = if os == "win" { &["openscad.com", "openscad.exe"] } else { &["openscad", "OpenSCAD"] };
    if truthy(get(cfg, "agentDir")) {
        let own = agent_dir(cfg).join("openscad");
        for d in std::iter::once(own.clone()).chain(kids(&own).into_iter().map(|n| own.join(n))) {
            for n in names {
                if is_file(&d.join(n)) {
                    return f(d.join(n), "own");
                }
            }
        }
        if os == "linux" {
            if let Some(img) = kids(&own).into_iter().find(|n| n.to_lowercase().ends_with(".appimage")) {
                if is_file(&own.join(&img)) {
                    return f(own.join(img), "own");
                }
            }
        }
    }
    if os == "win" {
        let bases: Vec<PathBuf> = [m.env("ProgramFiles"), m.env("ProgramFiles(x86)")]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .chain(m.env("LOCALAPPDATA").filter(|s| !s.is_empty()).map(|l| Path::new(l).join("Programs")))
            .collect();
        for b in bases {
            for sub in ["OpenSCAD", "OpenSCAD (Nightly)"] {
                for n in names {
                    if is_file(&b.join(sub).join(n)) {
                        return f(b.join(sub).join(n), "pc");
                    }
                }
            }
        }
    }
    if os == "mac" {
        for app in [PathBuf::from("/Applications/OpenSCAD.app"), Path::new(m.env("HOME").unwrap_or("")).join("Applications").join("OpenSCAD.app"), PathBuf::from("/Applications/OpenSCAD-Nightly.app")] {
            let p = app.join("Contents").join("MacOS").join("OpenSCAD");
            if is_file(&p) {
                return f(p, "pc");
            }
        }
    }
    for d in path_dirs(m) {
        for n in names {
            let p = Path::new(&d).join(n);
            if is_file(&p) {
                return f(p, "pc");
            }
        }
    }
    None
}

/// Whether the OpenSCAD found is Bob's own copy (installOpenscad's check after unpacking).
pub(crate) fn openscad_is_own(cfg: &Value, m: &Machine) -> bool {
    find_openscad(cfg, m).is_some_and(|f| f.where_ == "own")
}

/// platform.js onPath.
fn on_path(m: &Machine, name: &str) -> Option<PathBuf> {
    m.on_path(name)
}

// ---------------------------------------------------------------- engines.js

/// engineExe: where an engine's program is, or None.
pub fn engine_exe(cfg: &Value, m: &Machine, e: &Value) -> Option<PathBuf> {
    let dir = agent_dir(cfg).join(s(e, "dir"));
    let names: Vec<String> = std::iter::once(s(e, "exe").to_string()).chain(e["aka"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from))).collect();
    for sub in ["", "bin", "Release"] {
        for n in &names {
            let p = if sub.is_empty() { dir.join(n) } else { dir.join(sub).join(n) };
            if js::exists(&p) {
                return Some(p);
            }
        }
    }
    if m.os() == "linux" {
        for n in &names {
            if let Some(p) = on_path(m, n) {
                return Some(p);
            }
        }
    }
    let set = match s(e, "id") {
        "llamacpp" => at(cfg, &["llamacpp", "exe"]),
        "sdcpp" => at(cfg, &["painter", "sdcpp", "exe"]),
        "whispercpp" if at(cfg, &["stt", "provider"]).and_then(Value::as_str) == Some("whispercpp") => at(cfg, &["stt", "exe"]),
        "piper" => at(cfg, &["tts", "exe"]),
        _ => None,
    };
    set.and_then(Value::as_str).filter(|p| !p.is_empty() && is_file(Path::new(p))).map(PathBuf::from)
}

fn marker(folder: &Path, id: &str) -> Option<Value> {
    js::read_json_strict(&folder.join(format!("bob-{id}.json"))).filter(|v| truthy(Some(v)))
}

fn ready_of(cfg: &Value, m: &Machine, e: &Value) -> Option<bool> {
    Some(match s(e, "ready") {
        "" => return None,
        "audio" => {
            let (a, b) = audio_ready(cfg, m);
            a || b
        }
        "model3d" => model3d_ready(cfg, m),
        "kokoro" => voices_ready(cfg, m).0,
        "chatterbox" => voices_ready(cfg, m).1,
        "uv" => on_path(m, &m.exe_name("uvx")).is_some() || (truthy(get(cfg, "agentDir")) && js::exists(&workshop_dir(cfg).join(m.exe_name("uvx")))),
        "ffmpeg" => find_ffmpeg(cfg, m).is_some(),
        "office" => find_office(cfg, m).is_some(),
        "openscad" => find_openscad(cfg, m).is_some(),
        _ => false,
    })
}

pub(crate) fn found_of(cfg: &Value, m: &Machine, e: &Value) -> String {
    match s(e, "found") {
        "ffmpeg" => find_ffmpeg(cfg, m).filter(|f| f.where_ != "own").map(|f| format!("found on this replicant matrix ({})", f.exe)).unwrap_or_default(),
        "openscad" => find_openscad(cfg, m).filter(|f| f.where_ != "own").map(|f| format!("found on this replicant matrix ({})", f.exe)).unwrap_or_default(),
        "office" => find_office(cfg, m)
            .filter(|f| f.where_ != "own")
            .map(|f| format!("found on this replicant matrix: {}{}", f.name, if f.version.is_empty() { String::new() } else { format!(" {}", f.version) }))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// engineStatus: the Engines list.
pub fn engine_status(cfg: &Value, m: &Machine) -> Vec<Value> {
    let ad = agent_dir(cfg);
    let lab_off = cfg.get("computerLab") == Some(&json!(false));
    engines_for(m)
        .into_iter()
        .filter(|e| !(is_true(e.get("labOnly")) && lab_off))
        .map(|e| {
            let id = s(&e, "id");
            let dir = s(&e, "dir");
            let folder = ad.join(dir);
            let shared = is_true(e.get("shared"));
            let installed = ready_of(cfg, m, &e).unwrap_or_else(|| engine_exe(cfg, m, &e).is_some());
            let bundled = id == "llamacpp" && marker(&ad.join("llama.cpp"), "llamacpp").is_some_and(|j| is_true(j.get("bundled")));
            let mark = marker(&folder, id);
            let version_fn = if id == "libreoffice" { find_office(cfg, m).map(|o| o.version).filter(|v| !v.is_empty()).map(Value::from) } else { None };
            let version = mark.as_ref().and_then(|j| j.get("version")).filter(|v| truthy(Some(v))).cloned().or(version_fn).unwrap_or(Value::Null);
            let prev = ad.join(format!("{dir}.previous"));
            let previous = if shared {
                Value::Null
            } else {
                marker(&prev, id).and_then(|j| j.get("version").filter(|v| truthy(Some(v))).cloned()).unwrap_or_else(|| if js::exists(&prev) { json!("the one before") } else { Value::Null })
            };
            let found = found_of(cfg, m, &e);
            let blocked = js::read_json_strict(&ad.join("engine-blocked.json"))
                .filter(|r| truthy(Some(r)) && truthy(get(r, "engine")) && js::string(get(r, "engine")) == id)
                .map(|b| json!({ "version": js::string_or_empty(get(&b, "version")), "windows": is_true(b.get("windows")), "manual": is_true(b.get("manual")) }))
                .unwrap_or(Value::Null);
            let incomplete = if !shared && truthy(get(cfg, "agentDir")) {
                let f = ad.join(format!("{dir}.incomplete")).join("bob-incomplete.json");
                std::fs::read_to_string(&f)
                    .ok()
                    .and_then(|t| serde_json::from_str::<Value>(t.strip_prefix('\u{feff}').unwrap_or(&t)).ok())
                    .filter(|j| j.get("missing").and_then(Value::as_array).is_some_and(|a| !a.is_empty()))
                    .map(|h| {
                        let parts: Vec<String> = h["missing"].as_array().unwrap().iter().map(|p| js::string(Some(p))).collect();
                        let what = parts
                            .iter()
                            .map(|p| match p.as_str() {
                                "exe" => "the engine program (llama-server)".to_string(),
                                "llama" => "the llama.cpp library files (ggml)".to_string(),
                                "runtime" => "the CUDA runtime files".to_string(),
                                o => o.to_string(),
                            })
                            .collect::<Vec<_>>()
                            .join(" and ");
                        json!({ "missing": h["missing"], "what": what, "version": at(&h, &["mark", "version"]).filter(|v| truthy(Some(v))).cloned().unwrap_or(json!("")) })
                    })
                    .unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            let mut o = Map::new();
            for k in ["id", "name", "what", "sizeGB", "available", "note"] {
                o.insert(k.into(), e[k].clone());
            }
            o.insert("installed".into(), json!(installed));
            o.insert("bundled".into(), json!(bundled));
            o.insert("version".into(), version);
            o.insert("pinned".into(), e["pinned"].clone());
            o.insert("tested".into(), e["tested"].clone());
            o.insert("basedOn".into(), if s(&e, "base").is_empty() { Value::Null } else { mark.as_ref().and_then(|j| j.get("base")).filter(|v| truthy(Some(v))).cloned().unwrap_or(Value::Null) });
            o.insert("group".into(), e["group"].clone());
            o.insert("canSwap".into(), json!(!shared && !is_true(e.get("install")) && !is_true(e.get("after"))));
            o.insert("previous".into(), previous);
            o.insert("own".into(), json!(!shared && !is_true(e.get("install")) && js::exists(&folder) && found.is_empty()));
            o.insert("found".into(), json!(found));
            o.insert("pin".into(), e["pin"].clone());
            o.insert("folder".into(), json!(js::ps(&folder)));
            o.insert("blocked".into(), blocked);
            o.insert("incomplete".into(), incomplete);
            Value::Object(o)
        })
        .collect()
}

/// config.js brainEngineBuilt: Brain Engine has a build for Windows and x64 Linux.
pub fn brain_engine_built(m: &Machine) -> bool {
    m.platform == "win32" || (m.platform == "linux" && m.arch == "x64")
}

/// engineChoices.
pub fn engine_choices(cfg: &Value, m: &Machine) -> Value {
    let now = if cfg["engine"] == "ollama" {
        "ollama"
    } else {
        let exe = at(cfg, &["llamacpp", "exe"]).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_default();
        let be = js::resolve(&agent_dir(cfg).join("brain-engine"));
        let inside = !exe.is_empty() && {
            let e = js::resolve(Path::new(&exe));
            e != be && e.starts_with(&be)
        };
        if inside {
            "brainengine"
        } else {
            "llamacpp"
        }
    };
    let only = if brain_engine_built(m) { "brainengine" } else { "llamacpp" };
    let lab = cfg.get("labEngine").and_then(Value::as_str).filter(|l| ["", "brainengine", "llamacpp"].contains(l)).unwrap_or("");
    json!({ "brainsNow": now, "brainsPick": only, "only": only, "lab": lab })
}

/// checkEngine: one run with --help (it prints and exits, loading nothing).
fn check_engine(cfg: &Value, m: &Machine, id: &str) -> Value {
    let e = engines_for(m).into_iter().find(|e| s(e, "id") == id).unwrap_or(json!({}));
    let Some(exe) = (!s(&e, "exe").is_empty()).then(|| engine_exe(cfg, m, &e)).flatten() else {
        return json!({ "id": id, "ok": false, "why": "not downloaded yet" });
    };
    use std::process::{Command, Stdio};
    let kid = Command::new(&exe).arg("--help").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut kid = match kid {
        Ok(k) => k,
        Err(err) => {
            let code = match err.kind() {
                std::io::ErrorKind::NotFound => "ENOENT".to_string(),
                std::io::ErrorKind::PermissionDenied => "EACCES".to_string(),
                // libuv's word on Windows for a file that is not a program (ERROR_BAD_EXE_FORMAT).
                _ if cfg!(windows) && err.raw_os_error() == Some(193) => "EFTYPE".to_string(),
                _ => err.to_string(),
            };
            return json!({ "id": id, "ok": false, "why": format!("it couldn't be started ({code})") });
        }
    };
    // The output is read as it comes, so a chatty --help never fills the pipe and stalls.
    let take = |r: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut b);
            }
            b
        })
    };
    let out = take(kid.stdout.take().map(|x| Box::new(x) as Box<dyn std::io::Read + Send>));
    let err = take(kid.stderr.take().map(|x| Box::new(x) as Box<dyn std::io::Read + Send>));
    let start = std::time::Instant::now();
    let status = loop {
        match kid.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) if start.elapsed() < Duration::from_secs(20) => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = kid.kill();
                let _ = kid.wait();
                break None;
            }
        }
    };
    let Some(status) = status else { return json!({ "id": id, "ok": false, "why": "it didn't answer within 20 seconds" }) };
    let said = String::from_utf8_lossy(&[out.join().unwrap_or_default(), err.join().unwrap_or_default()].concat()).into_owned();
    let code = status.code().map(|c| c as u32).unwrap_or(0);
    if code >= 0xC000_0000 {
        return json!({ "id": id, "ok": false, "why": format!("it stopped as it started (code 0x{code:X}), usually a missing runtime file") });
    }
    if js::trim(&said).is_empty() {
        return json!({ "id": id, "ok": false, "why": "it started but said nothing" });
    }
    json!({ "id": id, "ok": true })
}

/// GET /api/engines/check.
pub fn engines_check(b: &Brain, _c: &Call) -> Reply {
    let cfg = b.cfg();
    let checks: Vec<Value> = ["llamacpp", "sdcpp", "whispercpp"].iter().map(|id| check_engine(&cfg, &b.machine, id)).collect();
    Reply::ok(json!({ "checks": checks }))
}

// ---------------------------------------------------------------- capabilities.js

/// stt.js sttProvider.
pub fn stt_provider(cfg: &Value, m: &Machine) -> String {
    let def = if m.platform == "darwin" { "brainengine" } else { "whispercpp" };
    let p = at(cfg, &["stt", "provider"]).filter(|v| truthy(Some(v))).map(|v| js::string(Some(v))).unwrap_or_else(|| def.into());
    let ollama_on = cfg.get("useOllama") == Some(&json!(true)) || cfg["engine"] == "ollama";
    if p == "ollama" && !ollama_on {
        return def.into();
    }
    if ["brainengine", "whispercpp", "http", "ollama"].contains(&p.as_str()) {
        p
    } else {
        def.into()
    }
}

/// hearing.js Ears.ready: the brain that hears, its reader file and the engine are all here.
pub(crate) fn ears_ready(cfg: &Value, m: &Machine, model: &str) -> bool {
    let Some(c) = cfg.as_object() else { return false };
    let files = catalog_file_for(c, model);
    let ok = files.is_some_and(|f| {
        let g = f.get("gguf").and_then(Value::as_str).unwrap_or("");
        let p = f.get("mmproj").and_then(Value::as_str).unwrap_or("");
        !g.is_empty() && !p.is_empty() && js::exists(Path::new(g)) && js::exists(Path::new(p))
    });
    let exe = at(cfg, &["llamacpp", "exe"]).filter(|v| truthy(Some(v))).map(|v| PathBuf::from(js::string(Some(v)))).unwrap_or_else(|| agent_dir(cfg).join("llama.cpp").join(m.exe_name("llama-server")));
    ok && js::exists(&exe)
}

fn sdcpp_ready(cfg: &Value, kind: &str) -> bool {
    let sd = at(cfg, &["painter", "sdcpp"]).cloned().unwrap_or(json!({}));
    let Some(spec) = sd.get(kind).filter(|v| truthy(Some(v))) else { return false };
    if !exists_str(get(&sd, "exe")) {
        return false;
    }
    let files: Vec<&Value> = ["diffusionModel", "model", "vae", "llm", "llmVision", "t5xxl", "clipL", "audioVae", "embeddingsConnectors"].iter().filter_map(|k| get(spec, k)).filter(|v| truthy(Some(v))).collect();
    !files.is_empty() && files.iter().all(|f| exists_str(Some(f)))
}

/// capabilities(cfg): what Bob can do on this computer right now.
pub fn capabilities(cfg: &Value, m: &Machine) -> Value {
    let stt = cfg.get("stt").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!({}));
    let ollama_on = cfg.get("useOllama") == Some(&json!(true)) || cfg["engine"] == "ollama";
    let hearing = match stt_provider(cfg, m).as_str() {
        "whispercpp" => {
            let exe = if truthy(get(&stt, "exe")) { PathBuf::from(js::string(get(&stt, "exe"))) } else { agent_dir(cfg).join("whisper.cpp").join(m.exe_name("whisper-cli")) };
            js::exists(&exe) && exists_str(get(&stt, "model"))
        }
        "http" => truthy(get(&stt, "url")),
        "ollama" => {
            let name = if truthy(get(&stt, "model")) { js::string(get(&stt, "model")) } else { "gemma4:e4b".into() };
            let mut it = name.split(':');
            let (mo, tag) = (it.next().unwrap_or(""), it.next().unwrap_or("latest"));
            let base = at(cfg, &["llamacpp", "ollamaModelsDir"]).filter(|v| truthy(Some(v))).map(|v| PathBuf::from(js::string(Some(v)))).unwrap_or_else(|| agent_dir(cfg).join("models"));
            ollama_on && js::exists(&base.join("manifests").join("registry.ollama.ai").join("library").join(mo).join(tag))
        }
        _ => {
            let model = if s(&stt, "provider") == "brainengine" && truthy(get(&stt, "model")) { js::string(get(&stt, "model")) } else { "gemma4-e4b".into() };
            ears_ready(cfg, m, &model)
        }
    };
    let p = cfg.get("painter").filter(|v| truthy(Some(v))).cloned().unwrap_or(json!({}));
    let maestro = |k: &str| at(cfg, &["maestro", "enabled"]).is_some_and(|v| truthy(Some(v))) && at(cfg, &["maestro", k]).is_some_and(|v| truthy(Some(v)));
    let pictures = match s(&p, "engine") {
        "sdcpp" => sdcpp_ready(cfg, "image"),
        "maestro" => maestro("image"),
        _ => exists_str(at(cfg, &["comfy", "workflowFile"])),
    };
    let video = sdcpp_ready(cfg, "video") || maestro("video");
    let edits = sdcpp_ready(cfg, "edit");
    let (music, sfx) = audio_ready(cfg, m);
    json!({
        "hearing": hearing, "pictures": pictures || edits, "video": video, "edits": edits, "voice": tts_ready(cfg, m), "music": music, "sfx": sfx,
        "model3d": cfg.get("model3d") == Some(&json!(true)) && model3d_ready(cfg, m), "workshop": at(cfg, &["workshop", "enabled"]) == Some(&json!(true))
    })
}

/// GET /api/capabilities.
pub fn get_capabilities(b: &Brain, _c: &Call) -> Reply {
    Reply::ok(capabilities(&b.cfg(), &b.machine))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_computer_has_the_whole_list() {
        for k in ["win-x64", "mac-arm64", "mac-x64", "linux-x64", "linux-arm64"] {
            assert_eq!(engines_table()["computers"][k].as_array().map(Vec::len), Some(13), "{k}");
        }
    }

    #[test]
    fn nothing_is_installed_in_an_empty_home() {
        let m = Machine::test();
        let cfg = json!({ "agentDir": "/nonexistent-bob", "engine": "llamacpp" });
        let st = engine_status(&cfg, &m);
        let llama = st.iter().find(|e| e["id"] == "llamacpp").unwrap();
        assert_eq!(llama["installed"], json!(false));
        // Built with the computer's own separator, as engine_status does.
        let folder = std::path::Path::new("/nonexistent-bob").join("llama.cpp");
        assert_eq!(llama["folder"], json!(folder.to_string_lossy()));
        assert_eq!(check_engine(&cfg, &m, "llamacpp"), json!({ "id": "llamacpp", "ok": false, "why": "not downloaded yet" }));
        assert_eq!(engine_choices(&cfg, &m), json!({ "brainsNow": "llamacpp", "brainsPick": "brainengine", "only": "brainengine", "lab": "" }));
    }

    #[test]
    fn hearing_falls_back_to_the_default_ears() {
        let mut m = Machine::test();
        assert_eq!(stt_provider(&json!({ "stt": { "provider": "ollama" } }), &m), "whispercpp");
        m.platform = "darwin".into();
        assert_eq!(stt_provider(&json!({}), &m), "brainengine");
    }
}
